use crate::config::Config;
use crate::db::{Db, Message};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

/// 配对码有效期：每 30 秒自动换一次。
const PAIR_CODE_TTL_MS: i64 = 30_000;
/// 旧配对码的宽限时间：手机扫码/手输可能刚好卡在换码前后，给三轮缓冲。
const PAIR_CODE_GRACE_MS: i64 = 90_000;
/// 动态配对码：当前码 + 最近三分钟内的旧码（宽限期内仍然可用）。
struct PairCodeState {
    current: String,
    issued: i64,
    previous: Vec<(String, i64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PairStatus {
    Pending,
    /// 令牌 + 客户端签名密钥（一起返回给手机，之后每个请求都要签名）
    Approved { token: String, client_key: String },
    Denied,
}

#[derive(Clone, Debug)]
pub struct PendingPair {
    pub id: String,
    pub name: String,
    pub mac: Option<String>,
    pub ip: String,
    pub created: i64,
    /// 发起配对时提交的 6 位配对码：用于给证书指纹生成 HMAC 证明。
    /// 只在内存里活到配对结束，不落盘、不写日志。
    pub code: String,
    pub status: PairStatus,
    /// true = 异地访问密钥配对（弹窗文案据此区分），false = 动态配对码配对。
    pub remote: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Notice {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub path: Option<String>,
    pub created: i64,
}

/// 批量接收文件的汇总缓冲。
///
/// 以前每个文件都直接弹一次系统通知（每次还起一个 PowerShell 进程），
/// 传 200 个文件就是 200 个进程 + 200 个浮层，机器直接卡死。
/// 现在先把它们堆在这里，等安静下来（或每 4 秒）合并成一条。
#[derive(Clone, Debug, Default)]
struct UploadBatch {
    files: u64,
    bytes: u64,
    dirs: u64,
    first: String,
    last: String,
    last_path: String,
    folder: Option<String>,
    last_push: i64,
    last_flush: i64,
}

#[derive(Clone, Debug)]
pub struct OnlineInfo {
    pub conns: u32,
    pub last_seen: i64,
    pub name: String,
    pub ip: String,
}

/// 一台设备同时占用的传输槽（局域网最多 8，公网最多 2）。
/// 释放靠 Drop：HTTP 流式响应结束/客户端断开时自动归还。
pub struct TransferSlot {
    _device: tokio::sync::OwnedSemaphorePermit,
    _global: tokio::sync::OwnedSemaphorePermit,
}

pub struct AppState {
    pub cfg: RwLock<Config>,
    pub db: Db,
    pub events: broadcast::Sender<String>,
    /// 设备被删除/拉黑时广播 token_hash 或 IP，已建立的 WebSocket 收到后立即断开。
    pub revoked: broadcast::Sender<String>,
    /// 每台设备的定向实时通道：`/api/push` 只发给选中的设备，
    /// 文件名/目录结构不会像广播那样被其他设备看到。
    push_sockets: Mutex<HashMap<String, Vec<(u64, tokio::sync::mpsc::UnboundedSender<String>)>>>,
    /// 定向通道连接序号（一台设备可能同时有多条实时连接）。
    ws_conn_seq: AtomicU64,
    /// 当前在线的设备（同时可能有多条实时连接）。
    online: Mutex<HashMap<String, OnlineInfo>>,
    /// 每台设备的传输并发槽：避免一台手机开 16 条连接把别的设备挤死。
    transfer_slots: Mutex<HashMap<String, Arc<tokio::sync::Semaphore>>>,
    /// 全局传输并发上限（所有设备加起来）。
    global_transfer: Arc<tokio::sync::Semaphore>,
    /// 当前 HTTPS 叶子证书的 SHA-256 指纹（服务启动后写入）。
    pub tls_fp: RwLock<String>,
    pub started: Instant,
    /// 最近消息缓存（UI 直接读，避免每帧查库）
    pub msgs: Mutex<Vec<Message>>,
    /// 设备表版本号，变化后 UI 重新加载
    pub dev_ver: AtomicU64,
    /// 文件系统版本号，任何写操作后自增，UI 比较后刷新列表
    pub fs_ver: AtomicU64,
    /// 下发任务版本号：创建/进度/结束/取消后自增，界面只在变化时重新读任务表
    pub push_ver: AtomicU64,
    /// 环形日志（UI 展示）
    pub log: Mutex<Vec<String>>,
    pub mac_hash: String,
    /// HTTP 监听是否已就绪（绑定失败时为 false，UI 用）
    pub up: AtomicBool,
    /// 实际正在监听的端口（0 = 还没启动监听）。改端口后配置里是新端口，
    /// 但重启前监听/发现仍用这个实际端口，避免广播一个没人听的端口。
    pub bound_port: AtomicU16,
    /// 等待电脑端确认的配对请求
    pub pending: Mutex<Vec<PendingPair>>,
    /// 动态配对码（UI 展示、/api/pair 校验）
    pair: Mutex<PairCodeState>,
    /// 桌面内通知（右下角浮层）
    pub notices: Mutex<Vec<Notice>>,
    next_notice: AtomicU64,
    /// 待汇总的上传通知
    upload_batch: Mutex<Option<UploadBatch>>,
    /// 同一个目标路径的上传串行化（避免两个连接抢同一个 .hcupload 临时文件）
    upload_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// 已请求取消的批量上传 session：解压线程跑完后据此丢弃暂存目录、不落正式文件
    batch_cancels: Mutex<HashSet<String>>,
    /// 文件 SHA-256 缓存：路径 -> (大小, 修改时间ms, 摘要)。
    /// 大文件每算一次要一两秒，加上「大小+mtime」校验后可以放心复用。
    pub hash_cache: Mutex<HashMap<String, (u64, i64, String)>>,
    /// 分块上传的「半截 SHA-256」：临时文件 -> (已哈希到的偏移, hasher)。
    /// 每块边落盘边更新，最后一块不用再把整个文件从头读一遍算摘要
    /// （大文件上传后的「后摇」主要就是那次全量重读）。
    upload_hashes: Mutex<HashMap<String, (u64, sha2::Sha256)>>,
    /// 内网穿透（DDNS / frp）状态与后台线程句柄
    pub tunnel: Arc<crate::tunnel::TunnelManager>,
    /// Nginx 反向代理（测试）状态与子进程句柄
    pub nginx: Arc<crate::nginx::NginxManager>,
    /// 入站暴露面体检（只读）
    pub exposure: Arc<crate::exposure::ExposureManager>,
    /// Windows 防火墙接管（直接调用 netsh，静默）
    pub firewall: Arc<crate::firewall::FirewallManager>,
    /// 远程桌面会话登记（UI 展示、主动断开、连接上限）。
    pub remote: Arc<crate::remote::RemoteHub>,
    /// 客户端签名请求的 nonce 去重：`token_hash:nonce` -> 过期时间
    nonces: Mutex<HashMap<String, i64>>,
    /// 客户端验证失败计数：IP -> (次数, 首次失败时间)
    auth_fails: Mutex<HashMap<String, (u32, i64)>>,
}

/// 规范化并校验一个展示名称（设备自定义名 / 服务器名）。
fn normalize_display_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.chars().count() > 32 {
        return Err("名称最多 32 个字".into());
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("名称不能包含换行或控制字符".into());
    }
    Ok(name.to_string())
}

fn name_key(s: &str) -> String {
    s.trim().to_lowercase()
}

/// 给设备设置自定义名称（手机端或电脑端都走这里）。
///
/// - 空字符串 / 与自身型号相同 → 清空自定义，回退到型号名；
/// - 非空时必须与其他设备（自定义名或型号名）以及服务器名称都不重复（忽略大小写）；
/// - 保存后立即通知所有已通告设备刷新列表。返回更新后的设备。
pub fn set_device_custom_name(
    st: &Arc<AppState>,
    token_hash: &str,
    raw: &str,
) -> Result<crate::db::Device, String> {
    let mut d = st
        .db
        .get_device(token_hash)
        .map_err(|e| format!("读取设备失败：{e}"))?
        .ok_or_else(|| "设备不存在（可能已解除配对）".to_string())?;
    let old_base = d.base_name();
    let new_name = normalize_display_name(raw)?;
    if new_name.is_empty() || new_name == d.name.trim() {
        d.custom_name.clear();
    } else {
        let key = name_key(&new_name);
        let server_key = name_key(&st.cfg().server_name);
        if key == server_key {
            return Err(format!("名称「{new_name}」已被服务器使用，请换一个"));
        }
        for other in st.db.devices().unwrap_or_default() {
            if other.token_hash == d.token_hash {
                continue;
            }
            if name_key(&other.base_name()) == key || name_key(&other.name) == key {
                return Err(format!(
                    "名称「{new_name}」已被设备「{}」使用，请换一个",
                    other.display_name()
                ));
            }
        }
        d.custom_name = new_name;
    }
    st.db
        .put_device(&d.token_hash, &d)
        .map_err(|e| format!("保存设备名称失败：{e}"))?;
    st.bump_devices();
    crate::peer::broadcast_update(st);
    st.log(format!(
        "设备名称已更新：{} -> {}",
        old_base,
        d.base_name()
    ));
    Ok(d)
}

/// 电脑端修改服务器自己的名称：校验非空且不与任何设备重名；保存后立刻广播给手机。
pub fn set_server_name(st: &Arc<AppState>, raw: &str) -> Result<String, String> {
    let new_name = normalize_display_name(raw)?;
    if new_name.is_empty() {
        return Err("服务器名称不能为空".into());
    }
    let key = name_key(&new_name);
    for d in st.db.devices().unwrap_or_default() {
        if name_key(&d.base_name()) == key
            || name_key(&d.name) == key
            || name_key(&d.custom_name) == key
        {
            return Err(format!(
                "名称「{new_name}」已被设备「{}」使用，请换一个",
                d.display_name()
            ));
        }
    }
    let mut c = st.cfg();
    c.server_name = new_name.clone();
    c.save().map_err(|e| format!("保存服务器名称失败：{e}"))?;
    st.set_cfg(c);
    st.emit(serde_json::json!({
        "type": "server_update",
        "data": { "server_name": new_name }
    }));
    st.log(format!("服务器名称已更新为：{new_name}"));
    Ok(new_name)
}

/// 永久删除一台已配对设备：记下已删除指纹（再次配对必须电脑端同意）、
/// 删库、踢连接、作废下发任务、清理会话和互传文件。返回 (设备记录, 清理消息数)。
pub fn remove_device_permanently(
    st: &Arc<AppState>,
    token_hash: &str,
) -> Result<(Option<crate::db::Device>, usize), String> {
    let dev = st
        .db
        .get_device(token_hash)
        .map_err(|e| format!("读取设备失败：{e}"))?;
    if let Some(d) = &dev {
        if let Some(mac) = d.mac_hash.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            st.db
                .mark_deleted_device(mac)
                .map_err(|e| format!("记录删除状态失败：{e}"))?;
        }
    }
    st.db
        .delete_device(token_hash)
        .map_err(|e| format!("删除设备失败：{e}"))?;
    st.kick(token_hash);
    st.drop_push_for_device(token_hash);
    let n = st.clear_messages_for_device(token_hash);
    crate::peer::on_device_removed(st, token_hash);
    st.bump_devices();
    Ok((dev, n))
}

impl AppState {
    pub fn new(cfg: Config) -> anyhow::Result<Self> {
        Self::open(cfg, &crate::config::data_dir().join("httpcore.db"))
    }

    /// 读 SHA-256 缓存（大小或修改时间变了就当缓存失效）。
    pub fn hash_get(&self, abs: &str, size: u64, mtime: i64) -> Option<String> {
        let g = self.hash_cache.lock().ok()?;
        match g.get(abs) {
            Some((s, m, sha)) if *s == size && *m == mtime => Some(sha.clone()),
            _ => None,
        }
    }

    pub fn hash_put(&self, abs: &str, size: u64, mtime: i64, sha: String) {
        if let Ok(mut g) = self.hash_cache.lock() {
            // 别让缓存无限长：超过 4096 条先清掉（文件不多，重建也不贵）
            if g.len() > 4096 {
                g.clear();
            }
            g.insert(abs.to_string(), (size, mtime, sha));
        }
    }

    /// 指定数据库文件（测试用；生产走 [`AppState::new`]）。
    pub fn open(cfg: Config, db_path: &std::path::Path) -> anyhow::Result<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let db = Db::open(db_path)?;
        let (events, _) = broadcast::channel::<String>(256);
        let (revoked, _) = broadcast::channel::<String>(64);
        let recent = db.messages(None, None, 2000)?;
        // 注意：启动时**不再**自动合并/删除设备记录。
        // 以前的 dedup_devices() 会按指纹或「名字 + IP」删掉旧记录，
        // 用户手里的长期令牌正好指向被删的那条，服务端重启后就变成 401。
        // 现在的约定：已配对设备的令牌永久有效，只有设备页手动删除才会失效。
        let initial_code = crate::config::normalize_pair_code(&cfg.pair_code);
        let st = Self {
            msgs: Mutex::new(recent),
            dev_ver: AtomicU64::new(0),
            fs_ver: AtomicU64::new(0),
            push_ver: AtomicU64::new(0),
            log: Mutex::new(Vec::new()),
            mac_hash: crate::config::mac_hash(),
            cfg: RwLock::new(cfg),
            db,
            events,
            revoked,
            push_sockets: Mutex::new(HashMap::new()),
            ws_conn_seq: AtomicU64::new(1),
            online: Mutex::new(HashMap::new()),
            transfer_slots: Mutex::new(HashMap::new()),
            global_transfer: Arc::new(tokio::sync::Semaphore::new(128)),
            tls_fp: RwLock::new(String::new()),
            started: Instant::now(),
            up: AtomicBool::new(false),
            bound_port: AtomicU16::new(0),
            pending: Mutex::new(Vec::new()),
            pair: Mutex::new(PairCodeState {
                current: initial_code,
                issued: now_ms(),
                previous: Vec::new(),
            }),
            notices: Mutex::new(Vec::new()),
            next_notice: AtomicU64::new(1),
            upload_batch: Mutex::new(None),
            upload_locks: Mutex::new(HashMap::new()),
            batch_cancels: Mutex::new(HashSet::new()),
            hash_cache: Mutex::new(HashMap::new()),
            upload_hashes: Mutex::new(HashMap::new()),
            tunnel: Arc::new(crate::tunnel::TunnelManager::new()),
            nginx: Arc::new(crate::nginx::NginxManager::new()),
            exposure: Arc::new(crate::exposure::ExposureManager::new()),
            firewall: Arc::new(crate::firewall::FirewallManager::new()),
            remote: Arc::new(crate::remote::RemoteHub::new()),
            nonces: Mutex::new(HashMap::new()),
            auth_fails: Mutex::new(HashMap::new()),
        };
        Ok(st)
    }

    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    pub fn set_cfg(&self, c: Config) {
        *self.cfg.write().unwrap() = c;
        // 配置一变，证书可能要按新的域名/节点地址重签（DDNS 域名、frp 每条连接）。
        // 这里只置标记唤醒后台线程，不在 UI 线程里生成证书。
        crate::certs::poke();
    }

    pub fn tunnel(&self) -> Arc<crate::tunnel::TunnelManager> {
        self.tunnel.clone()
    }


    /// 记录一个请求 nonce；返回 false 表示重放（短时间内已见过）。
    /// 过期时间按客户端时钟偏差上限的两倍保存，正常请求不会撞上。
    pub fn accept_nonce(&self, device: &str, nonce: &str, ttl_ms: i64) -> bool {
        let key = format!("{device}:{nonce}");
        let now = now_ms();
        let mut g = self.nonces.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() > 8192 {
            let cutoff = now - ttl_ms;
            g.retain(|_, exp| *exp > cutoff);
            if g.len() > 8192 {
                // 极端高频攻击下直接清空：宁可放过一次重放，也不能吃光内存。
                g.clear();
            }
        }
        if let Some(exp) = g.get(&key) {
            if *exp > now {
                return false;
            }
        }
        g.insert(key, now + ttl_ms);
        true
    }

    /// 客户端签名验证失败计数；达到阈值返回 true（调用方可以拉黑来源 IP）。
    pub fn note_auth_fail(&self, ip: &str, window_ms: i64) -> u32 {
        if ip.is_empty() {
            return 0;
        }
        let now = now_ms();
        let mut g = self.auth_fails.lock().unwrap_or_else(|e| e.into_inner());
        // 顺手清理很久以前的记录，避免被扫描器塞满
        if g.len() > 4096 {
            let cutoff = now - window_ms * 3;
            g.retain(|_, (_, first)| *first > cutoff);
        }
        let e = g.entry(ip.to_string()).or_insert((0, now));
        if now - e.1 > window_ms {
            *e = (1, now);
        } else {
            e.0 = e.0.saturating_add(1);
        }
        e.0
    }

    pub fn clear_auth_fails(&self, ip: &str) {
        if ip.is_empty() {
            return;
        }
        self.auth_fails
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(ip);
    }

    pub fn set_tls_fingerprint(&self, fp: String) {
        *self.tls_fp.write().unwrap() = fp;
        // 换证书（自动续期/手动切换）后 mDNS TXT 里的 fp 也要跟着换，
        // 否则发现阶段会一直广播过期指纹（App 会因此拒绝已配对服务器）。
        crate::discovery::refresh(self);
    }

    pub fn tls_fingerprint(&self) -> String {
        self.tls_fp.read().map(|s| s.clone()).unwrap_or_default()
    }

    /// 通知所有已建立的实时通道：这个 token / IP 已经失效，立刻断开。
    /// 删除设备、拉黑、封 IP 时调用，避免“删了设备但旧连接还在收消息”。
    pub fn kick(&self, key: &str) {
        let _ = self.revoked.send(key.to_string());
    }

    pub fn log(&self, s: impl Into<String>) {
        let s = s.into();
        tracing::info!("{}", s);
        let mut g = self.log.lock().unwrap();
        g.push(format!("{} {}", chrono_like(), s));
        if g.len() > 300 {
            let cut = g.len() - 300;
            g.drain(..cut);
        }
    }

    /// 只写日志文件/控制台，不进 UI 的「最近日志」环形缓冲。
    /// HTTP 请求这种高频事件走这里：完整留档，但不会把业务日志挤出界面。
    pub fn log_quiet(&self, s: impl Into<String>) {
        tracing::info!("{}", s.into());
    }

    pub fn logs(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn emit(&self, v: serde_json::Value) {
        let _ = self.events.send(v.to_string());
    }

    pub fn push_message(&self, m: Message) {
        if let Err(e) = self.db.insert_message(&m) {
            self.log(format!("消息写入失败: {e}"));
            return;
        }
        {
            let mut g = self.msgs.lock().unwrap();
            g.push(m.clone());
            if g.len() > 2000 {
                let cut = g.len() - 2000;
                g.drain(..cut);
            }
        }
        self.emit(serde_json::json!({"type":"msg","data": m}));
        // 电脑端通知：手机发来的消息在窗口收起/最小化时弹系统通知（v1.37）。
        // 窗口可见时不弹（用户正在看界面，消息气泡/未读数字就够了）；
        // 无界面模式/测试里 window_background() 恒为 false，不会拉起通知进程。
        if m.from == "android" && self.cfg().notify_message && crate::win::window_background() {
            let who = if m.device.trim().is_empty() {
                "手机".to_string()
            } else {
                m.device.clone()
            };
            let body = if m.kind == "file" {
                match &m.file {
                    Some(f) => format!("{who} 发来文件：{}", f.name),
                    None => format!("{who} 发来一个文件"),
                }
            } else {
                let t = m
                    .text
                    .as_deref()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                let t: String = t.chars().take(120).collect();
                if t.is_empty() {
                    format!("{who} 发来一条消息")
                } else {
                    format!("{who}：{t}")
                }
            };
            crate::win::notify("HTTPcore · 新消息", &body, None);
        }
    }

    pub fn messages(&self) -> Vec<Message> {
        self.msgs.lock().unwrap().clone()
    }

    pub fn delete_message(&self, id: u64) -> bool {
        let ok = self.db.delete_message(id).unwrap_or(false);
        if ok {
            self.msgs.lock().unwrap().retain(|m| m.id != id);
            self.emit(serde_json::json!({"type":"msg_delete","id": id}));
        }
        ok
    }

    /// 文件/文件夹被删除后，把引用它的文件消息一并删掉。
    /// 反过来删消息只删记录，不会动文件。
    pub fn delete_messages_for_paths(&self, paths: &[String]) -> usize {
        if paths.is_empty() {
            return 0;
        }
        let all = self.db.messages(None, None, 20_000).unwrap_or_default();
        let mut ids = Vec::new();
        for m in all {
            let Some(f) = &m.file else { continue };
            let hit = paths.iter().any(|p| {
                if p.is_empty() {
                    return false;
                }
                f.path == *p || f.path.starts_with(&format!("{p}/"))
            });
            if hit {
                ids.push(m.id);
            }
        }
        let mut n = 0;
        for id in ids {
            if self.delete_message(id) {
                n += 1;
            }
        }
        n
    }

    pub fn clear_messages(&self) -> usize {
        let n = self.db.clear_messages().unwrap_or(0);
        self.msgs.lock().unwrap().clear();
        self.emit(serde_json::json!({"type":"msg_clear"}));
        n
    }

    pub fn devices(&self) -> Vec<crate::db::Device> {
        self.db.devices().unwrap_or_default()
    }

    // ---------------------------------------------------------- 在线状态 / 定向通道

    /// 实时通道建立：登记在线状态并返回只属于这台设备的接收端。
    pub fn register_ws(
        &self,
        token_hash: &str,
        ip: &str,
    ) -> (u64, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let conn = self.ws_conn_seq.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        {
            let mut g = self.push_sockets.lock().unwrap_or_else(|e| e.into_inner());
            g.entry(token_hash.to_string()).or_default().push((conn, tx));
        }
        let name = self
            .db
            .get_device(token_hash)
            .ok()
            .flatten()
            .map(|d| d.name)
            .unwrap_or_default();
        let mut o = self.online.lock().unwrap_or_else(|e| e.into_inner());
        let info = o.entry(token_hash.to_string()).or_insert_with(|| OnlineInfo {
            conns: 0,
            last_seen: 0,
            name: name.clone(),
            ip: ip.to_string(),
        });
        info.conns = info.conns.saturating_add(1);
        info.last_seen = now_ms();
        info.ip = ip.to_string();
        if info.name.is_empty() {
            info.name = name;
        }
        (conn, rx)
    }

    /// 实时通道断开：只有最后一条连接断开才算离线。
    pub fn unregister_ws(&self, token_hash: &str, conn: u64) {
        {
            let mut g = self.push_sockets.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(v) = g.get_mut(token_hash) {
                v.retain(|(id, tx)| *id != conn && !tx.is_closed());
                if v.is_empty() {
                    g.remove(token_hash);
                }
            }
        }
        let mut o = self.online.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(info) = o.get_mut(token_hash) {
            info.conns = info.conns.saturating_sub(1);
            info.last_seen = now_ms();
            if info.conns == 0 {
                o.remove(token_hash);
            }
        }
    }

    pub fn is_online(&self, token_hash: &str) -> bool {
        self.online
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(token_hash)
            .map(|i| i.conns > 0)
            .unwrap_or(false)
    }

    /// 尝试占用一个传输槽：局域网设备 8 条、公网设备 2 条，全局 128 条。
    /// 多台设备同时上传/下载时，每台各自受 8/2 条限制，全局上限给足，
    /// 避免第二三台设备刚开始传就被全局槽位挡住（429）。
    /// 拿不到返回 None，调用方回 429 让客户端稍后重试（不要排队等，
    /// 否则客户端的 60 秒读超时先触发，看起来像「下载卡死」）。
    pub fn try_transfer_slot(&self, device: &str, public: bool) -> Option<TransferSlot> {
        let key = format!("{}#{}", device, if public { "pub" } else { "lan" });
        let sem = {
            let mut g = self.transfer_slots.lock().unwrap_or_else(|e| e.into_inner());
            g.entry(key)
                .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(if public { 2 } else { 8 })))
                .clone()
        };
        let dev = sem.try_acquire_owned().ok()?;
        let global = self
            .global_transfer
            .clone()
            .try_acquire_owned()
            .ok()?;
        Some(TransferSlot { _device: dev, _global: global })
    }

    /// 在线设备快照（token_hash -> (连接数, 最后活跃, 名字, IP)）。
    pub fn online_snapshot(&self) -> HashMap<String, OnlineInfo> {
        self.online
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 只发给指定设备的所有实时连接；返回实际送达的连接数（0 = 不在线）。
    pub fn send_to_device(&self, token_hash: &str, msg: &str) -> usize {
        let mut g = self.push_sockets.lock().unwrap_or_else(|e| e.into_inner());
        let Some(v) = g.get_mut(token_hash) else {
            return 0;
        };
        let mut ok = 0;
        v.retain(|(_, tx)| match tx.send(msg.to_string()) {
            Ok(()) => {
                ok += 1;
                true
            }
            Err(_) => false,
        });
        if v.is_empty() {
            g.remove(token_hash);
        }
        ok
    }

    /// 设备从「已配对」里删除/拉黑：它的下发任务已经没人能完成，全部取消。
    pub fn drop_push_for_device(&self, token_hash: &str) {
        if let Ok(jobs) = self.db.push_jobs() {
            for mut j in jobs {
                if j.device == token_hash && matches!(j.status.as_str(), "queued" | "sent") {
                    j.status = "cancelled".into();
                    j.note = "设备已删除或被拉黑".into();
                    j.updated = now_ms();
                    let _ = self.db.put_push(&j);
                    crate::push::cleanup_staging(self, &j.staging);
                }
            }
        }
        let mut g = self.push_sockets.lock().unwrap_or_else(|e| e.into_inner());
        g.remove(token_hash);
        let mut o = self.online.lock().unwrap_or_else(|e| e.into_inner());
        o.remove(token_hash);
        self.bump_push();
    }

    pub fn bump_devices(&self) {
        self.dev_ver.fetch_add(1, Ordering::SeqCst);
    }

    /// 下发任务有变化（新建 / 进度 / 取消 / 结束）：界面据此刷新任务列表。
    pub fn bump_push(&self) {
        self.push_ver.fetch_add(1, Ordering::SeqCst);
    }

    pub fn push_version(&self) -> u64 {
        self.push_ver.load(Ordering::SeqCst)
    }

    /// 删除某台设备的整个会话（设备页删除设备时一并调用）。
    pub fn clear_messages_for_device(&self, device_id: &str) -> usize {
        let n = self.db.delete_messages_for_device(device_id).unwrap_or(0);
        if let Ok(mut g) = self.msgs.lock() {
            g.retain(|m| m.device_id != device_id);
        }
        if n > 0 {
            self.emit(serde_json::json!({"type":"msg_clear_device","device_id": device_id}));
        }
        n
    }

    /// 重新配对后把旧令牌的会话迁到新令牌：同一个手机不丢聊天记录。
    pub fn reassign_messages(&self, from: &str, to: &str) -> usize {
        if from.is_empty() || to.is_empty() || from == to {
            return 0;
        }
        let n = self.db.reassign_messages(from, to).unwrap_or(0);
        if n > 0 {
            if let Ok(mut g) = self.msgs.lock() {
                for m in g.iter_mut() {
                    if m.device_id == from {
                        m.device_id = to.to_string();
                    }
                }
            }
        }
        n
    }

    /// 文件系统有变化：通知 UI 与手机端刷新。
    pub fn touch_fs(&self, op: &str, path: &str) {
        self.fs_ver.fetch_add(1, Ordering::SeqCst);
        self.emit(serde_json::json!({"type":"fs","data":{"op":op,"path":path}}));
    }

    pub fn fs_version(&self) -> u64 {
        self.fs_ver.load(Ordering::SeqCst)
    }

    // ---------------------------------------------------------- 动态配对码

    /// 当前配对码（UI / 二维码用）。
    pub fn pair_code(&self) -> String {
        self.pair.lock().unwrap().current.clone()
    }

    /// 距离下一次自动换码还有几秒（UI 倒计时用）。
    pub fn pair_code_ttl_secs(&self) -> i64 {
        let g = self.pair.lock().unwrap();
        let left = (PAIR_CODE_TTL_MS - (now_ms() - g.issued)).max(0);
        (left + 999) / 1000
    }

    /// 校验配对码：当前码，以及宽限期内的旧码都算对。
    /// 这样手机扫码/手输晚了几秒也不会白白失败一次。
    /// 大小写不敏感：手机键盘自动大写，粘贴进来的小写也认。
    pub fn check_pair_code(&self, given: &str) -> bool {
        let given = crate::config::normalize_pair_code(given);
        if given.len() != 6 {
            return false;
        }
        let now = now_ms();
        let g = self.pair.lock().unwrap();
        if crate::config::normalize_pair_code(&g.current) == given {
            return true;
        }
        g.previous.iter().any(|(code, t)| {
            now - *t <= PAIR_CODE_GRACE_MS && crate::config::normalize_pair_code(code) == given
        })
    }

    /// 立即换一个新配对码，返回新码。
    /// `reason` 只影响日志：自动刷新不写日志，手动/配对成功会记录。
    pub fn rotate_pair_code(&self, reason: &str) -> String {
        let code = crate::config::gen_pair_code();
        let now = now_ms();
        {
            let mut g = self.pair.lock().unwrap();
            let old = std::mem::replace(&mut g.current, code.clone());
            g.issued = now;
            g.previous.push((old, now));
            g.previous.retain(|(_, t)| now - *t <= PAIR_CODE_GRACE_MS);
            // 旧码最多留 6 个，防止内存里越堆越多
            if g.previous.len() > 6 {
                let cut = g.previous.len() - 6;
                g.previous.drain(..cut);
            }
        }
        // 同步写进配置：这样重启服务端后 UI、二维码、测试脚本读到的是同一个码；
        // 30 秒一次的小文件写入，换来的是「重启后不会突然换码」。
        {
            let mut c = self.cfg.write().unwrap();
            c.pair_code = code.clone();
            let _ = c.save();
        }
        if !reason.is_empty() && reason != "自动刷新" {
            self.log(format!("配对码已刷新（{reason}）"));
        }
        code
    }

    // ---------------------------------------------------------- 配对确认

    pub fn add_pending(&self, p: PendingPair) {
        let mut g = self.pending.lock().unwrap();
        g.retain(|x| now_ms_i64() - x.created < 120_000);
        g.push(p);
    }

    pub fn pending_list(&self) -> Vec<PendingPair> {
        self.pending.lock().unwrap().clone()
    }

    pub fn set_pending(&self, id: &str, status: PairStatus) -> Option<PendingPair> {
        let mut g = self.pending.lock().unwrap();
        let mut found = None;
        for p in g.iter_mut() {
            if p.id == id {
                p.status = status.clone();
                found = Some(p.clone());
            }
        }
        found
    }

    pub fn get_pending(&self, id: &str) -> Option<PendingPair> {
        self.pending.lock().unwrap().iter().find(|p| p.id == id).cloned()
    }

    pub fn prune_pending(&self) {
        let mut g = self.pending.lock().unwrap();
        g.retain(|x| match x.status {
            PairStatus::Pending => now_ms_i64() - x.created < 120_000,
            _ => now_ms_i64() - x.created < 300_000,
        });
    }

    pub fn add_notice(&self, title: &str, body: &str, path: Option<String>) {
        let id = self.next_notice.fetch_add(1, Ordering::SeqCst);
        let mut g = self.notices.lock().unwrap();
        g.push(Notice {
            id,
            title: title.to_string(),
            body: body.to_string(),
            path,
            created: now_ms(),
        });
        if g.len() > 12 {
            let cut = g.len() - 12;
            g.drain(..cut);
        }
    }

    /// 取最近 12 秒内、最多 4 条通知（过期的顺手清掉）。
    pub fn notices(&self) -> Vec<Notice> {
        let now = now_ms();
        let mut g = self.notices.lock().unwrap();
        g.retain(|n| now - n.created < 12_000);
        g.iter().rev().take(4).cloned().collect()
    }

    pub fn dismiss_notice(&self, id: u64) {
        self.notices.lock().unwrap().retain(|n| n.id != id);
    }

    // ---------------------------------------------------------- 上传通知汇总

    /// 单个文件落盘：先攒着，稍后合并成一条通知。
    pub fn queue_upload_notice(&self, name: &str, size: u64, path: &str) {
        let now = now_ms();
        let mut g = self.upload_batch.lock().unwrap();
        if g.is_none() {
            *g = Some(UploadBatch { last_flush: now - 30_000, ..Default::default() });
        }
        let b = g.as_mut().unwrap();
        if b.files == 0 && b.dirs == 0 && b.folder.is_none() {
            b.first = name.to_string();
        }
        b.files += 1;
        b.bytes = b.bytes.saturating_add(size);
        b.last = name.to_string();
        b.last_path = path.to_string();
        b.last_push = now;
    }

    /// 打包上传解压完成：一条汇总通知（不再按文件刷屏）。
    ///
    /// `label` 形如「文件夹「照片」」/「12 个文件」/「压缩包「a.zip」」，直接拼在「收到 …」后面。
    pub fn queue_batch_notice(&self, label: &str, files: usize, dirs: usize, bytes: u64, path: &str) {
        let now = now_ms();
        let mut g = self.upload_batch.lock().unwrap();
        if g.is_none() {
            *g = Some(UploadBatch { last_flush: now - 30_000, ..Default::default() });
        }
        let b = g.as_mut().unwrap();
        b.folder = Some(label.to_string());
        b.files += files as u64;
        b.dirs += dirs as u64;
        b.bytes = b.bytes.saturating_add(bytes);
        if b.first.is_empty() {
            b.first = label.to_string();
        }
        b.last = label.to_string();
        b.last_path = path.to_string();
        b.last_push = now;
    }

    /// 到点就发一条汇总通知；返回是否真的发了。
    pub fn flush_upload_notice(&self, force: bool) -> bool {
        let now = now_ms();
        let (title, body, path) = {
            let mut g = self.upload_batch.lock().unwrap();
            let Some(b) = g.as_mut() else { return false };
            if b.files == 0 && b.dirs == 0 {
                *g = None;
                return false;
            }
            let idle = now - b.last_push;
            let since = now - b.last_flush;
            // 安静 0.9 秒，或最多攒 4 秒，就发一条
            if !force && idle < 900 && since < 4000 {
                return false;
            }
            let title = if b.files == 0 && b.dirs > 0 {
                format!("本轮接收 {} 个文件夹", b.dirs)
            } else if b.files <= 1 {
                "本轮接收 1 个文件".to_string()
            } else {
                format!("本轮接收 {} 个文件", b.files)
            };
            let body = if let Some(label) = &b.folder {
                if b.dirs > 0 {
                    format!("{label} · {} 个文件 · {} 个文件夹 · {}", b.files, b.dirs, fmt_bytes(b.bytes))
                } else {
                    format!("{label} · {} 个文件 · {}", b.files, fmt_bytes(b.bytes))
                }
            } else if b.files == 1 {
                format!("{} · {}", b.first, fmt_bytes(b.bytes))
            } else {
                format!("{} 等 {} 个文件 · {}", b.first, b.files, fmt_bytes(b.bytes))
            };
            let p = if b.last_path.is_empty() {
                None
            } else {
                Some(b.last_path.clone())
            };
            *g = None;
            (title, body, p)
        };
        self.add_notice(&title, &body, path.clone());
        if self.cfg().notify_upload {
            crate::win::notify(&format!("HTTPcore · {title}"), &body, path);
        }
        true
    }

    /// 同一目标路径的上传串行化：避免两个连接同时写同一个 `.hcupload`。
    pub fn upload_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut g = self.upload_locks.lock().unwrap();
        if g.len() > 256 {
            g.retain(|_, v| Arc::strong_count(v) > 1);
        }
        g.entry(key.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    /// 取回「半截摘要」：只有偏移完全对得上才能继续累加。
    pub fn upload_hash_take(&self, key: &str, offset: u64) -> Option<sha2::Sha256> {
        let mut g = self.upload_hashes.lock().ok()?;
        match g.get(key) {
            Some((off, _)) if *off == offset => g.remove(key).map(|(_, h)| h),
            _ => None,
        }
    }

    pub fn upload_hash_put(&self, key: &str, offset: u64, hasher: sha2::Sha256) {
        if let Ok(mut g) = self.upload_hashes.lock() {
            if g.len() > 256 {
                g.clear();
            }
            g.insert(key.to_string(), (offset, hasher));
        }
    }

    pub fn upload_hash_clear(&self, key: &str) {
        if let Ok(mut g) = self.upload_hashes.lock() {
            g.remove(key);
        }
    }

    /// 客户端点了「取消」：批量解压线程无法中途打断，但跑完后会检查这个标记，
    /// 直接丢弃暂存目录，不把半成品合并进共享目录。
    pub fn mark_batch_cancel(&self, session: &str) {
        let mut g = self.batch_cancels.lock().unwrap();
        if g.len() > 1024 {
            if let Some(old) = g.iter().next().cloned() {
                g.remove(&old);
            }
        }
        g.insert(session.to_string());
    }

    pub fn is_batch_cancel(&self, session: &str) -> bool {
        self.batch_cancels.lock().unwrap().contains(session)
    }

    pub fn clear_batch_cancel(&self, session: &str) {
        self.batch_cancels.lock().unwrap().remove(session);
    }

    pub fn pending_map(&self) -> HashMap<String, PendingPair> {
        self.pending.lock().unwrap().iter().map(|p| (p.id.clone(), p.clone())).collect()
    }
}

/// 后台自动换码：每 30 秒一次；即使没 UI 也照常轮换。
pub fn spawn_pair_code_rotator(st: Arc<AppState>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let due = {
                let g = st.pair.lock().unwrap();
                now_ms() - g.issued >= PAIR_CODE_TTL_MS
            };
            if due {
                st.rotate_pair_code("自动刷新");
            }
        }
    });
}

/// 上传通知汇总线程：把一批上传合并成一条系统通知 / 浮层，
/// 不再每个文件起一个 PowerShell 进程（那是批量上传卡顿的主因）。
pub fn spawn_upload_notify_worker(st: Arc<AppState>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(350));
        st.flush_upload_notice(false);
    });
}

/// 人类可读体积（通知文案用）。
pub fn fmt_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0usize;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n}{}", U[i])
    } else {
        format!("{v:.1}{}", U[i])
    }
}

/// 轻量时间戳（本地时区），避免引入 chrono。
pub fn chrono_like() -> String {
    fmt_local(now_ms(), false, true)
}

/// 本地时区相对 UTC 的偏移（秒）。Windows 上只用当前时区偏置，
/// 对聊天/日志这种近期时间足够；不做历史 DST 换算。
fn local_offset_secs() -> i64 {
    #[cfg(windows)]
    {
        use std::sync::OnceLock;
        static OFF: OnceLock<i64> = OnceLock::new();
        *OFF.get_or_init(|| unsafe {
            #[repr(C)]
            struct SystemTime {
                year: u16,
                month: u16,
                day_of_week: u16,
                day: u16,
                hour: u16,
                minute: u16,
                second: u16,
                milliseconds: u16,
            }
            #[repr(C)]
            struct TzInfo {
                bias: i32,
                standard_name: [u16; 32],
                standard_date: SystemTime,
                standard_bias: i32,
                daylight_name: [u16; 32],
                daylight_date: SystemTime,
                daylight_bias: i32,
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn GetTimeZoneInformation(tzi: *mut TzInfo) -> u32;
            }
            let mut tzi: TzInfo = std::mem::zeroed();
            let id = GetTimeZoneInformation(&mut tzi);
            if id == u32::MAX {
                return 0;
            }
            // UTC = local + bias，所以 local = UTC - bias。
            // 夏令时再加 DaylightBias（通常 -60）。
            let bias = tzi.bias + if id == 2 { tzi.daylight_bias } else { tzi.standard_bias };
            -(bias as i64) * 60
        })
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// 把 Unix 毫秒格式化成**本地**时间：`with_date` 决定带不带日期，`with_seconds` 决定带不带秒。
pub fn fmt_local(ms: i64, with_date: bool, with_seconds: bool) -> String {
    let secs = ms.div_euclid(1000) + local_offset_secs();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    if with_date {
        if with_seconds {
            format!("{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}")
        } else {
            format!("{m:02}-{d:02} {hh:02}:{mm:02}")
        }
    } else if with_seconds {
        format!("{hh:02}:{mm:02}:{ss:02}")
    } else {
        format!("{hh:02}:{mm:02}")
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn now_ms_i64() -> i64 {
    now_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_code_check_is_case_insensitive() {
        let base = std::env::temp_dir().join(format!("httpcore-pair-{}", uuid::Uuid::new_v4()));
        let mut cfg = Config::default();
        cfg.share_root = base.join("share").to_string_lossy().to_string();
        cfg.pair_code = "A2B3C4".into();
        let _ = std::fs::create_dir_all(&cfg.share_root);
        let st = AppState::open(cfg, &base.join("state.db")).unwrap();
        assert!(st.check_pair_code("A2B3C4"));
        assert!(st.check_pair_code("a2b3c4"), "手机输入小写也要认");
        assert!(st.check_pair_code(" A2B-3C4 "), "粘贴带空格/短横线也要认");
        assert!(!st.check_pair_code("A2B3C5"));
        assert!(!st.check_pair_code("A2B3C"));
    }

    #[test]
    fn uploads_notice_merges_into_one_round() {
        let base = std::env::temp_dir().join(format!("httpcore-state-{}", uuid::Uuid::new_v4()));
        let mut cfg = Config::default();
        cfg.share_root = base.join("share").to_string_lossy().to_string();
        cfg.notify_upload = false;
        let _ = std::fs::create_dir_all(&cfg.share_root);
        let st = AppState::open(cfg, &base.join("state.db")).unwrap();

        // 12 个单文件上传：只发一条「本轮接收 12 个文件」，不能 12 条弹窗
        for i in 0..12 {
            st.queue_upload_notice(&format!("f{i}.bin"), 1024, "share/x");
        }
        assert!(st.flush_upload_notice(true));
        let n = st.notices();
        assert_eq!(n.len(), 1, "同一轮上传只能有一条通知");
        assert_eq!(n[0].title, "本轮接收 12 个文件");

        // 批量打包上传也是一条汇总
        st.queue_batch_notice("文件夹「照片」", 5, 1, 4096, "share/照片");
        assert!(st.flush_upload_notice(true));
        let n = st.notices();
        assert_eq!(n[0].title, "本轮接收 5 个文件");

        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn device_custom_name_unique_and_display_priority() {
        let base = std::env::temp_dir().join(format!("httpcore-name-{}", uuid::Uuid::new_v4()));
        let mut cfg = Config::default();
        cfg.share_root = base.join("share").to_string_lossy().to_string();
        cfg.server_name = "书房电脑".into();
        let _ = std::fs::create_dir_all(&cfg.share_root);
        let st = Arc::new(AppState::open(cfg, &base.join("state.db")).unwrap());
        let mk = |hash: &str, name: &str, custom: &str, remark: &str| crate::db::Device {
            name: name.into(),
            custom_name: custom.into(),
            remark: remark.into(),
            token_hash: hash.into(),
            mac_hash: Some(format!("mac-{hash}")),
            created: 1,
            last_seen: 1,
            last_ip: "192.168.1.2".into(),
            blocked: false,
            client_key: String::new(),
            remote_allowed: true,
            audio_allowed: true,
            push_auto: true,
            announce: false,
            accept_files: false,
            manual_disconnect: false,
        };
        st.db.put_device("a", &mk("a", "Pixel 7", "", "")).unwrap();
        st.db
            .put_device("b", &mk("b", "Xiaomi 14", "备用机", ""))
            .unwrap();

        // 显示优先级：备注 > 自定义名称 > 型号名。
        let a = st.db.get_device("a").unwrap().unwrap();
        let b = st.db.get_device("b").unwrap().unwrap();
        assert_eq!(a.display_name(), "Pixel 7");
        assert_eq!(b.display_name(), "备用机");
        let mut b2 = b.clone();
        b2.remark = "大肥鱼的手机".into();
        assert_eq!(b2.display_name(), "大肥鱼的手机");

        // 自定义名称不能与其他设备（自定义名或型号名）、服务器名称重复。
        assert!(set_device_custom_name(&st, "a", "备用机").is_err());
        assert!(set_device_custom_name(&st, "a", "Xiaomi 14").is_err());
        assert!(set_device_custom_name(&st, "a", "书房电脑").is_err());
        let updated = set_device_custom_name(&st, "a", "主力机").unwrap();
        assert_eq!(updated.custom_name, "主力机");
        assert_eq!(updated.display_name(), "主力机");

        // 重新配对（同一指纹）保留自定义名称。
        let b3 = crate::state::set_device_custom_name(&st, "b", "备用机").unwrap();
        assert_eq!(b3.base_name(), "备用机");

        // 空名称 / 与型号相同 → 恢复型号名。
        let reset = set_device_custom_name(&st, "a", "").unwrap();
        assert_eq!(reset.base_name(), "Pixel 7");
        let reset = set_device_custom_name(&st, "a", "Pixel 7").unwrap();
        assert!(reset.custom_name.is_empty());

        // 删除设备后记录已删除指纹：再次连接必须电脑端同意。
        let (removed, _) = remove_device_permanently(&st, "b").unwrap();
        assert!(removed.is_some());
        assert!(st.db.was_device_deleted("mac-b"));
        assert!(st.db.get_device("b").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

}
