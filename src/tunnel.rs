//! 内网穿透管理器：公网直连（只保留 IPv6 DDNS）与 frp。
//!
//! 一个常驻后台线程负责：
//! - 每 `poll_ms` 枚举一次本机 IPv6，地址一变就**立即**推送 DDNS（不等定时任务）；
//! - 即使地址没变，也每 `interval_secs` 强制推一次，兜底服务商侧记录被清空/回滚；
//! - 维护「第一次见到某地址」的历史，识别上游重新下发的新前缀；
//! - frp 进程的启动、停止与状态回读。
//!
//! UI 只读 [`TunnelStatus`]，写操作通过 [`poke`] / [`start_frp`] / [`stop_frp`]。

use crate::config::{DdnsCfg, FrpCfg, FrpTunnel};
use crate::ipv6::{self, Candidate};
use crate::state::AppState;
use serde::Serialize;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 当前 frpc 子进程 pid（全局，供进程退出路径清理）。
static FRP_PID: AtomicU32 = AtomicU32::new(0);
/// 正在拉起 frpc：UI 的「保存并启动」和后台线程可能同时触发，用这个门闩防止双开。
static FRP_STARTING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize, Default)]
pub struct TunnelStatus {
    pub enabled: bool,
    /// idle | disabled | detecting | updating | ok | error
    pub phase: String,
    pub message: String,
    /// 当前选中的 IPv6
    pub ipv6: String,
    pub candidates: Vec<Candidate>,
    pub ddns_provider: String,
    pub ddns_domain: String,
    pub ddns_last_ip: String,
    pub ddns_last_ok_ms: i64,
    pub ddns_last_try_ms: i64,
    pub ddns_updates: u64,
    pub ddns_errors: u64,
    /// DDNS 是否真的在跑：穿透总开关 + DDNS 开关都打开。
    /// 不满足时界面不该继续展示「上次成功 / 剩余 / 成功失败」这些会误导的旧数据。
    pub ddns_active: bool,
    /// 距离下一次强制更新还有多少秒（0 = 就在本轮）
    pub next_force_secs: u64,
    pub frp_state: String,
    pub frp_message: String,
    pub frp_pid: Option<u32>,
    pub frp_log: String,
    pub updated_ms: i64,
}

struct Inner {
    status: TunnelStatus,
    /// (地址, 第一次见到的时间)
    seen: Vec<(String, i64)>,
    kick_ddns: bool,
    kick_ipv6: bool,
    frp: Option<Child>,
    frp_auto_tried: bool,
    /// DDNS 身份签名（服务商|域名|Token|周期）：变了说明换了记录，
    /// 旧的计数与「上次成功」必须清空，否则界面会拿旧数据算「多少秒前」。
    ddns_sig: String,
}

pub struct TunnelManager {
    inner: Mutex<Inner>,
    cv: Condvar,
}

impl TunnelManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                status: TunnelStatus {
                    phase: "idle".into(),
                    frp_state: "stopped".into(),
                    ..Default::default()
                },
                seen: Vec::new(),
                kick_ddns: false,
                kick_ipv6: false,
                frp: None,
                frp_auto_tried: false,
                ddns_sig: String::new(),
            }),
            cv: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self) -> TunnelStatus {
        self.lock().status.clone()
    }

    fn set_phase(&self, phase: &str, msg: impl Into<String>) {
        let mut g = self.lock();
        g.status.phase = phase.to_string();
        g.status.message = msg.into();
        g.status.updated_ms = now_ms();
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- 对外操作

/// 配置改了 / 用户点了「立即更新」：唤醒后台线程马上重新检测。
pub fn poke(st: &Arc<AppState>, reason: &str) {
    let m = st.tunnel();
    {
        let mut g = m.lock();
        g.kick_ddns = true;
        g.kick_ipv6 = true;
        // 配置改了允许重新尝试自动拉起 frpc
        g.frp_auto_tried = false;
        g.status.message = reason.to_string();
    }
    m.cv.notify_all();
    st.log(format!("内网穿透：{reason}"));
}

/// 立即检测一次本机 IPv6（不写 DNS），返回候选列表。UI 用它做「检测地址」。
pub fn detect_ipv6_now(st: &Arc<AppState>) -> Result<Vec<Candidate>, String> {
    let m = st.tunnel();
    m.set_phase("detecting", "正在检测本机 IPv6…");
    let mut cands = ipv6::enumerate()?;
    let cfg = st.cfg();
    let last = cfg.tunnel.direct.ddns.last_ip.clone();
    let seen = {
        let g = m.lock();
        g.seen.clone()
    };
    let chosen = ipv6::choose(&cands, &seen, &last);
    if let Some(c) = &chosen {
        for x in cands.iter_mut() {
            if x.address == c.address {
                x.selected = true;
                x.reason = c.reason.clone();
            }
        }
        let mut g = m.lock();
        remember(&mut g.seen, &c.address);
        g.status.ipv6 = c.address.clone();
        g.status.candidates = cands.clone();
        g.status.last_phase_ok();
    } else {
        m.set_phase("error", "没有找到可公网路由的 IPv6 地址（网卡是否拿到 2000::/3 地址？）");
    }
    Ok(cands)
}

impl TunnelStatus {
    fn last_phase_ok(&mut self) {
        self.phase = "ok".into();
        self.message = "已找到可用的 IPv6 地址".into();
        self.updated_ms = now_ms();
    }
}

/// 手动「立即更新 DNS」：跳过「地址没变」的判断，强制推一次。
pub fn force_update(st: &Arc<AppState>) {
    poke(st, "用户点击立即更新 DDNS");
}

// ---------------------------------------------------------------- frp

pub fn frp_config_path() -> PathBuf {
    crate::config::data_dir().join("frp").join("frpc.toml")
}

fn frp_log_path() -> PathBuf {
    crate::config::data_dir().join("frp").join("frpc.log")
}

/// 生成 frpc.toml（frp v0.52+ 的 TOML 格式）。
///
/// 只写用户显式配置的字段：没 token 就不写 `auth` 段（公共 frps / 用 user 认证的
/// 服务商照样能连），没填的加密、压缩、URL 路由也不会写，避免把服务端不认识的配置硬塞过去。
pub fn render_frpc_toml(cfg: &FrpCfg, local_port: u16) -> String {
    let mut s = String::new();
    s.push_str("# 由 HTTPcore 自动生成；手动修改会在下次「保存并启动」时被覆盖。\n");
    s.push_str("# token / 服务商填写说明见 docs/FRP.md（发布包里的 frp/README.txt 是简版）。\n");
    s.push_str("# 目标版本：frp v0.72.1，TOML 格式（v0.52+）。\n");
    s.push_str("# 注意：token/用户标识/STCP 访问密码不在这个文件里，启动时通过环境变量传入\n");
    s.push_str("#       （frpc 的 {{ .Envs.XXX }} 模板），避免明文凭据留在 data/frp 目录。\n");
    s.push_str(&format!("serverAddr = \"{}\"\n", toml_escape(cfg.server_addr.trim())));
    s.push_str(&format!("serverPort = {}\n", cfg.server_port));
    s.push_str("loginFailExit = false\n");
    if !cfg.user.trim().is_empty() {
        s.push_str("user = \"{{ .Envs.HTTPCORE_FRP_USER }}\"\n");
    }
    if !cfg.token.trim().is_empty() {
        s.push_str("auth.method = \"token\"\n");
        s.push_str("auth.token = \"{{ .Envs.HTTPCORE_FRP_TOKEN }}\"\n");
    }
    let protocol = frp_protocol(cfg);
    if protocol != "tcp" {
        s.push_str(&format!("transport.protocol = \"{protocol}\"\n"));
    }
    // 显式写出来：v0.50+ 默认就是 true，但写清楚后看配置/排错不用猜。
    s.push_str(if cfg.tls_enable {
        "transport.tls.enable = true\n"
    } else {
        "transport.tls.enable = false\n"
    });

    let tunnels: Vec<FrpTunnel> = cfg
        .tunnels
        .iter()
        .filter(|t| t.enabled)
        .cloned()
        .collect();
    for (i, t) in tunnels.iter().enumerate() {
        s.push_str("\n[[proxies]]\n");
        render_one_proxy(&mut s, t, local_port, i);
    }
    s
}

/// STCP/XTCP 访问密码的环境变量名（按**启用顺序**编号，和 frpc.toml 里的代理一一对应）。
fn frp_secret_env(index: usize) -> String {
    format!("HTTPCORE_FRP_SECRET_KEY_{index}")
}

fn render_one_proxy(s: &mut String, t: &FrpTunnel, default_port: u16, index: usize) {
    s.push_str(&format!("name = \"{}\"\n", toml_escape(&frp_proxy_name(&t.name))));
    let ty = frp_proxy_type(&t.proxy_type);
    s.push_str(&format!("type = \"{ty}\"\n"));
    let local_host = if t.local_host.trim().is_empty() {
        "127.0.0.1"
    } else {
        t.local_host.trim()
    };
    s.push_str(&format!("localIP = \"{}\"\n", toml_escape(local_host)));
    let local_port = if t.local_port > 0 {
        t.local_port
    } else {
        default_port
    };
    s.push_str(&format!("localPort = {local_port}\n"));
    match ty {
        "tcp" | "udp" => {
            // remotePort = 0 在 frp 里表示「由 frps 随机分配」，这里不写；
            // 本程序读不到随机端口，启动校验会要求用户填服务商面板给的实际端口。
            if t.remote_port > 0 {
                s.push_str(&format!("remotePort = {}\n", t.remote_port));
            }
        }
        "http" | "https" => {
            // 面板上的「内置域名」和「自定义域名」在 frpc 里都落在 customDomains；
            // 去重后一起写，原生 frpc 都能识别。
            let mut domains = split_csv(&t.builtin_domain);
            domains.extend(split_csv(&t.custom_domain));
            let domains = dedupe(domains);
            if !domains.is_empty() {
                s.push_str(&format!("customDomains = {}\n", toml_array(&domains)));
            }
            if !t.subdomain.trim().is_empty() {
                s.push_str(&format!("subdomain = \"{}\"\n", toml_escape(t.subdomain.trim())));
            }
            // locations / hostHeaderRewrite / requestHeaders 只对 http 类型有效；
            // https 是 SNI 透传，写进去 frpc v0.72.1 会直接报 "unknown field"。
            if ty == "http" {
                let locs = split_csv(&t.locations);
                if !locs.is_empty() {
                    s.push_str(&format!("locations = {}\n", toml_array(&locs)));
                }
                if !t.host_header_rewrite.trim().is_empty() {
                    s.push_str(&format!(
                        "hostHeaderRewrite = \"{}\"\n",
                        toml_escape(t.host_header_rewrite.trim())
                    ));
                }
                if !t.source_tag.trim().is_empty() {
                    // 原生 frpc 的「给后端加请求头」能力；与 metadatas.source 一起写，
                    // 服务商插件读元数据，本地后端也能从请求头看到来源标识。
                    s.push_str(&format!(
                        "requestHeaders.set.X-Request-Source = \"{}\"\n",
                        toml_escape(t.source_tag.trim())
                    ));
                }
            }
        }
        "stcp" | "xtcp" => {
            if !t.secret_key.trim().is_empty() {
                // 访问密码同样走环境变量：frpc.toml 里只留模板占位符。
                s.push_str(&format!(
                    "secretKey = \"{{{{ .Envs.{} }}}}\"\n",
                    frp_secret_env(index)
                ));
            }
            let users = split_csv(&t.allow_users);
            if !users.is_empty() {
                s.push_str(&format!("allowUsers = {}\n", toml_array(&users)));
            }
        }
        _ => {}
    }
    if t.use_encryption {
        s.push_str("transport.useEncryption = true\n");
    }
    if t.use_compression {
        s.push_str("transport.useCompression = true\n");
    }
    if !t.source_tag.trim().is_empty() {
        s.push_str(&format!(
            "metadatas.source = \"{}\"\n",
            toml_escape(t.source_tag.trim())
        ));
    }
}

/// 控制连接协议；空值/非法值回退 tcp（老配置里没有这个字段）。
fn frp_protocol(cfg: &FrpCfg) -> &'static str {
    match cfg.protocol.trim().to_ascii_lowercase().as_str() {
        "kcp" => "kcp",
        "quic" => "quic",
        "websocket" => "websocket",
        "wss" => "wss",
        _ => "tcp",
    }
}

fn frp_proxy_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "udp" => "udp",
        "http" => "http",
        "https" => "https",
        "stcp" => "stcp",
        "xtcp" => "xtcp",
        _ => "tcp",
    }
}

/// 代理名：去掉首尾空白，内部空白换成 `-`；留空用 httpcore。
///
/// 服务商面板通常限制 3–15 个字符（中英文、数字、下划线），在面板里创建隧道时
/// 就按那个名字填；frps 上同名代理会互相顶掉，多台机器要起不同名字。
fn frp_proxy_name(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return "httpcore".to_string();
    }
    raw.chars()
        .map(|c| {
            if c.is_whitespace() || c == '/' || c == '\\' {
                '-'
            } else {
                c
            }
        })
        .collect()
}

/// 逗号分隔列表（中英文逗号都认），去空白、丢空项。
fn split_csv(s: &str) -> Vec<String> {
    s.split([',', '，'])
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect()
}

/// 域名去重（不区分大小写），保留首次出现的顺序。
fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&item)) {
            out.push(item);
        }
    }
    out
}

fn toml_array(items: &[String]) -> String {
    let mut out = String::from("[");
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('"');
        out.push_str(&toml_escape(item));
        out.push('"');
    }
    out.push(']');
    out
}

/// 找到映射「本机文件服务」的那条 frp 连接（启用的、本地端口 = HTTPcore 主端口）。
///
/// 手机 App 只会拿这条连接当远程入口；映射游戏/远程桌面的连接属于用户自己的服务，
/// HTTPcore 不下发、也不替它们鉴权。
pub fn frp_file_tunnel(f: &FrpCfg, default_port: u16) -> Option<&FrpTunnel> {
    f.tunnels
        .iter()
        .find(|t| t.enabled && t.is_file_service(default_port))
}

/// 最终给用户展示/下发的 frp 公网地址。
///
/// - 文件服务 tcp：`https://{serverAddr}:{remotePort}`（HTTPcore 只监听 HTTPS）；
/// - 其他服务 tcp：`{serverAddr}:{remotePort}`（协议由该服务自己决定，可能是 RDP/游戏协议）；
/// - http/https：优先自定义域名（多个取第一个），其次内置域名，
///   最后 `{subdomain}.{subdomain_host 或 serverAddr}`；
/// - udp：`{serverAddr}:{remotePort}/UDP`；
/// - stcp/xtcp：没有可直接访问的公网地址（需要 visitor）。
pub fn frp_public_url(f: &FrpCfg, t: &FrpTunnel, default_port: u16) -> Option<String> {
    let addr = f.server_addr.trim();
    if addr.is_empty() {
        return None;
    }
    match frp_proxy_type(&t.proxy_type) {
        "tcp" => {
            if t.remote_port == 0 {
                return None;
            }
            // 文件服务只监听 TLS，天然是 https；其他服务默认不冒充协议，
            // 只有用户明确勾了「HTTPS」才按 https:// 展示（TLS 由后端自己终止）。
            if t.is_file_service(default_port) || t.https {
                Some(format!("https://{addr}:{}", t.remote_port))
            } else {
                Some(format!("{addr}:{}", t.remote_port))
            }
        }
        "udp" => {
            (t.remote_port > 0).then(|| format!("{addr}:{}/UDP", t.remote_port))
        }
        "http" | "https" => {
            let scheme = if frp_proxy_type(&t.proxy_type) == "http" { "http" } else { "https" };
            if let Some(domain) = split_csv(&t.custom_domain).into_iter().next() {
                return Some(format!("{scheme}://{domain}"));
            }
            if let Some(domain) = split_csv(&t.builtin_domain).into_iter().next() {
                return Some(format!("{scheme}://{domain}"));
            }
            let sub = t.subdomain.trim();
            if !sub.is_empty() {
                let suffix = if t.subdomain_host.trim().is_empty() {
                    addr
                } else {
                    t.subdomain_host.trim().trim_start_matches('.')
                };
                return Some(format!("{scheme}://{sub}.{suffix}"));
            }
            None
        }
        _ => None,
    }
}

/// 单条连接的启动前校验（UI 也可以逐条调用，显示红字）。
pub fn validate_frp_tunnel(t: &FrpTunnel, default_port: u16) -> Result<(), String> {
    if t.local_host.trim().is_empty() {
        return Err("本地地址不能为空（一般填 127.0.0.1）".into());
    }
    let local = t.effective_local_port(default_port);
    if local == 0 {
        return Err("本地端口不能为 0".into());
    }
    let ty = frp_proxy_type(&t.proxy_type);
    // 域名在 tcp 上不写给 frpc，但会参与「这条连接自己的证书」的 SAN/SNI 匹配，
    // 所以任何类型都要检查格式（不能带 scheme/路径/空格）。
    let mut declared = split_csv(&t.custom_domain);
    declared.extend(split_csv(&t.builtin_domain));
    for d in &declared {
        if d.contains("://") || d.contains('/') || d.chars().any(char::is_whitespace) {
            return Err(format!(
                "域名 `{d}` 只填域名本身，不要带 https://、路径或空格"
            ));
        }
    }
    match ty {
        "tcp" | "udp" => {
            if t.remote_port == 0 {
                return Err(format!(
                    "{} 模式需要填远程端口（frps 或服务商面板给你的外网端口）",
                    ty.to_ascii_uppercase()
                ));
            }
        }
        "http" | "https" => {
            let mut domains = split_csv(&t.builtin_domain);
            domains.extend(split_csv(&t.custom_domain));
            if domains.is_empty() && t.subdomain.trim().is_empty() {
                return Err(
                    "http/https 模式至少要填「内置域名」「自定义域名」或「子域名」".into(),
                );
            }
            if t.subdomain.trim().contains('.') {
                return Err("子域名只填前缀（如 home），完整域名请填「内置域名/自定义域名」".into());
            }
            if ty == "http" {
                for loc in split_csv(&t.locations) {
                    if !loc.starts_with('/') {
                        return Err(format!("URL 路由 `{loc}` 要以 / 开头"));
                    }
                }
            }
        }
        "stcp" | "xtcp" => {
            // frp 允许空 secretKey（同 user 的 visitor 可连），但那样等于没上锁；
            // 这里不硬拦，只在 UI 里提醒，避免把服务商默认行为弄坏。
        }
        other => {
            return Err(format!(
                "不支持的隧道类型 `{other}`：可用 tcp / udp / http / https / stcp / xtcp"
            ))
        }
    }
    Ok(())
}

/// 一条 http/https 连接实际会占用的域名：内置域名、自定义域名、子域名拼出来的。
fn tunnel_http_domains(t: &FrpTunnel, server_addr: &str) -> Vec<String> {
    let mut out: Vec<String> = split_csv(&t.builtin_domain);
    out.extend(split_csv(&t.custom_domain));
    let sub = t.subdomain.trim();
    if !sub.is_empty() {
        let host = if !t.subdomain_host.trim().is_empty() {
            t.subdomain_host.trim()
        } else {
            server_addr.trim()
        };
        if !host.is_empty() {
            out.push(format!("{sub}.{}", host.trim_end_matches('.')));
        }
    }
    out.into_iter()
        .map(|d| d.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect()
}

/// 只看「会互相顶掉」的配置冲突（不检查必填项），UI 可以提前标红。
fn conflict_messages(f: &FrpCfg, default_port: u16) -> Vec<String> {
    let _ = default_port;
    let enabled: Vec<&FrpTunnel> = f.tunnels.iter().filter(|t| t.enabled).collect();
    let mut out = Vec::new();

    let mut names: Vec<String> = Vec::new();
    let mut remote: Vec<(String, u16, String)> = Vec::new();
    let mut routes: Vec<(String, String)> = Vec::new();
    // tcp/udp/stcp/xtcp 上填的域名不写给 frpc，只用来给这条连接签独立证书；
    // 两条连接声明同一个域名时按 SNI 只能命中一张，另一条会拿错证书。
    let mut cert_domains: Vec<(String, String)> = Vec::new();

    for t in enabled {
        let name = frp_proxy_name(&t.name);
        if names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            out.push(format!(
                "连接名称「{name}」重复：frps 上同名代理会互相顶掉，改一个名字"
            ));
        }
        names.push(name.clone());

        let ty = frp_proxy_type(&t.proxy_type).to_string();
        if ty == "tcp" || ty == "udp" {
            if t.remote_port > 0 {
                if let Some((_, _, other)) = remote
                    .iter()
                    .find(|(k, p, _)| *k == ty && *p == t.remote_port)
                {
                    out.push(format!(
                        "连接「{name}」和「{other}」都用了 {} 远程端口 {}：frps 同一端口只能给一条隧道，另一条会连不上",
                        ty.to_ascii_uppercase(),
                        t.remote_port
                    ));
                }
                remote.push((ty.clone(), t.remote_port, name.clone()));
            }
        }
        if ty == "http" || ty == "https" {
            // http 的 locations 相同才算冲突；不同路径可以共用域名。
            let route = if ty == "http" {
                let mut v = split_csv(&t.locations);
                v.sort();
                v.join(",")
            } else {
                String::new()
            };
            for d in tunnel_http_domains(t, &f.server_addr) {
                // http 与 https 走不同 vhost 端口，同一域名允许各挂一条；
                // 同类型下同域名 + 同路由才是真冲突。
                let key = format!("{ty}|{d}|{route}");
                if let Some((_, other)) = routes.iter().find(|(k, _)| *k == key) {
                    out.push(format!(
                        "域名 {d} 的路由（{}）同时被连接「{name}」和「{other}」占用：frps 同域名/同路径只能挂一条连接",
                        if route.is_empty() { "/" } else { route.as_str() }
                    ));
                }
                routes.push((key, name.clone()));
            }
        } else {
            // 非 http/https：域名只用于这条连接的证书（SNI），同域名挂两条会互相抢证书。
            for d in tunnel_http_domains(t, &f.server_addr) {
                if let Some((_, other)) = cert_domains.iter().find(|(k, _)| *k == d) {
                    out.push(format!(
                        "域名 {d} 同时被连接「{name}」和「{other}」声明：按 SNI 只能命中一张证书，另一条会拿错",
                    ));
                }
                cert_domains.push((d, name.clone()));
            }
        }
    }
    out
}

/// UI 用：当前配置里所有会互相顶掉的冲突 + 和 IPv6 DDNS 的域名冲突。
pub fn frp_conflicts(cfg: &crate::config::Config) -> Vec<String> {
    let mut out = conflict_messages(&cfg.tunnel.frp, cfg.port);
    let ddns = crate::ddns::full_domain(&cfg.tunnel.direct.ddns);
    let ddns = ddns.trim().trim_end_matches('.').to_ascii_lowercase();
    if !ddns.is_empty() {
        for t in cfg.tunnel.frp.tunnels.iter().filter(|t| t.enabled) {
            for d in tunnel_http_domains(t, &cfg.tunnel.frp.server_addr) {
                if d == ddns {
                    out.push(format!(
                        "连接「{}」的域名 {d} 和 IPv6 DDNS 域名相同：同一个域名只能有一个解析来源，换一个二级域名（例如 frp.example.com）",
                        frp_proxy_name(&t.name)
                    ));
                }
            }
        }
    }
    out
}

/// 启动前校验：先看 frps 公共参数，再逐条检查启用的连接（含重名）。
pub fn validate_frp(f: &FrpCfg, default_port: u16) -> Result<(), String> {
    let addr = f.server_addr.trim();
    if addr.is_empty() {
        return Err("先填 frps 服务器地址".into());
    }
    if addr.contains("://") {
        return Err("frps 地址只填域名或 IP，不要带 https:// 或 http://".into());
    }
    if addr.chars().any(char::is_whitespace) {
        return Err("frps 地址里不能有空格".into());
    }
    if f.server_port == 0 {
        return Err("frps 端口不能为 0".into());
    }
    if frp_protocol(f) == "wss" && !f.tls_enable {
        return Err("wss 协议自带 TLS，不能关闭「TLS 加密控制连接」".into());
    }
    let enabled: Vec<&FrpTunnel> = f.tunnels.iter().filter(|t| t.enabled).collect();
    if enabled.is_empty() {
        return Err("至少添加并启用一条 frp 连接，否则 frpc 没有可映射的端口".into());
    }
    for t in enabled {
        let name = frp_proxy_name(&t.name);
        validate_frp_tunnel(t, default_port)
            .map_err(|e| format!("连接「{name}」：{e}"))?;
    }
    if let Some(e) = conflict_messages(f, default_port).into_iter().next() {
        return Err(e);
    }
    Ok(())
}

fn toml_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn find_frpc(cfg: &FrpCfg) -> Option<PathBuf> {
    if !cfg.frpc_path.trim().is_empty() {
        let p = PathBuf::from(cfg.frpc_path.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let mut cands = vec![
        crate::config::app_dir().join("frpc.exe"),
        crate::config::app_dir().join("frp").join("frpc.exe"),
        crate::config::data_dir().join("frp").join("frpc.exe"),
    ];
    // `cargo run` / 开发态：exe 在 target/debug 下，真实的内置 frpc 在仓库根目录。
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
        cands.push(PathBuf::from(manifest).join("frp").join("frpc.exe"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join("frp").join("frpc.exe"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            cands.push(dir.join("frpc.exe"));
            cands.push(dir.join("frpc"));
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

/// 按当前 UI 里的路径配置找 frpc（「保存并启动」前展示用）。
pub fn frp_available_with(cfg: &FrpCfg) -> Option<PathBuf> {
    find_frpc(cfg)
}

/// 内置 frpc 的版本说明（优先读 frpc.exe 旁边的 VERSION.txt）。
pub fn frp_version(exe: &std::path::Path) -> String {
    let dir = exe.parent().unwrap_or(std::path::Path::new("."));
    if let Ok(s) = std::fs::read_to_string(dir.join("VERSION.txt")) {
        if let Some(first) = s.lines().next() {
            let v = first.trim();
            if !v.is_empty() {
                return v.to_string();
            }
        }
    }
    "已找到".to_string()
}

/// frp 功能开关：恢复可用。只保留此常量方便后续统一启停。
const FRP_ENABLED: bool = true;

/// 启动 frpc。成功返回 pid。
///
/// 幂等：已经在跑就直接返回现有 pid；两个线程同时点「启动」时只有一个能真正拉起进程。
pub fn start_frp(st: &Arc<AppState>) -> Result<u32, String> {
    if !FRP_ENABLED {
        return Err("frp 内网穿透开发中，暂不支持".into());
    }
    if frp_running(st) {
        let pid = st.tunnel().status().frp_pid.unwrap_or(0);
        let m = st.tunnel();
        let mut g = m.lock();
            g.status.frp_message = if pid > 0 {
            format!("frpc 已在运行（pid {pid}）")
        } else {
            "frpc 已在运行".to_string()
        };
        g.status.updated_ms = now_ms();
        return Ok(pid);
    }
    if FRP_STARTING.swap(true, Ordering::SeqCst) {
        // 另一个线程正在拉起：别立刻报错，等它把子进程挂上去（同一次「保存并启动」
        // 会先 poke 后台线程、再自己调用 start_frp，两边同时到的概率不低）。
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            if frp_running(st) {
                let pid = st.tunnel().status().frp_pid.unwrap_or(0);
                return Ok(pid);
            }
            if !FRP_STARTING.load(Ordering::SeqCst) {
                break;
            }
        }
        return Err("frpc 正在启动中，请稍候…".into());
    }
    let r = start_frp_inner(st);
    FRP_STARTING.store(false, Ordering::SeqCst);
    if let Err(e) = &r {
        let m = st.tunnel();
        let mut g = m.lock();
            g.status.frp_state = "error".into();
        g.status.frp_message = e.clone();
        g.status.frp_pid = None;
        g.frp_auto_tried = true;
        g.status.updated_ms = now_ms();
        drop(g);
        st.log(format!("frp 启动失败：{e}"));
    }
    r
}

fn start_frp_inner(st: &Arc<AppState>) -> Result<u32, String> {
    let cfg = st.cfg();
    let f = &cfg.tunnel.frp;
    validate_frp(f, cfg.port)?;
    if let Some(e) = frp_conflicts(&cfg).into_iter().next() {
        return Err(e);
    }
    let exe = find_frpc(f).ok_or_else(|| {
        "找不到 frpc.exe：内置版本应在程序目录/frp/frpc.exe，也可在上面手选路径".to_string()
    })?;
    let dir = frp_config_path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建 frp 目录失败: {e}"))?;
    let toml = render_frpc_toml(f, cfg.port);
    std::fs::write(frp_config_path(), toml.as_bytes()).map_err(|e| format!("写 frpc.toml 失败: {e}"))?;
    let log = std::fs::File::create(frp_log_path()).map_err(|e| format!("创建 frpc 日志失败: {e}"))?;
    let log2 = log.try_clone().map_err(|e| e.to_string())?;

    let mut cmd = Command::new(&exe);
    cmd.arg("-c").arg(frp_config_path());
    // 凭据不进文件：frpc.toml 里只有 `{{ .Envs.XXX }}`，真实值通过环境变量传给子进程。
    if !f.token.trim().is_empty() {
        cmd.env("HTTPCORE_FRP_TOKEN", f.token.trim());
    }
    if !f.user.trim().is_empty() {
        cmd.env("HTTPCORE_FRP_USER", f.user.trim());
    }
    for (i, t) in f.tunnels.iter().filter(|t| t.enabled).enumerate() {
        if !t.secret_key.trim().is_empty() {
            cmd.env(frp_secret_env(i), t.secret_key.trim());
        }
    }
    for a in f.extra_args.split_whitespace() {
        cmd.arg(a);
    }
    cmd.stdout(Stdio::from(log)).stderr(Stdio::from(log2));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|e| format!("启动 frpc 失败: {e}"))?;
    let pid = child.id();
    FRP_PID.store(pid, Ordering::SeqCst);

    let m = st.tunnel();
    {
        let mut g = m.lock();
        g.frp = Some(child);
        g.frp_auto_tried = true;
        g.status.frp_state = "running".into();
        g.status.frp_pid = Some(pid);
        g.status.frp_message = format!("frpc 已启动（pid {pid}）");
        g.status.updated_ms = now_ms();
    }
    st.log(format!("frp 已启动：{}（pid {pid}）", exe.display()));
    Ok(pid)
}

pub fn stop_frp(st: &Arc<AppState>) {
    FRP_STARTING.store(false, Ordering::SeqCst);
    let m = st.tunnel();
    let mut g = m.lock();
    if let Some(mut child) = g.frp.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    FRP_PID.store(0, Ordering::SeqCst);
    // 手动停止后不要在后台线程里自动拉起
    g.frp_auto_tried = true;
    g.status.frp_state = "stopped".into();
    g.status.frp_pid = None;
    g.status.frp_message = "frpc 已停止".into();
    g.status.updated_ms = now_ms();
    drop(g);
    st.log("frp 已停止");
}

pub fn frp_running(st: &Arc<AppState>) -> bool {
    let m = st.tunnel();
    let mut g = m.lock();
    if let Some(child) = g.frp.as_mut() {
        match child.try_wait() {
            Ok(None) => true,
            Ok(Some(code)) => {
                FRP_PID.store(0, Ordering::SeqCst);
                let log = tail_log(&frp_log_path(), 12);
                g.status.frp_state = "error".into();
                g.status.frp_message = frp_exit_message(code.code().unwrap_or(-1), &log);
                g.status.frp_pid = None;
                g.frp = None;
                false
            }
            Err(e) => {
                FRP_PID.store(0, Ordering::SeqCst);
                g.status.frp_state = "error".into();
                g.status.frp_message = format!("frpc 状态读取失败：{e}");
                g.frp = None;
                false
            }
        }
    } else {
        false
    }
}

/// 进程退出前的兜底：结束仍在运行的 frpc（tray 退出直接 TerminateProcess，
/// 不会执行 Drop，必须靠这里显式清理）。
pub fn kill_global_frp() {
    let pid = FRP_PID.swap(0, Ordering::SeqCst);
    if pid == 0 {
        return;
    }
    // pid 可能已经被系统复用；先确认它仍然是 frpc.exe 再动手。
    let mut q = Command::new("tasklist");
    q.args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        q.creation_flags(CREATE_NO_WINDOW);
    }
    let is_frpc = q
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("frpc"))
        .unwrap_or(false);
    if !is_frpc {
        return;
    }
    let mut c = Command::new("taskkill");
    c.args(["/PID", &pid.to_string(), "/F", "/T"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = c.output();
}

fn tail_log(path: &PathBuf, lines: usize) -> String {
    let Ok(s) = std::fs::read_to_string(path) else { return String::new() };
    let all: Vec<&str> = s.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

/// 把 frpc 最常见的退出原因翻译成能直接照着做的提示。
///
/// frpc 自己的日志很直白（connectex / authorization failed / tls），但对不熟 frp 的
/// 用户来说只是“退出了”；这里按关键字给出下一步，避免每次都去翻整份日志。
fn frp_exit_message(code: i32, log: &str) -> String {
    let l = log.to_ascii_lowercase();
    let hint = if l.contains("actively refused")
        || l.contains("connection refused")
        || l.contains("connectex")
    {
        "节点端口拒绝连接：先核对地址/端口，确认 frps 已启动、云防火墙/安全组已放行；\
         面板没给端口时才用 7000，节点只开 websocket/kcp 时要切换控制协议。"
    } else if l.contains("authorization failed")
        || l.contains("authentication failed")
        || l.contains("invalid token")
    {
        "认证失败：两端 token 不一致，或服务商要求专用客户端。"
    } else if l.contains("tls") || l.contains("handshake") {
        "TLS 握手失败：frps 可能强制 TLS，或节点要求 wss/websocket。"
    } else {
        "看 data/frp/frpc.log 末尾几行排查。"
    };
    format!("frpc 已退出（code {code}）：{hint}")
}

// ---------------------------------------------------------------- 后台线程

/// 启动穿透后台线程（服务端只调用一次）。
pub fn spawn(st: Arc<AppState>) {
    // 旧版本生成的 frpc.toml 里可能是明文 token：启动时先删掉，等真正拉起 frpc 时
    // 再按新模板（凭据走环境变量）重新生成。删文件不影响任何正在运行的东西。
    if frp_config_path().is_file() {
        let _ = std::fs::remove_file(frp_config_path());
    }
    std::thread::Builder::new()
        .name("httpcore-tunnel".into())
        .spawn(move || worker(st))
        .ok();
}

fn worker(st: Arc<AppState>) {
    loop {
        let mut cfg = st.cfg();
        let m = st.tunnel();

        // DDNS 身份签名：服务商 / 域名 / Token / 周期。换掉其中任何一项，
        // 旧的「上次成功」和成功失败计数都不再属于这条记录，必须清空重算，
        // 否则界面会拿着上一条记录的数据去算「多少秒前 / 剩余多少」。
        let ddns_sig = {
            let d = &cfg.tunnel.direct.ddns;
            if d.enabled {
                format!(
                    "{}|{}|{}|{}",
                    d.provider.trim(),
                    d.domain.trim(),
                    d.token.trim(),
                    d.interval_secs
                )
            } else {
                String::new()
            }
        };
        let mut identity_changed = false;
        {
            let mut g = m.lock();
            let active = cfg.tunnel.ddns_on();
            g.status.enabled = cfg.tunnel.enabled;
            g.status.ddns_provider = cfg.tunnel.direct.ddns.provider.clone();
            g.status.ddns_domain = cfg.tunnel.direct.ddns.domain.clone();
            g.status.ddns_active = active;
            if ddns_sig.is_empty() {
                // 关掉 DDNS 只是不显示，不抹掉记录本身。
                g.ddns_sig.clear();
            } else if g.ddns_sig.is_empty() {
                g.ddns_sig = ddns_sig.clone();
            } else if g.ddns_sig != ddns_sig {
                g.ddns_sig = ddns_sig.clone();
                g.status.ddns_updates = 0;
                g.status.ddns_errors = 0;
                g.status.ddns_last_try_ms = 0;
                g.status.ddns_last_ok_ms = 0;
                g.status.ddns_last_ip.clear();
                g.status.message.clear();
                g.status.phase = "idle".into();
                g.kick_ddns = true;
                identity_changed = true;
            }
        }
        if identity_changed {
            // 配置里的「上次成功」也是旧记录的：一并清掉，并立刻刷一次，
            // 用户改完域名/Token 保存后马上能看到真实结果。
            cfg = st.cfg();
            cfg.tunnel.direct.ddns.last_ip.clear();
            cfg.tunnel.direct.ddns.last_ok_ms = 0;
            if cfg.save().is_ok() {
                st.set_cfg(cfg.clone());
                st.log("DDNS 服务商/域名/密钥已变更：旧记录与计数已清空");
            }
        }
        {
            let d = &cfg.tunnel.direct.ddns;
            let active = cfg.tunnel.ddns_on();
            let mut g = m.lock();
            g.status.ddns_last_ip = d.last_ip.clone();
            if active {
                g.status.ddns_last_ok_ms = d.last_ok_ms;
                let interval = d.interval_secs.max(30) as i64;
                g.status.next_force_secs = if d.last_ok_ms <= 0 {
                    0
                } else {
                    let elapsed = (now_ms() - d.last_ok_ms).max(0) / 1000;
                    (interval - elapsed).max(0) as u64
                };
            } else {
                // 没在跑就别算「剩余」：算出来只会是 0，看着像马上要刷新，
                // 实际永远不会动（例如穿透模式是 frp 时）。
                g.status.next_force_secs = 0;
            }
        }

        let t = &cfg.tunnel;

        let mut kick = false;
        {
            let mut g = m.lock();
            if g.kick_ddns || g.kick_ipv6 {
                kick = true;
                g.kick_ddns = false;
                g.kick_ipv6 = false;
            }
        }

        // frpc 进程每轮都回读一次：不管「穿透」总开关有没有开，用户手动点过启动后
        // 状态/退出码/日志都能实时反映出来，不会永远停在「运行中」。
        let frp_now = frp_running(&st);
        if t.frp_on() && !frp_now {
            // 启用后自动拉起一次；异常退出后不自动狂重启，交给用户看日志。
            let auto = {
                let g = m.lock();
                !g.frp_auto_tried
            };
            if auto {
                if let Err(e) = start_frp(&st) {
                    st.log(format!("frp 自动启动失败：{e}"));
                }
            }
        }

        if t.ddns_on() {
            // 上次失败后 30 秒内不重复刷同一个错误（服务商 911/限流时别打爆）
            let stt = m.status();
            let retry_now = stt.ddns_last_try_ms > stt.ddns_last_ok_ms
                && now_ms().saturating_sub(stt.ddns_last_try_ms) >= 30_000;
            if let Err(e) = run_ddns_round(&st, &t.direct.ddns, kick, retry_now) {
                let m = st.tunnel();
                m.set_phase("error", e.clone());
                let mut g = m.lock();
                g.status.ddns_errors += 1;
                g.status.ddns_last_try_ms = now_ms();
                drop(g);
                st.log(format!("DDNS 更新失败：{e}"));
            }
        }

        // frp 日志尾巴：运行中要跟，刚失败退出也要把最后几行留着给用户排查。
        if frp_now {
            let log = tail_log(&frp_log_path(), 12);
            let mut g = m.lock();
            g.status.frp_log = log;
            g.status.updated_ms = now_ms();
        }

        // 睡到下一次轮询；期间被 poke() 唤醒就立刻重来。
        let poll = cfg.tunnel.direct.ddns.poll_ms.clamp(500, 10_000);
        let guard = m.lock();
        if !guard.kick_ddns && !guard.kick_ipv6 {
            let (g, _) = m
                .cv
                .wait_timeout_while(guard, Duration::from_millis(poll), |g| {
                    !g.kick_ddns && !g.kick_ipv6
                })
                .unwrap_or_else(|e| e.into_inner());
            drop(g);
        }
    }
}

fn run_ddns_round(
    st: &Arc<AppState>,
    cfg: &DdnsCfg,
    kick: bool,
    retry_now: bool,
) -> Result<(), String> {
    let m = st.tunnel();
    let mut cands = ipv6::enumerate()?;
    let seen = {
        let g = m.lock();
        g.seen.clone()
    };
    let chosen = ipv6::choose(&cands, &seen, &cfg.last_ip);
    let Some(chosen) = chosen else {
        let mut g = m.lock();
        g.status.candidates = cands;
        g.status.phase = "error".into();
        g.status.message = "没有可用的全球 IPv6（检查路由器是否下发 2000::/3 前缀）".into();
        g.status.updated_ms = now_ms();
        return Err("没有可用的全球 IPv6 地址".into());
    };
    for c in cands.iter_mut() {
        if c.address == chosen.address {
            c.selected = true;
            c.reason = chosen.reason.clone();
        }
    }
    {
        let mut g = m.lock();
        g.status.candidates = cands;
        g.status.ipv6 = chosen.address.clone();
        g.status.phase = "ok".into();
        g.status.message = chosen.reason.clone();
        g.status.updated_ms = now_ms();
        remember(&mut g.seen, &chosen.address);
    }

    let changed = chosen.address != cfg.last_ip;
    let force_due = cfg.last_ok_ms <= 0
        || now_ms().saturating_sub(cfg.last_ok_ms) >= (cfg.interval_secs as i64) * 1000;
    if !changed && !force_due && !kick && !retry_now {
        return Ok(());
    }

    m.set_phase(
        "updating",
        if changed {
            format!("地址变化：{} -> {}，正在更新 DDNS", cfg.last_ip, chosen.address)
        } else {
            "正在强制刷新 DDNS（定时兜底）".to_string()
        },
    );
    let provider = cfg.provider.clone();
    let outcome = crate::ddns::update(cfg, &chosen.address, |msg| st.log(msg.clone()))?;
    let (updates, errors, phase, msg) = {
        let mut g = m.lock();
        g.status.ddns_last_try_ms = now_ms();
        match outcome {
            crate::ddns::Outcome::Updated => {
                g.status.ddns_updates += 1;
                (
                    g.status.ddns_updates,
                    g.status.ddns_errors,
                    "ok",
                    format!("{provider} 已更新为 {}", chosen.address),
                )
            }
            crate::ddns::Outcome::NoChange => (
                g.status.ddns_updates,
                g.status.ddns_errors,
                "ok",
                format!("{provider}：记录已是 {}", chosen.address),
            ),
            other => {
                g.status.ddns_errors += 1;
                (
                    g.status.ddns_updates,
                    g.status.ddns_errors,
                    "warn",
                    format!("{provider}：{}", other.label()),
                )
            }
        }
    };
    {
        let mut g = m.lock();
        g.status.phase = phase.into();
        g.status.message = msg.clone();
        g.status.ddns_updates = updates;
        g.status.ddns_errors = errors;
        g.status.updated_ms = now_ms();
    }

    let ok = !matches!(
        outcome,
        crate::ddns::Outcome::AuthFailed
            | crate::ddns::Outcome::NoHost
            | crate::ddns::Outcome::RateLimited
            | crate::ddns::Outcome::Transient
            | crate::ddns::Outcome::Unknown
    );
    if ok {
        // 把成功结果写回配置：重启后 UI 仍能显示上次成功地址与时间。
        let now = now_ms();
        let mut c = st.cfg();
        c.tunnel.direct.ddns.last_ip = chosen.address.clone();
        c.tunnel.direct.ddns.last_ok_ms = now;
        if c.save().is_ok() {
            st.set_cfg(c);
        }
        {
            let mut g = m.lock();
            g.status.ddns_last_ip = chosen.address.clone();
            g.status.ddns_last_ok_ms = now;
            g.status.next_force_secs = cfg.interval_secs.max(30);
        }
        st.log(format!("DDNS {provider} 更新成功：{}", chosen.address));
    } else {
        st.log(format!("DDNS {provider} 未成功：{}", outcome.label()));
    }
    Ok(())
}

fn remember(seen: &mut Vec<(String, i64)>, addr: &str) {
    if seen.iter().any(|(a, _)| a == addr) {
        return;
    }
    let now = now_ms();
    seen.push((addr.to_string(), now));
    // 只留最近 64 条，避免长期运行无限增长。
    if seen.len() > 64 {
        let over = seen.len() - 64;
        seen.drain(0..over);
    }
}

// ---------------------------------------------------------------- 建议的访问地址

/// 按当前配置生成可在页面点击的远程访问地址。
/// `st_ipv6` 用后台线程已选好的地址，避免 UI 每帧调用一次 Win32 枚举。
pub fn access_urls(cfg: &crate::config::Config, _st_ipv6: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let t = &cfg.tunnel;
    if !t.enabled {
        return out;
    }
    // DDNS 与 frp 分开：各自看自己的开关与配置。frp 只下发映射「本机文件服务」
    // 的那条连接（其他服务/端口属于用户自己的服务，不替它们下发）。
    let d = &t.direct.ddns;
    if d.enabled && !d.domain.is_empty() {
        let host = if d.provider == "duckdns" && !d.domain.contains('.') {
            format!("{}.duckdns.org", d.domain.trim())
        } else {
            d.domain.trim().to_string()
        };
        out.push(("IPv6 DDNS".into(), format!("https://{host}:{}", cfg.port)));
    }
    if t.frp_on() {
        if let Some(tun) = frp_file_tunnel(&t.frp, cfg.port) {
            if let Some(url) = frp_public_url(&t.frp, tun, cfg.port) {
                out.push((format!("frp {}", tun.service_label(cfg.port)), url));
            }
        }
    }
    // 不再展示 IPv6 裸地址：运营商前缀随时会变，复制出去很快就失效；
    // 需要长期入口请用 DDNS 域名。
    out
}

/// 对外公布的远程接入点（`/api/info` 下发，App 据此在离开局域网时回连）。
#[derive(Clone, Debug, Serialize)]
pub struct AccessEndpoint {
    /// ddns | frp（直连 IP 不再下发）
    pub kind: String,
    pub label: String,
    pub url: String,
}

pub fn endpoint_kind(label: &str) -> &'static str {
    if label.starts_with("IPv4") {
        "ipv4"
    } else if label.contains("DDNS") {
        "ddns"
    } else if label.starts_with("IPv6") {
        "ipv6"
    } else if label.starts_with("frp") {
        "frp"
    } else {
        "remote"
    }
}

/// 把 [`access_urls`] 转成带 `kind` 的结构，给 App 做「局域网优先、远程兜底」的候选列表。
///
/// 只下发稳定入口：DDNS 域名 / frp（域名或 TCP）。
/// 直连 IP（IPv4 公网 IP、IPv6 裸地址）会随宽带重拨/前缀变化而失效，不再自动下发；
/// 用户确实需要时可以在手机「连接方式 → 手动」里自己填，不会被 App 自动选中。
pub fn access_endpoints(cfg: &crate::config::Config, st_ipv6: &str) -> Vec<AccessEndpoint> {
    access_urls(cfg, st_ipv6)
        .into_iter()
        .filter_map(|(label, url)| {
            let kind = endpoint_kind(&label).to_string();
            if !is_stable_kind(&kind) {
                return None;
            }
            Some(AccessEndpoint { kind, label, url })
        })
        .collect()
}

/// 稳定线路：不会因为重拨/前缀变化而失效的入口。
pub fn is_stable_kind(kind: &str) -> bool {
    matches!(kind, "ddns" | "frp")
}

/// 写一行到 frpc 日志（调试用，UI 不直接调用）。
#[allow(dead_code)]
pub fn append_frp_log(line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(frp_log_path())
    {
        let _ = writeln!(f, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frpc_toml_tcp_full() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            server_port: 7000,
            token: "a\"b".into(),
            user: "alice".into(),
            protocol: "kcp".into(),
            tls_enable: false,
            tunnels: vec![FrpTunnel {
                name: "my proxy".into(),
                proxy_type: "tcp".into(),
                remote_port: 6000,
                use_encryption: true,
                use_compression: true,
                source_tag: "frp_node_1".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("serverAddr = \"frp.example.com\""));
        assert!(s.contains("serverPort = 7000"));
        assert!(s.contains("loginFailExit = false"));
        assert!(s.contains("user = \"{{ .Envs.HTTPCORE_FRP_USER }}\""));
        assert!(s.contains("auth.token = \"{{ .Envs.HTTPCORE_FRP_TOKEN }}\""));
        assert!(!s.contains("a\\\"b"), "token 明文不能写进 frpc.toml");
        assert!(!s.contains("alice"), "用户标识/用户令牌明文不能写进 frpc.toml");
        assert!(s.contains("transport.protocol = \"kcp\""));
        assert!(s.contains("transport.tls.enable = false"));
        assert!(s.contains("name = \"my-proxy\""), "代理名里的空格要换成连字符");
        assert!(s.contains("type = \"tcp\""));
        assert!(s.contains("localPort = 48620"));
        assert!(s.contains("remotePort = 6000"));
        assert!(s.contains("transport.useEncryption = true"));
        assert!(s.contains("transport.useCompression = true"));
        assert!(s.contains("metadatas.source = \"frp_node_1\""));
    }

    #[test]
    fn frpc_toml_http_domain() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "http".into(),
                custom_domain: "home.example.com, www.example.com".into(),
                subdomain: "home".into(),
                locations: "/, /pic".into(),
                host_header_rewrite: "dev.example.com".into(),
                source_tag: "frp_node_1".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("type = \"http\""));
        assert!(s.contains("customDomains = [\"home.example.com\", \"www.example.com\"]"));
        assert!(s.contains("subdomain = \"home\""));
        assert!(s.contains("locations = [\"/\", \"/pic\"]"));
        assert!(s.contains("hostHeaderRewrite = \"dev.example.com\""));
        assert!(!s.contains("remotePort"), "http 隧道不写远程端口");
    }

    #[test]
    fn frpc_toml_https_skips_http_only_fields() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "https".into(),
                custom_domain: "home.example.com".into(),
                locations: "/".into(),
                host_header_rewrite: "dev.example.com".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("type = \"https\""));
        // https 是 SNI 透传，frpc v0.72.1 不认识 locations/hostHeaderRewrite。
        assert!(!s.contains("locations"));
        assert!(!s.contains("hostHeaderRewrite"));
    }

    #[test]
    fn toml_escape_handles_special_chars() {
        assert_eq!(toml_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        assert_eq!(toml_escape("tab\there"), "tab\\there");
    }

    #[test]
    fn frpc_toml_local_port_and_builtin_domain() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "https".into(),
                local_port: 8080,
                builtin_domain: "builtin.provider.com, shared.example.com".into(),
                custom_domain: "shared.example.com, home.example.com".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("type = \"https\""));
        assert!(s.contains("localPort = 8080"), "本地端口覆盖生效");
        // 内置域名 + 自定义域名合并去重，保持顺序
        assert!(s.contains(
            "customDomains = [\"builtin.provider.com\", \"shared.example.com\", \"home.example.com\"]"
        ));
    }

    #[test]
    fn frpc_toml_udp_uses_remote_port() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "udp".into(),
                local_port: 25565,
                remote_port: 10001,
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("type = \"udp\""));
        assert!(s.contains("localPort = 25565"));
        assert!(s.contains("remotePort = 10001"));
        assert!(!s.contains("customDomains"));
    }

    #[test]
    fn frpc_toml_stcp_and_xtcp_have_secret_key() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "stcp".into(),
                secret_key: "my-secret".into(),
                allow_users: "alice, bob".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("type = \"stcp\""));
        assert!(
            s.contains("secretKey = \"{{ .Envs.HTTPCORE_FRP_SECRET_KEY_0 }}\""),
            "访问密码走环境变量模板"
        );
        assert!(!s.contains("my-secret"), "访问密码明文不能写进 frpc.toml");
        assert!(s.contains("allowUsers = [\"alice\", \"bob\"]"));
        assert!(!s.contains("remotePort"));
        assert!(!s.contains("customDomains"));

        let mut f2 = f.clone();
        f2.tunnels[0].proxy_type = "xtcp".into();
        let s2 = render_frpc_toml(&f2, 48620);
        assert!(s2.contains("type = \"xtcp\""));
    }

    #[test]
    fn frpc_toml_http_source_header() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "http".into(),
                custom_domain: "plain.example.com".into(),
                source_tag: "frp_node_1".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("metadatas.source = \"frp_node_1\""));
        assert!(s.contains("requestHeaders.set.X-Request-Source = \"frp_node_1\""));
    }

    #[test]
    fn frp_public_url_supports_builtin_domain_and_private_types() {
        let f = FrpCfg {
            server_addr: "node.example.com".into(),
            ..Default::default()
        };
        let mut t = FrpTunnel {
            proxy_type: "https".into(),
            builtin_domain: "abc.provider.com".into(),
            ..Default::default()
        };
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("https://abc.provider.com")
        );
        t.custom_domain = "home.example.com".into();
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("https://home.example.com"),
            "自定义域名优先"
        );
        t.proxy_type = "stcp".into();
        assert_eq!(frp_public_url(&f, &t, 48620), None, "stcp 没有公网地址");
        t.proxy_type = "udp".into();
        assert_eq!(frp_public_url(&f, &t, 48620), None, "udp 没有 HTTP 地址");
    }

    #[test]
    fn frpc_toml_without_token_omits_auth() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                proxy_type: "tcp".into(),
                remote_port: 6000,
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(!s.contains("auth.method"), "没 token 时不要硬写 auth 段");
        assert!(!s.contains("auth.token"));
        assert!(s.contains("transport.tls.enable = true"), "默认显式开 TLS");
        assert!(s.contains("remotePort = 6000"));
    }

    #[test]
    fn frpc_toml_random_port_is_omitted() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            tunnels: vec![FrpTunnel {
                name: "  ".into(),
                proxy_type: "tcp".into(),
                remote_port: 0,
                ..Default::default()
            }],
            ..Default::default()
        };
        let s = render_frpc_toml(&f, 48620);
        assert!(s.contains("name = \"httpcore\""), "空代理名回退 httpcore");
        assert!(!s.contains("remotePort"));
    }

    #[test]
    fn frp_public_url_uses_subdomain_host_and_first_domain() {
        let f = FrpCfg {
            server_addr: "node.example.com".into(),
            ..Default::default()
        };
        let mut t = FrpTunnel {
            proxy_type: "https".into(),
            subdomain: "home".into(),
            subdomain_host: "frp.example.com".into(),
            ..Default::default()
        };
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("https://home.frp.example.com")
        );
        t.custom_domain = "a.example.com, b.example.com".into();
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("https://a.example.com")
        );
        t.proxy_type = "tcp".into();
        t.remote_port = 6000;
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("https://node.example.com:6000"),
            "映射文件服务主端口 → HTTPS 地址"
        );
        // 非文件服务不能假装成 HTTPS 入口。
        t.local_port = 25565;
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("node.example.com:6000")
        );
    }

    /// 用户要「添加连接时能勾 HTTPS」：TCP 透传勾上后公网地址按 https:// 展示，
    /// 但这只是展示标记，frpc.toml 里不能出现任何 frp 不认识的字段。
    #[test]
    fn tcp_https_flag_switches_scheme_only_in_display() {
        let f = FrpCfg {
            server_addr: "node.example.com".into(),
            ..Default::default()
        };
        let mut t = FrpTunnel {
            proxy_type: "tcp".into(),
            name: "nas".into(),
            local_port: 5001,
            remote_port: 16001,
            ..Default::default()
        };
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("node.example.com:16001"),
            "没勾 HTTPS 时保持「节点:端口」，不冒充协议"
        );
        t.https = true;
        assert_eq!(
            frp_public_url(&f, &t, 48620).as_deref(),
            Some("https://node.example.com:16001")
        );

        let mut cfg = f.clone();
        cfg.tunnels = vec![t];
        let s = render_frpc_toml(&cfg, 48620);
        assert!(!s.to_lowercase().contains("https ="), "展示标记不能写进 frpc.toml：{s}");
        assert!(s.contains("remotePort = 16001"));
        assert!(s.contains("type = \"tcp\""));
    }

    #[test]
    fn validate_frp_rejects_real_mistakes() {
        let mut f = FrpCfg {
            server_addr: "https://frp.example.com".into(),
            ..Default::default()
        };
        let mut t = FrpTunnel {
            proxy_type: "tcp".into(),
            remote_port: 6000,
            ..Default::default()
        };
        f.tunnels.push(t.clone());
        assert!(validate_frp(&f, 48620)
            .unwrap_err()
            .contains("不要带 https://"));
        f.server_addr = "frp.example.com".into();
        assert!(validate_frp(&f, 48620).is_ok());
        t.remote_port = 0;
        f.tunnels[0] = t.clone();
        assert!(validate_frp(&f, 48620).unwrap_err().contains("远程端口"));
        t.proxy_type = "http".into();
        f.tunnels[0] = t.clone();
        assert!(validate_frp(&f, 48620)
            .unwrap_err()
            .contains("自定义域名"));
        t.custom_domain = "home.example.com".into();
        t.locations = "pic".into();
        f.tunnels[0] = t.clone();
        assert!(validate_frp(&f, 48620)
            .unwrap_err()
            .contains("以 / 开头"));
        t.locations.clear();
        t.custom_domain = "https://home.example.com".into();
        f.tunnels[0] = t.clone();
        assert!(validate_frp(&f, 48620).unwrap_err().contains("只填域名"));
        t.custom_domain = "home.example.com".into();
        t.subdomain = "home.example.com".into();
        f.tunnels[0] = t.clone();
        assert!(validate_frp(&f, 48620)
            .unwrap_err()
            .contains("只填前缀"));
        t.subdomain.clear();
        f.tunnels[0] = t.clone();
        f.protocol = "wss".into();
        f.tls_enable = false;
        assert!(validate_frp(&f, 48620).unwrap_err().contains("wss"));
        // 没有启用的连接 / 重名，都要在启动前拦住。
        f.tls_enable = true;
        f.tunnels[0].enabled = false;
        assert!(validate_frp(&f, 48620).unwrap_err().contains("至少添加"));
        f.tunnels[0].enabled = true;
        let mut dup = f.tunnels[0].clone();
        dup.remote_port = 6001;
        f.tunnels.push(dup);
        assert!(validate_frp(&f, 48620).unwrap_err().contains("重复"));
    }

    /// 用随包 frpc 真正解析一遍生成结果，防止字段名写错（比如 https 写 locations）。
    #[test]
    fn multi_proxy_config_renders_all_enabled_and_skips_disabled() {
        let f = FrpCfg {
            server_addr: "frp.example.com".into(),
            ..Default::default()
        };
        let file = FrpTunnel {
            name: "httpcore".into(),
            remote_port: 10000,
            ..Default::default()
        };
        let game = FrpTunnel {
            name: "minecraft".into(),
            service_name: "我的世界".into(),
            local_port: 25565,
            remote_port: 10001,
            ..Default::default()
        };
        let mut off = FrpTunnel {
            name: "off".into(),
            local_port: 3389,
            remote_port: 10002,
            ..Default::default()
        };
        off.enabled = false;
        let mut f = f;
        f.tunnels = vec![file, game, off];
        let s = render_frpc_toml(&f, 48620);
        assert_eq!(s.matches("[[proxies]]").count(), 2, "停用的连接不写进配置");
        assert!(s.contains("name = \"httpcore\""));
        assert!(s.contains("name = \"minecraft\""));
        assert!(s.contains("localPort = 25565"));
        assert!(!s.contains("name = \"off\""));
        assert_eq!(frp_file_tunnel(&f, 48620).unwrap().name, "httpcore");
        assert!(validate_frp(&f, 48620).is_ok());
        assert_eq!(frp_public_url(&f, &f.tunnels[1], 48620).as_deref(), Some("frp.example.com:10001"));
    }

    #[test]
    fn rendered_config_is_accepted_by_bundled_frpc() {
        if !cfg!(windows) {
            return;
        }
        let exe = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("frp")
            .join("frpc.exe");
        if !exe.is_file() {
            return;
        }
        let common = || FrpCfg {
            server_addr: "frp.example.com".into(),
            server_port: 7000,
            token: "secret".into(),
            user: "alice".into(),
            tls_enable: true,
            ..Default::default()
        };
        let cases = [
            ("tcp", FrpCfg {
                protocol: "websocket".into(),
                tunnels: vec![FrpTunnel {
                    proxy_type: "tcp".into(),
                    remote_port: 6000,
                    use_encryption: true,
                    use_compression: true,
                    ..Default::default()
                }],
                ..common()
            }),
            ("udp", FrpCfg {
                tunnels: vec![FrpTunnel {
                    proxy_type: "udp".into(),
                    local_port: 25565,
                    remote_port: 6001,
                    ..Default::default()
                }],
                ..common()
            }),
            ("http", FrpCfg {
                tunnels: vec![FrpTunnel {
                    proxy_type: "http".into(),
                    builtin_domain: "abc.provider.com".into(),
                    custom_domain: "home.example.com".into(),
                    locations: "/, /pic".into(),
                    host_header_rewrite: "dev.example.com".into(),
                    source_tag: "frp_node_1".into(),
                    ..Default::default()
                }],
                ..common()
            }),
            ("https", FrpCfg {
                tunnels: vec![FrpTunnel {
                    proxy_type: "https".into(),
                    local_port: 48620,
                    builtin_domain: "abc.provider.com".into(),
                    subdomain: "home".into(),
                    use_encryption: true,
                    ..Default::default()
                }],
                ..common()
            }),
            ("stcp", FrpCfg {
                tunnels: vec![FrpTunnel {
                    proxy_type: "stcp".into(),
                    secret_key: "stcp-secret".into(),
                    allow_users: "alice, *".into(),
                    ..Default::default()
                }],
                ..common()
            }),
            ("xtcp", FrpCfg {
                tunnels: vec![FrpTunnel {
                    proxy_type: "xtcp".into(),
                    secret_key: "xtcp-secret".into(),
                    ..Default::default()
                }],
                ..common()
            }),
        ];
        for (i, (name, f)) in cases.iter().enumerate() {
            let toml = render_frpc_toml(f, 48620);
            let path = std::env::temp_dir().join(format!(
                "httpcore-frpc-{}-{i}.toml",
                std::process::id()
            ));
            std::fs::write(&path, toml).unwrap();
            let out = std::process::Command::new(&exe)
                .args(["verify", "-c"])
                .arg(&path)
                .output()
                .unwrap();
            let _ = std::fs::remove_file(&path);
            assert!(
                out.status.success(),
                "{name} 类型 frpc verify 失败：{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    /// 随包的 frps.toml.example / frpc.toml.example 必须能被对应程序直接解析
    /// （文档里的示例不能是假的）。
    #[test]
    fn examples_are_accepted_by_bundled_binaries() {
        if !cfg!(windows) {
            return;
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("frp");
        for (exe_name, sample_name) in [
            ("frps.exe", "frps.toml.example"),
            ("frpc.exe", "frpc.toml.example"),
        ] {
            let exe = root.join(exe_name);
            let sample = root.join(sample_name);
            if !exe.is_file() || !sample.is_file() {
                continue;
            }
            let out = std::process::Command::new(&exe)
                .args(["verify", "-c"])
                .arg(&sample)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{sample_name} 解析失败：{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn frp_exit_message_explains_connection_refused() {
        let m = frp_exit_message(1, "connect to server error: dial tcp 1.2.3.4:7000: connectex: No connection could be made because the target machine actively refused it.");
        assert!(m.contains("拒绝连接"));
        assert!(m.contains("7000"));
        let t = frp_exit_message(1, "authorization failed");
        assert!(t.contains("认证失败"));
        let d = frp_exit_message(1, "some other error");
        assert!(d.contains("frpc.log"));
    }

    #[test]
    fn tcp_custom_domain_is_validated_and_cert_conflicts_are_reported() {
        // tcp 的域名不写进 frpc，但会给这条连接签独立证书，所以格式照样要校验。
        let mut t = FrpTunnel {
            local_port: 8080,
            remote_port: 6000,
            ..Default::default()
        };
        t.custom_domain = "https://home.example.com".into();
        assert!(validate_frp_tunnel(&t, 48620).is_err(), "带 scheme 要拒绝");
        t.custom_domain = "home.example.com".into();
        assert!(validate_frp_tunnel(&t, 48620).is_ok());

        let mut f = FrpCfg {
            server_addr: "frp.example.com".into(),
            ..Default::default()
        };
        let mut a = t.clone();
        a.name = "a".into();
        let mut b = t.clone();
        b.name = "b".into();
        b.local_port = 8081;
        b.remote_port = 6001;
        f.tunnels = vec![a, b];
        assert!(
            conflict_messages(&f, 48620)
                .iter()
                .any(|m| m.contains("只能命中一张证书")),
            "两条连接声明同一域名会抢证书，必须提示"
        );
    }

    #[test]
    fn frp_file_endpoint_is_advertised_when_enabled() {
        // frp 恢复可用：映射本机文件服务的那条连接作为稳定入口下发。
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.tunnel.enabled = true;
        cfg.tunnel.frp.server_addr = "frp.example.com".into();
        cfg.tunnel.frp.tunnels[0].proxy_type = "tcp".into();
        cfg.tunnel.frp.tunnels[0].remote_port = 6000;

        let eps = access_endpoints(&cfg, "");
        assert!(
            eps.iter().any(|e| e.kind == "frp" && e.url == "https://frp.example.com:6000"),
            "frp 文件服务入口应下发：{eps:?}"
        );
    }

    #[test]
    fn access_urls_direct_ipv6() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.tunnel.enabled = true;
        cfg.tunnel.direct.ddns.enabled = true;
        cfg.tunnel.direct.ddns.provider = "duckdns".into();
        cfg.tunnel.direct.ddns.domain = "home".into();
        let urls = access_urls(&cfg, "2408:8000::1");
        assert!(urls.iter().any(|(_, u)| u == "https://home.duckdns.org:48620"));
        assert!(
            !urls.iter().any(|(l, _)| l.contains("IPv6 裸")),
            "IPv6 裸地址会随前缀变化，页面和下发都不再提供"
        );
        assert_eq!(urls.len(), 1);

        let eps = access_endpoints(&cfg, "2408:8000::1");
        assert_eq!(eps.len(), 1, "直连 IP / IPv6 裸地址不再自动下发");
        assert_eq!(eps[0].kind, "ddns");
        assert!(eps.iter().all(|e| !e.url.contains('[')), "下发列表里不允许出现 IPv6 字面量");
    }

    /// v1.42：DDNS 与 frp 彻底分开。frp 开发中不参与入口下发，DDNS 只看
    /// 总开关 + DDNS 开关（旧配置 mode=frp 也不会再把 DDNS 抑制掉）。
    #[test]
    fn ddns_runs_independently_of_legacy_frp_mode() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.tunnel.enabled = true;
        cfg.tunnel.direct.ddns.enabled = true;
        cfg.tunnel.direct.ddns.provider = "duckdns".into();
        cfg.tunnel.direct.ddns.domain = "home".into();
        cfg.tunnel.frp.server_addr = "node.example.com".into();
        cfg.tunnel.frp.tunnels = vec![FrpTunnel {
            name: "httpcore".into(),
            proxy_type: "tcp".into(),
            remote_port: 10000,
            ..Default::default()
        }];
        assert!(cfg.tunnel.ddns_on(), "DDNS 只看自己的开关，不再受 frp 模式影响");

        let urls = access_urls(&cfg, "");
        assert_eq!(urls.len(), 2, "DDNS 与 frp 各自下发：{urls:?}");
        assert!(urls.iter().any(|(_, u)| u == "https://home.duckdns.org:48620"));
        assert!(urls.iter().any(|(_, u)| u == "https://node.example.com:10000"));

        let eps = access_endpoints(&cfg, "");
        assert!(eps.iter().any(|e| e.kind == "ddns"));
        assert!(eps.iter().any(|e| e.kind == "frp"));
    }

    #[test]
    fn frp_conflicts_catch_real_collisions() {
        let mut f = FrpCfg {
            server_addr: "node.example.com".into(),
            ..Default::default()
        };
        let a = FrpTunnel {
            enabled: true,
            proxy_type: "tcp".into(),
            name: "file".into(),
            remote_port: 6000,
            ..Default::default()
        };
        let mut b = FrpTunnel {
            enabled: true,
            proxy_type: "tcp".into(),
            name: "game".into(),
            remote_port: 6000,
            ..Default::default()
        };
        f.tunnels = vec![a.clone(), b.clone()];
        assert!(
            conflict_messages(&f, 48620)
                .iter()
                .any(|m| m.contains("远程端口")),
            "同一 TCP 远程端口必须报冲突"
        );
        assert!(validate_frp(&f, 48620).unwrap_err().contains("远程端口"));

        // 换一个远程端口就不冲突
        b.remote_port = 6001;
        f.tunnels = vec![a.clone(), b.clone()];
        assert!(conflict_messages(&f, 48620).is_empty());

        // 同域名 + 同路由（空 = /）冲突；不同 locations 允许
        let h1 = FrpTunnel {
            enabled: true,
            proxy_type: "http".into(),
            name: "web".into(),
            custom_domain: "home.example.com".into(),
            ..Default::default()
        };
        let mut h2 = FrpTunnel {
            enabled: true,
            proxy_type: "http".into(),
            name: "web2".into(),
            custom_domain: "home.example.com".into(),
            ..Default::default()
        };
        f.tunnels = vec![h1.clone(), h2.clone()];
        assert!(conflict_messages(&f, 48620)
            .iter()
            .any(|m| m.contains("路由")));
        h2.locations = "/api".into();
        f.tunnels = vec![h1.clone(), h2.clone()];
        assert!(
            conflict_messages(&f, 48620).is_empty(),
            "同域名不同路径是合法的"
        );

        // frp 域名和 IPv6 DDNS 域名相同：必须报冲突
        let mut cfg = crate::config::Config::default();
        cfg.tunnel.frp = f.clone();
        cfg.tunnel.frp.tunnels = vec![h1];
        cfg.tunnel.direct.ddns.provider = "cloudflare".into();
        cfg.tunnel.direct.ddns.domain = "home.example.com".into();
        assert!(frp_conflicts(&cfg)
            .iter()
            .any(|m| m.contains("DDNS")), "DDNS 与 frp 同名域名必须报冲突");
    }

}
