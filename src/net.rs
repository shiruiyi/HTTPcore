use crate::archive::{self, ArchiveError};
use crate::config;
use crate::db::{self, Device, FileRef, Message};
use crate::fsops::{self, FsError};
use crate::state::{now_ms, AppState};
use axum::body::Body;
use axum::extract::ws::{Message as WsMsg, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRequestParts, Path as AxPath, Query, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures::StreamExt;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

pub const PROTO: i32 = 2;

/// 超过这个数量就打包上传 / 打包下载（服务端一次解压，避免几百次请求把 UI 拖卡）。
/// App 从 /api/info 读取这个值，默认 10：批量上传单文件超过 10 个也打外层包。

// ---------------------------------------------------------------- 错误

#[derive(Debug)]
pub enum ApiError {
    Bad(String),
    Unauthorized,
    NotFound,
    Forbidden,
    Conflict(String),
    Internal(String),
    /// 压缩 / 解压相关错误（带稳定错误码，客户端按码弹密码框或普通提示）
    Archive(ArchiveError),
    /// 同一种 ArchiveError，但对外用另一个错误码（例如批量上传密码错误
    /// 仍回 password_required，让客户端继续弹密码框，而不是结束整个批次）。
    ArchiveCode(ArchiveError, &'static str),
    /// 上传/下载的文件内容校验失败（SHA-256 对不上）
    Checksum(String),
    /// 传输并发超过上限（每设备/全局）：客户端稍后重试
    Busy(String),
    /// 远程桌面被策略拒绝（带稳定错误码，App 按码显示「未勾选/已关闭/会话已满」）
    Remote(&'static str, String),
    /// 设备间通信被安全护栏拒绝（带稳定错误码，例如 peer_files_disabled）
    Peer(&'static str, String),
    /// 设备被手动断开连接：保留配对信息，必须手动重新连接
    ManualDisconnect,
}

fn archive_status(e: &ArchiveError) -> StatusCode {
    match e {
        ArchiveError::PasswordRequired | ArchiveError::BadPassword => StatusCode::BAD_REQUEST,
        ArchiveError::Unsupported(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ArchiveError::TooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
        ArchiveError::Forbidden(_) => StatusCode::FORBIDDEN,
        ArchiveError::MissingVolume(_) => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (code, status, msg) = match self {
            ApiError::Bad(m) => ("bad_request", StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized => ("unauthorized", StatusCode::UNAUTHORIZED, "未配对或令牌失效".into()),
            ApiError::NotFound => ("not_found", StatusCode::NOT_FOUND, "不存在".into()),
            ApiError::Forbidden => ("forbidden", StatusCode::FORBIDDEN, "路径不允许".into()),
            ApiError::Conflict(m) => ("conflict", StatusCode::CONFLICT, m),
            ApiError::Internal(m) => ("internal", StatusCode::INTERNAL_SERVER_ERROR, m),
            ApiError::Archive(e) => {
                let status = archive_status(&e);
                (e.code(), status, e.to_string())
            }
            ApiError::ArchiveCode(e, code) => (code, archive_status(&e), e.to_string()),
            ApiError::Checksum(m) => ("checksum_mismatch", StatusCode::UNPROCESSABLE_ENTITY, m),
            ApiError::Busy(m) => ("busy", StatusCode::TOO_MANY_REQUESTS, m),
            ApiError::Remote(code, m) => (code, StatusCode::FORBIDDEN, m),
            ApiError::Peer(code, m) => (code, StatusCode::FORBIDDEN, m),
            ApiError::ManualDisconnect => (
                "manual_disconnect",
                StatusCode::FORBIDDEN,
                "设备已手动断开连接（配对信息保留），请在手机或电脑端点击连接".into(),
            ),
        };
        (status, Json(json!({"error": {"code": code, "message": msg}}))).into_response()
    }
}

impl From<ArchiveError> for ApiError {
    fn from(e: ArchiveError) -> Self {
        ApiError::Archive(e)
    }
}

impl From<FsError> for ApiError {
    fn from(e: FsError) -> Self {
        match e {
            FsError::Bad(m) => ApiError::Bad(m),
            FsError::Forbidden => ApiError::Forbidden,
            FsError::NotFound => ApiError::NotFound,
            FsError::Conflict(m) => ApiError::Conflict(m),
            FsError::Io(m) => ApiError::Internal(m),
        }
    }
}

impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::NotFound => ApiError::NotFound,
            std::io::ErrorKind::PermissionDenied => ApiError::Forbidden,
            _ => ApiError::Internal(e.to_string()),
        }
    }
}

impl From<crate::peer::PeerError> for ApiError {
    fn from(e: crate::peer::PeerError) -> Self {
        ApiError::Peer(e.code, e.msg)
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError::Internal(e.to_string())
    }
}

// ---------------------------------------------------------------- 鉴权

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())
}

fn new_token() -> String {
    let mut v = Vec::with_capacity(64);
    v.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    v.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    hex::encode(v)
}

/// 证书指纹的配对证明：HMAC-SHA256(key=配对码, msg=server_id|证书指纹)。
/// 客户端输入的是 6 位配对码（字母+数字），中间人不知道它，因此无法用自己的证书伪造这个证明；
/// 客户端在 TLS 通道里拿到的叶证书指纹必须与证明里的一致，才能完成配对。
fn fp_proof(server_id: &str, fingerprint: &str, code: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(code.as_bytes()).expect("HMAC 接受任意长度密钥");
    mac.update(server_id.as_bytes());
    mac.update(b"|");
    mac.update(fingerprint.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub struct Auth {
    pub device: Device,
    /// 本次请求的实际来源 IP（由 axum-server 注入），传输槽按它判断内网/公网，
    /// 不再用 60 秒才刷新一次的 device.last_ip。
    pub ip: String,
}

impl FromRequestParts<Arc<AppState>> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let raw = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let token = raw.strip_prefix("Bearer ").unwrap_or(raw).trim();
        if token.is_empty() {
            return Err(ApiError::Unauthorized);
        }
        let hash = sha256_hex(token);
        if state.db.is_blocked(&hash) {
            return Err(ApiError::Unauthorized);
        }
        let mut dev = state
            .db
            .get_device(&hash)
            .map_err(|e| ApiError::Internal(e.to_string()))?
            .ok_or(ApiError::Unauthorized)?;
        if dev.blocked {
            return Err(ApiError::Unauthorized);
        }
        let ip = client_ip(parts);
        // 手动断开：保留配对信息，但普通请求/实时连接一律拒绝；只放行「手动重新连接」
        // 这一个接口（用来清除服务端的断开标志）。普通断网不会置位这个标志。
        if dev.manual_disconnect && parts.uri.path() != "/api/connection/reconnect" {
            return Err(ApiError::ManualDisconnect);
        }

        // 严格客户端验证：设备签名（HMAC）+ 时间窗 + nonce 防重放。
        // 局域网同样生效——同 WiFi 的扫描器/浏览器只拿 Bearer 也进不来。
        let cfg = state.cfg();
        let gate = &cfg.security.client_gate;
        if gate.require_signature {
            if let Err(why) = verify_client_sig(parts, state, &dev, gate.skew_secs) {
                let ip = client_ip(parts);
                let n = state.note_auth_fail(&ip, 300_000);
                state.log_quiet(format!(
                    "客户端签名校验失败：{}（{ip}，{why}，连续 {n} 次）",
                    dev.display_name()
                ));
                return Err(ApiError::Forbidden);
            }
        }

        // 60 秒内不重复写库
        let now = now_ms();
        if state.db.is_blocked(&ip) {
            return Err(ApiError::Unauthorized);
        }
        if now - dev.last_seen > 60_000 {
            dev.last_seen = now;
            dev.last_ip = ip.clone();
            let _ = state.db.put_device(&hash, &dev);
            state.bump_devices();
        }
        Ok(Auth { device: dev, ip })
    }
}

/// 可选鉴权：没令牌/令牌无效/签名不对都按「未连接」处理，不返回 401。
/// `/api/info` 是发现阶段的公开接口，但远程入口和远程密钥只给已配对连接下发；
/// 这样未配对的扫描器、浏览器、广播都拿不到远程地址，更不会把地址播出去。
pub struct OptAuth {
    pub authenticated: bool,
    /// 这个令牌对应的设备被手动断开了：/api/info 也要返回 manual_disconnect，
    /// 让 App 在重连探测时立刻认出「手动断开」而不是把它当普通网络失败。
    pub manual: bool,
    /// 鉴权通过时的设备记录：/api/info 用它下发设备自己的名称。
    pub device: Option<crate::db::Device>,
}

impl FromRequestParts<Arc<AppState>> for OptAuth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<AppState>) -> Result<Self, Self::Rejection> {
        let raw = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let token = raw.strip_prefix("Bearer ").unwrap_or(raw).trim();
        if token.is_empty() {
            return Ok(OptAuth { authenticated: false, manual: false, device: None });
        }
        let hash = sha256_hex(token);
        if state.db.is_blocked(&hash) {
            return Ok(OptAuth { authenticated: false, manual: false, device: None });
        }
        let dev = match state.db.get_device(&hash) {
            Ok(Some(d)) if !d.blocked && !d.manual_disconnect => d,
            // 手动断开后 /api/info 也按「手动断开」处理：不下发远程入口和访问密钥，
            // 并且返回 403 manual_disconnect 让 App 停止探测/重连。
            Ok(Some(d)) if d.manual_disconnect => {
                return Ok(OptAuth { authenticated: false, manual: true, device: None });
            }
            _ => return Ok(OptAuth { authenticated: false, manual: false, device: None }),
        };
        if state.db.is_blocked(&client_ip(parts)) {
            return Ok(OptAuth { authenticated: false, manual: false, device: None });
        }
        // 与 Auth 保持一致：严格模式下带 client_key 的设备必须签名，
        // 光偷到 Bearer 也拿不到远程密钥和远程入口。
        let cfg = state.cfg();
        let gate = &cfg.security.client_gate;
        if gate.require_signature {
            if let Err(why) = verify_client_sig(parts, state, &dev, gate.skew_secs) {
                let ip = client_ip(parts);
                let n = state.note_auth_fail(&ip, 300_000);
                state.log_quiet(format!(
                    "客户端签名校验失败（/api/info）：{}（{ip}，{why}，连续 {n} 次）",
                    dev.display_name()
                ));
                return Ok(OptAuth { authenticated: false, manual: false, device: None });
            }
        }
        Ok(OptAuth { authenticated: true, manual: false, device: Some(dev) })
    }
}

/// 内网来源（含 frp 本机回环）：允许每设备 8 条传输连接；公网只给 2 条。
fn is_private_peer(ip: &str) -> bool {
    use std::net::IpAddr;
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()
        }
        Ok(IpAddr::V6(v6)) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
        }
        Err(_) => true,
    }
}

/// 获取一个传输槽；超限返回 429（带 Retry-After 由 handler 统一处理即可）。
fn acquire_transfer(
    st: &Arc<AppState>,
    device: &str,
    ip: &str,
) -> Result<crate::state::TransferSlot, ApiError> {
    st.try_transfer_slot(device, !is_private_peer(ip)).ok_or_else(|| {
        ApiError::Busy("传输连接数达到上限，请稍后重试".into())
    })
}

/// 请求来源 IP（ConnectInfo 由 axum-server 注入）。
fn client_ip(parts: &Parts) -> String {
    parts
        .extensions
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_default()
}

/// 客户端签名协议（v1.19+，见 docs/PROTOCOL.md）：
///
/// ```text
/// canonical = METHOD + "\n" + path_and_query + "\n" + unix_ts_secs + "\n" + nonce
/// sig       = hex(HMAC-SHA256(key = client_key, msg = canonical))
/// headers   = X-HC-Ts, X-HC-Nonce, X-HC-Sig
/// ```
///
/// 客户端 key 只存在于服务端设备记录和手机上；光偷到 Bearer token 没法伪造签名。
fn verify_client_sig(
    parts: &Parts,
    state: &Arc<AppState>,
    dev: &Device,
    skew_secs: u64,
) -> Result<(), String> {
    let get = |name: &str| {
        parts
            .headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let ts_raw = get("x-hc-ts");
    let nonce = get("x-hc-nonce");
    let sig_hex = get("x-hc-sig");
    if ts_raw.is_empty() || nonce.is_empty() || sig_hex.is_empty() {
        return Err("缺少签名头".into());
    }
    if nonce.len() < 8 || nonce.len() > 128 {
        return Err("nonce 长度不合法".into());
    }
    let ts: i64 = ts_raw.parse().map_err(|_| "时间戳不是整数")?;
    let now = now_ms() / 1000;
    if (now - ts).abs() > skew_secs as i64 {
        return Err(format!("时钟偏差过大（客户端 {ts}，服务端 {now}）"));
    }
    let target = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/");
    let canonical = format!("{}\n{}\n{}\n{}", parts.method.as_str(), target, ts, nonce);
    let key_bytes = hex::decode(&dev.client_key).map_err(|_| "客户端密钥不是合法 hex，请重新配对")?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&key_bytes)
        .map_err(|_| "客户端密钥无效，请重新配对")?;
    mac.update(canonical.as_bytes());
    let got = hex::decode(&sig_hex).map_err(|_| "签名不是合法 hex")?;
    mac.verify_slice(&got).map_err(|_| "签名不匹配")?;
    // nonce 只在这个时间窗内有效；重复出现就是重放。
    let ttl = (skew_secs as i64 * 2000).max(60_000);
    if !state.accept_nonce(&dev.token_hash, &nonce, ttl) {
        return Err("重复的 nonce（疑似重放）".into());
    }
    Ok(())
}

// ---------------------------------------------------------------- 路由

pub fn router(state: Arc<AppState>) -> Router {
    // 请求日志中间件需要一份 state；with_state 会把 state 移走，先克隆。
    let log_state = state.clone();
    Router::new()
        .route("/api/info", get(api_info))
        .route("/api/pair", post(api_pair))
        .route("/api/pair/status", get(api_pair_status))
        .route("/api/pair/remote", post(api_pair_remote))
        .route("/api/devices", get(api_devices))
        .route("/api/devices/revoke", post(api_device_revoke))
        .route("/api/device/rename", post(api_device_rename))
        .route("/api/devices/block", post(api_device_block))
        .route("/api/devices/blocklist", post(api_blocklist))
        // 手动断开 / 重新连接（保留配对，普通断网不会置位 manual_disconnect）
        .route("/api/connection/disconnect", post(api_connection_disconnect))
        .route("/api/connection/reconnect", post(api_connection_reconnect))
        // 设备间通信（双方都需开启「通告此设备」）
        .route("/api/peer/state", get(api_peer_state))
        .route("/api/peer/pref", post(api_peer_pref))
        .route("/api/peer/messages", get(api_peer_messages))
        .route("/api/peer/send", post(api_peer_send))
        .route("/api/peer/files/start", post(api_peer_file_start))
        .route("/api/peer/files/finish", post(api_peer_file_finish))
        .route(
            "/api/peer/files/{id}",
            put(api_peer_file_put)
                .get(api_peer_file_raw)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/api/msg/clear", post(api_msg_clear))
        .route("/api/msg/delete", post(api_msg_delete))
        .route("/api/fs/category", get(api_fs_category))
        .route("/api/fs/extract", post(api_fs_extract))
        .route("/api/fs/list", get(api_fs_list))
        .route("/api/fs/search", get(api_fs_search))
        .route("/api/fs/stat", get(api_fs_stat))
        .route("/api/fs/hash", get(api_fs_hash))
        .route("/api/fs/raw", get(api_fs_raw))
        .route("/api/fs/text", get(api_fs_text_get).put(api_fs_text_put))
        .route("/api/fs/upload", post(api_fs_upload).layer(axum::extract::DefaultBodyLimit::disable()))
        .route("/api/fs/upload/cancel", post(api_fs_upload_cancel))
        .route("/api/fs/upload/status", get(api_upload_status))
        // v1.32：单文件多连接分片上传（大文件跑满局域网）。每个分片写到目标文件
        // 的独立偏移，服务端只记「第几片已完成」的标记，最后 commit 直接 rename。
        .route("/api/fs/upload/parts/start", post(api_parts_start))
        .route("/api/fs/upload/parts/status", get(api_parts_status))
        .route(
            "/api/fs/upload/part",
            post(api_parts_put).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/api/fs/upload/parts/commit", post(api_parts_commit))
        .route("/api/fs/upload/parts/cancel", post(api_parts_cancel))
        .route("/api/fs/mkdir", post(api_fs_mkdir))
        .route("/api/fs/rename", post(api_fs_rename))
        .route("/api/fs/delete", post(api_fs_delete))
        // 「下载到设备」：电脑下发任务 + 手机拉清单/回执。不打包，逐文件走 /api/fs/raw。
        .route("/api/push", post(api_push_create))
        .route("/api/push/current", get(api_push_current))
        .route("/api/push/items", get(api_push_items))
        .route("/api/push/ack", post(api_push_ack))
        .route("/api/push/pref", post(api_push_pref))
        .route("/api/push/consent", post(api_push_consent))
        .route("/api/push/list", get(api_push_list))
        .route("/api/push/cancel", post(api_push_cancel))
        // 只给手机端做「文件夹/多选下载」用的清单：和下发同一套展开逻辑，不打包。
        .route("/api/fs/manifest", post(api_fs_manifest))
        .route("/api/msg/list", get(api_msg_list))
        .route("/api/msg/send", post(api_msg_send))
        .route("/api/remote/info", get(api_remote_info))
        .route("/api/remote/ws", get(api_remote_ws))
        .route("/api/ws", get(api_ws))
        .route("/", get(root_page))
        .fallback(not_found)
        .layer(axum::middleware::from_fn_with_state(log_state, log_requests))
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(state)
}

/// 每个 HTTP 请求落一条运行日志：方法、路径、状态码、耗时、来源地址。
/// 只写日志文件和「最近日志」之外的静默通道，避免高频请求把业务日志挤掉。
async fn log_requests(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let started = std::time::Instant::now();
    let resp = next.run(req).await;
    let mut target = uri.path().to_string();
    if let Some(q) = uri.query() {
        target.push('?');
        target.push_str(q);
    }
    // 查询串里是文件路径，极端情况下会很长；单条日志截到 400 字。
    if target.chars().count() > 400 {
        target = target.chars().take(400).collect::<String>() + "…";
    }
    st.log_quiet(format!(
        "HTTP {} {} -> {} {}ms {}",
        method,
        target,
        resp.status().as_u16(),
        started.elapsed().as_millis(),
        addr
    ));
    resp
}

async fn not_found() -> ApiError {
    ApiError::NotFound
}

/// 所有响应统一加安全头：强制 HTTPS、禁止嗅探/嵌入/缓存。
/// 服务端只监听 TLS，这里的 HSTS 是给浏览器和服务端前面的反向代理兜底的。
async fn security_headers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=31536000"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn root_page(State(_st): State<Arc<AppState>>) -> impl IntoResponse {
    // 不再向任何浏览器/探测器展示「HTTPcore 正在运行」之类的页面：
    // 合法客户端不会访问根路径，非客户端在 TLS 之后的客户端门禁就会被直接掐断。
    (axum::http::StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "application/json")], "{}")
}

// ---------------------------------------------------------------- /api/info

async fn api_info(
    State(st): State<Arc<AppState>>,
    opt: OptAuth,
) -> Result<Json<serde_json::Value>, ApiError> {
    if opt.manual {
        return Err(ApiError::ManualDisconnect);
    }
    let cfg = st.cfg();
    let ts = st.tunnel().status();
    // 远程入口只发给「已配对且签名通过」的连接；没连上时连地址都不出现，
    // 更不会进 mDNS/UDP 广播。局域网配对上手机后，App 会在这里一次性拿到
    // 稳定的远程入口和远程密钥，离开家就不用再配置。
    let remote_endpoints = if opt.authenticated {
        crate::tunnel::access_endpoints(&cfg, &ts.ipv6)
    } else {
        Vec::new()
    };
    let bound = st.bound_port.load(std::sync::atomic::Ordering::SeqCst);
    let listening_port = if bound != 0 { bound } else { cfg.port };
    let mut body = json!({
        "server_id": cfg.server_id,
        "server_name": cfg.server_name,
        "version": env!("CARGO_PKG_VERSION"),
        "port": listening_port,
        "mac_hash": st.mac_hash,
        "root_name": cfg.root_name(),
        "protocol": PROTO,
        "tls": true,
        "tls_fp": st.tls_fingerprint(),
        // 证书来源与到期时间：App 用它们在「自动证书续期」时做 CA 链校验兜底
        // （指纹变了但仍是同名域名的公共 CA 证书 → 允许更新指纹，不用重新配对），
        // 也让设置页能显示「还有几天到期」。
        "tls_mode": cfg.cert.mode,
        // 域名只发给带有效令牌的已配对连接：域名本身公开，但没必要对匿名探测
        // 暴露「这台机器对应哪个 DDNS」。
        "cert_expire_ms": cfg.cert.acme_expire_ms,
        "time": now_ms(),
        "allow_edit": cfg.allow_edit,
        // authenticated = 这次 /api/info 是否带着有效配对令牌；App 只用它决定
        // 能不能把远程候选/密钥写进本地，不拿它做鉴权。
        "authenticated": opt.authenticated,
        // 「最近」分类的时间窗口（天），客户端标签/文案可以据此显示
        "recent_days": fsops::RECENT_WINDOW_MS / (24 * 60 * 60 * 1000),
        "archive": archive::supported(),
        "peer_max_file_bytes": crate::peer::MAX_PEER_FILE_BYTES,
        // 非 HTTPcore 客户端（没带 X-HC-Client 头）会在 TLS 之后被直接断开、收不到 HTTP 响应。
        "client_gate": true,
        "client_header": "X-HC-Client",
        // 客户端准入：所有设备配对时都会拿到 client_key，这里只公布是否强制签名。
        "signed_requests": cfg.security.client_gate.require_signature,
        "clock_skew_secs": cfg.security.client_gate.skew_secs,
        // 用户已在「穿透」页配置好的稳定远程接入点（DDNS 域名 / frp），
        // 局域网不可用时客户端回连用；直连 IP 会变，不再下发。
        "remote_endpoints": remote_endpoints,
        // 远程桌面能力：App 在「远程」页用它决定是否显示入口。真正的准入
        // 还要看 /api/remote/info 的 allowed（每台设备单独勾选）。
        "remote": {
            "enabled": cfg.remote.enabled,
            "input_enabled": cfg.remote.input_enabled,
            "protocol": crate::remote::PROTOCOL,
        },
    });
    if opt.authenticated {
        if let Some(dev) = &opt.device {
            // 设备自己的名称：custom_name 为空 = 还没自定义（App 回退到 device_model）。
            body["device_name"] = json!(dev.custom_name);
            body["device_model"] = json!(dev.name);
            body["device_display_name"] = json!(dev.base_name());
        }
        body["domain"] = json!(crate::acme::target_domain(&cfg));
        // 访问密钥只在「允许异地设备用访问密钥直接配对」开启时下发；关闭时连密钥都不给 App。
        body["remote_access"] = json!({
            "enabled": cfg.security.remote_enabled,
            "key": if cfg.security.remote_enabled { cfg.security.remote_key.as_str() } else { "" },
        });
    }
    Ok(Json(body))
}

// ---------------------------------------------------------------- /api/pair

#[derive(Deserialize)]
struct PairReq {
    code: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mac_hash: Option<String>,
}

#[derive(Deserialize, Default)]
struct PairStatusQ {
    #[serde(default)]
    req: String,
}

/// 把一次配对请求挂进「等待电脑端同意」队列并返回 pending 响应。
/// 配对码与异地访问密钥共用同一套审批/超时/状态轮询逻辑。
fn queue_pair_pending(
    st: &Arc<AppState>,
    cfg: &crate::config::Config,
    name: String,
    mac: Option<String>,
    ip: String,
    proof_key: String,
    remote: bool,
) -> Json<serde_json::Value> {
    let id = uuid::Uuid::new_v4().to_string();
    let created = now_ms();
    let tls_fp = st.tls_fingerprint();
    let proof = fp_proof(&cfg.server_id, &tls_fp, &proof_key);
    let timeout = cfg.security.pair_timeout_secs.max(5);
    st.add_pending(crate::state::PendingPair {
        id: id.clone(),
        name: name.clone(),
        mac,
        ip: ip.clone(),
        created,
        code: proof_key,
        status: crate::state::PairStatus::Pending,
        remote,
    });
    st.emit(json!({
        "type": "pair_request",
        "data": {"id": id, "name": name, "ip": ip, "remote": remote}
    }));
    if remote {
        st.log(format!("远程密钥配对请求待确认（需电脑端同意）：{name}（{ip}）"));
    } else {
        st.log(format!("配对请求待确认：{name}（{ip}）"));
    }
    let st2 = st.clone();
    let id2 = id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(timeout)).await;
        if let Some(p) = st2.get_pending(&id2) {
            if p.status == crate::state::PairStatus::Pending {
                st2.set_pending(&id2, crate::state::PairStatus::Denied);
                st2.log(format!("配对超时自动拒绝：{}", p.name));
                st2.emit(json!({"type":"pair_timeout","data":{"id":id2}}));
            }
        }
    });
    Json(json!({
        "status": "pending",
        "req": id,
        "timeout": timeout,
        "protocol": PROTO,
        "server_id": cfg.server_id,
        "server_name": cfg.server_name,
        "root_name": cfg.root_name(),
        "tls_fp": tls_fp,
        "fp_proof": proof,
    }))
}

/// 生成设备并落库，返回 token。
fn create_device(
    st: &Arc<AppState>,
    name: &str,
    mac: Option<String>,
    ip: &str,
) -> Result<(String, String), ApiError> {
    let mac = mac.filter(|m| !m.trim().is_empty());
    // 同一台手机重新配对时不要新增一条记录：按设备指纹匹配。
    let all = st.db.devices().unwrap_or_default();
    let mut keep_created = now_ms();
    let mut keep_blocked = false;
    // 重新配对同一台设备时，用户之前「禁止远程控制」的选择必须保留；
    // 否则手机重装 App 再配一次就把安全设置悄悄恢复成允许了。
    let mut keep_remote_allowed = true;
    // 音频共享权限同理：重新配对不能把用户关掉的麦克风/扬声器共享又打开。
    let mut keep_audio_allowed = true;
    // 手机端「允许电脑直接下发文件」的选择也沿用：重配对不能把用户关掉的自动接收又打开。
    let mut keep_push_auto = true;
    // 设备自己的自定义名称也沿用：重装 App 再配对，名称不能悄悄丢。
    let mut keep_custom_name = String::new();
    // 电脑端手动写的备注也沿用：重装 App 再配对，备注不能悄悄丢。
    let mut keep_remark = String::new();
    // 设备间互聊的两个开关也沿用：重新配对不能悄悄打开通告或文件接收。
    let mut keep_announce = false;
    let mut keep_accept_files = false;
    let mut matched = false;
    let mut remove: Vec<String> = Vec::new();
    for d in &all {
        let same_mac = mac.is_some() && d.mac_hash.as_deref() == mac.as_deref();
        if same_mac {
            if !matched {
                keep_created = d.created;
                keep_blocked = d.blocked;
                keep_remote_allowed = d.remote_allowed;
                keep_audio_allowed = d.audio_allowed;
                keep_push_auto = d.push_auto;
                keep_custom_name = d.custom_name.clone();
                keep_remark = d.remark.clone();
                keep_announce = d.announce;
                keep_accept_files = d.accept_files;
                matched = true;
            }
            remove.push(d.token_hash.clone());
        }
    }
    for h in remove.iter() {
        let _ = st.db.delete_device(h);
    }
    let old_hashes = remove.clone();

    let token = new_token();
    // 所有新配对都下发客户端签名密钥；不再区分「支不支持签名」的旧客户端。
    let client_key = new_token();
    let hash = sha256_hex(&token);
    let dev = Device {
        name: name.to_string(),
        custom_name: keep_custom_name,
        remark: keep_remark,
        token_hash: hash.clone(),
        mac_hash: mac,
        created: keep_created,
        last_seen: now_ms(),
        last_ip: ip.to_string(),
        blocked: keep_blocked,
        client_key: client_key.clone(),
        // 新配对设备默认允许远程控制；重新配对沿用之前的选择。
        remote_allowed: keep_remote_allowed,
        // 新配对设备默认允许共享音频；重新配对沿用之前的选择。
        audio_allowed: keep_audio_allowed,
        // 新配对设备默认允许电脑直接下发文件；重新配对沿用之前的选择。
        push_auto: keep_push_auto,
        // 通告与接收设备文件默认关闭；重新配对沿用之前的选择。
        announce: keep_announce,
        accept_files: keep_accept_files,
        // 重新配对是一次主动连接：清掉之前的手动断开标志。
        manual_disconnect: false,
    };
    st.db.put_device(&hash, &dev).map_err(|e| ApiError::Internal(e.to_string()))?;
    // 电脑端允许/自动放行之后，这台设备不再算「已删除待重新同意」。
    if let Some(m) = dev.mac_hash.as_deref() {
        let _ = st.db.clear_deleted_device(m);
    }
    // 同一个手机重新配对（令牌换了）：把旧令牌的会话迁到新令牌，聊天记录不丢。
    if matched {
        let mut moved = 0;
        for old in &old_hashes {
            moved += st.reassign_messages(old, &hash);
        }
        if moved > 0 {
            st.log(format!("重新配对：已继承旧令牌的 {moved} 条会话消息"));
        }
        for old in &old_hashes {
            let _ = st.db.reassign_peer_device(old, &hash);
        }
    }
    st.bump_devices();
    // 每成功配对一台设备就立刻换码：旧码进宽限期，已经拿到码的手机仍能完成，
    // 但「配对成功后配对码失效」这件事不会拖到 30 秒轮换。
    st.rotate_pair_code("新设备配对成功");
    if matched {
        st.log(format!("更新已有设备记录：{name}（{ip}）"));
    } else {
        st.log(format!("新设备配对成功：{name}"));
    }
    Ok((token, client_key))
}

/// 电脑端 UI 点「允许」时调用。
pub fn approve_pair(st: &Arc<AppState>, id: &str) -> Option<String> {
    let p = st.get_pending(id)?;
    if p.status != crate::state::PairStatus::Pending {
        return None;
    }
    let (token, client_key) = create_device(st, &p.name, p.mac.clone(), &p.ip).ok()?;
    st.set_pending(
        id,
        crate::state::PairStatus::Approved { token: token.clone(), client_key },
    );
    st.log(format!("已允许配对：{}（{}）", p.name, p.ip));
    Some(token)
}

/// 电脑端 UI 点「拒绝」或超时。
pub fn deny_pair(st: &Arc<AppState>, id: &str, reason: &str) {
    if let Some(p) = st.get_pending(id) {
        if p.status == crate::state::PairStatus::Pending {
            st.set_pending(id, crate::state::PairStatus::Denied);
            st.log(format!("已拒绝配对：{}（{}）{reason}", p.name, p.ip));
        }
    }
}

async fn api_pair(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    Json(req): Json<PairReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    // 统一成大写 6 位再校验/算 HMAC：手机键盘自动大写，粘贴小写也认。
    let given = crate::config::normalize_pair_code(&req.code);
    if !st.check_pair_code(&given) {
        st.log(format!("配对失败：验证码错误或已过期（{}）", req.name));
        return Err(ApiError::Unauthorized);
    }
    let ip = addr.ip().to_string();
    if st.db.is_blocked(&ip) {
        st.log(format!("拒绝黑名单 IP 配对：{ip}"));
        return Err(ApiError::Forbidden);
    }
    let name = if req.name.trim().is_empty() { "未命名设备".to_string() } else { req.name.trim().to_string() };
    let mac = req.mac_hash.clone();
    let tls_fp = st.tls_fingerprint();
    let proof = fp_proof(&cfg.server_id, &tls_fp, &given);

    // 被电脑端删除过的设备再次配对：不管配对码还是访问密钥、也不管
    // 「新设备配对需要电脑端确认」是否关闭，都必须重新经过电脑端同意。
    let force_confirm = mac
        .as_deref()
        .map(|m| st.db.was_device_deleted(m))
        .unwrap_or(false);
    if !cfg.security.confirm_pair && !force_confirm {
        let (token, client_key) = create_device(&st, &name, mac, &ip)?;
        return Ok(Json(json!({
            "status": "approved",
            "token": token,
            "client_key": client_key,
            "server_id": cfg.server_id,
            "server_name": cfg.server_name,
            "root_name": cfg.root_name(),
            "protocol": PROTO,
            "tls_fp": tls_fp,
            "fp_proof": proof,
        })));
    }

    Ok(queue_pair_pending(&st, &cfg, name, mac, ip, given, false))
}

async fn api_pair_status(
    State(st): State<Arc<AppState>>,
    Query(q): Query<PairStatusQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let p = st.get_pending(&q.req).ok_or(ApiError::NotFound)?;
    let tls_fp = st.tls_fingerprint();
    let proof = fp_proof(&cfg.server_id, &tls_fp, &p.code);
    Ok(match p.status {
        crate::state::PairStatus::Pending => Json(json!({"status":"pending","protocol":PROTO})),
        crate::state::PairStatus::Denied => Json(json!({"status":"denied","protocol":PROTO})),
        crate::state::PairStatus::Approved { token, client_key } => Json(json!({
            "status":"approved",
            "token": token,
            "client_key": client_key,
            "server_id": cfg.server_id,
            "server_name": cfg.server_name,
            "root_name": cfg.root_name(),
            "protocol": PROTO,
            "tls_fp": tls_fp,
            "fp_proof": proof,
        })),
    })
}

/// 恒定时间比较两个密钥：先各自 HMAC 再 verify_slice，
/// 避免按字符逐位比较泄露「前几位对了」的时序信息。
fn secret_eq(a: &str, b: &str) -> bool {
    let mut ma = Hmac::<Sha256>::new_from_slice(a.as_bytes()).expect("HMAC 接受任意长度密钥");
    ma.update(b"httpcore|remote-access");
    let expected = ma.finalize().into_bytes();
    let mut mb = Hmac::<Sha256>::new_from_slice(b.as_bytes()).expect("HMAC 接受任意长度密钥");
    mb.update(b"httpcore|remote-access");
    mb.verify_slice(&expected).is_ok()
}

#[derive(Deserialize)]
struct RemotePairReq {
    /// 电脑「安全」页显示的远程访问密钥（允许带空格/短横线，服务端会规范化）
    key: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mac_hash: Option<String>,
}

/// 异地（不在同一个局域网）直接用远程密钥配对。
///
/// 不是「免密」：密钥是 128 位随机串，只会通过已配对的 HTTPS 连接下发给手机；
/// 服务端「安全」页可以随时关闭或重新生成。配对成功后仍然固定 TLS 指纹，
/// 之后的连接与局域网配对完全一样（令牌 + 设备签名）。
async fn api_pair_remote(
    State(st): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    Json(req): Json<RemotePairReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let ip = addr.ip().to_string();
    if st.db.is_blocked(&ip) {
        st.log(format!("拒绝黑名单 IP 远程配对：{ip}"));
        return Err(ApiError::Forbidden);
    }
    if !cfg.security.remote_enabled {
        st.log(format!("拒绝远程密钥配对：功能未开启（{ip}）"));
        return Err(ApiError::Forbidden);
    }
    let given = crate::config::normalize_remote_key(&req.key);
    let want = crate::config::normalize_remote_key(&cfg.security.remote_key);
    if given.len() != 32 || want.len() != 32 || !secret_eq(&given, &want) {
        let n = st.note_auth_fail(&ip, 300_000);
        st.log(format!("远程密钥配对失败：密钥错误（{ip}，连续 {n} 次）"));
        return Err(ApiError::Unauthorized);
    }
    let name = if req.name.trim().is_empty() {
        "未命名设备".to_string()
    } else {
        req.name.trim().to_string()
    };
    let mac = req.mac_hash.clone();
    let force_confirm = mac
        .as_deref()
        .map(|m| st.db.was_device_deleted(m))
        .unwrap_or(false);
    // 访问密钥同样默认需要电脑端确认；只有没被删除过、且电脑端关闭了
    // 「新设备配对需要电脑端确认」时，才沿用旧的直接放行行为。
    if !cfg.security.confirm_pair && !force_confirm {
        let (token, client_key) = create_device(&st, &name, mac, &ip)?;
        st.clear_auth_fails(&ip);
        let tls_fp = st.tls_fingerprint();
        // 与 6 位码配对一致：HMAC(密钥, server_id|tls_fp)。手机按同一算法校验，
        // 确认「拿着密钥的这台服务端」就是证书对应的服务端。
        let proof = fp_proof(&cfg.server_id, &tls_fp, &given);
        st.log(format!("远程密钥配对成功：{name}（{ip}）"));
        return Ok(Json(json!({
            "status": "approved",
            "token": token,
            "client_key": client_key,
            "server_id": cfg.server_id,
            "server_name": cfg.server_name,
            "root_name": cfg.root_name(),
            "protocol": PROTO,
            "tls_fp": tls_fp,
            "fp_proof": proof,
        })));
    }
    st.clear_auth_fails(&ip);
    Ok(queue_pair_pending(&st, &cfg, name, mac, ip, given, true))
}

// ---------------------------------------------------------------- 设备管理

async fn api_devices(State(st): State<Arc<AppState>>, _a: Auth) -> Json<serde_json::Value> {
    let online = st.online_snapshot();
    let devs: Vec<serde_json::Value> = st
        .devices()
        .into_iter()
        .map(|d| {
            json!({
                "id": d.token_hash,
                "name": d.name,
                "custom_name": d.custom_name,
                "remark": d.remark,
                "display_name": d.display_name(),
                "mac_hash": d.mac_hash,
                "last_seen": d.last_seen,
                "last_ip": d.last_ip,
                "created": d.created,
                "blocked": d.blocked,
                "remote_allowed": d.remote_allowed,
                "audio_allowed": d.audio_allowed,
                // 手机设置里的「允许电脑直接发送文件」：false = 下发任务会先等手机同意。
                "push_auto": d.push_auto,
                "announce": d.announce,
                "accept_files": d.accept_files,
                "manual_disconnect": d.manual_disconnect,
                // 「下载到设备」用：在线 = 现在能立刻收到任务；离线任务会排队等它上线。
                "online": online.get(&d.token_hash).map(|i| i.conns > 0).unwrap_or(false),
                "push_pending": st.db.push_pending_count(&d.token_hash),
            })
        })
        .collect();
    let blocks = st
        .db
        .blocks()
        .unwrap_or_default()
        .into_iter()
        .map(|b| json!({"key": b.key, "kind": b.kind, "note": b.note, "created": b.created}))
        .collect::<Vec<_>>();
    Json(json!({"devices": devs, "blocked": blocks}))
}

#[derive(Deserialize)]
struct IdReq {
    id: String,
}

async fn api_device_revoke(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<IdReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (dev, n) = crate::state::remove_device_permanently(&st, &r.id)
        .map_err(ApiError::Internal)?;
    let shown = dev
        .as_ref()
        .map(|d| d.display_name())
        .unwrap_or_else(|| "未知设备".to_string());
    st.log(format!(
        "已删除设备「{shown}」（令牌立即失效，清理 {n} 条会话消息；再次连接需电脑端同意）"
    ));
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct DeviceRenameReq {
    #[serde(default)]
    name: String,
}

/// 设备自己改自定义名称（手机「设置 → 服务器 → 本机名称」）。
async fn api_device_rename(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<DeviceRenameReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let updated = crate::state::set_device_custom_name(&st, &a.device.token_hash, &r.name)
        .map_err(ApiError::Conflict)?;
    Ok(Json(json!({
        "ok": true,
        "name": updated.custom_name,
        "device_name": updated.base_name(),
        "display_name": updated.display_name(),
        "model": updated.name,
    })))
}

#[derive(Deserialize)]
struct BlockDeviceReq {
    id: String,
    #[serde(default)]
    blocked: bool,
}

async fn api_device_block(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<BlockDeviceReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(mut d) = st.db.get_device(&r.id).map_err(|e| ApiError::Internal(e.to_string()))? {
        d.blocked = r.blocked;
        st.db.put_device(&d.token_hash.clone(), &d).map_err(|e| ApiError::Internal(e.to_string()))?;
        if r.blocked {
            st.db
                .put_block(&crate::db::BlockEntry {
                    key: r.id.clone(),
                    kind: "token".into(),
                    note: d.display_name(),
                    created: now_ms(),
                })
                .ok();
        } else {
            st.db.remove_block(&r.id).ok();
        }
        st.bump_devices();
        if r.blocked {
            st.kick(&d.token_hash);
            st.drop_push_for_device(&d.token_hash);
        }
        crate::peer::broadcast_update(&st);
        st.log(format!("设备 {} 已{}", d.display_name(), if r.blocked { "拉黑" } else { "解除拉黑" }));
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct BlockReq {
    key: String,
    #[serde(default = "default_block_kind")]
    kind: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    blocked: bool,
}

fn default_block_kind() -> String {
    "ip".into()
}

async fn api_blocklist(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<BlockReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let key = r.key.trim().to_string();
    if key.is_empty() {
        return Err(ApiError::Bad("缺少 key".into()));
    }
    if r.blocked {
        st.db
            .put_block(&crate::db::BlockEntry { key: key.clone(), kind: r.kind.clone(), note: r.note, created: now_ms() })
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        st.log(format!("黑名单新增：{} {}", r.kind, key));
        if r.kind == "ip" || r.kind == "token" {
            st.kick(&key);
        }
    } else {
        st.db.remove_block(&key).map_err(|e| ApiError::Internal(e.to_string()))?;
        st.log(format!("黑名单移除：{key}"));
    }
    Ok(Json(json!({"ok": true})))
}
// ---------------------------------------------------------------- 手动断开 / 重新连接

/// App 或电脑端手动断开：保留配对信息与历史，只把连接掐掉并记住状态。
/// 普通网络断开不会调用这里，所以看门狗/重连仍照常工作。
async fn api_connection_disconnect(
    State(st): State<Arc<AppState>>,
    a: Auth,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut dev = a.device.clone();
    dev.manual_disconnect = true;
    st.db
        .put_device(&dev.token_hash, &dev)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    st.bump_devices();
    // 正在进行中的远程桌面会话一并断开（它们不属于「配对」）。
    for s in st.remote.list() {
        if s.token_hash == dev.token_hash {
            st.remote.kick(s.id);
        }
    }
    // kick 会让 ws_loop 检查 manual_disconnect 并先推 manual_disconnect 再断开。
    st.kick(&dev.token_hash);
    crate::peer::broadcast_update(&st);
    st.log(format!("设备 {} 手动断开连接（配对信息保留）", dev.display_name()));
    Ok(Json(json!({"ok": true, "manual_disconnect": true})))
}

/// 手动重新连接：清除服务端的断开标志，之后 App 才能重新建立实时连接。
async fn api_connection_reconnect(
    State(st): State<Arc<AppState>>,
    a: Auth,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut dev = a.device.clone();
    if dev.manual_disconnect {
        dev.manual_disconnect = false;
        st.db
            .put_device(&dev.token_hash, &dev)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        st.bump_devices();
        st.log(format!("设备 {} 手动重新连接（已清除断开标志）", dev.display_name()));
    }
    Ok(Json(json!({"ok": true, "manual_disconnect": false})))
}

// ---------------------------------------------------------------- 设备间通信

fn fresh_self(st: &Arc<AppState>, a: &Auth) -> Device {
    st.db
        .get_device(&a.device.token_hash)
        .ok()
        .flatten()
        .unwrap_or_else(|| a.device.clone())
}

async fn api_peer_state(
    State(st): State<Arc<AppState>>,
    a: Auth,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = fresh_self(&st, &a);
    Ok(Json(crate::peer::state_for(&st, &me)))
}

#[derive(Deserialize, Default)]
struct PeerPrefReq {
    #[serde(default)]
    announce: Option<bool>,
    #[serde(default)]
    accept_files: Option<bool>,
}

async fn api_peer_pref(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PeerPrefReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let me = fresh_self(&st, &a);
    let nd = crate::peer::set_prefs(&st, &me, r.announce, r.accept_files)?;
    Ok(Json(crate::peer::state_for(&st, &nd)))
}

#[derive(Deserialize, Default)]
struct PeerMsgQ {
    #[serde(default)]
    peer: String,
    #[serde(default)]
    after: Option<u64>,
    #[serde(default = "default_peer_limit")]
    limit: usize,
}

fn default_peer_limit() -> usize {
    200
}

async fn api_peer_messages(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PeerMsgQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if q.peer.trim().is_empty() {
        return Err(ApiError::Bad("缺少 peer".into()));
    }
    let me = fresh_self(&st, &a);
    let msgs = crate::peer::history(&st, &me, q.peer.trim(), q.after, q.limit)?;
    Ok(Json(json!({
        "self_id": me.token_hash,
        "peer": q.peer.trim(),
        "messages": msgs,
        "max_id": msgs.last().map(|m| m.id).unwrap_or(q.after.unwrap_or(0)),
    })))
}

#[derive(Deserialize)]
struct PeerSendReq {
    to: String,
    #[serde(default)]
    text: String,
}

async fn api_peer_send(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PeerSendReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if r.to.trim().is_empty() {
        return Err(ApiError::Bad("没有选择接收设备".into()));
    }
    let me = fresh_self(&st, &a);
    let m = crate::peer::send_text(&st, &me, r.to.trim(), &r.text)?;
    Ok(Json(json!({"ok": true, "message": m})))
}

#[derive(Deserialize)]
struct PeerFileStartReq {
    to: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    mime: String,
}

async fn api_peer_file_start(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PeerFileStartReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if r.to.trim().is_empty() {
        return Err(ApiError::Bad("没有选择接收设备".into()));
    }
    let me = fresh_self(&st, &a);
    let f = crate::peer::start_file(&st, &me, r.to.trim(), &r.name, r.size, &r.mime)?;
    Ok(Json(json!({
        "ok": true,
        "id": f.id,
        "name": f.name,
        "size": f.size,
    })))
}

#[derive(Deserialize, Default)]
struct PeerPutQ {
    #[serde(default)]
    offset: u64,
}

/// 上传设备间文件分块（可带 offset 续传）。流式写私有目录，不经过共享目录。
async fn api_peer_file_put(
    State(st): State<Arc<AppState>>,
    a: Auth,
    AxPath(id): AxPath<u64>,
    Query(q): Query<PeerPutQ>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _slot = acquire_transfer(&st, &a.device.token_hash, &a.ip)?;
    let me = fresh_self(&st, &a);
    let f = st
        .db
        .get_peer_file(id)
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::Peer("peer_file_unknown", "文件任务不存在或已过期".into()))?;
    if f.from != me.token_hash {
        return Err(ApiError::Peer("peer_file_owner", "只能上传自己发起的文件".into()));
    }
    if f.status != "uploading" {
        return Err(ApiError::Peer("peer_file_done", "文件已上传完成或已失效".into()));
    }
    let to = st
        .db
        .get_device(&f.to)
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::Peer("peer_unknown", "接收设备不存在".into()))?;
    crate::peer::can_interact(&st, &me, &to)?;
    if !to.accept_files {
        return Err(ApiError::Peer("peer_files_disabled", "对方不允许文件".into()));
    }
    if q.offset > f.size {
        return Err(ApiError::Bad("offset 超过文件大小".into()));
    }
    if let Some(v) = headers.get(header::CONTENT_LENGTH) {
        if let Some(cl) = v.to_str().ok().and_then(|s| s.parse::<u64>().ok()) {
            if cl > f.size - q.offset {
                return Err(ApiError::Bad("上传长度超过文件大小".into()));
            }
        }
    }
    let lock = st.upload_lock(&format!("peer:{}", id));
    let _guard = lock.lock().await;
    let path = crate::peer::file_path(id);
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .await?;
    file.seek(std::io::SeekFrom::Start(q.offset)).await?;
    let mut written = q.offset;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| ApiError::Bad(format!("读取上传内容失败：{e}")))?;
        if bytes.is_empty() {
            continue;
        }
        if written + bytes.len() as u64 > f.size {
            return Err(ApiError::Bad("上传内容超过声明的文件大小".into()));
        }
        file.write_all(&bytes).await?;
        written += bytes.len() as u64;
    }
    file.flush().await?;
    drop(file);
    // 记录实际写入的字节数（finish 时校验；预分配不能当成「已传完」）。
    let mut latest = st
        .db
        .get_peer_file(id)
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .unwrap_or(f);
    if written > latest.uploaded_bytes || q.offset == 0 {
        latest.uploaded_bytes = written;
        st.db
            .put_peer_file(&latest)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    }
    Ok(Json(json!({
        "ok": true,
        "id": id,
        "received": written,
        "size": latest.size,
        "done": written >= latest.size,
    })))
}

#[derive(Deserialize, Default)]
struct PeerFileFinishReq {
    id: u64,
    #[serde(default)]
    text: String,
}

async fn api_peer_file_finish(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PeerFileFinishReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let m = crate::peer::finish_file(&st, &a.device.token_hash, r.id, &r.text)?;
    Ok(Json(json!({"ok": true, "message": m})))
}

/// 下载设备间文件（支持 Range 续传）。只有会话双方、且接收方允许文件时才能拿到。
async fn api_peer_file_raw(
    State(st): State<Arc<AppState>>,
    a: Auth,
    AxPath(id): AxPath<u64>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let slot = acquire_transfer(&st, &a.device.token_hash, &a.ip)?;
    let f = st
        .db
        .get_peer_file(id)
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::Peer("peer_file_unknown", "文件不存在或已过期".into()))?;
    crate::peer::can_fetch(&st, &a.device, &f)?;
    let p = crate::peer::file_path(id);
    let meta = tokio::fs::metadata(&p).await?;
    if meta.is_dir() {
        return Err(ApiError::Bad("目标是目录".into()));
    }
    let total = meta.len();
    if total != f.size {
        return Err(ApiError::Peer("peer_file_incomplete", "文件尚未传完".into()));
    }
    let mut file = tokio::fs::File::open(&p).await?;
    let range = parse_range(headers.get(header::RANGE), total);
    let (status, start, len) = match range {
        Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e - s + 1),
        None => (StatusCode::OK, 0, total),
    };
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start)).await?;
    }
    let raw = ReaderStream::with_capacity(file.take(len), 512 * 1024);
    let guarded = GuardedStream { inner: raw, _slot: slot };
    let body = Body::from_stream(guarded);
    let mut resp = Response::new(body);
    let h = resp.headers_mut();
    let mime = if f.mime.trim().is_empty() {
        mime_guess::from_path(&f.name).first_or_octet_stream().to_string()
    } else {
        f.mime.clone()
    };
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&content_disposition(&f.name))
            .unwrap_or(HeaderValue::from_static("attachment")),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from_str(&len.to_string()).unwrap());
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {}-{}/{}", start, start + len - 1, total)).unwrap(),
        );
    }
    *resp.status_mut() = status;
    Ok(resp)
}

// ---------------------------------------------------------------- 文件系统

#[derive(Deserialize, Default)]
struct PathQ {
    #[serde(default)]
    path: String,
}

#[derive(Deserialize, Default)]
struct ListQ {
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
    /// 排序方式：new（默认，按修改时间从新到旧）/ size / name
    #[serde(default)]
    sort: String,
}
fn default_limit() -> usize {
    200
}

/// 目录扫描的容错版本。
///
/// Windows 上目录偶尔会被杀毒/索引/资源管理器短暂占用（ERROR_SHARING_VIOLATION），
/// 以前一次 `read_dir` 失败就整个接口 500 / 404，手机端就显示「读取目录失败」。
/// 现在重试几次、单条元信息失败就跳过，尽量把能读到的内容返回。
fn scan_dir(dir: &std::path::Path) -> std::io::Result<Vec<(PathBuf, std::fs::Metadata)>> {
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..8 {
        match std::fs::read_dir(dir) {
            Ok(rd) => {
                let mut out = Vec::new();
                for e in rd.flatten() {
                    if out.len() >= 50_000 {
                        break;
                    }
                    match e.metadata() {
                        Ok(m) => out.push((e.path(), m)),
                        Err(_) => continue,
                    }
                }
                return Ok(out);
            }
            Err(e) => {
                if e.kind() == std::io::ErrorKind::NotFound {
                    return Err(e);
                }
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(20 + attempt * 20));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("读取目录失败")))
}

fn scan_err(e: std::io::Error) -> ApiError {
    if e.kind() == std::io::ErrorKind::NotFound {
        ApiError::NotFound
    } else {
        ApiError::Internal(format!("读取目录失败：{e}"))
    }
}

async fn api_fs_list(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<ListQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let dir = fsops::resolve(&root, &q.path)?;
    let dir2 = dir.clone();
    let raw = tokio::task::spawn_blocking(move || scan_dir(&dir2))
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .map_err(scan_err)?;
    let mut items: Vec<fsops::Entry> = Vec::with_capacity(raw.len());
    for (p, meta) in &raw {
        let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if name.starts_with('.') && name != ".httpcore-trash" {
            continue;
        }
        if name == ".httpcore-trash" || name.ends_with(".hcupload") || name.ends_with(".hctmp") || name.contains(".hcparts-") {
            continue;
        }
        items.push(fsops::entry_of(&root, p, meta));
    }
    // 排序在分页之前做：否则第一页可能只剩「旧文件夹」，新文件翻页才看得到。
    // 默认按修改时间从新到旧，目录不置顶（刚放进来的文件永远排最前）。
    fsops::sort_entries(&mut items, fsops::SortMode::parse(&q.sort));
    let total = items.len();
    let limit = q.limit.clamp(1, 1000);
    let start = q.offset.min(total);
    let end = (start + limit).min(total);
    let page = &items[start..end];
    Ok(Json(json!({
        "path": q.path,
        "entries": page,
        "total": total,
        "next_offset": if end < total { Some(end) } else { None },
    })))
}

#[derive(Deserialize, Default)]
struct SearchQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
}

async fn api_fs_search(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<SearchQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let query = q.q.trim().to_lowercase();
    // 递归扫描放到阻塞线程：以前直接在 async 里扫 2000 个条目，
    // 会把 tokio 工作线程占住，同一条连接上的上传/列目录全被拖慢。
    let (root, query) = (root, query);
    let mut items = tokio::task::spawn_blocking(move || {
        let mut items: Vec<fsops::Entry> = Vec::new();
        if !query.is_empty() {
            let mut budget = 2000usize;
            walk_search(&root, &root, 0, &mut budget, 8, &query, &mut items);
        }
        items
    })
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    fsops::sort_entries(&mut items, fsops::SortMode::New);
    let total = items.len();
    let limit = q.limit.clamp(1, 1000);
    let start = q.offset.min(total);
    let end = (start + limit).min(total);
    Ok(Json(json!({
        "query": q.q,
        "entries": &items[start..end],
        "total": total,
        "next_offset": if end < total { Some(end) } else { None },
    })))
}

fn walk_search(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    budget: &mut usize,
    max_depth: usize,
    query: &str,
    out: &mut Vec<fsops::Entry>,
) {
    if depth > max_depth || *budget == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.ends_with(".hcupload") || name.ends_with(".hctmp") || name.contains(".hcparts-") {
            continue;
        }
        let p = e.path();
        let Ok(meta) = e.metadata() else {
            continue;
        };
        *budget -= 1;
        let rel = fsops::rel_of(root, &p);
        let hit = rel.to_lowercase().contains(query);
        if meta.is_dir() {
            walk_search(root, &p, depth + 1, budget, max_depth, query, out);
            if hit {
                out.push(fsops::entry_of(root, &p, &meta));
            }
        } else if hit {
            out.push(fsops::entry_of(root, &p, &meta));
        }
    }
}

async fn api_fs_stat(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<PathQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let p = fsops::resolve(&root, &q.path)?;
    let meta = tokio::fs::metadata(&p).await?;
    let e = fsops::entry_of(&root, &p, &meta);
    Ok(Json(json!({
        "name": e.name,
        "path": e.path,
        "is_dir": e.is_dir,
        "size": e.size,
        "mtime": e.mtime,
        "kind": e.kind,
        "etag": fsops::etag_of(&meta),
        "readonly": e.readonly,
    })))
}

/// 同名冲突时怎么办：
/// - `rename`（默认）：另存为「名字 (1).扩展名」，绝不覆盖
/// - `overwrite`：覆盖旧文件（老行为，客户端显式要求才用）
/// - `skip`：同名就跳过，不改任何文件
#[derive(Clone, Copy, PartialEq)]
enum ConflictPolicy {
    Rename,
    Overwrite,
    Skip,
}

impl ConflictPolicy {
    fn parse(v: Option<&str>) -> Self {
        match v.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("overwrite") => Self::Overwrite,
            Some("skip") => Self::Skip,
            _ => Self::Rename,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Overwrite => "overwrite",
            Self::Skip => "skip",
            Self::Rename => "rename",
        }
    }
}

#[derive(Deserialize, Default)]
struct HashQ {
    #[serde(default)]
    path: String,
    /// 1 = 忽略缓存，强制重算
    #[serde(default)]
    refresh: u8,
}

/// 文件的 SHA-256（供客户端上传/下载后校验）。按「大小 + 修改时间」缓存，
/// 大文件只算一次；`refresh=1` 可强制重算。
async fn api_fs_hash(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<HashQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if q.path.trim().is_empty() {
        return Err(ApiError::Bad("缺少 path".into()));
    }
    let root = st.cfg().root();
    let p = fsops::resolve(&root, &q.path)?;
    let meta = tokio::fs::metadata(&p).await?;
    if meta.is_dir() {
        return Err(ApiError::Bad("目标是目录，没有文件摘要".into()));
    }
    let size = meta.len();
    let mtime = fsops::mtime_ms(&meta);
    let abs = p.to_string_lossy().to_string();
    let mut cached = true;
    let sha = match st.hash_get(&abs, size, mtime) {
        Some(v) if q.refresh == 0 => v,
        _ => {
            cached = false;
            let p2 = p.clone();
            let sha = tokio::task::spawn_blocking(move || fsops::sha256_file(&p2))
                .await
                .map_err(|e| ApiError::Internal(format!("摘要线程崩溃: {e}")))??;
            st.hash_put(&abs, size, mtime, sha.clone());
            sha
        }
    };
    Ok(Json(json!({
        "path": q.path,
        "size": size,
        "mtime": mtime,
        "sha256": sha,
        "cached": cached,
    })))
}

fn parse_range(h: Option<&HeaderValue>, total: u64) -> Option<(u64, u64)> {
    let s = h?.to_str().ok()?;
    let s = s.strip_prefix("bytes=")?;
    let (a, b) = s.split_once('-')?;
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        if n == 0 || total == 0 {
            return None;
        }
        let start = total.saturating_sub(n);
        return Some((start, total - 1));
    }
    let start: u64 = a.parse().ok()?;
    let end = if b.is_empty() { total.saturating_sub(1) } else { b.parse().ok()? };
    if start >= total {
        return None;
    }
    Some((start, end.min(total.saturating_sub(1))))
}

fn content_disposition(name: &str) -> String {
    use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
    const SET: &AsciiSet = &CONTROLS.add(b'"').add(b'\\').add(b';').add(b' ');
    let enc = utf8_percent_encode(name, SET).to_string();
    format!("attachment; filename*=UTF-8''{}", enc)
}

/// 把传输槽的生命周期绑到流式响应上：客户端读到一半断开也会立刻释放。
struct GuardedStream<S> {
    inner: S,
    _slot: crate::state::TransferSlot,
}

impl<S: futures::Stream + Unpin> futures::Stream for GuardedStream<S> {
    type Item = S::Item;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.inner).poll_next(cx)
    }
}

async fn api_fs_raw(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PathQ>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    // 每设备/全局并发槽：手机开 8 段 Range 也行，超过就 429 让客户端排队重试。
    let slot = acquire_transfer(&st, &a.device.token_hash, &a.ip)?;
    let cfg = st.cfg();
    let root = cfg.root();
    let p = fsops::resolve(&root, &q.path)?;
    let meta = tokio::fs::metadata(&p).await?;
    if meta.is_dir() {
        return Err(ApiError::Bad("目标是目录".into()));
    }
    let total = meta.len();
    let etag = fsops::etag_of(&meta);
    let mime = mime_guess::from_path(&p).first_or_octet_stream().to_string();
    let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();

    let mut file = tokio::fs::File::open(&p).await?;
    let range = parse_range(headers.get(header::RANGE), total);
    let (status, start, len) = match range {
        Some((s, e)) => (StatusCode::PARTIAL_CONTENT, s, e - s + 1),
        None => (StatusCode::OK, 0, total),
    };
    if start > 0 {
        file.seek(std::io::SeekFrom::Start(start)).await?;
    }
    // 512 KiB 一块：大文件下载时 syscall 和唤醒次数直接少一个数量级。
    let raw = ReaderStream::with_capacity(file.take(len), 512 * 1024);
    // 整文件下载时「边发边算」摘要并塞进缓存：App 下完立刻回来问 /api/fs/hash，
    // 直接命中缓存，不用让服务端把刚发出去的那 2~3 GB 再从头读一遍（下载的「后摇」）。
    // 只有从头整文件下载（不带 Range）才值得算。
    type BodyStream = std::pin::Pin<Box<dyn futures::Stream<Item = Result<axum::body::Bytes, std::io::Error>> + Send>>;
    let stream: BodyStream = if start == 0 && len == total {
        let st2 = st.clone();
        let abs = p.to_string_lossy().to_string();
        let mtime = fsops::mtime_ms(&meta);
        let mut hasher: Option<Sha256> = Some(Sha256::new());
        let mut sent = 0u64;
        Box::pin(futures::StreamExt::map(raw, move |item| {
            if let Ok(bytes) = &item {
                if let Some(h) = hasher.as_mut() {
                    h.update(bytes);
                    sent += bytes.len() as u64;
                    if sent >= len {
                        if let Some(d) = hasher.take().map(|h| h.finalize()) {
                            st2.hash_put(&abs, len, mtime, hex::encode(d));
                        }
                    }
                }
            }
            item
        }))
    } else {
        Box::pin(raw)
    };
    let guarded = GuardedStream { inner: stream, _slot: slot };
    let body = Body::from_stream(guarded);

    let mut resp = Response::new(body);
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(&mime).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    // 明确长度有两层好处：HTTP/1.1 不用改成 chunked（省掉每块的长度前缀和小包），
    // App 也能拿它显示「已下载 / 总大小」和百分比，而不是只有 MB 数。
    h.insert(header::CONTENT_LENGTH, HeaderValue::from_str(&len.to_string()).unwrap());
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    // 如果这个文件刚上传过/算过摘要，顺手带上，App 就能「边下边算」校验，
    // 不用下完再去 /api/fs/hash 把同一个文件从头读一遍（大文件的「后摇」）。
    if let Some(sha) = st.hash_get(&p.to_string_lossy(), total, fsops::mtime_ms(&meta)) {
        if let Ok(v) = HeaderValue::from_str(&sha) {
            h.insert("x-hc-sha256", v);
        }
    }
    h.insert(header::ETAG, HeaderValue::from_str(&format!("\"{etag}\"")).unwrap());
    if let Ok(v) = HeaderValue::from_str(&content_disposition(&name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(t) = HeaderValue::from_str(&httpdate_now()) {
        h.insert(header::LAST_MODIFIED, t);
    }
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {}-{}/{}", start, start + len - 1, total)).unwrap(),
        );
    }
    *resp.status_mut() = status;
    Ok(resp)
}

fn httpdate_now() -> String {
    // RFC1123：不引 chrono，用固定格式近似（仅用于 Last-Modified）
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let days = secs / 86400;
    let rem = secs % 86400;
    let (y, m, d) = civil_from_days(days as i64);
    let wd = ((days + 4) % 7) as usize;
    const WD: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MO: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        WD[wd],
        d,
        MO[(m - 1) as usize],
        y,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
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

async fn api_fs_text_get(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<PathQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let p = fsops::resolve(&root, &q.path)?;
    let meta = tokio::fs::metadata(&p).await?;
    if meta.len() > 64 * 1024 * 1024 {
        return Err(ApiError::Bad("文件过大，不适合文本编辑".into()));
    }
    let max = cfg.text_max.min(meta.len().max(1));
    let (content, enc, truncated) = fsops::read_text(&p, max).map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(json!({
        "path": q.path,
        "content": content,
        "encoding": enc,
        "truncated": truncated,
        "etag": fsops::etag_of(&meta),
        "mtime": fsops::mtime_ms(&meta),
        "size": meta.len(),
    })))
}

#[derive(Deserialize)]
struct TextPut {
    path: String,
    content: String,
    #[serde(default)]
    etag: Option<String>,
}

async fn api_fs_text_put(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(req): Json<TextPut>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    if !cfg.allow_edit {
        return Err(ApiError::Forbidden);
    }
    let root = cfg.root();
    let p = fsops::resolve(&root, &req.path)?;
    if p.exists() {
        let meta = tokio::fs::metadata(&p).await?;
        if let Some(et) = &req.etag {
            if &fsops::etag_of(&meta) != et {
                return Err(ApiError::Conflict("文件已被其他端修改".into()));
            }
        }
    }
    tokio::fs::write(&p, req.content.as_bytes()).await?;
    let meta = tokio::fs::metadata(&p).await?;
    st.touch_fs("update", &req.path);
    Ok(Json(json!({"etag": fsops::etag_of(&meta), "mtime": fsops::mtime_ms(&meta)})))
}

#[derive(Deserialize, Default)]
struct UploadQ {
    #[serde(default)]
    path: String,
    #[serde(default)]
    offset: u64,
    #[serde(default)]
    total: Option<u64>,
    /// 同名冲突策略：rename（默认）/ overwrite / skip
    #[serde(default)]
    on_conflict: Option<String>,
}

/// 断点续传的偏移对齐：offset 小于已收字节就截掉重写（客户端重发旧块是幂等的），
/// offset 大于已收字节直接拒绝（否则 seek 过去会写出一个中间带空洞的坏文件）。
async fn align_offset(tmp: &std::path::Path, offset: u64) -> Result<(), ApiError> {
    let actual = tokio::fs::metadata(tmp).await.map(|m| m.len()).unwrap_or(0);
    if offset == 0 {
        let f = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(tmp)
            .await?;
        drop(f);
    } else if offset > actual {
        return Err(ApiError::Conflict(format!(
            "续传偏移无效：服务端只收到 {actual} 字节，客户端却从 {offset} 续传"
        )));
    } else if offset < actual {
        let f = tokio::fs::OpenOptions::new().write(true).open(tmp).await?;
        f.set_len(offset).await?;
    }
    Ok(())
}

async fn write_body(
    f: &mut tokio::fs::File,
    body: Body,
    start: u64,
    mut hasher: Option<Sha256>,
) -> Result<(u64, Option<Sha256>), ApiError> {
    use futures::StreamExt;
    use tokio::io::AsyncWriteExt;
    // 4 MiB 缓冲：hyper 每次给的块往往只有几十 KB，直接 write_all 会把每次
    // 写都丢进 blocking 线程池；块一多，大文件上传就会有点「一顿一顿」。
    let mut w = tokio::io::BufWriter::with_capacity(4 * 1024 * 1024, f);
    let mut written = start;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| ApiError::Bad(format!("读取请求体失败（连接中断？）: {e}")))?;
        // 边收边算摘要：最后一块落盘时直接拿结果，不用再把整个临时文件重读一遍。
        if let Some(h) = hasher.as_mut() {
            h.update(&chunk);
        }
        w.write_all(&chunk).await?;
        written += chunk.len() as u64;
    }
    w.flush().await?;
    Ok((written, hasher))
}

/// 临时文件落成正式文件。
///
/// Windows 上一个只读的目标文件、或者正被别的程序（预览/播放器/杀毒）占用的文件，
/// `rename` 会直接 ACCESS_DENIED——但此时上传其实已经完整写进 `.hcupload` 了，
/// 表现就是「文件明明传上去了却报错」。这里先清只读位、再重试几次，最后给出人话错误。
async fn finalize_upload(tmp: &std::path::Path, dest: &std::path::Path) -> Result<(), ApiError> {
    if let Ok(meta) = std::fs::metadata(dest) {
        if meta.permissions().readonly() {
            let mut perm = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(dest, perm);
        }
    }
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..3u64 {
        match tokio::fs::rename(tmp, dest).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(std::time::Duration::from_millis(60 + attempt * 120)).await;
            }
        }
    }
    Err(ApiError::Conflict(format!(
        "文件已接收完整，但覆盖目标失败（目标可能被占用/只读）：{}",
        last.map(|e| e.to_string()).unwrap_or_default()
    )))
}

fn file_message(st: &Arc<AppState>, device: &str, device_id: &str, rel: &str, name: String, size: u64, kind: &str) -> Message {
    Message {
        id: st.db.alloc_msg_id(),
        ts: now_ms(),
        from: "android".into(),
        device: device.to_string(),
        device_id: device_id.to_string(),
        kind: "file".into(),
        text: None,
        file: Some(FileRef { path: rel.to_string(), name, size, kind: kind.to_string() }),
        push: None,
    }
}

fn text_message(st: &Arc<AppState>, device: &str, device_id: &str, text: String) -> Message {
    Message {
        id: st.db.alloc_msg_id(),
        ts: now_ms(),
        from: "android".into(),
        device: device.to_string(),
        device_id: device_id.to_string(),
        kind: "text".into(),
        text: Some(text),
        file: None,
        push: None,
    }
}

async fn api_fs_upload(
    State(st): State<Arc<AppState>>,
    auth: Auth,
    Query(q): Query<UploadQ>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    if q.path.trim().is_empty() {
        return Err(ApiError::Bad("缺少 path".into()));
    }
    // 单块上传也占一个传输槽：6 路并发分片上传时不会无限开连接。
    let _slot = acquire_transfer(&st, &auth.device.token_hash, &auth.ip)?;
    let dest = fsops::resolve(&root, &q.path)?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp = PathBuf::from(format!("{}.hcupload", dest.to_string_lossy()));
    let hash_key = tmp.to_string_lossy().to_string();

    // 同一目标路径串行：两个连接同时传同名文件时不会交叉写同一个临时文件
    let lock = st.upload_lock(&dest.to_string_lossy());
    let _guard = lock.lock().await;

    // 续传前先看临时文件里到底有多少字节：q.offset 小于它会被截断重写，
    // 这时旧「半截摘要」已经对不上，必须丢掉，最后退回全量重算（正确性优先）。
    let existed = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
    if q.offset == 0 {
        st.upload_hash_clear(&hash_key);
    }
    let hash_still_valid = q.offset == existed;
    align_offset(&tmp, q.offset).await?;
    let hasher = if q.offset == 0 {
        Some(Sha256::new())
    } else if hash_still_valid {
        st.upload_hash_take(&hash_key, q.offset)
    } else {
        st.upload_hash_clear(&hash_key);
        None
    };

    let mut f = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .open(&tmp)
        .await?;
    f.seek(std::io::SeekFrom::Start(q.offset)).await?;
    let (written, hasher) = write_body(&mut f, body, q.offset, hasher).await?;
    drop(f);

    let done = match q.total {
        Some(t) => written >= t,
        None => true,
    };
    if !done {
        // 没传完：把「半截摘要」留给下一块接着累加（客户端断点续传很常见）。
        if let Some(h) = hasher {
            st.upload_hash_put(&hash_key, written, h);
        }
        return Ok(Json(json!({"path": q.path, "offset": written, "done": false})));
    }

    // ---- 最后一块才处理「同名冲突」和「内容校验」：
    // 断点续传中途不能动目标文件，不然续传就找不到原来的临时文件了。
    let policy = ConflictPolicy::parse(q.on_conflict.as_deref());
    let mut final_dest = dest.clone();
    let mut renamed = false;
    if final_dest.exists() {
        match policy {
            ConflictPolicy::Skip => {
                let _ = tokio::fs::remove_file(&tmp).await;
                st.upload_hash_clear(&hash_key);
                st.log(format!("同名文件已存在，按「跳过」处理：{}", q.path));
                return Ok(Json(json!({
                    "path": q.path,
                    "offset": written,
                    "done": true,
                    "skipped": true,
                    "conflict": true,
                    "size": 0,
                })));
            }
            ConflictPolicy::Rename => {
                final_dest = fsops::unique_path(&dest);
                renamed = true;
            }
            ConflictPolicy::Overwrite => {}
        }
    }

    // 算一遍临时文件的摘要：既给客户端回执（App 拿来和自己算的比），
    // 也在客户端带了 X-Hc-Sha256 时做落盘前校验——坏文件绝不顶掉好文件。
    // 正常分块上传时这个是「边收边算」的结果，落盘完成即可直接返回；
    // 只有续传接不上、或临时文件被截断重写时才回退到全量重读。
    let sha = match hasher {
        Some(h) => hex::encode(h.finalize()),
        None => {
            let p = tmp.clone();
            tokio::task::spawn_blocking(move || fsops::sha256_file(&p))
                .await
                .map_err(|e| ApiError::Internal(format!("摘要线程崩溃: {e}")))?
                .map_err(|e| ApiError::Internal(format!("读取上传临时文件失败: {e}")))?
        }
    };
    st.upload_hash_clear(&hash_key);
    let want = headers
        .get("x-hc-sha256")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| v.len() == 64);
    if let Some(w) = &want {
        if *w != sha {
            let _ = tokio::fs::remove_file(&tmp).await;
            st.upload_hash_clear(&hash_key);
            st.log(format!("上传校验失败 {}：期望 {w}，实际 {sha}", q.path));
            return Err(ApiError::Checksum(format!(
                "上传内容校验失败（文件可能损坏，请重试）：期望 {w}，实际 {sha}"
            )));
        }
    }

    finalize_upload(&tmp, &final_dest).await?;
    let meta = tokio::fs::metadata(&final_dest).await?;
    let final_rel = fsops::rel_of(&root, &final_dest);
    st.hash_put(
        &final_dest.to_string_lossy(),
        meta.len(),
        fsops::mtime_ms(&meta),
        sha.clone(),
    );
    st.touch_fs("create", &final_rel);
    st.log(format!(
        "收到文件 {} ({} 字节){}{}",
        final_rel,
        meta.len(),
        if renamed { "（同名已另存）" } else { "" },
        if want.is_some() { "，校验通过" } else { "" }
    ));

    let name = final_dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let msg = file_message(&st, &auth.device.display_name(), &auth.device.token_hash, &final_rel, name.clone(), meta.len(), fsops::kind_of(&final_dest));
    st.push_message(msg);
    // 通知只入队，由后台线程汇总成一条，避免每个文件一个 PowerShell
    st.queue_upload_notice(&name, meta.len(), &final_dest.to_string_lossy());

    Ok(Json(json!({
        "path": final_rel,
        "final_path": final_rel,
        "name": name,
        "renamed": renamed,
        "sha256": sha,
        "offset": written,
        "done": true,
        "size": meta.len(),
    })))
}

// ---------------------------------------------------------------- 打包上传 + 自动解压

#[derive(Deserialize, Default)]
struct UploadCancelQ {
    #[serde(default)]
    path: String,
    /// App 仅在确认目标文件是本次上传新建时置 true，避免误删共享目录里原有的同名文件
    #[serde(default)]
    delete_final: bool,
}

/// 取消单个文件上传：删 `.hcupload` 临时文件；必要时再删已经落盘的最终文件。
async fn api_fs_upload_cancel(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<UploadCancelQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if q.path.trim().is_empty() {
        return Err(ApiError::Bad("缺少 path".into()));
    }
    let root = st.cfg().root();
    let dest = fsops::resolve(&root, &q.path)?;
    let lock = st.upload_lock(&dest.to_string_lossy());
    let _guard = lock.lock().await;
    let tmp = PathBuf::from(format!("{}.hcupload", dest.to_string_lossy()));
    st.upload_hash_clear(&tmp.to_string_lossy());
    let temp_removed = tokio::fs::remove_file(&tmp).await.is_ok();
    let mut final_removed = false;
    if q.delete_final && dest.is_file() {
        final_removed = tokio::fs::remove_file(&dest).await.is_ok();
        if final_removed {
            st.touch_fs("delete", &q.path);
            // 如果最终文件已经落盘并生成过文件消息，也一起清掉
            st.delete_messages_for_paths(&[q.path.clone()]);
        }
    }
    st.log(format!(
        "取消上传 {}（临时文件：{}，最终文件：{}）",
        q.path,
        if temp_removed { "已删" } else { "无" },
        if final_removed { "已删" } else { "保留" }
    ));
    Ok(Json(json!({
        "cancelled": true,
        "temp_removed": temp_removed,
        "final_removed": final_removed,
    })))
}

fn check_session(s: &str) -> Result<(), ApiError> {
    let ok = (8..=64).contains(&s.len())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(ApiError::Bad("session 参数不合法".into()))
    }
}

fn tmp_dir() -> PathBuf {
    let d = crate::config::data_dir().join("tmp");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// 清理一小时前的上传临时包，避免中断的批次一直占磁盘。
fn cleanup_tmp() {
    let dir = tmp_dir();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                if m.modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .map(|d| d.as_secs() > 3600)
                    .unwrap_or(false)
                {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct MkdirReq {
    path: String,
}

async fn api_fs_mkdir(State(st): State<Arc<AppState>>, _a: Auth, Json(r): Json<MkdirReq>) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let p = fsops::resolve(&cfg.root(), &r.path)?;
    tokio::fs::create_dir_all(&p).await?;
    st.touch_fs("create", &r.path);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct RenameReq {
    from: String,
    to: String,
}

async fn api_fs_rename(State(st): State<Arc<AppState>>, _a: Auth, Json(r): Json<RenameReq>) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let a = fsops::resolve(&cfg.root(), &r.from)?;
    let b = fsops::resolve(&cfg.root(), &r.to)?;
    if b.exists() {
        return Err(ApiError::Conflict("目标已存在".into()));
    }
    tokio::fs::rename(&a, &b).await?;
    st.touch_fs("rename", &r.to);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct DeleteReq {
    paths: Vec<String>,
}

async fn api_fs_delete(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<DeleteReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let mut ok = 0;
    let mut deleted_paths: Vec<String> = Vec::new();
    let mut failed: Vec<serde_json::Value> = Vec::new();
    for p in r.paths {
        // 统一走 fsops::move_to_trash：同一批里「不同目录同名文件」会自动加 (1)/(2)，
        // 不会出现第二个 rename 失败后静默留在原地的「删了个寂寞」。
        match fsops::move_to_trash(&root, &p) {
            Ok(true) => {
                ok += 1;
                deleted_paths.push(p.clone());
                st.touch_fs("delete", &p);
            }
            Ok(false) => {}
            Err(e) => {
                st.log(format!("删除失败 {p}: {e}"));
                failed.push(json!({"path": p, "reason": e.to_string()}));
            }
        }
    }
    // 文件没了，对应的文件消息也一起删（消息只是记录，删除消息不会反过来删文件）
    let msgs = st.delete_messages_for_paths(&deleted_paths);
    if msgs > 0 {
        st.log(format!("删除 {ok} 项（已移入回收站），同步删除 {msgs} 条文件消息"));
    } else {
        st.log(format!("删除 {ok} 项（已移入回收站）"));
    }
    Ok(Json(json!({"deleted": ok, "messages": msgs, "failed": failed})))
}

// ---------------------------------------------------------------- 下发到设备

#[derive(Deserialize)]
struct PushCreateReq {
    /// 目标设备 token_hash（`/api/devices` 里的 id）列表
    #[serde(default)]
    devices: Vec<String>,
    /// 共享目录内相对路径（文件或文件夹，可多选）
    paths: Vec<String>,
    #[serde(default)]
    title: Option<String>,
}

async fn api_push_create(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<PushCreateReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let devices = r.devices;
    if devices.is_empty() {
        return Err(ApiError::Bad("没有选择设备".into()));
    }
    if r.paths.is_empty() {
        return Err(ApiError::Bad("没有选择要下发的文件".into()));
    }
    let st2 = st.clone();
    let paths = r.paths;
    let title = r.title;
    // 目录展开要递归扫盘（最多 5 万项）：别在 async worker 上把整个运行时卡住。
    // 多设备共享一次展开结果，各自一条任务，同时开始下发。
    let jobs = tokio::task::spawn_blocking(move || {
        crate::push::create_multi_with_staging(&st2, &devices, &paths, title, "")
    })
    .await
    .map_err(|e| ApiError::Internal(format!("下发任务执行失败：{e}")))?
    .map_err(ApiError::Bad)?;
    let summaries: Vec<serde_json::Value> = jobs.iter().map(|j| j.summary()).collect();
    Ok(Json(json!({
        "ok": true,
        "jobs": summaries,
    })))
}

async fn api_push_current(State(st): State<Arc<AppState>>, a: Auth) -> Json<serde_json::Value> {
    Json(crate::push::current_for_device(&st, &a.device.token_hash))
}

#[derive(Deserialize)]
struct PushItemsQ {
    id: u64,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_push_page")]
    limit: usize,
}

fn default_push_page() -> usize {
    500
}

async fn api_push_items(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PushItemsQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::push::items_page(&st, &a.device.token_hash, q.id, q.offset, q.limit)
        .map(Json)
        .map_err(ApiError::Bad)
}

#[derive(Deserialize)]
struct PushAckReq {
    id: u64,
    /// running | done | partial | failed | cancelled
    state: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    failed: u64,
    /// 实时进度（running 回执用）：已完成文件数 / 已完成字节数
    #[serde(default)]
    files: u64,
    #[serde(default)]
    bytes: u64,
}

async fn api_push_ack(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PushAckReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let job = crate::push::ack(
        &st,
        &a.device.token_hash,
        r.id,
        &r.state,
        &r.reason,
        r.failed,
        r.files,
        r.bytes,
    )
    .map_err(ApiError::Bad)?;
    Ok(Json(json!({"ok": true, "job": job.summary()})))
}

#[derive(Deserialize, Default)]
struct PushListQ {
    #[serde(default)]
    device: Option<String>,
}

/// 手机上报「是否允许电脑直接下发文件」（设置页的勾选框，默认允许）。
///
/// 每次 App 连上实时通道、以及用户改动勾选时都会调一次；服务端把它写进设备记录，
/// 下发任务时据此决定「直接开始下载」还是「先问手机」。
#[derive(Deserialize)]
struct PushPrefReq {
    #[serde(default = "default_true")]
    auto: bool,
}

fn default_true() -> bool {
    true
}

async fn api_push_pref(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PushPrefReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut dev = a.device.clone();
    if dev.push_auto != r.auto {
        dev.push_auto = r.auto;
        st.db
            .put_device(&dev.token_hash, &dev)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        st.bump_devices();
        st.log(format!(
            "{} 的「允许电脑直接下发文件」已{}（手机设置里改的）",
            dev.display_name(),
            if r.auto { "开启" } else { "关闭，下发会先询问手机" }
        ));
    }
    // 用户重新允许直接接收：停在「等同意」的队头任务直接放行，不用他再去弹窗点一次。
    if dev.push_auto {
        let pending: Vec<u64> = st
            .db
            .push_metas()
            .unwrap_or_default()
            .iter()
            .filter(|j| j.device == dev.token_hash && j.status == "pending_consent")
            .map(|j| j.id)
            .collect();
        for id in pending {
            let _ = crate::push::consent(&st, &dev.token_hash, id, true, "");
        }
    }
    Ok(Json(json!({"ok": true, "auto": dev.push_auto})))
}

#[derive(Deserialize)]
struct PushConsentReq {
    id: u64,
    #[serde(default = "default_true")]
    accept: bool,
    #[serde(default)]
    reason: String,
}

/// 手机对「等同意」下发任务表态：接受后服务端发 `push` 事件，手机开始逐文件下载。
async fn api_push_consent(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Json(r): Json<PushConsentReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let job = crate::push::consent(&st, &a.device.token_hash, r.id, r.accept, &r.reason)
        .map_err(ApiError::Bad)?;
    Ok(Json(json!({"ok": true, "job": job.summary()})))
}

async fn api_push_list(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<PushListQ>,
) -> Json<serde_json::Value> {
    Json(json!({"jobs": crate::push::list(&st, q.device.as_deref())}))
}

#[derive(Deserialize)]
struct PushCancelReq {
    id: u64,
}

async fn api_push_cancel(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<PushCancelReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::push::cancel(&st, r.id).map_err(ApiError::Bad)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ManifestReq {
    paths: Vec<String>,
}

/// 文件夹 / 多选下载的文件清单：手机逐文件下载，不再让服务端现场压 zip。
async fn api_fs_manifest(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<ManifestReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if r.paths.is_empty() {
        return Err(ApiError::Bad("没有选择文件".into()));
    }
    let st2 = st.clone();
    let paths = r.paths;
    let (items, files, dirs, total_bytes) =
        tokio::task::spawn_blocking(move || crate::push::expand_paths(&st2, &paths))
            .await
            .map_err(|e| ApiError::Internal(format!("生成清单失败：{e}")))?
            .map_err(ApiError::Bad)?;
    Ok(Json(json!({
        "items": items,
        "files": files,
        "dirs": dirs,
        "total_bytes": total_bytes,
    })))
}

// ---------------------------------------------------------------- 消息

#[derive(Deserialize, Default)]
struct MsgQ {
    #[serde(default)]
    after: Option<u64>,
    #[serde(default)]
    before: Option<u64>,
    #[serde(default = "default_msg_limit")]
    limit: usize,
}
fn default_msg_limit() -> usize {
    100
}

/// 这条消息是否属于某台设备的会话：
/// - 新数据看 `device_id`；
/// - 老数据没有 device_id 时，只把「同名设备当初发来的安卓消息」算进来，
///   电脑发的旧消息不串台（桌面 UI 归到「旧版消息」）。
fn message_belongs_to(m: &Message, device_id: &str, device_name: &str) -> bool {
    m.device_id == device_id
        || (m.device_id.is_empty() && m.from == "android" && m.device == device_name)
}

async fn api_msg_list(State(st): State<Arc<AppState>>, a: Auth, Query(q): Query<MsgQ>) -> Result<Json<serde_json::Value>, ApiError> {
    let mut msgs = st
        .db
        .messages(q.after, q.before, q.limit.clamp(1, 500))
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    // 每台设备一个会话：手机只拿「发给它 / 它发来的」消息。
    let me = a.device.token_hash.clone();
    let name = a.device.name.clone();
    msgs.retain(|m| message_belongs_to(m, &me, &name));
    Ok(Json(json!({"messages": msgs})))
}

#[derive(Deserialize)]
struct SendReq {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

async fn api_msg_send(
    State(st): State<Arc<AppState>>,
    auth: Auth,
    Json(r): Json<SendReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let m = if r.kind == "file" || r.path.is_some() {
        let path = r.path.ok_or_else(|| ApiError::Bad("缺少 path".into()))?;
        let p = fsops::resolve(&cfg.root(), &path)?;
        let meta = tokio::fs::metadata(&p).await?;
        Message {
            id: st.db.alloc_msg_id(),
            ts: now_ms(),
            from: "android".into(),
            device: auth.device.display_name(),
            device_id: auth.device.token_hash.clone(),
            kind: "file".into(),
            text: None,
            file: Some(FileRef {
                path: path.clone(),
                name: p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                size: meta.len(),
                kind: fsops::kind_of(&p).to_string(),
            }),
            push: None,
        }
    } else {
        let text = r.text.ok_or_else(|| ApiError::Bad("缺少 text".into()))?;
        if text.len() > 32 * 1024 {
            return Err(ApiError::Bad("文本过长".into()));
        }
        Message {
            id: st.db.alloc_msg_id(),
            ts: now_ms(),
            from: "android".into(),
            device: auth.device.display_name(),
            device_id: auth.device.token_hash.clone(),
            kind: "text".into(),
            text: Some(text),
            file: None,
            push: None,
        }
    };
    let id = m.id;
    let ts = m.ts;
    st.push_message(m);
    Ok(Json(json!({"id": id, "ts": ts})))
}

// ---------------------------------------------------------------- 远程桌面

/// 远程桌面状态：即使未授权也返回 200 + allowed=false，让 App 能显示
/// 「去电脑上勾选允许远程控制」而不是一个没有上下文的 403。
async fn api_remote_info(State(st): State<Arc<AppState>>, a: Auth) -> Json<serde_json::Value> {
    Json(crate::remote::status(&st, &a.device))
}

/// 远程桌面实时通道。和 `/api/ws` 一样走原端口 WSS，所以局域网、DDNS、frp
/// 三种入口都能直接用；鉴权/签名/黑名单完全复用 `Auth`。
async fn api_remote_ws(
    State(st): State<Arc<AppState>>,
    a: Auth,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    ws: WebSocketUpgrade,
) -> Result<impl IntoResponse, ApiError> {
    let cfg = st.cfg();
    if let Some((code, msg)) = crate::remote::access_denial(&cfg.remote, &a.device) {
        return Err(ApiError::Remote(code, msg));
    }
    let ip = addr.ip().to_string();
    let dev = a.device.clone();
    Ok(ws.on_upgrade(move |sock| crate::remote::serve(sock, st, dev, ip)))
}

// ---------------------------------------------------------------- WebSocket

async fn api_ws(
    State(st): State<Arc<AppState>>,
    a: Auth,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let token_hash = a.device.token_hash.clone();
    ws.on_upgrade(move |sock| ws_loop(sock, st, addr, token_hash))
}

/// 广播事件里，消息必须只投给会话所属设备：每台手机一个聊天框，不能互相串台。
/// 其它事件（文件变化 / 下发任务等）仍然广播（下发任务另有定向通道）。
fn event_visible_to_device(raw: &str, token_hash: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else { return true };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("msg") => {
            let did = v
                .get("data")
                .and_then(|d| d.get("device_id"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            did.is_empty() || did == token_hash
        }
        Some("msg_clear_device") => {
            v.get("device_id").and_then(|x| x.as_str()).unwrap_or("") == token_hash
        }
        _ => true,
    }
}

async fn ws_loop(mut socket: WebSocket, st: Arc<AppState>, addr: std::net::SocketAddr, token_hash: String) {
    st.log(format!("实时连接已建立: {addr}"));
    let peer_ip = addr.ip().to_string();
    let mut rx = st.events.subscribe();
    let mut revoked = st.revoked.subscribe();
    // 只属于这台设备的定向通道：下发任务/取消通知不会广播给其他手机。
    let (ws_conn, mut direct) = st.register_ws(&token_hash, &peer_ip);
    let hello = json!({"type":"hello","server_id": st.cfg().server_id, "tls_fp": st.tls_fingerprint()});
    let _ = socket.send(WsMsg::Text(hello.to_string().into())).await;
    // 通告设备互相刷新在线状态
    crate::peer::broadcast_update(&st);
    // 连接建立后立刻补发排队中的下发任务（手机离线期间任务一直留在库里）。
    crate::push::on_device_online(&st, &token_hash);
    // 服务端主动心跳：手机 Wi-Fi / 路由器 NAT 不会把空闲的实时通道悄悄掐掉。
    // 同时兼作“劫持检测”：75 秒没有任何回包就认为这条连接已经僵死/被接管，主动断开。
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(20));
    // 每 30 秒回库复核一次：设备被删除、拉黑或 IP 被封后，不必等下一次请求才发现。
    let mut recheck = tokio::time::interval(std::time::Duration::from_secs(30));
    let mut last_alive = std::time::Instant::now();
    loop {
        tokio::select! {
            _ = recheck.tick() => {
                let dev_now = st.db.get_device(&token_hash).ok().flatten();
                let still_ok = dev_now
                    .as_ref()
                    .map(|d| !d.blocked && !d.manual_disconnect)
                    .unwrap_or(false)
                    && !st.db.is_blocked(&peer_ip);
                if !still_ok {
                    // 手动断开：先告诉 App 是「手动断开」而不是普通断网，App 会停止自动重连
                    // 并保留配对信息；删除/拉黑则直接踢断。
                    let manual = dev_now.as_ref().map(|d| d.manual_disconnect).unwrap_or(false);
                    if manual {
                        let bye = json!({"type":"manual_disconnect","data":{"reason":"server"}}).to_string();
                        let _ = socket.send(WsMsg::Text(bye.into())).await;
                    }
                    st.log(format!("实时连接断开：设备已撤销/被拉黑/手动断开 {addr}"));
                    break;
                }
            }
            r = revoked.recv() => {
                match r {
                    Ok(key) if key == token_hash || key == peer_ip => {
                        // 手动断开时先推一条 manual_disconnect，让 App 记住状态、不自动重连。
                        let manual = st
                            .db
                            .get_device(&token_hash)
                            .ok()
                            .flatten()
                            .map(|d| d.manual_disconnect)
                            .unwrap_or(false);
                        if manual {
                            let bye = json!({"type":"manual_disconnect","data":{"reason":"server"}}).to_string();
                            let _ = socket.send(WsMsg::Text(bye.into())).await;
                        }
                        st.log(format!("实时连接断开：令牌/IP 已被撤销 {addr}"));
                        break;
                    }
                    Ok(_) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            _ = ping.tick() => {
                if last_alive.elapsed() > std::time::Duration::from_secs(75) {
                    st.log(format!("实时连接超时，主动断开: {addr}"));
                    break;
                }
                if socket.send(WsMsg::Ping(Vec::new().into())).await.is_err() { break; }
            }
            r = rx.recv() => {
                match r {
                    Ok(s) => {
                        if !event_visible_to_device(&s, &token_hash) { continue; }
                        if socket.send(WsMsg::Text(s.into())).await.is_err() { break; }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            r = direct.recv() => {
                match r {
                    Some(s) => { if socket.send(WsMsg::Text(s.into())).await.is_err() { break; } }
                    None => break,
                }
            }
            m = socket.recv() => {
                last_alive = std::time::Instant::now();
                match m {
                    Some(Ok(WsMsg::Close(_))) | None => break,
                    Some(Ok(WsMsg::Ping(p))) => { let _ = socket.send(WsMsg::Pong(p)).await; }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }
    st.unregister_ws(&token_hash, ws_conn);
    crate::peer::broadcast_update(&st);
    st.log(format!("实时连接已断开: {addr}"));
}

// ---------------------------------------------------------------- 汇总结构

#[derive(Serialize)]
pub struct InfoOut {
    pub server_id: String,
    pub server_name: String,
    pub port: u16,
    pub mac_hash: String,
    pub root_name: String,
    pub protocol: i32,
}

pub fn share_root_of(cfg: &config::Config) -> PathBuf {
    cfg.root()
}

pub fn device_count(st: &Arc<AppState>) -> usize {
    st.db.devices().map(|v| v.len()).unwrap_or(0)
}

pub fn _unused(_d: &db::Device) {}

// ---------------------------------------------------------------- 消息清空

#[derive(Deserialize)]
struct MsgIdReq {
    #[serde(default)]
    id: u64,
}

async fn api_msg_delete(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<MsgIdReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // 幂等：另一端可能已经删掉 / 重复点击。删不到也算成功，
    // 否则客户端会出现"提示报错但消息确实没了"。
    st.delete_message(r.id);
    Ok(Json(json!({"ok": true, "id": r.id})))
}

async fn api_msg_clear(State(st): State<Arc<AppState>>, a: Auth) -> Json<serde_json::Value> {
    // 每个设备一个会话：手机只能清空自己的那一份，不能顺手把别的设备聊天记录抹掉。
    let n = st.clear_messages_for_device(&a.device.token_hash);
    st.log(format!("设备「{}」清空了 {n} 条会话消息", a.device.display_name()));
    Json(json!({"cleared": n}))
}

// ---------------------------------------------------------------- 文件分类

#[derive(Deserialize, Default)]
struct CatQ {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    offset: usize,
    #[serde(default = "default_limit")]
    limit: usize,
}

fn kind_matches(want: &str, k: &str) -> bool {
    match want {
        "" | "all" | "recent" => true,
        _ => k == want,
    }
}

fn walk_collect(
    root: &std::path::Path,
    dir: &std::path::Path,
    depth: usize,
    budget: &mut usize,
    want: &str,
    now: i64,
    out: &mut Vec<fsops::Entry>,
) {
    if depth > 8 || *budget == 0 {
        return;
    }
    let rd = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return,
    };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.ends_with(".hcupload") || name.ends_with(".hctmp") || name.contains(".hcparts-") {
            continue;
        }
        let p = e.path();
        let meta = match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        *budget -= 1;
        if meta.is_dir() {
            walk_collect(root, &p, depth + 1, budget, want, now, out);
        } else {
            let k = fsops::kind_of(&p);
            if kind_matches(want, k) {
                let e = fsops::entry_of(root, &p, &meta);
                // 「最近」只留窗口内的：以前等于全量文件按时间排，永远都最近
                if want != "recent" || fsops::is_recent(&e, now) {
                    out.push(e);
                }
            }
        }
    }
}

async fn api_fs_category(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<CatQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let want = q.kind.clone();
    let limit = q.limit.clamp(1, 500);
    let offset = q.offset;
    let now = now_ms();
    let mut items = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let mut budget = 20000usize;
        walk_collect(&root, &root, 0, &mut budget, &want, now, &mut out);
        out
    })
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;

    fsops::sort_entries(&mut items, fsops::SortMode::New);
    let total = items.len();
    let start = offset.min(total);
    let end = (start + limit).min(total);
    Ok(Json(json!({
        "kind": q.kind,
        "entries": &items[start..end],
        "total": total,
        "next_offset": if end < total { Some(end) } else { None },
    })))
}

// ---------------------------------------------------------------- 解压（zip/7z/rar/tar…）

#[derive(Deserialize)]
struct ExtractReq {
    path: String,
    /// 解压到哪（共享目录相对路径）；不传则解到压缩包所在目录
    #[serde(default)]
    dest: Option<String>,
    #[serde(default)]
    password: Option<String>,
    /// 解压成功后删掉原压缩包
    #[serde(default)]
    delete_after: bool,
}

async fn api_fs_extract(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Json(r): Json<ExtractReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let src = fsops::resolve(&root, &r.path)?;
    let meta = tokio::fs::metadata(&src).await?;
    if meta.is_dir() {
        return Err(ApiError::Bad("目标是目录，不是压缩包".into()));
    }
    // 不在这里用 is_archive 预检：分卷缺卷 / 密码 / 损坏要返回各自的错误码，
    // 预检会把它们统一吞成「不认识这个格式」。真正的格式判断在 archive::extract 里。
    let dest_rel = match r.dest.as_deref().map(|s| s.trim_matches('/')) {
        Some(d) if !d.is_empty() => d.to_string(),
        _ => {
            // 默认解到压缩包所在目录：单层文件夹的包不会多套一层
            r.path.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default()
        }
    };
    let dest = fsops::resolve(&root, &dest_rel)?;
    tokio::fs::create_dir_all(&dest).await?;

    let src2 = src.clone();
    let dest2 = dest.clone();
    let pw = r.password.clone();
    let rep = tokio::task::spawn_blocking(move || archive::extract(&src2, &dest2, pw.as_deref()))
        .await
        .map_err(|e| ApiError::Internal(format!("解压线程崩溃: {e}")))??;

    let name = src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if r.delete_after {
        let _ = tokio::fs::remove_file(&src).await;
    }
    st.touch_fs("create", &dest_rel);
    st.log(format!(
        "解压完成：{}（{}，{} 个文件 / {} 个文件夹）→ {}",
        name, rep.format, rep.files, rep.dirs, dest_rel
    ));
    st.add_notice(
        "解压完成",
        &format!("{}：{} 个文件 · {}", name, rep.files, human_bytes(rep.bytes)),
        Some(dest.to_string_lossy().to_string()),
    );
    if st.cfg().notify_upload {
        crate::win::notify(
            "HTTPcore · 解压完成",
            &format!("{name}：{} 个文件", rep.files),
            Some(dest.to_string_lossy().to_string()),
        );
    }
    Ok(Json(json!({
        "ok": true,
        "format": rep.format,
        "files": rep.files,
        "dirs": rep.dirs,
        "bytes": rep.bytes,
        "skipped": rep.skipped,
        "volumes": rep.volumes,
        "warnings": rep.warnings,
        "dest": dest_rel,
        "deleted": r.delete_after,
    })))
}

// ---------------------------------------------------------------- 断点续传：查询已上传偏移

async fn api_upload_status(
    State(st): State<Arc<AppState>>,
    _a: Auth,
    Query(q): Query<PathQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let cfg = st.cfg();
    let root = cfg.root();
    let dest = fsops::resolve(&root, &q.path)?;
    let tmp = PathBuf::from(format!("{}.hcupload", dest.to_string_lossy()));
    let uploaded = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
    let done = tokio::fs::metadata(&dest).await.map(|m| m.len()).ok();
    Ok(Json(json!({
        "path": q.path,
        "uploaded": uploaded,
        "size": done,
        "exists": uploaded > 0 || done.is_some(),
    })))
}

fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{}{}", n, U[i])
    } else {
        format!("{v:.1}{}", U[i])
    }
}

// ---------------------------------------------------------------- 大文件多连接分片上传（v1.32）

const PART_MIN: u64 = 1024 * 1024;
const PART_MAX: u64 = 64 * 1024 * 1024;
const PART_COUNT_MAX: u64 = 65_536;

#[derive(Clone, Serialize, Deserialize)]
struct PartsMeta {
    path: String,
    total: u64,
    part_size: u64,
    device: String,
    created: i64,
    on_conflict: String,
}

#[derive(Deserialize)]
struct PartsStartQ {
    session: String,
    path: String,
    total: u64,
    part_size: u64,
    #[serde(default)]
    on_conflict: Option<String>,
}

#[derive(Deserialize)]
struct PartsSessionQ {
    session: String,
}

#[derive(Deserialize)]
struct PartsPutQ {
    session: String,
    index: u64,
    offset: u64,
    length: u64,
}

fn parts_dir(session: &str) -> PathBuf {
    tmp_dir().join(format!("parts-{session}"))
}

fn parts_meta_path(session: &str) -> PathBuf {
    parts_dir(session).join("meta.json")
}

/// 已完成会话的回执缓存：commit 成功但响应在断网时丢了，客户端重试 start
/// 能直接拿到回执，而不是重建会话把整个大文件再传一遍。
fn parts_done_path(session: &str) -> PathBuf {
    tmp_dir().join(format!("parts-done-{session}.json"))
}

fn parts_data_path(dest: &std::path::Path, session: &str) -> PathBuf {
    PathBuf::from(format!("{}.hcparts-{}", dest.to_string_lossy(), session))
}

fn parts_count(total: u64, part_size: u64) -> u64 {
    total.div_ceil(part_size.max(1))
}

fn parts_received(session: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(parts_dir(session)) else {
        return out;
    };
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        let Some(num) = name
            .strip_prefix('p')
            .and_then(|s| s.strip_suffix(".done"))
            .and_then(|s| s.parse::<u64>().ok())
        else {
            continue;
        };
        out.push(num);
    }
    out.sort_unstable();
    out
}

async fn read_parts_meta(session: &str) -> Result<PartsMeta, ApiError> {
    let s = tokio::fs::read_to_string(parts_meta_path(session))
        .await
        .map_err(|_| ApiError::NotFound)?;
    serde_json::from_str(&s).map_err(|e| ApiError::Internal(format!("分片会话元数据损坏：{e}")))
}

async fn cleanup_parts(session: &str, dest: &std::path::Path) {
    let _ = tokio::fs::remove_file(parts_data_path(dest, session)).await;
    let _ = tokio::fs::remove_dir_all(parts_dir(session)).await;
}

async fn api_parts_start(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PartsStartQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    check_session(&q.session)?;
    if let Ok(s) = tokio::fs::read_to_string(parts_done_path(&q.session)).await {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            if v.get("device").and_then(|d| d.as_str()) == Some(a.device.token_hash.as_str()) {
                return Ok(Json(v));
            }
        }
    }
    if q.total == 0 {
        return Err(ApiError::Bad("total 不能为 0".into()));
    }
    if !(PART_MIN..=PART_MAX).contains(&q.part_size) {
        return Err(ApiError::Bad(format!(
            "part_size 必须在 {}..{} 之间",
            PART_MIN, PART_MAX
        )));
    }
    let count = parts_count(q.total, q.part_size);
    if count > PART_COUNT_MAX {
        return Err(ApiError::Bad("分片数量过多，请增大 part_size".into()));
    }
    let root = st.cfg().root();
    let dest = fsops::resolve(&root, &q.path)?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let dir = parts_dir(&q.session);
    tokio::fs::create_dir_all(&dir).await?;
    let conflict = ConflictPolicy::parse(q.on_conflict.as_deref())
        .as_str()
        .to_string();
    let meta_path = parts_meta_path(&q.session);
    let data = parts_data_path(&dest, &q.session);
    // 临时数据文件还在、大小对得上才复用会话；被清理过就重建，避免标记说传完了却没有数据。
    let data_ok = tokio::fs::metadata(&data)
        .await
        .map(|m| m.len() == q.total)
        .unwrap_or(false);
    let existing = tokio::fs::read_to_string(&meta_path).await.ok();
    if data_ok {
        if let Some(s) = existing {
            if let Ok(m) = serde_json::from_str::<PartsMeta>(&s) {
                if m.device == a.device.token_hash
                    && m.path == q.path
                    && m.total == q.total
                    && m.part_size == q.part_size
                {
                    return Ok(Json(json!({
                        "session": q.session,
                        "total": q.total,
                        "part_size": q.part_size,
                        "received": parts_received(&q.session),
                        "done": false,
                    })));
                }
            }
        }
    }
    // 新会话（或参数变了）：重建元数据 + 预分配目标临时文件，清掉旧标记。
    let meta = PartsMeta {
        path: q.path.clone(),
        total: q.total,
        part_size: q.part_size,
        device: a.device.token_hash.clone(),
        created: now_ms(),
        on_conflict: conflict,
    };
    tokio::fs::write(&meta_path, serde_json::to_vec(&meta).map_err(|e| ApiError::Internal(e.to_string()))?).await?;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with('p') && name.ends_with(".done") {
                let _ = tokio::fs::remove_file(ent.path()).await;
            }
        }
    }
    let data = parts_data_path(&dest, &q.session);
    let f = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .truncate(true)
        .open(&data)
        .await?;
    f.set_len(q.total).await?;
    drop(f);
    Ok(Json(json!({
        "session": q.session,
        "total": q.total,
        "part_size": q.part_size,
        "received": [],
        "done": false,
    })))
}

async fn api_parts_status(
    State(_st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PartsSessionQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    check_session(&q.session)?;
    if let Ok(s) = tokio::fs::read_to_string(parts_done_path(&q.session)).await {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            if v.get("device").and_then(|d| d.as_str()) == Some(a.device.token_hash.as_str()) {
                return Ok(Json(v));
            }
        }
    }
    let meta = read_parts_meta(&q.session).await?;
    if meta.device != a.device.token_hash {
        return Err(ApiError::Forbidden);
    }
    Ok(Json(json!({
        "session": q.session,
        "total": meta.total,
        "part_size": meta.part_size,
        "received": parts_received(&q.session),
        "done": false,
    })))
}

async fn api_parts_put(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PartsPutQ>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _slot = acquire_transfer(&st, &a.device.token_hash, &a.ip)?;
    if let Some(v) = headers.get(header::CONTENT_LENGTH) {
        let announced = v.to_str().ok().and_then(|s| s.parse::<u64>().ok());
        if announced != Some(q.length) {
            return Err(ApiError::Bad("Content-Length 与 length 不一致".into()));
        }
    }
    check_session(&q.session)?;
    let meta = read_parts_meta(&q.session).await?;
    if meta.device != a.device.token_hash {
        return Err(ApiError::Forbidden);
    }
    let count = parts_count(meta.total, meta.part_size);
    if q.index >= count {
        return Err(ApiError::Bad("分片序号越界".into()));
    }
    let expect_off = q.index * meta.part_size;
    let expect_len = (meta.total - expect_off).min(meta.part_size);
    if q.offset != expect_off || q.length != expect_len {
        return Err(ApiError::Bad(format!(
            "分片 {}/{} 的 offset/length 不匹配（期望 {expect_off}/{expect_len}）",
            q.index, count
        )));
    }
    let dir = parts_dir(&q.session);
    let marker = dir.join(format!("p{}.done", q.index));
    if marker.exists() {
        return Ok(Json(json!({"ok": true, "index": q.index, "already": true})));
    }
    let dest = fsops::resolve(&st.cfg().root(), &meta.path)?;
    let data = parts_data_path(&dest, &q.session);
    let lock = st.upload_lock(&format!("part:{}:{}", q.session, q.index));
    let _guard = lock.lock().await;
    if marker.exists() {
        return Ok(Json(json!({"ok": true, "index": q.index, "already": true})));
    }
    let mut f = tokio::fs::OpenOptions::new()
        .write(true)
        .read(true)
        .open(&data)
        .await?;
    f.seek(std::io::SeekFrom::Start(q.offset)).await?;
    let (written, _) = write_body(&mut f, body, q.offset, None).await?;
    f.flush().await?;
    drop(f);
    if written != q.offset + q.length {
        return Err(ApiError::Bad(format!(
            "分片 {} 不完整：收到 {} 字节，期望 {}",
            q.index,
            written.saturating_sub(q.offset),
            q.length
        )));
    }
    tokio::fs::write(&marker, q.length.to_string()).await?;
    Ok(Json(json!({"ok": true, "index": q.index, "offset": q.offset, "bytes": q.length})))
}

async fn api_parts_commit(
    State(st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PartsSessionQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    check_session(&q.session)?;
    let meta = read_parts_meta(&q.session).await?;
    if meta.device != a.device.token_hash {
        return Err(ApiError::Forbidden);
    }
    let dest = fsops::resolve(&st.cfg().root(), &meta.path)?;
    let data = parts_data_path(&dest, &q.session);
    let meta_attr = tokio::fs::metadata(&data).await?;
    if meta_attr.len() != meta.total {
        return Err(ApiError::Bad(format!(
            "分片临时文件大小不对：{}/{}",
            meta_attr.len(),
            meta.total
        )));
    }
    let count = parts_count(meta.total, meta.part_size);
    let dir = parts_dir(&q.session);
    let mut sum = 0u64;
    for i in 0..count {
        let marker = dir.join(format!("p{i}.done"));
        let s = tokio::fs::read_to_string(&marker)
            .await
            .map_err(|_| ApiError::Bad(format!("分片 {} 还没传完", i + 1)))?;
        sum = sum.saturating_add(s.trim().parse::<u64>().unwrap_or(0));
    }
    if sum != meta.total {
        return Err(ApiError::Bad(format!(
            "分片总长度不对：{sum}/{}",
            meta.total
        )));
    }
    let policy = ConflictPolicy::parse(Some(&meta.on_conflict));
    let mut final_dest = dest.clone();
    let mut renamed = false;
    if final_dest.exists() {
        match policy {
            ConflictPolicy::Skip => {
                cleanup_parts(&q.session, &dest).await;
                return Ok(Json(json!({
                    "path": meta.path,
                    "done": true,
                    "skipped": true,
                    "size": 0,
                })));
            }
            ConflictPolicy::Rename => {
                final_dest = fsops::unique_path(&dest);
                renamed = true;
            }
            ConflictPolicy::Overwrite => {
                if final_dest.is_dir() {
                    return Err(ApiError::Conflict("同名目录已存在".into()));
                }
                let _ = tokio::fs::remove_file(&final_dest).await;
            }
        }
    }
    // 分片直接写进目标目录的临时文件，commit 只 rename，不复制几 GB。
    tokio::fs::rename(&data, &final_dest).await?;
    let attr = tokio::fs::metadata(&final_dest).await?;
    let final_rel = fsops::rel_of(&st.cfg().root(), &final_dest);
    st.touch_fs("create", &final_rel);
    let name = final_dest
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let msg = file_message(
        &st,
        &a.device.display_name(),
        &a.device.token_hash,
        &final_rel,
        name.clone(),
        attr.len(),
        fsops::kind_of(&final_dest),
    );
    st.push_message(msg);
    st.queue_upload_notice(&name, attr.len(), &final_dest.to_string_lossy());
    st.log(format!(
        "分片上传完成 {}（{} 个分片，{} 字节）{}",
        final_rel,
        count,
        attr.len(),
        if renamed { "（同名已另存）" } else { "" }
    ));
    cleanup_parts(&q.session, &dest).await;
    let receipt = json!({
        "device": a.device.token_hash,
        "session": q.session,
        "path": final_rel,
        "final_path": final_rel,
        "name": name,
        "renamed": renamed,
        "skipped": false,
        "sha256": "",
        "done": true,
        "size": attr.len(),
        "parts": count,
    });
    // 留一份完成回执：客户端收到回执前断网，重试 start/status 能直接复用结果。
    let _ = tokio::fs::write(
        parts_done_path(&q.session),
        serde_json::to_vec(&receipt).unwrap_or_default(),
    )
    .await;
    Ok(Json(receipt))
}

async fn api_parts_cancel(
    State(_st): State<Arc<AppState>>,
    a: Auth,
    Query(q): Query<PartsSessionQ>,
) -> Result<Json<serde_json::Value>, ApiError> {
    check_session(&q.session)?;
    let meta = read_parts_meta(&q.session).await?;
    if meta.device != a.device.token_hash {
        return Err(ApiError::Forbidden);
    }
    let dest = fsops::resolve(&_st.cfg().root(), &meta.path)?;
    cleanup_parts(&q.session, &dest).await;
    Ok(Json(json!({"cancelled": true})))
}

#[cfg(test)]
mod upload_hash_tests {
    use super::*;

    /// 与安卓 TlsTest 使用同一组向量，防止两端 HMAC 实现跑偏。
    #[test]
    fn pair_fp_proof_matches_android_vector() {
        let sid = "11111111-2222-3333-4444-555555555555";
        let fp = "7ba9220c4acbf0c23f0b361cf4dbae0c9bf147f5db7d8f4847a73ad68bcafe13";
        assert_eq!(
            "1c6906dc7906fef9b0524b9d967b647cb66d610d34c12cd82b775ca3afbabff2",
            fp_proof(sid, fp, "123456"),
        );
    }

    /// 远程密钥：错误密钥必须拒绝；正确密钥的证明和 6 位码走同一套 HMAC。
    #[test]
    fn remote_key_secret_and_proof() {
        let key = "0123456789abcdef0123456789abcdef";
        assert!(secret_eq(key, key));
        assert!(!secret_eq(key, "0123456789abcdef0123456789abcdee"));
        let proof = fp_proof(
            "11111111-2222-3333-4444-555555555555",
            "7ba9220c4acbf0c23f0b361cf4dbae0c9bf147f5db7d8f4847a73ad68bcafe13",
            key,
        );
        // 与安卓 TlsTest.remoteKeyProofMatchesRustHmac 同一向量。
        assert_eq!(
            "eac71be04e4449105d29dde52ded28654858c0a6cb69d75ad1aab8a2cd36eeeb",
            proof,
        );
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hc_{tag}_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn body_of(chunks: Vec<Vec<u8>>) -> Body {
        let items: Vec<Result<axum::body::Bytes, std::io::Error>> =
            chunks.into_iter().map(|c| Ok(axum::body::Bytes::from(c))).collect();
        Body::from_stream(futures::stream::iter(items))
    }

    /// 重新配对同一台设备时，之前「禁止远程控制」的选择不能被重置成允许。
    #[test]
    fn re_pairing_keeps_remote_permission_choice() {
        let d = tmpdir("repair_remote");
        let st = Arc::new(
            AppState::open(crate::config::Config::default(), &d.join("httpcore.db")).unwrap(),
        );
        let (t1, _) = create_device(&st, "Pixel 7", Some("mac-1".into()), "192.168.1.20").unwrap();
        let h1 = sha256_hex(&t1);
        let mut dev = st.db.get_device(&h1).unwrap().unwrap();
        assert!(dev.remote_allowed, "首次配对默认允许");
        dev.remote_allowed = false;
        st.db.put_device(&h1, &dev).unwrap();

        let (t2, _) = create_device(&st, "Pixel 7", Some("mac-1".into()), "192.168.1.21").unwrap();
        let h2 = sha256_hex(&t2);
        let dev2 = st.db.get_device(&h2).unwrap().unwrap();
        assert!(!dev2.remote_allowed, "重新配对必须沿用之前的禁止状态");
        assert_eq!(st.db.devices().unwrap().len(), 1, "同一台设备不应留下重复记录");

        // 一台真正的新设备仍然默认允许。
        let (t3, _) = create_device(&st, "iPad", Some("mac-2".into()), "192.168.1.30").unwrap();
        let h3 = sha256_hex(&t3);
        assert!(st.db.get_device(&h3).unwrap().unwrap().remote_allowed);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 删除设备后再次配对：已删除指纹必须保留到「电脑端允许」之后，
    /// 并且允许时沿用此前设备自定义名称；禁止配对关闭时也不能绕过审批。
    #[test]
    fn deleted_device_reconfirmation_and_name_keep() {
        let d = tmpdir("deleted_pair");
        let mut cfg = crate::config::Config::default();
        cfg.share_root = d.to_string_lossy().to_string();
        cfg.security.confirm_pair = false; // 即使关闭「新设备需确认」，被删除的设备也必须审批
        let st = Arc::new(AppState::open(cfg, &d.join("httpcore.db")).unwrap());
        let (t1, _) =
            create_device(&st, "Pixel 7", Some("mac-del".into()), "192.168.1.20").unwrap();
        let h1 = sha256_hex(&t1);
        let updated =
            crate::state::set_device_custom_name(&st, &h1, "大肥鱼的手机").unwrap();
        assert_eq!(updated.custom_name, "大肥鱼的手机");

        // 同一台设备只是重装 App 再配对（没被删除）：沿用自定义名称。
        let (t_keep, _) =
            create_device(&st, "Pixel 7", Some("mac-del".into()), "192.168.1.21").unwrap();
        let h_keep = sha256_hex(&t_keep);
        let kept = st.db.get_device(&h_keep).unwrap().unwrap();
        assert_eq!(kept.custom_name, "大肥鱼的手机");

        let (removed, _) = crate::state::remove_device_permanently(&st, &h_keep).unwrap();
        assert!(removed.is_some());
        assert!(st.db.was_device_deleted("mac-del"), "删除后要记住这台设备");
        let force_confirm = st.db.was_device_deleted("mac-del");
        assert!(force_confirm, "删除过的设备必须走电脑端确认");

        // 模拟电脑端点「允许」重新配对：create_device 清除已删除标记。
        // （删除时原记录已清空，自定义名称由手机在配对成功后再恢复。）
        let (t2, _) =
            create_device(&st, "Pixel 7", Some("mac-del".into()), "192.168.1.22").unwrap();
        assert!(!st.db.was_device_deleted("mac-del"));
        let h2 = sha256_hex(&t2);
        let dev2 = st.db.get_device(&h2).unwrap().unwrap();
        assert!(dev2.custom_name.is_empty());
        // 真正的新设备不会被误判成已删除。
        assert!(!st.db.was_device_deleted("mac-new"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 分块写入时摘要必须等于整文件摘要（不用落盘后再读一遍）。
    #[tokio::test]
    async fn write_body_hashes_while_streaming() {
        let d = tmpdir("hash_stream");
        let p = d.join("a.bin");
        let chunks = vec![vec![1u8; 3 * 1024 * 1024], vec![2u8; 777], vec![3u8; 64 * 1024]];
        let mut f = tokio::fs::File::create(&p).await.unwrap();
        let (n, hasher) = write_body(&mut f, body_of(chunks), 0, Some(Sha256::new()))
            .await
            .unwrap();
        drop(f);
        assert_eq!(n, std::fs::metadata(&p).unwrap().len());
        assert_eq!(
            hex::encode(hasher.unwrap().finalize()),
            fsops::sha256_file(&p).unwrap(),
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 断点续传：第二块带着第一块留下的 hasher 继续累加，结果仍是整文件摘要。
    #[tokio::test]
    async fn write_body_resumes_hash_across_chunks() {
        let d = tmpdir("hash_resume");
        let p = d.join("b.bin");
        let first = vec![9u8; 1024 * 1024];
        let second = vec![4u8; 1024 * 1024];

        let mut f = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .open(&p)
            .await
            .unwrap();
        let (n1, hasher) = write_body(&mut f, body_of(vec![first.clone()]), 0, Some(Sha256::new()))
            .await
            .unwrap();
        drop(f);

        let mut f = tokio::fs::OpenOptions::new().write(true).open(&p).await.unwrap();
        f.seek(std::io::SeekFrom::Start(n1)).await.unwrap();
        let (n2, hasher) = write_body(&mut f, body_of(vec![second.clone()]), n1, hasher)
            .await
            .unwrap();
        drop(f);
        assert_eq!(n2, (first.len() + second.len()) as u64);
        assert_eq!(
            hex::encode(hasher.unwrap().finalize()),
            fsops::sha256_file(&p).unwrap(),
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// v1.32 分片上传全链路：start -> 3 个 part -> commit，内容按 offset 拼对。
    /// 依赖进程级 HTTPCORE_HOME（logging 测试也会改它），全量并行跑会串目录；
    /// 单独跑 `cargo test --bin httpcore parts_upload_roundtrip` 验证。
    #[tokio::test]
    #[ignore = "依赖全局 HTTPCORE_HOME，和 logging 测试并行会冲突"]
    async fn parts_upload_roundtrip_assembles_by_offset() {
        let d = tmpdir("parts_roundtrip");
        let mut cfg = crate::config::Config::default();
        cfg.share_root = d.to_string_lossy().to_string();
        let st = Arc::new(AppState::open(cfg, &d.join("test.db")).unwrap());
        let dev = Device {
            name: "Pixel".into(),
            custom_name: String::new(),
            remark: String::new(),
            token_hash: "tok".into(),
            mac_hash: None,
            created: now_ms(),
            last_seen: now_ms(),
            last_ip: "192.168.1.20".into(),
            blocked: false,
            client_key: String::new(),
            remote_allowed: true,
            audio_allowed: true,
            push_auto: true,
            announce: false,
            accept_files: false,
            manual_disconnect: false,
        };
        st.db.put_device("tok", &dev).unwrap();
        let auth = || Auth { device: dev.clone(), ip: "127.0.0.1".into() };
        let session = format!("s-{}-{}", std::process::id(), now_ms());
        let part = 1024 * 1024u64;
        let total = part * 2 + 12345;
        let start = api_parts_start(
            State(st.clone()),
            auth(),
            Query(PartsStartQ {
                session: session.clone(),
                path: "big.bin".into(),
                total,
                part_size: part,
                on_conflict: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(start.0["received"].as_array().unwrap().len(), 0);

        let data = (0..total).map(|i| (i % 251) as u8).collect::<Vec<u8>>();
        for i in 0..3u64 {
            let off = i * part;
            let len = (total - off).min(part);
            let seg = data[off as usize..(off + len) as usize].to_vec();
            let r = api_parts_put(
                State(st.clone()),
                auth(),
                Query(PartsPutQ {
                    session: session.clone(),
                    index: i,
                    offset: off,
                    length: len,
                }),
                HeaderMap::new(),
                Body::from(seg),
            )
            .await
            .unwrap();
            assert_eq!(r.0["index"], i);
        }
        let done = api_parts_commit(
            State(st.clone()),
            auth(),
            Query(PartsSessionQ { session: session.clone() }),
        )
        .await
        .unwrap();
        assert_eq!(done.0["done"], true);
        let saved = std::fs::read(d.join("big.bin")).unwrap();
        assert_eq!(saved, data);
        // commit 回执缓存：丢响应后重试 start 直接拿到 done，不会重传
        let again = api_parts_start(
            State(st.clone()),
            auth(),
            Query(PartsStartQ {
                session: session.clone(),
                path: "big.bin".into(),
                total,
                part_size: part,
                on_conflict: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(again.0["done"], true);
        let _ = std::fs::remove_file(parts_done_path(&session));
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod msg_route_tests {
    use super::{event_visible_to_device, message_belongs_to};
    use crate::db::Message;

    fn m(from: &str, device: &str, device_id: &str) -> Message {
        Message {
            id: 1,
            ts: 1,
            from: from.into(),
            device: device.into(),
            device_id: device_id.into(),
            kind: "text".into(),
            text: Some("x".into()),
            file: None,
            push: None,
        }
    }

    #[test]
    fn conversations_are_per_device() {
        assert!(message_belongs_to(&m("pc", "Pixel", "A"), "A", "Pixel"));
        assert!(!message_belongs_to(&m("pc", "Pixel", "A"), "B", "Pixel"));
        // 老安卓消息按设备名归属（升级前没有 device_id）
        assert!(message_belongs_to(&m("android", "Pixel", ""), "A", "Pixel"));
        assert!(!message_belongs_to(&m("android", "Other", ""), "A", "Pixel"));
        // 老电脑消息没有归属：手机端不显示，桌面归「旧版消息」
        assert!(!message_belongs_to(&m("pc", "电脑", ""), "A", "Pixel"));
    }

    #[test]
    fn message_events_only_reach_their_device() {
        let to_a = r#"{"type":"msg","data":{"device_id":"A"}}"#;
        assert!(event_visible_to_device(to_a, "A"));
        assert!(!event_visible_to_device(to_a, "B"));

        // 升级前的老消息没有 device_id：维持原来的广播行为，老客户端仍能看到。
        let legacy = r#"{"type":"msg","data":{"device_id":""}}"#;
        assert!(event_visible_to_device(legacy, "B"));

        // 清空会话事件也只发给对应设备。
        let clear = r#"{"type":"msg_clear_device","device_id":"A"}"#;
        assert!(event_visible_to_device(clear, "A"));
        assert!(!event_visible_to_device(clear, "B"));

        // 其它事件（文件变化/下发任务）照旧广播。
        let fs = r#"{"type":"fs","data":{"op":"create"}}"#;
        assert!(event_visible_to_device(fs, "B"));
    }
}
