//! 免费 DDNS 服务商的更新接口。
//!
//! 只做「把当前 IPv6 写进 AAAA 记录」这一件事，不碰 A 记录。各家的接口
//! 差异很大（返回文本、认证方式、参数名都不同），这里统一成 [`Outcome`]。
//!
//! HTTPS 请求通过系统自带的 `curl.exe`（Windows 10 1803+）发起：这样不用为了
//! 几个 DDNS 请求引一整套 TLS 客户端依赖，也能复用系统根证书与代理设置。
//! 明文 HTTP 只作为「系统没有 curl」时的兜底，且会在 UI 上明确提示。

use crate::config::DdnsCfg;
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Updated,
    NoChange,
    AuthFailed,
    NoHost,
    RateLimited,
    Transient,
    Unknown,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Updated => "已更新",
            Outcome::NoChange => "未变化",
            Outcome::AuthFailed => "认证失败（检查 Token/密码）",
            Outcome::NoHost => "记录不存在（先在服务商面板建好 AAAA 记录）",
            Outcome::RateLimited => "请求太频繁，稍后重试",
            Outcome::Transient => "服务商临时异常，稍后重试",
            Outcome::Unknown => "未知返回",
        }
    }
}

#[derive(Clone)]
pub struct ProviderMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub register: &'static str,
    pub domain_hint: &'static str,
    pub token_hint: &'static str,
    pub need_username: bool,
    pub https_only: bool,
    pub note: &'static str,
}

/// UI 展示顺序也是这里；「免费、常用、有公开 HTTP API」优先。
pub const PROVIDERS: &[ProviderMeta] = &[
    ProviderMeta {
        id: "duckdns",
        name: "DuckDNS",
        register: "https://www.duckdns.org/",
        domain_hint: "子域名（只填 xxx，不用带 .duckdns.org）",
        token_hint: "账号 Token（首页登录后可见）",
        need_username: false,
        https_only: false,
        note: "最省事：一条 URL 就更新 AAAA。免费，无备案；国内解析一般。",
    },
    ProviderMeta {
        id: "dynv6",
        name: "dynv6",
        register: "https://dynv6.com/users/sign_up",
        domain_hint: "完整域名（例如 home.dynv6.net）",
        token_hint: "Zone 的 HTTP Token（/keys 页面生成）",
        need_username: false,
        https_only: false,
        note: "IPv6 支持最完整：免费、支持 AAAA 与前缀；国内解析速度一般。",
    },
    ProviderMeta {
        id: "cloudflare",
        name: "Cloudflare",
        register: "https://dash.cloudflare.com/sign-up",
        domain_hint: "完整记录名（例如 home.example.com，域名要托管在 CF）",
        token_hint: "API Token（权限选 Zone.DNS:Edit）",
        need_username: false,
        https_only: true,
        note: "有自己的域名就选它：免费套餐即可、TTL 60s、全球解析快。",
    },
    ProviderMeta {
        id: "freedns",
        name: "FreeDNS (afraid.org)",
        register: "https://freedns.afraid.org/signup/",
        domain_hint: "不用填（AAAA 记录有独立的更新 hash）",
        token_hint: "AAAA 记录专用更新 hash（v6.sync 那条 URL 里的 /u/<hash>/）",
        need_username: false,
        https_only: false,
        note: "域名池最大；注意 A 与 AAAA 是两条不同 hash，重复更新有 2 分钟缓存。",
    },
    ProviderMeta {
        id: "dynu",
        name: "Dynu FreeDNS",
        register: "https://www.dynu.com/en-US/ControlPanel/CreateAccount",
        domain_hint: "完整主机名（例如 home.dynu.net）",
        token_hint: "IP Update 密码（建议单独设置，可用明文/MD5/SHA256）",
        need_username: true,
        https_only: false,
        note: "永久免费 4 个域名，支持 myipv6；国内一般可用。",
    },
    ProviderMeta {
        id: "noip",
        name: "No-IP",
        register: "https://www.noip.com/sign-up",
        domain_hint: "完整主机名（例如 home.ddns.net）",
        token_hint: "账号密码或 DDNS Key",
        need_username: true,
        https_only: false,
        note: "老牌免费 DDNS；免费账号每月要确认一次，必须用 AAAA 类型主机名。",
    },
];

pub fn provider(id: &str) -> Option<&'static ProviderMeta> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// DDNS 配置对应的**完整域名**：DuckDNS 只填子域名，这里补上 `.duckdns.org`。
/// ACME 证书要签给完整域名，所以两处共用这一个解析。
pub fn full_domain(cfg: &DdnsCfg) -> String {
    // Cloudflare 允许「域名」填 Zone、另填记录名；真正的主机名是记录名。
    let raw = if cfg.provider == "cloudflare" && !cfg.record_name.trim().is_empty() {
        cfg.record_name.trim().trim_end_matches('.').to_string()
    } else {
        cfg.domain.trim().trim_end_matches('.').to_string()
    };
    if raw.is_empty() {
        return String::new();
    }
    if cfg.provider == "duckdns" && !raw.to_ascii_lowercase().ends_with(".duckdns.org") {
        return format!("{raw}.duckdns.org");
    }
    raw
}

/// DuckDNS 更新接口要的是子域名（`home`），不是 `home.duckdns.org`。
pub fn duckdns_sub(domain: &str) -> String {
    domain
        .trim()
        .trim_end_matches('.')
        .trim_end_matches(".duckdns.org")
        .trim_end_matches(".DUCKDNS.ORG")
        .trim_end_matches('.')
        .to_string()
}

/// 这个服务商能不能由程序直接写 TXT（自动 ACME DNS-01）。
pub fn supports_txt_auto(provider: &str) -> bool {
    matches!(provider, "cloudflare" | "duckdns")
}

// ---------------------------------------------------------------- 对外入口

/// 把 IPv6 写进 DDNS。`force=true` 时即使和配置里记录的上次地址相同也发请求。
pub fn update(cfg: &DdnsCfg, ip: &str, log: impl Fn(String)) -> Result<Outcome, String> {
    let meta = provider(&cfg.provider).ok_or_else(|| format!("不支持的服务商：{}", cfg.provider))?;
    if cfg.domain.trim().is_empty() && cfg.provider != "freedns" {
        return Err("还没填域名".into());
    }
    if cfg.token.trim().is_empty() {
        return Err("还没填 Token / 更新密码".into());
    }
    if meta.need_username && cfg.username.trim().is_empty() {
        return Err("这个服务商需要用户名/邮箱".into());
    }
    if !crate::ipv6::is_global_unicast_str(ip) {
        return Err(format!("{ip} 不是可公网路由的全球 IPv6 地址，拒绝写入 DNS"));
    }

    let scheme = if cfg.use_https { "https" } else { "http" };
    let https_ok = has_curl();
    let scheme = if scheme == "https" && !https_ok {
        log("未找到系统 curl.exe，DDNS 请求暂时退回明文 HTTP（建议安装 curl 或更新系统）".into());
        "http"
    } else {
        scheme
    };

    match cfg.provider.as_str() {
        "duckdns" => {
            let sub = cfg
                .domain
                .trim()
                .trim_end_matches(".duckdns.org")
                .trim_end_matches('.');
            let url = format!(
                "{scheme}://www.duckdns.org/update?domains={}&token={}&ipv6={}&verbose=true",
                enc(sub),
                enc(cfg.token.trim()),
                enc(ip)
            );
            let (code, body) = http_get(&url, None, UA)?;
            if code >= 400 {
                return Err(format!("DuckDNS HTTP {code}"));
            }
            if body.lines().next().map(|l| l.trim()) == Some("OK") {
                Ok(Outcome::Updated)
            } else if body.trim().is_empty() || body.starts_with("KO") {
                Err("DuckDNS 返回 KO（检查子域名和 Token）".into())
            } else {
                Ok(Outcome::Updated)
            }
        }
        "dynv6" => {
            let url = format!(
                "{scheme}://dynv6.com/api/update?zone={}&token={}&ipv6={}",
                enc(cfg.domain.trim()),
                enc(cfg.token.trim()),
                enc(ip)
            );
            let (code, body) = http_get(&url, None, UA)?;
            if code == 401 || code == 403 {
                return Ok(Outcome::AuthFailed);
            }
            if code >= 400 {
                return Err(format!("dynv6 HTTP {code}: {}", short(&body)));
            }
            let b = body.to_ascii_lowercase();
            if b.contains("error") || b.contains("fail") {
                Err(format!("dynv6 返回：{}", short(&body)))
            } else if b.contains("nothing") || b.contains("unchanged") {
                Ok(Outcome::NoChange)
            } else {
                Ok(Outcome::Updated)
            }
        }
        "freedns" => {
            // AAAA 记录用的是 v6.sync 的独立 hash；`?ip=` 是官方指南里的参数。
            let token = cfg.token.trim().trim_matches('/');
            let url = format!("{scheme}://v6.sync.afraid.org/u/{token}/?ip={}", enc(ip));
            let (code, body) = http_get(&url, None, UA)?;
            if code >= 400 {
                return Err(format!("FreeDNS HTTP {code}: {}", short(&body)));
            }
            let b = body.to_ascii_lowercase();
            if b.contains("fail") || b.contains("error") || b.contains("invalid") {
                Err(format!("FreeDNS 返回：{}", short(&body)))
            } else if b.contains("updated") {
                Ok(Outcome::Updated)
            } else if b.contains("nochg") || b.contains("no change") {
                Ok(Outcome::NoChange)
            } else {
                Ok(Outcome::Unknown)
            }
        }
        "dynu" => {
            let url = format!(
                "{scheme}://api.dynu.com/nic/update?hostname={}&myip=no&myipv6={}&username={}&password={}",
                enc(cfg.domain.trim()),
                enc(ip),
                enc(cfg.username.trim()),
                enc(cfg.token.trim())
            );
            let (code, body) = http_get(&url, None, UA)?;
            ddns2_outcome(code, &body, "dynu")
        }
        "noip" => {
            let url = format!(
                "{scheme}://dynupdate.no-ip.com/nic/update?hostname={}&myipv6={}",
                enc(cfg.domain.trim()),
                enc(ip)
            );
            let (code, body) = http_get(
                &url,
                Some((cfg.username.trim(), cfg.token.trim())),
                // No-IP 要求带稳定 UA，否则会被限速/封禁。
                "HTTPcore/1.19 (Windows) maintainer@example.com",
            )?;
            ddns2_outcome(code, &body, "noip")
        }
        "cloudflare" => cloudflare_update(cfg, ip),
        other => Err(format!("不支持的服务商：{other}")),
    }
}

fn ddns2_outcome(code: u16, body: &str, who: &str) -> Result<Outcome, String> {
    if code == 401 || code == 403 {
        return Ok(Outcome::AuthFailed);
    }
    let b = body.trim().to_ascii_lowercase();
    if b.starts_with("good") {
        Ok(Outcome::Updated)
    } else if b.starts_with("nochg") {
        Ok(Outcome::NoChange)
    } else if b.starts_with("badauth") {
        Ok(Outcome::AuthFailed)
    } else if b.starts_with("nohost") {
        Ok(Outcome::NoHost)
    } else if b.starts_with("abuse") || b.starts_with("!donator") {
        Err(format!("{who} 拒绝了这次更新：{b}"))
    } else if b.starts_with("911") {
        Ok(Outcome::Transient)
    } else if code >= 400 {
        Err(format!("{who} HTTP {code}: {}", short(body)))
    } else {
        Ok(Outcome::Unknown)
    }
}

// ---------------------------------------------------------------- Cloudflare

fn cloudflare_update(cfg: &DdnsCfg, ip: &str) -> Result<Outcome, String> {
    let token = cfg.token.trim();
    let name = if cfg.record_name.trim().is_empty() {
        cfg.domain.trim()
    } else {
        cfg.record_name.trim()
    };
    if name.is_empty() {
        return Err("没填 Cloudflare 记录名".into());
    }

    // 1) Zone：优先用用户填的 zone_id，否则按域名后缀逐级试。
    let mut zone = cfg.zone_id.trim().to_string();
    if zone.is_empty() {
        for cand in zone_suffixes(name) {
            let url = format!(
                "https://api.cloudflare.com/client/v4/zones?name={}",
                enc(&cand)
            );
            let (code, body) = curl_json("GET", &url, token, None)?;
            if code == 200 {
                if let Ok(v) = serde_json::from_str::<Value>(&body) {
                    if let Some(id) = v["result"][0]["id"].as_str() {
                        zone = id.to_string();
                        break;
                    }
                }
            }
        }
    }
    if zone.is_empty() {
        return Err("找不到 Cloudflare Zone：确认域名已托管在 Cloudflare，或手动填 Zone ID".into());
    }

    // 2) 查 AAAA 记录 id。
    let list = format!(
        "https://api.cloudflare.com/client/v4/zones/{zone}/dns_records?type=AAAA&name={}",
        enc(name)
    );
    let (code, body) = curl_json("GET", &list, token, None)?;
    if code == 401 || code == 403 {
        return Ok(Outcome::AuthFailed);
    }
    if code >= 400 {
        return Err(format!("Cloudflare 查询记录失败 HTTP {code}: {}", short(&body)));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("Cloudflare 返回不是 JSON: {e}"))?;
    if !v["success"].as_bool().unwrap_or(false) {
        return Err(format!("Cloudflare 查询记录失败：{}", short(&body)));
    }
    let records = v["result"].as_array().cloned().unwrap_or_default();
    let existing = records.first().and_then(|r| r["id"].as_str()).map(|s| s.to_string());

    let payload = serde_json::json!({
        "type": "AAAA",
        "name": name,
        "content": ip,
        "ttl": 60,
        // DDNS 必须 DNS only，不能让 Cloudflare 代理走它自己的边缘 IP。
        "proxied": false,
    })
    .to_string();

    let (code, body) = match existing {
        Some(record_id) => {
            let url = format!("https://api.cloudflare.com/client/v4/zones/{zone}/dns_records/{record_id}");
            curl_json("PATCH", &url, token, Some(&payload))?
        }
        None => {
            let url = format!("https://api.cloudflare.com/client/v4/zones/{zone}/dns_records");
            curl_json("POST", &url, token, Some(&payload))?
        }
    };
    if code == 401 || code == 403 {
        return Ok(Outcome::AuthFailed);
    }
    if code == 429 {
        return Ok(Outcome::RateLimited);
    }
    if code >= 400 {
        return Err(format!("Cloudflare 写入失败 HTTP {code}: {}", short(&body)));
    }
    let ok = serde_json::from_str::<Value>(&body)
        .map(|v| v["success"].as_bool().unwrap_or(false))
        .unwrap_or(false);
    if ok {
        Ok(Outcome::Updated)
    } else {
        Err(format!("Cloudflare 写入失败：{}", short(&body)))
    }
}

/// home.a.example.com -> ["home.a.example.com", "a.example.com", "example.com", "com"]
pub fn zone_suffixes(name: &str) -> Vec<String> {
    let mut parts: Vec<&str> = name.split('.').filter(|s| !s.is_empty()).collect();
    let mut out = Vec::new();
    while parts.len() >= 2 {
        out.push(parts.join("."));
        parts.remove(0);
    }
    out
}

// ---------------------------------------------------------------- HTTP

const UA: &str = "HTTPcore/1.19 (Windows; DDNS)";

pub fn has_curl() -> bool {
    if cfg!(windows) {
        let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        if std::path::Path::new(&format!("{sysroot}\\System32\\curl.exe")).is_file() {
            return true;
        }
    }
    which("curl").is_some()
}

fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join(format!("{name}.exe"));
        if p.is_file() {
            return Some(p);
        }
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn curl_exe() -> String {
    if cfg!(windows) {
        let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        let p = format!("{sysroot}\\System32\\curl.exe");
        if std::path::Path::new(&p).is_file() {
            return p;
        }
    }
    "curl".to_string()
}

fn http_get(url: &str, auth: Option<(&str, &str)>, ua: &str) -> Result<(u16, String), String> {
    if url.starts_with("https://") {
        let mut cmd = Command::new(curl_exe());
        cmd.args([
            "-sS",
            "--location",
            "--max-time",
            "15",
            "--connect-timeout",
            "8",
            "-A",
            ua,
            "-w",
            "\n%{http_code}",
        ]);
        if let Some((u, p)) = auth {
            cmd.args(["--user", &format!("{u}:{p}")]);
        }
        cmd.arg(url);
        run_curl(cmd)
    } else {
        http_get_plain(url, auth, ua)
    }
}

fn run_curl(mut cmd: Command) -> Result<(u16, String), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = cmd.output().map_err(|e| format!("启动 curl 失败: {e}"))?;
    let body = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() && body.trim().is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("curl 失败: {}", short(err.trim())));
    }
    let code = match_codes_line(&body);
    Ok((code, strip_code_line(&body)))
}

/// 让 curl 把 HTTP 状态码追加成最后一行。
fn curl_json(method: &str, url: &str, token: &str, body: Option<&str>) -> Result<(u16, String), String> {
    let mut cmd = Command::new(curl_exe());
    cmd.args([
        "-sS",
        "--location",
        "--max-time",
        "20",
        "--connect-timeout",
        "8",
        "-A",
        UA,
        "-X",
        method,
        "-H",
        &format!("Authorization: Bearer {token}"),
        "-H",
        "Content-Type: application/json",
        "-w",
        "\n%{http_code}",
    ]);
    if let Some(b) = body {
        cmd.args(["--data-binary", b]);
    }
    cmd.arg(url);
    run_curl(cmd)
}

fn match_codes_line(body: &str) -> u16 {
    body.trim_end()
        .rsplit('\n')
        .next()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(0)
}

fn strip_code_line(body: &str) -> String {
    match body.trim_end().rfind('\n') {
        Some(i) => body[..i].to_string(),
        None => body.to_string(),
    }
}

/// 极简明文 HTTP/1.1 GET（DDNS 响应都很小；不做 chunked/重定向）。
fn http_get_plain(
    url: &str,
    auth: Option<(&str, &str)>,
    ua: &str,
) -> Result<(u16, String), String> {
    let rest = url.strip_prefix("http://").ok_or("只支持 http/https")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse::<u16>().unwrap_or(80)),
        _ => (hostport, 80u16),
    };
    let addr = format!("{host}:{port}");
    let sock_addr = std::net::ToSocketAddrs::to_socket_addrs(&addr)
        .map_err(|e| format!("解析 {addr} 失败: {e}"))?
        .next()
        .ok_or_else(|| format!("{addr} 没有地址"))?;
    let mut s = std::net::TcpStream::connect_timeout(&sock_addr, Duration::from_secs(8))
        .map_err(|e| format!("连接 {addr} 失败: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(15))).ok();
    s.set_write_timeout(Some(Duration::from_secs(10))).ok();

    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {hostport}\r\nUser-Agent: {ua}\r\nAccept: */*\r\nConnection: close\r\n"
    );
    if let Some((u, p)) = auth {
        let raw = format!("{u}:{p}");
        req.push_str(&format!("Authorization: Basic {}\r\n", base64(raw.as_bytes())));
    }
    req.push_str("\r\n");
    use std::io::Write;
    s.write_all(req.as_bytes()).map_err(|e| format!("发送请求失败: {e}"))?;

    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(|e| format!("读取响应失败: {e}"))?;
    let text = String::from_utf8_lossy(&buf).to_string();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let code = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        dechunk(body)
    } else {
        body.to_string()
    };
    Ok((code, body))
}

fn dechunk(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let line_end = match s[i..].find("\r\n") {
            Some(n) => i + n,
            None => break,
        };
        let size = usize::from_str_radix(s[i..line_end].trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let start = line_end + 2;
        let end = (start + size).min(bytes.len());
        out.extend_from_slice(&bytes[start..end]);
        i = end + 2;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// 查询参数值编码：保留 RFC 3986 unreserved，其余百分号转义。
pub fn enc(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn short(s: &str) -> String {
    let one = s.lines().next().unwrap_or("").trim();
    one.chars().take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlenc() {
        assert_eq!(enc("a b&c/中"), "a%20b%26c%2F%E4%B8%AD");
        assert_eq!(enc("home.dynv6.net"), "home.dynv6.net");
    }

    #[test]
    fn base64_basic() {
        assert_eq!(base64(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn zone_lookup_order() {
        assert_eq!(
            zone_suffixes("home.a.example.com"),
            vec![
                "home.a.example.com",
                "a.example.com",
                "example.com"
            ]
        );
    }

    #[test]
    fn dechunk_basic() {
        assert_eq!(dechunk("5\r\nhello\r\n0\r\n\r\n"), "hello");
    }

    #[test]
    fn acme_domain_and_duckdns_sub() {
        let mut d = DdnsCfg::default();
        d.provider = "duckdns".into();
        d.domain = "home".into();
        assert_eq!(full_domain(&d), "home.duckdns.org");
        d.domain = "home.duckdns.org".into();
        assert_eq!(full_domain(&d), "home.duckdns.org");
        assert_eq!(duckdns_sub("home.duckdns.org"), "home");

        d.provider = "cloudflare".into();
        d.domain = "example.com".into();
        d.record_name = "home.example.com".into();
        assert_eq!(full_domain(&d), "home.example.com");
        d.record_name.clear();
        assert_eq!(full_domain(&d), "example.com");

        assert!(!supports_txt_auto("noip"));
        assert!(supports_txt_auto("cloudflare"));
    }

}
