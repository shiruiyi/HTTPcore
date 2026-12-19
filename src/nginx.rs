//! Nginx 反向代理（测试）：用**文件服务管理的域名证书**，在 HTTPS 端口（默认 443）
//! 上按路径把请求转给本机其他服务。
//!
//! 约定（与需求一一对应）：
//! - **只走 HTTPS**：生成的配置只有 `listen <端口> ssl`，绝不监听明文 HTTP；
//! - **证书归文件服务管**：不在这里维护独立证书，而是把文件服务当前正在用的主证书
//!   （certs 模块选出的 self_signed / acme / import）解封后写到 `data/nginx/tls/`
//!   供 nginx 读取；主证书刷新后后台线程会自动重启 nginx 换新证书；
//! - **不代理文件服务端口**：外部端口与任何规则的目标端口都不能等于文件服务主端口；
//! - **路径代理**：`/api` → `http://127.0.0.1:8080`，默认保留原路径，可选去掉前缀；
//! - **防火墙自动放行**：启用后由 [`crate::firewall`] 自动放行外部端口（默认 443）。
//!
//! Nginx 二进制随包提供（`nginx/nginx.exe`），也允许在页面手选；配置先 `nginx -t`
//! 校验通过才替换旧配置，校验失败不会把正在工作的 Nginx 弄挂。

use crate::config::{Config, NginxCfg};
use crate::state::AppState;
use serde::Serialize;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Nginx 反代功能开关：DDNS 代理配置可用；frp 的 Nginx 配置仍是「开发中」占位。
pub const AVAILABLE: bool = true;

/// 当前托管的 nginx 主进程 pid（供进程退出路径清理）。
static NGINX_PID: AtomicU32 = AtomicU32::new(0);
/// 并发保护：保存配置的后台线程与 UI 的「保存并应用」可能同时触发。
static OP_LOCK: Mutex<()> = Mutex::new(());
static EXIT_CLEANUP: Once = Once::new();

#[derive(Clone, Debug, Default, Serialize)]
pub struct NginxStatus {
    pub enabled: bool,
    pub running: bool,
    pub pid: Option<u32>,
    pub port: u16,
    pub domain: String,
    pub cert_fingerprint: String,
    pub nginx_exe: String,
    pub config_path: String,
    pub message: String,
    pub error: String,
    pub updated_ms: i64,
    /// 每次状态写入自增：UI 用「点击时的 rev」判断后台 apply 线程是否已经结算。
    #[serde(skip)]
    pub rev: u64,
}

pub struct NginxManager {
    status: RwLock<NginxStatus>,
    child: Mutex<Option<Child>>,
    last_sig: Mutex<String>,
}

impl NginxManager {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(NginxStatus::default()),
            child: Mutex::new(None),
            last_sig: Mutex::new(String::new()),
        }
    }
}

impl Default for NginxManager {
    fn default() -> Self {
        Self::new()
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn status(st: &AppState) -> NginxStatus {
    st.nginx
        .status
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn set_status(st: &AppState, f: impl FnOnce(&mut NginxStatus)) {
    if let Ok(mut g) = st.nginx.status.write() {
        f(&mut g);
        g.updated_ms = now_ms();
        g.rev = g.rev.wrapping_add(1);
    }
}

/// 数据目录：`data/nginx/`（配置、日志、证书明文副本、临时文件）。
fn nginx_dir() -> PathBuf {
    crate::config::data_dir().join("nginx")
}

fn conf_path() -> PathBuf {
    nginx_dir().join("conf").join("nginx.conf")
}

fn candidate_conf_path() -> PathBuf {
    nginx_dir().join("conf").join("nginx.conf.new")
}

fn plain_cert_path() -> PathBuf {
    // nginx 的相对证书路径是相对**配置文件所在目录**（conf/）解析的，
    // 所以明文副本放在 `data/nginx/conf/tls/`，配置里写 `tls/server-cert.pem`。
    nginx_dir().join("conf").join("tls").join("server-cert.pem")
}

fn plain_key_path() -> PathBuf {
    nginx_dir().join("conf").join("tls").join("server-key.pem")
}

/// `nginx -p` 需要以 `/` 结尾；Windows 上 nginx 也接受正斜杠。
fn prefix_arg() -> String {
    let s = nginx_dir().to_string_lossy().replace('\\', "/");
    if s.ends_with('/') {
        s
    } else {
        format!("{s}/")
    }
}

fn ensure_dirs() -> Result<(), String> {
    let root = nginx_dir();
    for p in [
        root.join("conf").join("tls"),
        root.join("logs"),
        root.join("temp").join("client_body"),
        root.join("temp").join("proxy"),
    ] {
        std::fs::create_dir_all(&p)
            .map_err(|e| format!("创建目录 {} 失败：{e}", p.display()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 校验 / 规范化

/// 校验 Nginx 配置（保存前和启动前都会调用）。返回的错误直接展示给用户。
pub fn validate_config(cfg: &Config) -> Result<(), String> {
    let n = &cfg.nginx;
    // 没启用时允许保存未填完的草稿规则（方便先停用再慢慢改）；启用前会严格校验。
    if !n.enabled {
        return Ok(());
    }
    let file_port = cfg.port;
    if n.port == 0 {
        return Err("Nginx 外部端口必须在 1-65535 之间".into());
    }
    if file_port > 0 && n.port == file_port {
        return Err(format!(
            "Nginx 外部端口 {} 与文件服务端口相同：文件服务端口由文件服务自己管理，Nginx 不代理它；请换一个端口（默认 443）",
            n.port
        ));
    }
    if n.port == crate::discovery::BEACON_PORT {
        return Err(format!("{} 是 UDP 发现端口，不能给 Nginx 用", n.port));
    }
    if n.nginx_path.trim().chars().any(|c| c.is_control()) {
        return Err("nginx.exe 路径里不能有控制字符".into());
    }
    let mut seen: Vec<String> = Vec::new();
    for (i, r) in n.rules.iter().enumerate() {
        if !r.enabled {
            continue;
        }
        let idx = i + 1;
        let path = r.path.trim();
        if !path.starts_with('/') {
            return Err(format!("第 {idx} 条规则：路径必须以 / 开头（例如 /api）"));
        }
        if path.len() > 200 {
            return Err(format!("第 {idx} 条规则：路径太长（最多 200 个字符）"));
        }
        if path.contains("..") {
            return Err(format!("第 {idx} 条规则：路径里不能包含 .."));
        }
        for ch in path.chars() {
            if !(ch.is_ascii_alphanumeric() || matches!(ch, '/' | '-' | '_' | '.' | '~' | '@' | '%'))
            {
                return Err(format!(
                    "第 {idx} 条规则：路径「{path}」含不支持的字符「{ch}」（只支持字母/数字和 / - _ . ~ @ %）"
                ));
            }
        }
        let key = path.to_ascii_lowercase();
        if seen.contains(&key) {
            return Err(format!("第 {idx} 条规则：路径「{path}」重复了，每条路径只能出现一次"));
        }
        seen.push(key);

        let host = r.target_host.trim();
        if host.is_empty() {
            return Err(format!("第 {idx} 条规则：目标主机不能为空（默认 127.0.0.1）"));
        }
        if host.contains("://") || host.contains('/') {
            return Err(format!(
                "第 {idx} 条规则：目标主机只填主机名或 IP（不要带 http:// 或路径），例如 127.0.0.1"
            ));
        }
        for ch in host.chars() {
            if !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ':' | '[' | ']')) {
                return Err(format!(
                    "第 {idx} 条规则：目标主机「{host}」含不支持的字符「{ch}」"
                ));
            }
        }
        if r.target_port == 0 {
            return Err(format!("第 {idx} 条规则：目标端口不能为 0（填本机服务实际监听的端口）"));
        }
        if file_port > 0 && r.target_port == file_port {
            return Err(format!(
                "第 {idx} 条规则：目标端口 {} 是文件服务端口，Nginx 不代理文件服务（文件服务端口由文件服务自己管理）",
                r.target_port
            ));
        }
        if r.target_port == n.port && is_loopback_host(host) {
            return Err(format!(
                "第 {idx} 条规则：目标端口与 Nginx 外部端口相同（{}），会转发回 Nginx 自己形成循环",
                n.port
            ));
        }
    }
    // 允许启用但还没规则（先开开关再慢慢加）；Nginx 的默认 location 会返回 404，
    // 不会误转发到文件服务。
    Ok(())
}

fn is_loopback_host(h: &str) -> bool {
    let h = h.trim().trim_matches(|c| c == '[' || c == ']');
    h.eq_ignore_ascii_case("localhost")
        || h == "127.0.0.1"
        || h == "::1"
        || h == "0.0.0.0"
}

// ---------------------------------------------------------------- 配置生成

fn sanitize_server_name(domain: &str) -> String {
    let d = domain.trim().trim_end_matches('.');
    if !d.is_empty()
        && d.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    {
        d.to_ascii_lowercase()
    } else {
        "_".to_string()
    }
}

fn target_authority(host: &str, port: u16) -> String {
    let h = host.trim();
    if h.contains(':') && !h.starts_with('[') {
        format!("[{h}]:{port}")
    } else {
        format!("{h}:{port}")
    }
}

fn proxy_location_block(rule: &crate::config::NginxRule, location: &str, strip: bool) -> String {
    let authority = target_authority(&rule.target_host, rule.target_port);
    // 路径前缀在 proxy_pass 里带 `/` 时表示「用 / 替换匹配到的 location」= 去掉前缀；
    // 不带 URI 则原样转发完整路径。
    let pass = if strip {
        format!("http://{authority}/")
    } else {
        format!("http://{authority}")
    };
    format!(
        "        location {location} {{\n\
         \x20           proxy_pass {pass};\n\
         \x20           proxy_http_version 1.1;\n\
         \x20           proxy_set_header Host $host;\n\
         \x20           proxy_set_header X-Real-IP $remote_addr;\n\
         \x20           proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;\n\
         \x20           proxy_set_header X-Forwarded-Proto https;\n\
         \x20           proxy_set_header Upgrade $http_upgrade;\n\
         \x20           proxy_set_header Connection $connection_upgrade;\n\
         \x20           proxy_read_timeout 3600s;\n\
         \x20           proxy_send_timeout 3600s;\n\
         \x20           proxy_buffering off;\n\
         }}\n"
    )
}

/// 生成 nginx.conf。`ipv6` = 是否额外监听 `[::]:端口`（系统禁用 IPv6 时不要写，
/// 否则 nginx 会因 bind 失败整个起不来）。
///
/// `nginx -t` 的配置文件路径语义：证书相对于配置文件目录（conf/），
    // 日志相对于 prefix（data/nginx/），两者都已在配置/目录里对齐。
    //
    // 注意：这里**不会**出现文件服务端口：Nginx 只处理启用的路径规则，
/// 没有匹配的路径直接 404。
pub fn render_nginx_conf(cfg: &Config, domain: &str, ipv6: bool) -> String {
    let n = &cfg.nginx;
    let port = if n.port == 0 { 443 } else { n.port };
    let server_name = sanitize_server_name(domain);
    let mut s = String::new();
    s.push_str(
        "# 由 HTTPcore 自动生成（Nginx 反向代理 · 测试）。不要手工修改，保存配置会覆盖。\n\
         # 只监听 HTTPS；证书来自文件服务统一管理的域名证书。\n\
         worker_processes 1;\n\
         daemon off;\n\
         pid logs/nginx.pid;\n\
         error_log logs/error.log warn;\n\
         \n\
         events {\n\
         \x20   worker_connections 1024;\n\
         }\n\
         \n\
         http {\n\
         \x20   default_type application/octet-stream;\n\
         \x20   access_log logs/access.log;\n\
         \x20   client_max_body_size 0;\n\
         \x20   client_body_temp_path temp/client_body;\n\
         \x20   proxy_temp_path temp/proxy;\n\
         \x20   server_tokens off;\n\
         \n\
         \x20   map $http_upgrade $connection_upgrade {\n\
         \x20       default upgrade;\n\
         \x20       '' close;\n\
         \x20   }\n\
         \n\
         \x20   server {\n",
    );
    s.push_str(&format!("        listen {port} ssl;\n"));
    if ipv6 {
        s.push_str(&format!("        listen [::]:{port} ssl ipv6only=on;\n"));
    }
    s.push_str(&format!("        server_name {server_name};\n"));
    s.push_str(
        "        ssl_certificate tls/server-cert.pem;\n\
         \x20       ssl_certificate_key tls/server-key.pem;\n\
         \x20       ssl_protocols TLSv1.2 TLSv1.3;\n\
         \x20       ssl_session_cache shared:HTTPCORE_SSL:10m;\n\
         \x20       ssl_session_timeout 10m;\n\
         \x20       ssl_prefer_server_ciphers off;\n\
         \n",
    );

    let mut has_root = false;
    for r in n.rules.iter().filter(|r| r.enabled) {
        let path = r.path.trim();
        let name = r.name.trim();
        if !name.is_empty() {
            s.push_str(&format!("        # {}\n", name.replace(['\r', '\n'], " ")));
        }
        if path == "/" {
            has_root = true;
            s.push_str(&proxy_location_block(r, "/", r.strip_prefix));
        } else {
            // `location = /api` 处理不带结尾斜杠的精确访问；
            // `location /api/` 处理所有子路径。两者都只代理到规则目标。
            s.push_str(&proxy_location_block(r, &format!("= {path}"), r.strip_prefix));
            s.push_str(&proxy_location_block(r, &format!("{path}/"), r.strip_prefix));
        }
    }
    if !has_root {
        s.push_str("        location / { return 404; }\n");
    }
    s.push_str("    }\n}\n");
    s
}

// ---------------------------------------------------------------- 二进制查找 / 证书

fn find_nginx(n: &NginxCfg) -> Result<PathBuf, String> {
    let manual = n.nginx_path.trim();
    if !manual.is_empty() {
        let p = PathBuf::from(manual);
        if p.is_file() {
            return Ok(p);
        }
        return Err(format!("手动指定的 nginx.exe 不存在：{}", p.display()));
    }
    let app = crate::config::app_dir();
    let mut candidates = vec![
        app.join("nginx").join("nginx.exe"),
        app.join("nginx.exe"),
        crate::config::data_dir().join("nginx").join("nginx.exe"),
    ];
    // 调试构建（cargo run）：仓库根的 nginx/nginx.exe，方便本机验证。
    #[cfg(debug_assertions)]
    {
        if let Ok(exe) = std::env::current_exe() {
            for anc in exe.ancestors().skip(1).take(6) {
                let p = anc.join("nginx").join("nginx.exe");
                if !candidates.contains(&p) {
                    candidates.push(p);
                }
            }
        }
    }
    for p in &candidates {
        if p.is_file() {
            return Ok(p.clone());
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join("nginx.exe");
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    Err(format!(
        "找不到 nginx.exe：请确认随包目录 nginx/nginx.exe 存在，或在页面「nginx.exe 路径」里手动指定（已查找：{}）",
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("；")
    ))
}

fn write_plain_cert() -> Result<String, String> {
    let id = crate::certs::active_identity().ok_or_else(|| {
        "文件服务主证书还没准备好（证书管理模块尚未完成初始化）".to_string()
    })?;
    let cert = crate::secret::read_sealed(&id.cert_path)
        .map_err(|e| format!("读取主证书失败（{}）：{e:#}", id.cert_path.display()))?;
    let key = crate::secret::read_sealed(&id.key_path)
        .map_err(|e| format!("读取主证书私钥失败（{}）：{e:#}", id.key_path.display()))?;
    ensure_dirs()?;
    // nginx 只能从文件读 PEM，所以这里必须放一份明文副本；停止/退出时清理。
    std::fs::write(plain_cert_path(), &cert)
        .map_err(|e| format!("写 Nginx 证书副本失败：{e}"))?;
    std::fs::write(plain_key_path(), &key)
        .map_err(|e| format!("写 Nginx 私钥副本失败：{e}"))?;
    Ok(id.fingerprint)
}

fn cleanup_plain_cert() {
    let _ = std::fs::remove_file(plain_key_path());
    let _ = std::fs::remove_file(plain_cert_path());
}

fn ipv6_available() -> bool {
    std::net::TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, 0)).is_ok()
}

// ---------------------------------------------------------------- 进程管理

fn run_nginx_cmd(exe: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .current_dir(nginx_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("启动 {} 失败：{e}", exe.display()))?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    if !err.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&err);
    }
    if out.status.success() {
        Ok(text)
    } else {
        Err(if text.trim().is_empty() {
            format!("nginx 返回非 0 退出码 {:?}", out.status.code())
        } else {
            text.trim().to_string()
        })
    }
}

fn test_config(exe: &Path, conf_rel: &str) -> Result<(), String> {
    let prefix = prefix_arg();
    run_nginx_cmd(exe, &["-t", "-p", &prefix, "-c", conf_rel])
        .map(|_| ())
        .map_err(|e| format!("nginx.conf 校验失败：{e}"))
}

fn tail_text(path: &Path, max_lines: usize) -> String {
    let Ok(s) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let lines: Vec<&str> = s.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

fn startup_error_detail() -> String {
    let mut parts: Vec<String> = Vec::new();
    let console = tail_text(&nginx_dir().join("logs").join("console.log"), 12);
    if !console.trim().is_empty() {
        parts.push(console.trim().to_string());
    }
    let errlog = tail_text(&nginx_dir().join("logs").join("error.log"), 12);
    if !errlog.trim().is_empty() {
        parts.push(format!("error.log：{}", errlog.trim()));
    }
    let msg = parts.join(" | ");
    if msg.len() > 600 {
        msg.chars().take(600).collect()
    } else {
        msg
    }
}

fn terminate_child(child: &mut Child) {
    let pid = child.id();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = c.output();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn stop_child(st: &AppState) -> bool {
    let mut g = st
        .nginx
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(mut child) = g.take() {
        terminate_child(&mut child);
        NGINX_PID.store(0, Ordering::SeqCst);
        true
    } else {
        false
    }
}

/// 启动 nginx 并确认它真的在监听端口。
fn spawn_nginx(st: &Arc<AppState>, exe: &Path, port: u16) -> Result<u32, String> {
    let prefix = prefix_arg();
    let log_path = nginx_dir().join("logs").join("console.log");
    let log = std::fs::File::create(&log_path)
        .map_err(|e| format!("创建 Nginx 控制台日志失败：{e}"))?;
    let log2 = log
        .try_clone()
        .map_err(|e| format!("克隆 Nginx 日志句柄失败：{e}"))?;
    let mut cmd = Command::new(exe);
    cmd.args(["-p", &prefix, "-c", "conf/nginx.conf"])
        .current_dir(nginx_dir())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log2));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("启动 nginx.exe 失败：{e}"))?;
    let pid = child.id();
    NGINX_PID.store(pid, Ordering::SeqCst);
    *st.nginx.child.lock().unwrap_or_else(|e| e.into_inner()) = Some(child);

    // 等一小会儿：nginx 立刻退出（端口被占/配置错/证书错）就不该报「运行中」。
    std::thread::sleep(Duration::from_millis(350));
    let exited = {
        let mut g = st
            .nginx
            .child
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(child) = g.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    g.take();
                    NGINX_PID.store(0, Ordering::SeqCst);
                    Some(format!("nginx 启动后立即退出（{}）", status))
                }
                Ok(None) => None,
                Err(e) => Some(format!("nginx 状态读取失败：{e}")),
            }
        } else {
            Some("nginx 进程未保持".to_string())
        }
    };
    if let Some(why) = exited {
        let detail = startup_error_detail();
        cleanup_plain_cert();
        return Err(if detail.is_empty() {
            why
        } else {
            format!("{why}：{detail}")
        });
    }
    // 确认端口真的在监听（IPv4 回环；配置里同时监听了 0.0.0.0）。
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut listening = false;
    for _ in 0..12 {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
            listening = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    if !listening {
        stop_child(st);
        cleanup_plain_cert();
        let detail = startup_error_detail();
        return Err(if detail.is_empty() {
            format!("Nginx 已启动，但端口 {port} 没有在监听（可能被其他程序占用）")
        } else {
            format!("Nginx 端口 {port} 没有在监听：{detail}")
        });
    }
    Ok(pid)
}

/// 退出清理：父进程 TerminateProcess 不会带走独立的 nginx 子进程。
pub fn kill_global_nginx() {
    let pid = NGINX_PID.swap(0, Ordering::SeqCst);
    if pid == 0 {
        cleanup_plain_cert();
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // pid 可能被系统复用：先确认它确实是 nginx.exe。
        let mut q = Command::new("tasklist");
        q.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW);
        let is_nginx = q
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("nginx")
            })
            .unwrap_or(false);
        if is_nginx {
            let mut c = Command::new("taskkill");
            c.args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            let _ = c.output();
        }
    }
    cleanup_plain_cert();
}

fn register_exit_cleanup() {
    EXIT_CLEANUP.call_once(|| {
        crate::win::register_exit_cleanup(|| kill_global_nginx());
    });
}

// ---------------------------------------------------------------- 应用配置

fn signature(cfg: &Config, cert_fp: &str, domain: &str) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        cfg.port,
        cfg.nginx.enabled,
        cfg.nginx.port,
        cfg.nginx.nginx_path.trim(),
        serde_json::to_string(&cfg.nginx.rules).unwrap_or_default(),
        domain,
        cert_fp
    )
}

fn apply_locked(st: &Arc<AppState>, force: bool) -> Result<String, String> {
    if !AVAILABLE {
        let _ = stop_child(st);
        cleanup_plain_cert();
        let _ = crate::firewall::sync_nginx_rule(st);
        set_status(st, |s| {
            s.enabled = false;
            s.running = false;
            s.pid = None;
            s.error.clear();
            s.message = "Nginx 转发开发中，暂不支持".into();
        });
        return Ok("Nginx 转发开发中，暂不支持".into());
    }
    let cfg = st.cfg();
    let domain = crate::ddns::full_domain(&cfg.tunnel.direct.ddns);
    let cert_fp = crate::certs::state().ddns.fingerprint;
    let sig = signature(&cfg, &cert_fp, &domain);
    {
        let last = st
            .nginx
            .last_sig
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let running = st
            .nginx
            .child
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        // 幂等：配置/证书签名没变，且该开的在运行、该关的已停止 → 直接复用，
        // 避免 UI 线程和后台线程同时触发时把 nginx 连续重启两次。
        if !force && last == sig && (!cfg.nginx.enabled || running) {
            // 即使配置没变也要刷新 updated_ms：UI 的「保存并应用」靠它判断
            // 后台 apply 线程已经完成，否则提示会一直停在「正在应用配置…」。
            set_status(st, |s| {
                if s.message.is_empty() {
                    s.message = "Nginx 配置无变化".into();
                }
            });
            let cur = status(st);
            return Ok(if cur.message.is_empty() {
                "Nginx 配置无变化".into()
            } else {
                cur.message
            });
        }
    }
    if let Ok(mut g) = st.nginx.last_sig.lock() {
        *g = sig;
    }

    if !cfg.nginx.enabled {
        let stopped = stop_child(st);
        cleanup_plain_cert();
        set_status(st, |s| {
            s.enabled = false;
            s.running = false;
            s.pid = None;
            s.port = cfg.nginx.port;
            s.domain = domain.clone();
            s.cert_fingerprint = cert_fp.clone();
            s.error.clear();
            s.message = if stopped {
                "Nginx 转发已停用，端口已释放".into()
            } else {
                "Nginx 转发未启用".into()
            };
        });
        // 关掉 Nginx 转发时删掉专用放行规则；若仍在接管防火墙，重新应用一次
        // 让 443 从接管白名单里也消失（文件服务端口不受影响）。
        if let Err(e) = crate::firewall::sync_nginx_rule(st) {
            st.log(format!("移除 Nginx 防火墙规则失败：{e}"));
        }
        if crate::firewall::needs_apply(st) {
            crate::firewall::apply_now(st);
        }
        return Ok("Nginx 转发未启用".into());
    }

    if let Err(e) = validate_config(&cfg) {
        let was_running = st
            .nginx
            .child
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        set_status(st, |s| {
            s.enabled = true;
            s.running = was_running;
            if !was_running {
                s.pid = None;
            }
            s.port = cfg.nginx.port;
            s.domain = domain.clone();
            s.cert_fingerprint = cert_fp.clone();
            s.error = e.clone();
            s.message = format!("Nginx 配置有误：{e}");
        });
        return Err(e);
    }

    let exe = match find_nginx(&cfg.nginx) {
        Ok(p) => p,
        Err(e) => {
            set_status(st, |s| {
                s.enabled = true;
                s.running = false;
                s.pid = None;
                s.port = cfg.nginx.port;
                s.domain = domain.clone();
                s.cert_fingerprint = cert_fp.clone();
                s.error = e.clone();
                s.message = format!("Nginx 未启动：{e}");
            });
            return Err(e);
        }
    };
    let fp = match write_plain_cert() {
        Ok(fp) => fp,
        Err(e) => {
            set_status(st, |s| {
                s.enabled = true;
                s.running = false;
                s.pid = None;
                s.port = cfg.nginx.port;
                s.domain = domain.clone();
                s.cert_fingerprint = cert_fp.clone();
                s.error = e.clone();
                s.message = format!("Nginx 未启动：{e}");
            });
            return Err(e);
        }
    };
    if let Err(e) = ensure_dirs() {
        set_status(st, |s| {
            s.enabled = true;
            s.running = false;
            s.pid = None;
            s.port = cfg.nginx.port;
            s.domain = domain.clone();
            s.cert_fingerprint = fp.clone();
            s.error = e.clone();
            s.message = format!("Nginx 未启动：{e}");
        });
        return Err(e);
    }
    let conf = render_nginx_conf(&cfg, &domain, ipv6_available());
    // 先写候选配置并让 nginx -t 校验；失败不覆盖正在工作的旧配置。
    if let Err(e) = std::fs::write(candidate_conf_path(), conf.as_bytes())
        .map_err(|e| format!("写 nginx.conf 失败：{e}"))
    {
        set_status(st, |s| {
            s.enabled = true;
            s.port = cfg.nginx.port;
            s.domain = domain.clone();
            s.cert_fingerprint = fp.clone();
            s.nginx_exe = exe.display().to_string();
            s.config_path = conf_path().display().to_string();
            s.error = e.clone();
            s.message = format!("Nginx 配置写入失败：{e}");
        });
        return Err(e);
    }
    if let Err(e) = test_config(&exe, "conf/nginx.conf.new") {
        let _ = std::fs::remove_file(candidate_conf_path());
        // 旧 Nginx 可能还在跑：不能把它的状态改成「未运行」，也不能删掉它
        // 正在引用的证书副本。只在实际没有运行进程时才清理。
        let was_running = st
            .nginx
            .child
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        if !was_running {
            cleanup_plain_cert();
        }
        set_status(st, |s| {
            s.enabled = true;
            s.running = was_running;
            if !was_running {
                s.pid = None;
            }
            s.port = cfg.nginx.port;
            s.domain = domain.clone();
            s.cert_fingerprint = fp.clone();
            s.nginx_exe = exe.display().to_string();
            s.config_path = conf_path().display().to_string();
            s.error = e.clone();
            s.message = if was_running {
                format!("新配置校验失败，旧 Nginx 仍在运行：{e}")
            } else {
                format!("Nginx 配置有误：{e}")
            };
        });
        return Err(e);
    }
    if let Err(e) = std::fs::rename(candidate_conf_path(), conf_path())
        .map_err(|e| format!("替换 nginx.conf 失败：{e}"))
    {
        let _ = std::fs::remove_file(candidate_conf_path());
        let was_running = st
            .nginx
            .child
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        set_status(st, |s| {
            s.enabled = true;
            s.running = was_running;
            s.port = cfg.nginx.port;
            s.domain = domain.clone();
            s.cert_fingerprint = fp.clone();
            s.nginx_exe = exe.display().to_string();
            s.config_path = conf_path().display().to_string();
            s.error = e.clone();
            s.message = format!("Nginx 配置应用失败：{e}");
        });
        return Err(e);
    }

    // 配置校验通过后再重启（nginx 不热加载配置，直接重启最稳）。
    stop_child(st);
    let pid = match spawn_nginx(st, &exe, cfg.nginx.port) {
        Ok(pid) => pid,
        Err(e) => {
            set_status(st, |s| {
                s.enabled = true;
                s.running = false;
                s.pid = None;
                s.port = cfg.nginx.port;
                s.domain = domain.clone();
                s.cert_fingerprint = fp.clone();
                s.nginx_exe = exe.display().to_string();
                s.config_path = conf_path().display().to_string();
                s.error = e.clone();
                s.message = format!("Nginx 启动失败：{e}");
            });
            return Err(e);
        }
    };
    let mut fw_note = String::new();
    match crate::firewall::sync_nginx_rule(st) {
        Ok(m) => {
            if !m.is_empty() {
                fw_note = format!("；{m}");
            }
        }
        Err(e) => {
            fw_note = format!("；防火墙自动开放 {} 失败：{e}", cfg.nginx.port);
            st.log(format!("Nginx 已启动，但自动开放 {} 失败：{e}", cfg.nginx.port));
        }
    }
    if crate::firewall::needs_apply(st) {
        // 如果开启了防火墙接管，把新端口并进接管白名单（后台线程执行）。
        crate::firewall::apply_now(st);
    }
    let msg = format!(
        "Nginx 已启动，正在监听 https://{}:{}（pid {pid}）{fw_note}",
        if domain.is_empty() { "<DDNS 域名>" } else { &domain },
        cfg.nginx.port
    );
    set_status(st, |s| {
        s.enabled = true;
        s.running = true;
        s.pid = Some(pid);
        s.port = cfg.nginx.port;
        s.domain = domain.clone();
        s.cert_fingerprint = fp.clone();
        s.nginx_exe = exe.display().to_string();
        s.config_path = conf_path().display().to_string();
        s.error.clear();
        s.message = msg.clone();
    });
    st.log(format!("Nginx 转发：{msg}"));
    Ok(msg)
}

/// 同步应用当前配置（幂等：配置/证书没变时直接复用）。供 UI 的「保存并应用」
/// 或后台线程调用。
pub fn apply_now(st: &Arc<AppState>) -> Result<String, String> {
    let _g = OP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let r = apply_locked(st, false);
    settle_apply_status(st, &r);
    r
}

/// 强制重新应用：即使配置/证书没变也重启 Nginx（页面上的「重新应用 / 重启」）。
pub fn restart_now(st: &Arc<AppState>) -> Result<String, String> {
    let _g = OP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let r = apply_locked(st, true);
    settle_apply_status(st, &r);
    r
}

/// 兜底：任何提前返回的错误都必须落到 Nginx 状态里并刷新 updated_ms，
/// 让 UI 的「正在应用」提示一定能结算成成功/失败。
fn settle_apply_status(st: &Arc<AppState>, r: &Result<String, String>) {
    if let Err(e) = r {
        let cur = status(st);
        if cur.error.is_empty() {
            set_status(st, |s| {
                s.error = e.clone();
                s.message = format!("Nginx 应用失败：{e}");
            });
        } else {
            set_status(st, |_| {});
        }
    }
}

/// 后台线程：配置/证书变化时自动重启 Nginx；进程意外退出时回读状态。
fn check_child_alive(st: &Arc<AppState>) -> bool {
    let mut g = st
        .nginx
        .child
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some(child) = g.as_mut() else {
        return false;
    };
    match child.try_wait() {
        Ok(None) => true,
        Ok(Some(status)) => {
            let log = startup_error_detail();
            *g = None;
            NGINX_PID.store(0, Ordering::SeqCst);
            drop(g);
            let msg = if log.is_empty() {
                format!("Nginx 已退出（{}）", status)
            } else {
                format!("Nginx 已退出（{}）：{}", status, log)
            };
            set_status(st, |s| {
                s.running = false;
                s.pid = None;
                s.error = msg.clone();
                s.message = msg.clone();
            });
            st.log(format!("Nginx 转发：{msg}"));
            cleanup_plain_cert();
            false
        }
        Err(e) => {
            *g = None;
            NGINX_PID.store(0, Ordering::SeqCst);
            drop(g);
            set_status(st, |s| {
                s.running = false;
                s.pid = None;
                s.error = format!("Nginx 状态读取失败：{e}");
                s.message = format!("Nginx 状态读取失败：{e}");
            });
            false
        }
    }
}

fn config_changed(st: &Arc<AppState>, sig: &str) -> bool {
    let last = st
        .nginx
        .last_sig
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    sig != last
}

/// 启动 Nginx 管理后台线程（服务端只调用一次）。
pub fn spawn(st: Arc<AppState>) {
    register_exit_cleanup();
    if !AVAILABLE {
        set_status(&st, |s| {
            s.message = "Nginx 转发开发中，暂不支持".into();
        });
        return;
    }
    std::thread::Builder::new()
        .name("httpcore-nginx".into())
        .spawn(move || {
            loop {
                let cfg = st.cfg();
                let domain = crate::ddns::full_domain(&cfg.tunnel.direct.ddns);
                let cert_fp = crate::certs::state().ddns.fingerprint;
                let sig = signature(&cfg, &cert_fp, &domain);
                if config_changed(&st, &sig) {
                    // 配置/证书变化（或刚启动）才应用；失败不每秒重试，避免日志刷屏。
                    // 启动失败会停在错误状态，等用户在页面上「保存并应用 / 重启」重试，
                    // 或者配置/证书再次变化时自动重试。
                    if let Err(e) = apply_now(&st) {
                        st.log(format!("Nginx 自动应用失败：{e}"));
                    }
                } else if cfg.nginx.enabled {
                    // 进程意外退出时回读状态，不自动狂重启。
                    check_child_alive(&st);
                }
                std::thread::sleep(Duration::from_millis(800));
            }
        })
        .ok();
}

/// 供 UI 使用的辅助：当前 DDNS 完整域名（Nginx 的对外域名）。
pub fn current_domain(cfg: &Config) -> String {
    crate::ddns::full_domain(&cfg.tunnel.direct.ddns)
}

/// 供 UI/测试使用：按域名 + 路径拼出外部访问地址。
pub fn public_url(cfg: &Config, rule: &crate::config::NginxRule) -> String {
    let domain = current_domain(cfg);
    let host = if domain.is_empty() { "<DDNS 域名>" } else { &domain };
    let port = if cfg.nginx.port == 0 { 443 } else { cfg.nginx.port };
    let suffix = if port == 443 {
        String::new()
    } else {
        format!(":{port}")
    };
    format!("https://{host}{suffix}{}", rule.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NginxRule;

    fn cfg_with_rule(port: u16, target_port: u16) -> Config {
        let mut cfg = Config::default();
        cfg.port = 48620;
        cfg.tunnel.direct.ddns.provider = "dynv6".into();
        cfg.tunnel.direct.ddns.domain = "home.example.com".into();
        cfg.nginx.enabled = true;
        cfg.nginx.port = port;
        cfg.nginx.rules = vec![NginxRule {
            enabled: true,
            name: "API".into(),
            path: "/api".into(),
            target_host: "127.0.0.1".into(),
            target_port,
            strip_prefix: false,
        }];
        cfg
    }

    #[test]
    fn render_is_https_only_and_uses_file_service_cert() {
        let cfg = cfg_with_rule(443, 8080);
        let s = render_nginx_conf(&cfg, "home.example.com", false);
        assert!(s.contains("listen 443 ssl;"));
        assert!(!s.contains("listen 80"), "不能监听明文 HTTP");
        assert!(!s.contains("listen 443;"), "443 必须带 ssl");
        assert!(s.contains("ssl_certificate tls/server-cert.pem;"));
        assert!(s.contains("ssl_certificate_key tls/server-key.pem;"));
        assert!(s.contains("server_name home.example.com;"));
        assert!(s.contains("location = /api {"));
        assert!(s.contains("location /api/ {"));
        assert!(s.contains("proxy_pass http://127.0.0.1:8080;"));
        assert!(s.contains("location / { return 404; }"));
    }

    #[test]
    fn render_with_ipv6_and_strip_prefix() {
        let mut cfg = cfg_with_rule(8443, 9000);
        cfg.nginx.rules[0].strip_prefix = true;
        let s = render_nginx_conf(&cfg, "home.example.com", true);
        assert!(s.contains("listen 8443 ssl;"));
        assert!(s.contains("listen [::]:8443 ssl"));
        assert!(s.contains("proxy_pass http://127.0.0.1:9000/;"));
    }

    #[test]
    fn render_never_routes_to_file_service_port() {
        // 即使手改配置把禁用规则指向文件服务端口，启用的规则里也不会出现它。
        let mut cfg = cfg_with_rule(443, 8080);
        cfg.nginx.rules.push(NginxRule {
            enabled: false,
            path: "/file".into(),
            target_host: "127.0.0.1".into(),
            target_port: 48620,
            ..Default::default()
        });
        let s = render_nginx_conf(&cfg, "home.example.com", false);
        assert!(!s.contains("48620"));
        assert!(!s.contains("/file"));
    }

    #[test]
    fn validate_rejects_file_service_port_as_external_or_target() {
        let cfg = cfg_with_rule(48620, 8080);
        let e = validate_config(&cfg).unwrap_err();
        assert!(e.contains("文件服务端口"));

        let cfg = cfg_with_rule(443, 48620);
        let e = validate_config(&cfg).unwrap_err();
        assert!(e.contains("文件服务端口"));
    }

    #[test]
    fn validate_rejects_duplicate_and_bad_paths() {
        let mut cfg = cfg_with_rule(443, 8080);
        cfg.nginx.rules.push(cfg.nginx.rules[0].clone());
        assert!(validate_config(&cfg).unwrap_err().contains("重复"));

        cfg.nginx.rules.truncate(1);
        cfg.nginx.rules[0].path = "/bad path".into();
        assert!(validate_config(&cfg).unwrap_err().contains("不支持的字符"));

        cfg.nginx.rules[0].path = "/api;".into();
        assert!(validate_config(&cfg).unwrap_err().contains("不支持的字符"));
    }

    #[test]
    fn validate_rejects_target_loop_to_nginx_itself() {
        let cfg = cfg_with_rule(443, 443);
        let e = validate_config(&cfg).unwrap_err();
        assert!(e.contains("循环"));
    }

    #[test]
    fn validate_accepts_standard_config_and_normalize_path() {
        let mut cfg = cfg_with_rule(443, 8080);
        assert!(validate_config(&cfg).is_ok());
        let mut r = NginxRule {
            path: "api/".into(),
            ..Default::default()
        };
        r.normalize();
        assert_eq!(r.path, "/api");
        cfg.nginx.rules[0].name = "API".into();
        assert!(public_url(&cfg, &cfg.nginx.rules[0]).starts_with("https://home.example.com/api"));
        cfg.nginx.port = 8443;
        assert_eq!(
            public_url(&cfg, &cfg.nginx.rules[0]),
            "https://home.example.com:8443/api"
        );
    }
}