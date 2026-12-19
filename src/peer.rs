//! 设备间通信（「通告此设备」之间）：消息与文件都经服务端中转、落库。
//!
//! 安全护栏：
//! - 双方都必须开启「通告此设备」（announce），任一方关闭就看不到也发不了；
//! - 双方都不能被拉黑；
//! - 接收文件方必须开启「允许接受其他设备发送的文件」（accept_files，默认关闭），
//!   且发送方/接收方在发送与下载时各校验一次（防止中途改设置绕过）；
//! - 每条消息/文件发送限速，文本长度、文件名、文件大小都有上限；
//! - 文件落到服务端私有目录 `data/peer-files/`，只有会话双方能通过鉴权接口下载，
//!   不会出现在共享目录或 `/api/fs/*` 里；
//! - 过期文件（7 天）与删除设备的关联文件会清理。

use crate::db::{Device, PeerFile, PeerFileRef, PeerMessage};
use crate::state::{now_ms, AppState};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// 单条设备间文本消息上限（字符）。
pub const MAX_PEER_TEXT: usize = 8000;
/// 单个设备间文件上限（8 GiB）。
pub const MAX_PEER_FILE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// 设备间文件在服务端的保留时间，超时清理。
const PEER_FILE_KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const RATE_WINDOW_MS: i64 = 60_000;
const RATE_MAX: usize = 60;

#[derive(Debug, Clone)]
pub struct PeerError {
    pub code: &'static str,
    pub msg: String,
}

impl PeerError {
    pub fn new(code: &'static str, msg: impl Into<String>) -> Self {
        Self { code, msg: msg.into() }
    }
}

#[cfg(test)]
static TEST_FILES_DIR: OnceLock<PathBuf> = OnceLock::new();

fn files_dir() -> PathBuf {
    // 单测里其他用例会临时改 HTTPCORE_HOME（data_dir 依赖环境变量），并行跑时
    // 同一个测试前后可能落到不同目录。测试用自己的固定临时目录，生产仍走 data_dir。
    #[cfg(test)]
    if let Some(d) = TEST_FILES_DIR.get() {
        return d.clone();
    }
    crate::config::data_dir().join("peer-files")
}

/// 文件本体路径（只按自增 id 命名，不接受客户端路径）。
pub fn file_path(id: u64) -> PathBuf {
    files_dir().join(format!("{id}.bin"))
}

fn device(st: &Arc<AppState>, hash: &str) -> Result<Device, PeerError> {
    st.db
        .get_device(hash)
        .ok()
        .flatten()
        .ok_or_else(|| PeerError::new("peer_unknown", "设备不存在（可能已解除配对）"))
}

fn display_name(d: &Device) -> String {
    d.display_name()
}

fn rate_ok(key: &str) -> bool {
    static RATE: OnceLock<Mutex<HashMap<String, Vec<i64>>>> = OnceLock::new();
    let now = now_ms();
    let g = RATE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = g.lock().unwrap_or_else(|e| e.into_inner());
    let v = g.entry(key.to_string()).or_default();
    v.retain(|t| now - *t < RATE_WINDOW_MS);
    if v.len() >= RATE_MAX {
        return false;
    }
    v.push(now);
    // 防止一次性发送大量不同设备 key 把表撑大
    if g.len() > 4096 {
        g.retain(|_, ts| ts.iter().any(|t| now - *t < RATE_WINDOW_MS));
    }
    true
}

/// 双方当前是否允许互相通信（消息/文件都过这一关）。
pub fn can_interact(st: &Arc<AppState>, a: &Device, b: &Device) -> Result<(), PeerError> {
    if a.token_hash == b.token_hash {
        return Err(PeerError::new("peer_self", "不能和自己通信"));
    }
    if a.blocked || b.blocked || st.db.is_blocked(&a.token_hash) || st.db.is_blocked(&b.token_hash) {
        return Err(PeerError::new("peer_blocked", "设备已被拉黑，不能通信"));
    }
    if !a.announce {
        return Err(PeerError::new(
            "announce_required",
            "请先在设置里开启「通告此设备」",
        ));
    }
    if !b.announce {
        return Err(PeerError::new(
            "peer_not_announced",
            "对方未开启「通告此设备」，不能与它通信",
        ));
    }
    Ok(())
}

/// 某台设备看到的「设备互聊」状态：自己的开关 + 已通告且可见的其它设备。
pub fn state_for(st: &Arc<AppState>, me: &Device) -> Value {
    let online = st.online_snapshot();
    let peers: Vec<Value> = if me.announce && !me.blocked {
        st.devices()
            .into_iter()
            .filter(|d| d.token_hash != me.token_hash && d.announce && !d.blocked)
            .map(|d| {
                json!({
                    "id": d.token_hash,
                    // 其他设备看到的显示名：电脑端备注 > 设备自定义名称 > 型号名
                    "name": d.display_name(),
                    "custom_name": d.custom_name,
                    "model": d.name,
                    "accept_files": d.accept_files,
                    "online": online.get(&d.token_hash).map(|i| i.conns > 0).unwrap_or(false),
                    "last_seen": d.last_seen,
                })
            })
            .collect()
    } else {
        Vec::new()
    };
    json!({
        "self_id": me.token_hash,
        // 自己看到的是自己给自己起的名字（备注只在别人看自己/电脑端时优先）
        "self_name": me.base_name(),
        "announce": me.announce,
        "accept_files": me.accept_files,
        "peers": peers,
    })
}

/// 通知所有已通告设备刷新「设备互聊」列表（有人上线/下线、改开关时调用）。
pub fn broadcast_update(st: &Arc<AppState>) {
    for d in st.devices() {
        if !d.announce || d.blocked {
            continue;
        }
        let msg = json!({"type":"peer_update","data": state_for(st, &d)}).to_string();
        let _ = st.send_to_device(&d.token_hash, &msg);
    }
}

/// 设置「通告此设备」/「允许接受其他设备发送的文件」。None = 不改。
pub fn set_prefs(
    st: &Arc<AppState>,
    dev: &Device,
    announce: Option<bool>,
    accept_files: Option<bool>,
) -> Result<Device, PeerError> {
    let mut nd = dev.clone();
    let mut changed = false;
    if let Some(v) = announce {
        if nd.announce != v {
            nd.announce = v;
            changed = true;
        }
    }
    if let Some(v) = accept_files {
        if nd.accept_files != v {
            nd.accept_files = v;
            changed = true;
        }
    }
    if changed {
        st.db
            .put_device(&nd.token_hash, &nd)
            .map_err(|e| PeerError::new("internal", format!("保存设备设置失败：{e}")))?;
        st.bump_devices();
        st.log(format!(
            "设备 {} 的互聊设置：通告{}，接收设备文件{}",
            nd.display_name(),
            if nd.announce { "开" } else { "关" },
            if nd.accept_files { "开" } else { "关" }
        ));
        broadcast_update(st);
        // 接收方关闭文件接收后，未下载完成的文件立即不可下载（can_fetch 会二次校验）。
        if !nd.accept_files {
            restrict_files_to(st, &nd.token_hash);
        }
    }
    Ok(nd)
}

/// 关闭文件接收时，把目标为该设备的未下载文件标记为 rejected 并删除本体，
/// 避免之后绕开列表直接拿旧链接下载。
fn restrict_files_to(st: &Arc<AppState>, to: &str) {
    for mut f in st.db.peer_files().unwrap_or_default() {
        if f.to == to && f.status == "ready" {
            f.status = "rejected".into();
            let _ = st.db.put_peer_file(&f);
            let _ = std::fs::remove_file(file_path(f.id));
        }
    }
}

fn relay(st: &Arc<AppState>, m: &PeerMessage) {
    let msg = json!({"type":"peer_msg","data": m}).to_string();
    let _ = st.send_to_device(&m.from, &msg);
    let _ = st.send_to_device(&m.to, &msg);
}

/// 发送文本消息：校验双方通告/拉黑/限速/长度，落库后通过 WS 推给双方。
pub fn send_text(
    st: &Arc<AppState>,
    from: &Device,
    to_hash: &str,
    text: &str,
) -> Result<PeerMessage, PeerError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(PeerError::new("peer_empty", "消息内容不能为空"));
    }
    if text.chars().count() > MAX_PEER_TEXT {
        return Err(PeerError::new(
            "peer_too_long",
            format!("消息太长（最多 {MAX_PEER_TEXT} 字）"),
        ));
    }
    let to = device(st, to_hash)?;
    can_interact(st, from, &to)?;
    if !rate_ok(&from.token_hash) {
        return Err(PeerError::new("peer_rate", "发送太频繁，请稍后再试"));
    }
    let m = PeerMessage {
        id: st.db.alloc_peer_msg_id(),
        ts: now_ms(),
        from: from.token_hash.clone(),
        from_name: display_name(from),
        to: to.token_hash.clone(),
        to_name: display_name(&to),
        kind: "text".into(),
        text: Some(text.to_string()),
        file: None,
    };
    st.db
        .put_peer_msg(&m)
        .map_err(|e| PeerError::new("internal", format!("保存消息失败：{e}")))?;
    relay(st, &m);
    Ok(m)
}

/// 规范文件名：只保留最后一段，去掉控制字符与路径分隔符，限制 180 字符。
fn safe_peer_name(raw: &str) -> String {
    let last = raw
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    let cleaned: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() {
        "文件".to_string()
    } else {
        cleaned.chars().take(180).collect()
    }
}

/// 开始一次设备间文件传输：预建记录、准备私有落盘文件，返回 file_id。
pub fn start_file(
    st: &Arc<AppState>,
    from: &Device,
    to_hash: &str,
    raw_name: &str,
    size: u64,
    mime: &str,
) -> Result<PeerFile, PeerError> {
    if size > MAX_PEER_FILE_BYTES {
        return Err(PeerError::new(
            "peer_file_too_large",
            format!(
                "文件太大（上限 {}）",
                crate::push::human_bytes(MAX_PEER_FILE_BYTES)
            ),
        ));
    }
    let to = device(st, to_hash)?;
    can_interact(st, from, &to)?;
    if !to.accept_files {
        return Err(PeerError::new("peer_files_disabled", "对方不允许文件"));
    }
    if !rate_ok(&from.token_hash) {
        return Err(PeerError::new("peer_rate", "发送太频繁，请稍后再试"));
    }
    let id = st.db.alloc_peer_file_id();
    let f = PeerFile {
        id,
        from: from.token_hash.clone(),
        to: to.token_hash.clone(),
        name: safe_peer_name(raw_name),
        size,
        created: now_ms(),
        status: "uploading".into(),
        message_id: 0,
        received: false,
        mime: mime.chars().take(100).collect(),
        uploaded_bytes: 0,
    };
    let dir = files_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| PeerError::new("internal", format!("创建文件目录失败：{e}")))?;
    let path = file_path(id);
    // 预先占位并按大小截断：上传完成后必须长度一致。
    let fp = std::fs::File::create(&path)
        .map_err(|e| PeerError::new("internal", format!("创建临时文件失败：{e}")))?;
    if size > 0 {
        fp.set_len(size)
            .map_err(|e| PeerError::new("internal", format!("预分配文件失败：{e}")))?;
    }
    drop(fp);
    st.db
        .put_peer_file(&f)
        .map_err(|e| PeerError::new("internal", format!("保存文件记录失败：{e}")))?;
    Ok(f)
}

/// 上传完成：校验双方权限/长度，写文件消息并推给双方。
pub fn finish_file(
    st: &Arc<AppState>,
    from_hash: &str,
    file_id: u64,
    caption: &str,
) -> Result<PeerMessage, PeerError> {
    let mut f = st
        .db
        .get_peer_file(file_id)
        .ok()
        .flatten()
        .ok_or_else(|| PeerError::new("peer_file_unknown", "文件任务不存在或已过期"))?;
    if f.from != from_hash {
        return Err(PeerError::new("peer_file_owner", "只能发送自己上传的文件"));
    }
    if f.status == "ready" && f.message_id != 0 {
        // 重复提交：直接返回已有消息，避免网络重试生成两条。
        let msgs = st
            .db
            .peer_messages_between(&f.from, &f.to, None, 500)
            .unwrap_or_default();
        if let Some(m) = msgs.into_iter().find(|m| m.id == f.message_id) {
            return Ok(m);
        }
    }
    let from = device(st, &f.from)?;
    let to = device(st, &f.to)?;
    can_interact(st, &from, &to)?;
    if !to.accept_files {
        let _ = std::fs::remove_file(file_path(f.id));
        f.status = "rejected".into();
        let _ = st.db.put_peer_file(&f);
        return Err(PeerError::new("peer_files_disabled", "对方不允许文件"));
    }
    let path = file_path(f.id);
    let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    // 预分配会把文件长度撑到 size，所以必须看「实际上传字节数」，不能只看文件长度。
    if len != f.size || f.uploaded_bytes != f.size {
        return Err(PeerError::new(
            "peer_file_incomplete",
            format!(
                "文件尚未传完（已上传 {}/{} 字节）",
                f.uploaded_bytes.min(f.size), f.size
            ),
        ));
    }
    let caption = caption.trim();
    if caption.chars().count() > MAX_PEER_TEXT {
        return Err(PeerError::new("peer_too_long", "附言太长"));
    }
    let m = PeerMessage {
        id: st.db.alloc_peer_msg_id(),
        ts: now_ms(),
        from: from.token_hash.clone(),
        from_name: display_name(&from),
        to: to.token_hash.clone(),
        to_name: display_name(&to),
        kind: "file".into(),
        text: if caption.is_empty() {
            None
        } else {
            Some(caption.to_string())
        },
        file: Some(PeerFileRef {
            id: f.id,
            name: f.name.clone(),
            size: f.size,
        }),
    };
    f.status = "ready".into();
    f.message_id = m.id;
    st.db
        .put_peer_msg(&m)
        .map_err(|e| PeerError::new("internal", format!("保存文件消息失败：{e}")))?;
    st.db
        .put_peer_file(&f)
        .map_err(|e| PeerError::new("internal", format!("更新文件记录失败：{e}")))?;
    relay(st, &m);
    st.log(format!(
        "设备间文件：{} → {}「{}」（{}）",
        display_name(&from),
        display_name(&to),
        f.name,
        crate::push::human_bytes(f.size)
    ));
    Ok(m)
}

/// 历史消息（双方最近 limit 条；after 用于增量拉取）。
pub fn history(
    st: &Arc<AppState>,
    me: &Device,
    peer_hash: &str,
    after: Option<u64>,
    limit: usize,
) -> Result<Vec<PeerMessage>, PeerError> {
    let other = device(st, peer_hash)?;
    can_interact(st, me, &other)?;
    let limit = limit.clamp(1, 500);
    let mut msgs = st
        .db
        .peer_messages_between(&me.token_hash, &peer_hash, after, limit)
        .map_err(|e| PeerError::new("internal", format!("读取消息失败：{e}")))?;
    // 设备改名/电脑改备注后，历史消息里的展示名也按最新名称刷新。
    let all = st.devices();
    let name_of = |hash: &str| {
        all.iter()
            .find(|d| d.token_hash == hash)
            .map(|d| d.display_name())
            .unwrap_or_default()
    };
    for m in &mut msgs {
        let from = name_of(&m.from);
        if !from.is_empty() {
            m.from_name = from;
        }
        let to = name_of(&m.to);
        if !to.is_empty() {
            m.to_name = to;
        }
    }
    Ok(msgs)
}

/// 下载/续传设备间文件前的权限校验。
pub fn can_fetch(st: &Arc<AppState>, me: &Device, f: &PeerFile) -> Result<(), PeerError> {
    if me.token_hash != f.from && me.token_hash != f.to {
        return Err(PeerError::new("peer_forbidden", "不能访问其他设备的文件"));
    }
    if f.status != "ready" {
        return Err(PeerError::new("peer_file_unavailable", "文件不可用或发送方已取消"));
    }
    let sender = device(st, &f.from)?;
    let receiver = device(st, &f.to)?;
    if me.token_hash == f.to {
        can_interact(st, &sender, &receiver)?;
        if !receiver.accept_files {
            return Err(PeerError::new("peer_files_disabled", "对方不允许文件"));
        }
    } else {
        // 发送方重新取回自己上传的文件：至少自己还处于通告状态且未拉黑
        if me.blocked || !me.announce {
            return Err(PeerError::new("announce_required", "设备未开启通告"));
        }
    }
    Ok(())
}

/// 删除设备（解除配对）时清理它的设备间消息与文件。
pub fn on_device_removed(st: &Arc<AppState>, token_hash: &str) {
    // 先按记录把磁盘文件删掉，再删数据库记录（顺序反了会留下孤儿文件）。
    for f in st.db.peer_files().unwrap_or_default() {
        if f.from == token_hash || f.to == token_hash {
            let _ = std::fs::remove_file(file_path(f.id));
            let _ = st.db.delete_peer_file(f.id);
        }
    }
    let _ = st.db.delete_peer_messages_for_device(token_hash);
    broadcast_update(st);
}

/// 定期清理过期/未完成的设备间文件（每台设备上传一半就断网的残留）。
pub fn spawn_cleanup(st: Arc<AppState>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        loop {
            tick.tick().await;
            let now = now_ms();
            for f in st.db.peer_files().unwrap_or_default() {
                let too_old = now - f.created > PEER_FILE_KEEP_MS;
                let abandoned = f.status == "uploading" && now - f.created > 24 * 60 * 60 * 1000;
                if too_old || abandoned || f.status == "rejected" || f.status == "expired" {
                    let _ = std::fs::remove_file(file_path(f.id));
                    let _ = st.db.delete_peer_file(f.id);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(tag: &str) -> (Arc<AppState>, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "hc-peer-{}-{}-{}",
            tag,
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut cfg = crate::config::Config::default();
        cfg.share_root = root.to_string_lossy().to_string();
        let _ = TEST_FILES_DIR.set(root.join("peer-files"));
        let st = Arc::new(AppState::open(cfg, &root.join("test.db")).unwrap());
        (st, root)
    }

    fn add_dev(st: &Arc<AppState>, hash: &str, name: &str, announce: bool, accept_files: bool) {
        let dev = Device {
            name: name.into(),
            custom_name: String::new(),
            remark: String::new(),
            token_hash: hash.into(),
            mac_hash: None,
            created: now_ms(),
            last_seen: now_ms(),
            last_ip: "127.0.0.1".into(),
            blocked: false,
            client_key: String::new(),
            remote_allowed: true,
            audio_allowed: true,
            push_auto: true,
            announce,
            accept_files,
            manual_disconnect: false,
        };
        st.db.put_device(hash, &dev).unwrap();
    }

    #[test]
    fn peer_chat_requires_mutual_announce_and_file_needs_accept_files() {
        let (st, root) = test_state("rules");
        add_dev(&st, "a", "Phone A", true, false);
        add_dev(&st, "b", "Phone B", false, false);
        add_dev(&st, "c", "Phone C", true, true);
        let a = device(&st, "a").unwrap();
        let b = device(&st, "b").unwrap();
        let c = device(&st, "c").unwrap();

        // 对方没开通告：消息都发不了
        let e = send_text(&st, &a, "b", "hello").unwrap_err();
        assert_eq!(e.code, "peer_not_announced");
        assert!(e.msg.contains("通告"));
        // 自己没开通告也不行
        let e = send_text(&st, &b, "a", "hello").unwrap_err();
        assert_eq!(e.code, "announce_required");

        // b 开通告但仍不允许文件：文本消息放行，文件被拒绝（提示「对方不允许文件」）
        let b2 = set_prefs(&st, &b, Some(true), None).unwrap();
        let m = send_text(&st, &a, &b2.token_hash, "hi").unwrap();
        assert_eq!(m.kind, "text");
        assert_eq!(m.from_name, "Phone A");
        let e = start_file(&st, &a, &b2.token_hash, "x.bin", 4, "").unwrap_err();
        assert_eq!(e.code, "peer_files_disabled");
        assert_eq!(e.msg, "对方不允许文件");

        // 打开文件接收后可以传：未实际传完不能 finish（预分配长度不算）
        let b3 = set_prefs(&st, &b2, None, Some(true)).unwrap();
        let f = start_file(&st, &a, &b3.token_hash, "../evil/x.bin", 4, "").unwrap();
        assert_eq!(f.name, "x.bin", "文件名只保留最后一段");
        let e = finish_file(&st, &a.token_hash, f.id, "").unwrap_err();
        assert_eq!(e.code, "peer_file_incomplete");
        // 测试与其他用例并行时可能有人改了 HTTPCORE_HOME，写之前确保目录存在。
        let fpath = file_path(f.id);
        if let Some(d) = fpath.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        std::fs::write(&fpath, b"1234").unwrap();
        let mut rec = st.db.get_peer_file(f.id).unwrap().unwrap();
        rec.uploaded_bytes = 4;
        st.db.put_peer_file(&rec).unwrap();
        let fm = finish_file(&st, &a.token_hash, f.id, "下个文件").unwrap();
        assert_eq!(fm.kind, "file");
        assert_eq!(fm.file.as_ref().unwrap().name, "x.bin");
        // 历史里能看到文本 + 文件；第三方 c 不能访问文件
        let hist = history(&st, &a, &b3.token_hash, None, 50).unwrap();
        assert_eq!(hist.len(), 2);
        let ready = st.db.get_peer_file(f.id).unwrap().unwrap();
        assert!(can_fetch(&st, &b3, &ready).is_ok());
        assert_eq!(can_fetch(&st, &c, &ready).unwrap_err().code, "peer_forbidden");
        // 接收方关闭文件接收：已就绪文件立即不可下载且被清理
        let _ = set_prefs(&st, &b3, None, Some(false)).unwrap();
        let closed = st.db.get_peer_file(f.id).unwrap().unwrap();
        assert_eq!(closed.status, "rejected");
        assert_eq!(can_fetch(&st, &b3, &closed).unwrap_err().code, "peer_file_unavailable");
        assert!(!file_path(f.id).exists());

        // 删除设备时清理记录与文件
        on_device_removed(&st, "a");
        assert!(st.db.peer_messages_between("a", "b", None, 50).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }


    #[test]
    fn safe_name_strips_paths_and_control_chars() {
        assert_eq!(safe_peer_name("C:\\Users\\a\\..\\b.txt"), "b.txt");
        assert_eq!(safe_peer_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_peer_name("a\u{0}b\nc.txt"), "abc.txt");
        assert_eq!(safe_peer_name("..."), "文件");
        assert_eq!(safe_peer_name("  "), "文件");
    }
}
