use anyhow::{Context, Result};
use redb::{Database, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const KV: TableDefinition<&str, &[u8]> = TableDefinition::new("kv");
const MSG: TableDefinition<u64, &[u8]> = TableDefinition::new("msg");
const DEV: TableDefinition<&str, &[u8]> = TableDefinition::new("dev");
const BLOCK: TableDefinition<&str, &[u8]> = TableDefinition::new("block");
/// 「下载到设备」的下发任务。每台设备一条串行队列，任务落库后重启也不丢。
const PUSH: TableDefinition<u64, &[u8]> = TableDefinition::new("push");
/// 下发任务摘要（不含 items）。UI 每帧刷新任务状态/计数只读这张表，
/// 否则几十万个文件清单会被反复 JSON 解析，界面直接卡住。
const PUSH_META: TableDefinition<u64, &[u8]> = TableDefinition::new("push_meta");
/// 设备间（通告设备之间）聊天消息：独立于电脑会话，App 有单独的聊天框。
const PEER_MSG: TableDefinition<u64, &[u8]> = TableDefinition::new("peer_msg");
/// 设备间互传文件的元信息（文件本体在 data/peer-files/，按 id 命名）。
const PEER_FILE: TableDefinition<u64, &[u8]> = TableDefinition::new("peer_file");
/// 已被电脑端删除过的设备指纹（mac_hash）：删除后再次配对，无论用配对码还是
/// 访问密钥、也无论「配对需确认」是否关闭，都必须重新经过电脑端同意。
const DELETED_DEV: TableDefinition<&str, &[u8]> = TableDefinition::new("deleted_dev");

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileRef {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id: u64,
    pub ts: i64,
    /// server | android | pc
    pub from: String,
    pub device: String,
    /// 会话归属：设备 token_hash（电脑发给某台手机、手机发来的消息都落在这里）。
    /// 老数据没有这个字段：UI 会把它们归到「旧版消息」会话里。
    #[serde(default)]
    pub device_id: String,
    /// text | file
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub file: Option<FileRef>,
    /// v1.37：电脑「下载到设备」下发文件时，会在会话里留一条 kind=push 的卡片消息。
    /// 老客户端不认识这个字段，会把 `text` 当普通文本消息显示，不会报错。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push: Option<PushRef>,
}

/// 下发卡片引用的任务摘要（会话消息 kind=push 用）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushRef {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub files: u64,
    #[serde(default)]
    pub dirs: u64,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub root: String,
}

/// 设备间文件消息里携带的文件摘要（不带服务端路径）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerFileRef {
    pub id: u64,
    pub name: String,
    pub size: u64,
}

/// 设备间聊天消息。`from`/`to` 是设备 token_hash（设备在配对时已拿到自己的 id
/// 和通告设备清单，token 本身不会出现在消息里）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerMessage {
    pub id: u64,
    pub ts: i64,
    pub from: String,
    #[serde(default)]
    pub from_name: String,
    pub to: String,
    #[serde(default)]
    pub to_name: String,
    /// text | file
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PeerFileRef>,
}

/// 设备间互传文件的落盘记录。`status`：uploading（正在传）/ ready（可下载）/
/// rejected（接收方关闭了文件接收）/ expired（过期清理）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerFile {
    pub id: u64,
    pub from: String,
    pub to: String,
    pub name: String,
    pub size: u64,
    pub created: i64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub message_id: u64,
    #[serde(default)]
    pub received: bool,
    #[serde(default)]
    pub mime: String,
    /// 已经通过上传接口实际写入的字节数（finish 时必须等于 size；预分配不算）。
    #[serde(default)]
    pub uploaded_bytes: u64,
}

/// 老设备记录没有这个字段：默认允许远程控制（与「默认允许访问」一致），
/// 需要收回时在设备页取消勾选，界面密码开启时还要先验证密码。
fn default_remote_allowed() -> bool {
    true
}

/// 是否允许把电脑这边的声音共享给手机（「设备 → 已配对」里的第二个勾选框）。
/// 默认允许：和远程控制一样，新配对设备直接可用；不想要就取消勾选。
fn default_audio_allowed() -> bool {
    true
}

/// 手机是否允许电脑「直接下发文件」到这台设备（手机 设置 → 传输与存储 里的勾选框）。
///
/// 默认 true：电脑点了「下载到设备」就自动开始下载。手机上取消勾选后，App 用
/// `/api/push/pref` 上报 false，之后电脑下发任务先进入 `pending_consent`，
/// 手机上点「接受」才真正开始下载（`/api/push/consent`）。
fn default_push_auto() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    /// 手机/客户端上报的型号名（Build.MODEL），用于显示和旧数据兼容。
    pub name: String,
    /// 设备自己自定义的名称（在手机「设置 → 服务器」里改，电脑端也能改）。
    /// 空 = 没自定义，回退到型号名 `name`；非空时在所有设备之间必须唯一。
    #[serde(default)]
    pub custom_name: String,
    /// 电脑端给这台手机起的备注（「这是谁的手机」）。
    ///
    /// 备注只存在服务端，由用户在「设备 → 已配对」里编辑，不随配对令牌变化。
    /// 显示优先级：备注 > 设备自定义名称 > 型号名。
    #[serde(default)]
    pub remark: String,
    pub token_hash: String,
    #[serde(default)]
    pub mac_hash: Option<String>,
    pub created: i64,
    pub last_seen: i64,
    #[serde(default)]
    pub last_ip: String,
    #[serde(default)]
    pub blocked: bool,
    /// 客户端请求签名密钥（32 字节随机 hex）。
    /// 和 token 分开保存：token 泄漏但没有它，也无法伪造请求签名。
    /// 老版本配对的设备为空，允许继续用 Bearer（见 ClientGateCfg 注释）。
    #[serde(default)]
    pub client_key: String,
    /// 是否允许这台设备远程控制桌面（「设备 → 已配对」里的勾选框）。
    /// 默认 true；只有取消勾选的设备会被 `/api/remote/ws` 拒绝。
    #[serde(default = "default_remote_allowed")]
    pub remote_allowed: bool,
    /// 是否允许这台设备收听电脑的声音（远程桌面音频共享）。
    /// 默认 true；取消勾选后该设备的会话里音频请求会被拒绝，正在播的声音立即停。
    #[serde(default = "default_audio_allowed")]
    pub audio_allowed: bool,
    /// 这台手机是否允许电脑直接下发文件（不用手机点同意）。
    /// 默认 true；手机端取消勾选后变成 false，下发任务会先等手机确认。
    #[serde(default = "default_push_auto")]
    pub push_auto: bool,
    /// 「通告此设备」：开启后能发现其他已通告设备，也允许被它们发现并互相通信。
    /// 默认关闭（不主动暴露自己）。
    #[serde(default)]
    pub announce: bool,
    /// 是否允许接收其他设备发来的文件（默认关闭：只允许收发消息）。
    #[serde(default)]
    pub accept_files: bool,
    /// 手动断开：用户主动断开连接后保持为 true，普通断网不会改它。
    /// 为 true 时服务端拒绝该设备的请求/实时连接，直到任一端手动重新连接。
    #[serde(default)]
    pub manual_disconnect: bool,
}

impl Device {
    /// 设备自己的名称：自定义名称优先，没自定义就用上报的型号名。
    pub fn base_name(&self) -> String {
        let c = self.custom_name.trim();
        if c.is_empty() {
            self.name.trim().to_string()
        } else {
            c.to_string()
        }
    }

    /// 界面上显示的设备名：电脑端备注 > 设备自定义名称 > 型号名。
    pub fn display_name(&self) -> String {
        let r = self.remark.trim();
        if !r.is_empty() {
            r.to_string()
        } else {
            self.base_name()
        }
    }
}

/// 从库里读出的设备：把加密的签名密钥解回明文，调用方拿到的结构与老版本一致。
fn open_device(mut d: Device) -> Device {
    if !d.client_key.is_empty() {
        d.client_key = crate::secret::open_str(&d.client_key);
    }
    d
}

/// 黑名单条目：可以按设备令牌、MAC 指纹或 IP 拉黑。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BlockEntry {
    pub key: String,
    /// token | mac | ip
    pub kind: String,
    #[serde(default)]
    pub note: String,
    pub created: i64,
}

/// 下发任务里的一个条目。
///
/// - `path` 是共享目录内的源路径（手机用 `/api/fs/raw` 下载它）；
/// - `dest` 是手机本地的相对落盘路径（保留用户选中的文件夹结构）；
/// - `is_dir` 目前只用于「空文件夹」，普通文件夹由文件的 dest 自然带出来。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushItem {
    pub path: String,
    pub dest: String,
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    #[serde(default)]
    pub is_dir: bool,
}

/// 一次「下载到设备」任务。
///
/// 状态：`queued`（排队）/ `sent`（已通知手机，等回执）/ `done` / `partial` /
/// `failed` / `cancelled`。同一台设备同一时间只有一条 `sent`，手机回执后才发下一条。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushJob {
    pub id: u64,
    pub device: String,
    pub device_name: String,
    pub title: String,
    pub created: i64,
    pub updated: i64,
    pub status: String,
    pub files: u64,
    pub dirs: u64,
    pub total_bytes: u64,
    /// 手机端的顶层目标目录（空 = 直接放在下载子目录下）。
    /// 多选/混合选择时用它收拢文件，避免多个同名顶层互相覆盖。
    #[serde(default)]
    pub root: String,
    /// 已经统计过的失败条目（手机回执 partial 时写入）
    #[serde(default)]
    pub failed_items: u64,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub sent_at: i64,
    /// 手机回执的实时进度：已完成文件数 / 已完成字节数（用于聊天框/设备页进度条）。
    #[serde(default)]
    pub done_files: u64,
    #[serde(default)]
    pub done_bytes: u64,
    /// 本任务在共享目录里的临时暂存目录（相对路径，空 = 直接用的共享目录原路径）。
    /// 电脑端从任意位置选文件下发时，会先硬链接/复制到 `.httpcore-send/<时间戳>/`，
    /// 任务完成/取消后连同暂存目录一起清掉，用户的原文件不动。
    #[serde(default)]
    pub staging: String,
    pub items: Vec<PushItem>,
}

impl PushJob {
    pub fn meta(&self) -> PushMeta {
        PushMeta {
            id: self.id,
            device: self.device.clone(),
            device_name: self.device_name.clone(),
            title: self.title.clone(),
            created: self.created,
            updated: self.updated,
            status: self.status.clone(),
            files: self.files,
            dirs: self.dirs,
            total_bytes: self.total_bytes,
            root: self.root.clone(),
            failed_items: self.failed_items,
            note: self.note.clone(),
            sent_at: self.sent_at,
            done_files: self.done_files,
            done_bytes: self.done_bytes,
            staging: self.staging.clone(),
        }
    }

    /// 发给 UI / 手机的精简信息：不带几万条 items。
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "device": self.device,
            "device_name": self.device_name,
            "title": self.title,
            "created": self.created,
            "updated": self.updated,
            "status": self.status,
            "files": self.files,
            "dirs": self.dirs,
            "total_bytes": self.total_bytes,
            "root": self.root,
            "failed_items": self.failed_items,
            "note": self.note,
            "sent_at": self.sent_at,
            "done_files": self.done_files,
            "done_bytes": self.done_bytes,
        })
    }
}

/// 下发任务摘要（不含 items），单独存一张表给 UI 高频读取。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PushMeta {
    pub id: u64,
    pub device: String,
    pub device_name: String,
    pub title: String,
    pub created: i64,
    pub updated: i64,
    pub status: String,
    pub files: u64,
    pub dirs: u64,
    pub total_bytes: u64,
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub failed_items: u64,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub sent_at: i64,
    #[serde(default)]
    pub done_files: u64,
    #[serde(default)]
    pub done_bytes: u64,
    #[serde(default)]
    pub staging: String,
}

pub struct Db {
    db: Database,
    next_msg: AtomicU64,
    next_push: AtomicU64,
    next_peer_msg: AtomicU64,
    next_peer_file: AtomicU64,
    write_lock: Mutex<()>,
}

impl Db {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).ok();
        }
        let db = Database::create(path).with_context(|| format!("打开数据库失败: {}", path.display()))?;
        {
            let wtx = db.begin_write()?;
            wtx.open_table(KV)?;
            wtx.open_table(MSG)?;
            wtx.open_table(DEV)?;
            wtx.open_table(BLOCK)?;
            wtx.open_table(PUSH)?;
            wtx.open_table(PUSH_META)?;
            wtx.open_table(PEER_MSG)?;
            wtx.open_table(PEER_FILE)?;
            wtx.open_table(DELETED_DEV)?;
            wtx.commit()?;
        }
        let max_id = {
            let rtx = db.begin_read()?;
            let t = rtx.open_table(MSG)?;
            let mut max = 0u64;
            for item in t.iter()? {
                let (k, _v) = item?;
                max = k.value();
            }
            max
        };
        let max_push = {
            let rtx = db.begin_read()?;
            let t = rtx.open_table(PUSH)?;
            let mut max = 0u64;
            for item in t.iter()? {
                let (k, _v) = item?;
                max = max.max(k.value());
            }
            max
        };
        let max_peer_msg = {
            let rtx = db.begin_read()?;
            let t = rtx.open_table(PEER_MSG)?;
            let mut max = 0u64;
            for item in t.iter()? {
                let (k, _v) = item?;
                max = max.max(k.value());
            }
            max
        };
        let max_peer_file = {
            let rtx = db.begin_read()?;
            let t = rtx.open_table(PEER_FILE)?;
            let mut max = 0u64;
            for item in t.iter()? {
                let (k, _v) = item?;
                max = max.max(k.value());
            }
            max
        };
        Ok(Self {
            db,
            next_msg: AtomicU64::new(max_id),
            next_push: AtomicU64::new(max_push),
            next_peer_msg: AtomicU64::new(max_peer_msg),
            next_peer_file: AtomicU64::new(max_peer_file),
            write_lock: Mutex::new(()),
        })
    }

    pub fn alloc_msg_id(&self) -> u64 {
        self.next_msg.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn insert_message(&self, m: &Message) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let bytes = serde_json::to_vec(m)?;
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(MSG)?;
            t.insert(m.id, bytes.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn messages(&self, after: Option<u64>, before: Option<u64>, limit: usize) -> Result<Vec<Message>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(MSG)?;
        let mut out: Vec<Message> = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let id = k.value();
            if let Some(a) = after {
                if id <= a {
                    continue;
                }
            }
            if let Some(b) = before {
                if id >= b {
                    continue;
                }
            }
            if let Ok(m) = serde_json::from_slice::<Message>(v.value()) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| m.id);
        if out.len() > limit {
            out = out.split_off(out.len() - limit);
        }
        Ok(out)
    }

    /// 删除单条消息。
    pub fn delete_message(&self, id: u64) -> Result<bool> {
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        let existed;
        {
            let mut t = wtx.open_table(MSG)?;
            existed = t.remove(id)?.is_some();
        }
        wtx.commit()?;
        Ok(existed)
    }

    /// 清空全部消息（不可撤销，UI 需二次确认）。
    pub fn clear_messages(&self) -> Result<usize> {
        let _g = self.write_lock.lock().unwrap();
        let keys: Vec<u64> = {
            let rtx = self.db.begin_read()?;
            let t = rtx.open_table(MSG)?;
            let mut v = Vec::new();
            for item in t.iter()? {
                let (k, _) = item?;
                v.push(k.value());
            }
            v
        };
        let n = keys.len();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(MSG)?;
            for k in keys {
                t.remove(k)?;
            }
            t.insert(0u64, b"".as_slice())?;
            t.remove(0u64)?;
        }
        wtx.commit()?;
        self.next_msg.store(0, Ordering::SeqCst);
        Ok(n)
    }

    /// 删除会话里的全部消息（按 device_id）；老数据 device_id 为空时传 "" 只删老数据。
    pub fn delete_messages_for_device(&self, device_id: &str) -> Result<usize> {
        let _g = self.write_lock.lock().unwrap();
        let keys: Vec<u64> = {
            let rtx = self.db.begin_read()?;
            let t = rtx.open_table(MSG)?;
            let mut v = Vec::new();
            for item in t.iter()? {
                let (k, val) = item?;
                let Ok(m) = serde_json::from_slice::<Message>(val.value()) else { continue };
                if m.device_id == device_id {
                    v.push(k.value());
                }
            }
            v
        };
        let n = keys.len();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(MSG)?;
            for k in keys {
                t.remove(k)?;
            }
        }
        wtx.commit()?;
        Ok(n)
    }

    /// 重新配对时把旧 token_hash 的会话迁到新 hash：同一个手机换令牌不丢聊天记录。
    pub fn reassign_messages(&self, from: &str, to: &str) -> Result<usize> {
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(0);
        }
        let _g = self.write_lock.lock().unwrap();
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(MSG)?;
        let mut rows: Vec<(u64, Message)> = Vec::new();
        for item in t.iter()? {
            let (k, val) = item?;
            let Ok(m) = serde_json::from_slice::<Message>(val.value()) else { continue };
            if m.device_id == from {
                rows.push((k.value(), m));
            }
        }
        drop(t);
        let n = rows.len();
        if n > 0 {
            let wtx = self.db.begin_write()?;
            {
                let mut t = wtx.open_table(MSG)?;
                for (k, mut m) in rows {
                    m.device_id = to.to_string();
                    t.insert(k, serde_json::to_vec(&m)?.as_slice())?;
                }
            }
            wtx.commit()?;
        }
        Ok(n)
    }

    pub fn put_device(&self, token_hash: &str, d: &Device) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        // 设备签名密钥（client_key）落库前加密：拿到 .db 文件也伪造不了请求签名。
        let mut stored = d.clone();
        if !stored.client_key.is_empty() {
            stored.client_key = crate::secret::seal_str(&stored.client_key);
        }
        let bytes = serde_json::to_vec(&stored)?;
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(DEV)?;
            t.insert(token_hash, bytes.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn get_device(&self, token_hash: &str) -> Result<Option<Device>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(DEV)?;
        Ok(t.get(token_hash)?
            .and_then(|v| serde_json::from_slice::<Device>(v.value()).ok())
            .map(open_device))
    }

    pub fn delete_device(&self, token_hash: &str) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(DEV)?;
            t.remove(token_hash)?;
        }
        wtx.commit()?;
        Ok(())
    }

    /// 记录「这台设备已被电脑端删除」：之后它重新配对时必须电脑端同意。
    pub fn mark_deleted_device(&self, mac_hash: &str) -> Result<()> {
        let key = mac_hash.trim();
        if key.is_empty() {
            return Ok(());
        }
        let _g = self.write_lock.lock().unwrap();
        let now = crate::state::now_ms().to_le_bytes();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(DELETED_DEV)?;
            t.insert(key, now.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn was_device_deleted(&self, mac_hash: &str) -> bool {
        let key = mac_hash.trim();
        if key.is_empty() {
            return false;
        }
        if let Ok(rtx) = self.db.begin_read() {
            if let Ok(t) = rtx.open_table(DELETED_DEV) {
                if let Ok(v) = t.get(key) {
                    return v.is_some();
                }
            }
        }
        false
    }

    pub fn clear_deleted_device(&self, mac_hash: &str) -> Result<()> {
        let key = mac_hash.trim();
        if key.is_empty() {
            return Ok(());
        }
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(DELETED_DEV)?;
            t.remove(key)?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(DEV)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (_, v) = item?;
            if let Ok(d) = serde_json::from_slice::<Device>(v.value()) {
                out.push(open_device(d));
            }
        }
        out.sort_by_key(|d| -d.last_seen);
        Ok(out)
    }

    /// 合并重复设备记录：同一 MAC 指纹只保留最近在线的一条；
    /// 没有指纹的旧记录按「名字 + IP」合并（IP 为空的不合并，避免误删）。
    /// `devices()` 已按 last_seen 倒序，所以每个 key 第一次出现的就是要保留的。
    pub fn dedup_devices(&self) -> Result<usize> {
        let all = self.devices()?;
        let mut seen_mac: std::collections::HashMap<String, String> = Default::default();
        let mut seen_name_ip: std::collections::HashMap<String, String> = Default::default();
        let mut remove: Vec<String> = Vec::new();
        // 被合并掉的那条如果带备注、保留的那条没有，就把备注挪过去：
        // 用户手写的「这是谁的手机」不能因为一次自动去重就消失。
        let mut merge_remark: Vec<(String, String)> = Vec::new();
        for d in &all {
            if let Some(mac) = d.mac_hash.as_deref().filter(|m| !m.is_empty()) {
                if let Some(keep) = seen_mac.get(mac) {
                    remove.push(d.token_hash.clone());
                    if !d.remark.is_empty() {
                        merge_remark.push((keep.clone(), d.remark.clone()));
                    }
                } else {
                    seen_mac.insert(mac.to_string(), d.token_hash.clone());
                }
            } else if !d.last_ip.is_empty() {
                let key = format!("{}\u{1}{}", d.name, d.last_ip);
                if let Some(keep) = seen_name_ip.get(&key) {
                    remove.push(d.token_hash.clone());
                    if !d.remark.is_empty() {
                        merge_remark.push((keep.clone(), d.remark.clone()));
                    }
                } else {
                    seen_name_ip.insert(key, d.token_hash.clone());
                }
            }
        }
        let n = remove.len();
        for (keep, remark) in merge_remark {
            if let Some(orig) = all.iter().find(|x| x.token_hash == keep) {
                if orig.remark.is_empty() {
                    let mut nd = orig.clone();
                    nd.remark = remark;
                    let _ = self.put_device(&keep, &nd);
                }
            }
        }
        for h in remove {
            let _ = self.delete_device(&h);
        }
        Ok(n)
    }

    // ---------------------------------------------------------- 下发任务

    pub fn alloc_push_id(&self) -> u64 {
        self.next_push.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn put_push(&self, j: &PushJob) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let bytes = serde_json::to_vec(j)?;
        let meta = serde_json::to_vec(&j.meta())?;
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(PUSH)?;
            t.insert(j.id, bytes.as_slice())?;
        }
        {
            let mut m = wtx.open_table(PUSH_META)?;
            m.insert(j.id, meta.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn get_push(&self, id: u64) -> Result<Option<PushJob>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(PUSH)?;
        Ok(t.get(id)?
            .and_then(|v| serde_json::from_slice::<PushJob>(v.value()).ok()))
    }

    /// 全部下发任务摘要（不含 items），按 id 升序。UI 刷新/队列判断都走这里。
    pub fn push_metas(&self) -> Result<Vec<PushMeta>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(PUSH_META)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (_, v) = item?;
            if let Ok(m) = serde_json::from_slice::<PushMeta>(v.value()) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| m.id);
        Ok(out)
    }

    /// 全部下发任务，按创建时间（= id）升序：调用方按设备取队头。
    pub fn push_jobs(&self) -> Result<Vec<PushJob>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(PUSH)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (_, v) = item?;
            if let Ok(j) = serde_json::from_slice::<PushJob>(v.value()) {
                out.push(j);
            }
        }
        out.sort_by_key(|j| j.id);
        Ok(out)
    }

    pub fn delete_push(&self, id: u64) -> Result<bool> {
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        let existed;
        {
            let mut t = wtx.open_table(PUSH)?;
            existed = t.remove(id)?.is_some();
        }
        {
            let mut m = wtx.open_table(PUSH_META)?;
            m.remove(id)?;
        }
        wtx.commit()?;
        Ok(existed)
    }

    /// 某台设备还有没有没送完的任务（重启后前端「下发中」计数用）。
    pub fn push_pending_count(&self, device: &str) -> usize {
        self.push_metas()
            .map(|v| {
                v.iter()
                    .filter(|m| m.device == device && matches!(m.status.as_str(), "queued" | "sent"))
                    .count()
            })
            .unwrap_or(0)
    }

    // ---------------------------------------------------------- 设备间通信

    pub fn alloc_peer_msg_id(&self) -> u64 {
        self.next_peer_msg.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn alloc_peer_file_id(&self) -> u64 {
        self.next_peer_file.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn put_peer_msg(&self, m: &PeerMessage) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let bytes = serde_json::to_vec(m)?;
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(PEER_MSG)?;
            t.insert(m.id, bytes.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    /// 两个设备之间的会话消息，按 id 升序，只保留最近 limit 条。
    pub fn peer_messages_between(
        &self,
        a: &str,
        b: &str,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<PeerMessage>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(PEER_MSG)?;
        let mut out: Vec<PeerMessage> = Vec::new();
        for item in t.iter()? {
            let (k, v) = item?;
            let id = k.value();
            if let Some(a0) = after {
                if id <= a0 {
                    continue;
                }
            }
            let Ok(m) = serde_json::from_slice::<PeerMessage>(v.value()) else { continue };
            if (m.from == a && m.to == b) || (m.from == b && m.to == a) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| m.id);
        if out.len() > limit {
            out = out.split_off(out.len() - limit);
        }
        Ok(out)
    }

    pub fn delete_peer_messages_for_device(&self, device: &str) -> Result<usize> {
        let _g = self.write_lock.lock().unwrap();
        let keys: Vec<u64> = {
            let rtx = self.db.begin_read()?;
            let t = rtx.open_table(PEER_MSG)?;
            let mut v = Vec::new();
            for item in t.iter()? {
                let (k, val) = item?;
                let Ok(m) = serde_json::from_slice::<PeerMessage>(val.value()) else { continue };
                if m.from == device || m.to == device {
                    v.push(k.value());
                }
            }
            v
        };
        let n = keys.len();
        if n > 0 {
            let wtx = self.db.begin_write()?;
            {
                let mut t = wtx.open_table(PEER_MSG)?;
                for k in keys {
                    t.remove(k)?;
                }
            }
            wtx.commit()?;
        }
        Ok(n)
    }

    /// 重新配对时把自增的 id 从旧 hash 改成新 hash：设备间聊天不因换令牌丢失。
    pub fn reassign_peer_device(&self, from: &str, to: &str) -> Result<()> {
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }
        let _g = self.write_lock.lock().unwrap();
        let (msgs, files) = {
            let rtx = self.db.begin_read()?;
            let mut msgs: Vec<PeerMessage> = Vec::new();
            let mut files: Vec<PeerFile> = Vec::new();
            {
                let t = rtx.open_table(PEER_MSG)?;
                for item in t.iter()? {
                    let (_k, val) = item?;
                    if let Ok(mut m) = serde_json::from_slice::<PeerMessage>(val.value()) {
                        if m.from == from || m.to == from {
                            if m.from == from {
                                m.from = to.to_string();
                            }
                            if m.to == from {
                                m.to = to.to_string();
                            }
                            msgs.push(m);
                        }
                    }
                }
            }
            {
                let t = rtx.open_table(PEER_FILE)?;
                for item in t.iter()? {
                    let (_k, val) = item?;
                    if let Ok(mut f) = serde_json::from_slice::<PeerFile>(val.value()) {
                        if f.from == from || f.to == from {
                            if f.from == from {
                                f.from = to.to_string();
                            }
                            if f.to == from {
                                f.to = to.to_string();
                            }
                            files.push(f);
                        }
                    }
                }
            }
            (msgs, files)
        };
        if msgs.is_empty() && files.is_empty() {
            return Ok(());
        }
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(PEER_MSG)?;
            for m in &msgs {
                t.insert(m.id, serde_json::to_vec(m)?.as_slice())?;
            }
        }
        {
            let mut t = wtx.open_table(PEER_FILE)?;
            for f in &files {
                t.insert(f.id, serde_json::to_vec(f)?.as_slice())?;
            }
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn put_peer_file(&self, f: &PeerFile) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let bytes = serde_json::to_vec(f)?;
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(PEER_FILE)?;
            t.insert(f.id, bytes.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn get_peer_file(&self, id: u64) -> Result<Option<PeerFile>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(PEER_FILE)?;
        Ok(t.get(id)?
            .and_then(|v| serde_json::from_slice::<PeerFile>(v.value()).ok()))
    }

    pub fn peer_files(&self) -> Result<Vec<PeerFile>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(PEER_FILE)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (_, v) = item?;
            if let Ok(f) = serde_json::from_slice::<PeerFile>(v.value()) {
                out.push(f);
            }
        }
        Ok(out)
    }

    pub fn delete_peer_file(&self, id: u64) -> Result<bool> {
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        let existed;
        {
            let mut t = wtx.open_table(PEER_FILE)?;
            existed = t.remove(id)?.is_some();
        }
        wtx.commit()?;
        Ok(existed)
    }

    pub fn delete_peer_files_for_device(&self, device: &str) -> Result<Vec<u64>> {
        let _g = self.write_lock.lock().unwrap();
        let keys: Vec<u64> = {
            let rtx = self.db.begin_read()?;
            let t = rtx.open_table(PEER_FILE)?;
            let mut v = Vec::new();
            for item in t.iter()? {
                let (k, val) = item?;
                if let Ok(f) = serde_json::from_slice::<PeerFile>(val.value()) {
                    if f.from == device || f.to == device {
                        v.push(k.value());
                    }
                }
            }
            v
        };
        if !keys.is_empty() {
            let wtx = self.db.begin_write()?;
            {
                let mut t = wtx.open_table(PEER_FILE)?;
                for k in &keys {
                    t.remove(*k)?;
                }
            }
            wtx.commit()?;
        }
        Ok(keys)
    }

    pub fn put_block(&self, e: &BlockEntry) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let bytes = serde_json::to_vec(e)?;
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(BLOCK)?;
            t.insert(e.key.as_str(), bytes.as_slice())?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn remove_block(&self, key: &str) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(BLOCK)?;
            t.remove(key)?;
        }
        wtx.commit()?;
        Ok(())
    }

    pub fn blocks(&self) -> Result<Vec<BlockEntry>> {
        let rtx = self.db.begin_read()?;
        let t = rtx.open_table(BLOCK)?;
        let mut out = Vec::new();
        for item in t.iter()? {
            let (_, v) = item?;
            if let Ok(b) = serde_json::from_slice::<BlockEntry>(v.value()) {
                out.push(b);
            }
        }
        Ok(out)
    }

    /// 某个键是否被拉黑（三张键空间共用一张表）。
    pub fn is_blocked(&self, key: &str) -> bool {
        if key.is_empty() {
            return false;
        }
        if let Ok(rtx) = self.db.begin_read() {
            if let Ok(t) = rtx.open_table(BLOCK) {
                if let Ok(v) = t.get(key) {
                    return v.is_some();
                }
            }
        }
        false
    }

    pub fn kv_set(&self, k: &str, v: &[u8]) -> Result<()> {
        let _g = self.write_lock.lock().unwrap();
        let wtx = self.db.begin_write()?;
        {
            let mut t = wtx.open_table(KV)?;
            t.insert(k, v)?;
        }
        wtx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_device_without_remote_field_defaults_to_allowed() {
        // 1.28 及以前的设备记录没有 remote_allowed：升级后必须继续可用，
        // 否则用户什么都没点，远程控制就被默收回了。
        let json = r#"{
            "name":"Pixel 7","token_hash":"abc","created":1,"last_seen":2,
            "last_ip":"192.168.1.20","blocked":false,"client_key":"00"
        }"#;
        let d: Device = serde_json::from_str(json).unwrap();
        assert!(d.remote_allowed);
        // 显式 false 要能读出来（用户取消勾选后的记录）。
        let json = json.replace("\"blocked\":false", "\"blocked\":false,\"remote_allowed\":false");
        let d: Device = serde_json::from_str(&json).unwrap();
        assert!(!d.remote_allowed);
    }

    #[test]
    fn new_peer_and_manual_fields_default_safe() {
        let json = r#"{
            "name":"Pixel 7","token_hash":"abc","created":1,"last_seen":2,
            "last_ip":"192.168.1.20","blocked":false,"client_key":"00"
        }"#;
        let d: Device = serde_json::from_str(json).unwrap();
        assert!(!d.announce, "通告默认关闭");
        assert!(!d.accept_files, "接收设备文件默认关闭");
        assert!(!d.manual_disconnect, "旧设备不能一升级就被判手动断开");
    }

    #[test]
    fn old_device_without_audio_field_defaults_to_allowed() {
        // 1.30.3 及以前的记录没有 audio_allowed：升级后默认允许共享音频，
        // 和「允许远程控制」保持一致的默认；显式 false 也要能读回来。
        let json = r#"{
            "name":"Pixel 7","token_hash":"abc","created":1,"last_seen":2,
            "last_ip":"192.168.1.20","blocked":false,"client_key":"00","remote_allowed":true
        }"#;
        let d: Device = serde_json::from_str(json).unwrap();
        assert!(d.audio_allowed);
        let json = json.replace("\"remote_allowed\":true", "\"remote_allowed\":true,\"audio_allowed\":false");
        let d: Device = serde_json::from_str(&json).unwrap();
        assert!(!d.audio_allowed);
    }
}
