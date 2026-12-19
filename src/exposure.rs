//! 入站暴露面体检（配合防火墙接管，只读）。
//!
//! 防火墙接管负责「拦」，这里负责「让你看见拦了什么」：
//!
//! - 枚举本机正在监听的 TCP 端口和进程名，标出哪些属于 HTTPcore 白名单
//!   （主端口 + 手动开放端口），哪些是别的程序在监听；
//! - 读系统防火墙三个配置文件的开关状态（只读，不需要管理员）；
//! - 结果只写内存缓存，UI 每 15 秒读一次，不阻塞界面。
//!
//! 所有系统命令都走 [`crate::win::command`]（CREATE_NO_WINDOW），
//! 不会在桌面闪命令提示符。

use crate::config::Config;
use crate::state::AppState;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// 体检结果（UI 只读）。
#[derive(Clone, Debug, Default, Serialize)]
pub struct ExposureStatus {
    /// HTTPcore 自己白名单里的 TCP 端口（主端口 + 启用中的转发）
    pub allowed_ports: Vec<u16>,
    /// 本机正在监听的 TCP 端口
    pub listening: Vec<ListenPort>,
    /// 不在白名单里的对外监听端口数量（别的程序）
    pub unexpected: usize,
    /// 枚举监听端口失败的原因（netstat 不可用等）
    pub audit_error: String,
    /// 系统防火墙现状（全部关闭 / 部分开启 / 未知）；只用于提示
    pub firewall_state: String,
    /// 最近一次体检时间（毫秒）
    pub checked_ms: i64,
    /// 正在后台体检
    pub pending: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ListenPort {
    pub port: u16,
    /// 监听地址（`0.0.0.0:80` / `[::]:443` / `127.0.0.1:5173`）
    pub addr: String,
    pub pid: u32,
    pub process: String,
    /// 是否在 HTTPcore 白名单里
    pub allowed: bool,
    /// 只绑回环：路由器/公网转发不到，风险低
    pub loopback_only: bool,
}

pub struct ExposureManager {
    status: RwLock<ExposureStatus>,
    refreshing: AtomicBool,
}

impl ExposureManager {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(ExposureStatus::default()),
            refreshing: AtomicBool::new(false),
        }
    }

    pub fn status(&self) -> ExposureStatus {
        self.status
            .read()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    fn set(&self, s: ExposureStatus) {
        *self.status.write().unwrap_or_else(|e| e.into_inner()) = s;
    }
}

/// 当前 HTTPcore 认领的 TCP 端口：**主端口 + 手动「开放端口」+ 启用中的 Nginx 反代端口**。
///
/// - 文件服务主端口由文件服务自己监听，始终在清单里；
/// - Nginx 反代（测试）开启后，它自己监听的外部端口（默认 443）自动并进放行清单；
///   Nginx **不代理文件服务端口**，所以这里只加上 Nginx 自己的外部端口。
///
/// 其他服务的鉴权由服务自己负责，HTTPcore 只负责在防火墙里放行它们要用的端口。
///
/// frp 的本地端口**不在这里**：frpc 是从本机主动连到本地端口（走回环），
/// 不需要入站放行；真正对外的是 frps 的 `remote_port`，不归本机防火墙管。
pub fn allowed_ports(cfg: &Config) -> BTreeSet<u16> {
    let mut ports = BTreeSet::new();
    ports.insert(cfg.port);
    for p in &cfg.local_services.allow_ports {
        if *p > 0 {
            ports.insert(*p);
        }
    }
    if crate::nginx::AVAILABLE && cfg.nginx.enabled && cfg.nginx.port > 0 {
        ports.insert(cfg.nginx.port);
    }
    ports
}

/// 端口占用说明：主端口 + 手动开放端口；重复的端口只列一次。
/// 目前只用于单测/排错，UI 直接展示 [`allowed_ports`]。
#[cfg(test)]
pub fn port_owners(cfg: &Config) -> Vec<(u16, String)> {
    let mut out: Vec<(u16, String)> = Vec::new();
    out.push((cfg.port, "文件服务（HTTPcore）".to_string()));
    for p in &cfg.local_services.allow_ports {
        if *p > 0 && *p != cfg.port && !out.iter().any(|(q, _)| *q == *p) {
            out.push((*p, "手动开放端口".to_string()));
        }
    }
    out
}

fn now_ms() -> i64 {
    crate::state::now_ms()
}

/// 体检一次：枚举监听端口 + 防火墙状态。阻塞几十到几百毫秒，别在 UI 线程调。
pub fn refresh(st: &Arc<AppState>) {
    if st.exposure.refreshing.swap(true, Ordering::SeqCst) {
        return;
    }
    let cfg = st.cfg();
    let allowed = allowed_ports(&cfg);

    let (listening, error) = match listening_tcp() {
        Ok(v) => {
            let names = process_names();
            let mut out: Vec<ListenPort> = v
                .into_iter()
                .map(|(port, addr, pid)| {
                    let process = names
                        .get(&pid)
                        .cloned()
                        .unwrap_or_else(|| format!("pid {pid}"));
                    ListenPort {
                        port,
                        loopback_only: is_loopback_addr(&addr),
                        addr,
                        pid,
                        process,
                        allowed: allowed.contains(&port),
                    }
                })
                .collect();
            out.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| a.addr.cmp(&b.addr)));
            (out, String::new())
        }
        Err(e) => (Vec::new(), e),
    };

    let unexpected = listening
        .iter()
        .filter(|p| !p.allowed && !p.loopback_only)
        .map(|p| p.port)
        .collect::<BTreeSet<_>>()
        .len();
    let fw_state = crate::firewall::profiles_state();

    let prev = st.exposure.status();
    if prev.checked_ms == 0
        || prev.unexpected != unexpected
        || prev.firewall_state != fw_state
    {
        st.log(format!(
            "暴露面体检：白名单 {:?}；未登记对外监听 {} 个；系统防火墙 {}",
            allowed, unexpected, fw_state
        ));
    }
    st.exposure.set(ExposureStatus {
        allowed_ports: allowed.into_iter().collect(),
        listening,
        unexpected,
        audit_error: error,
        firewall_state: fw_state,
        checked_ms: now_ms(),
        pending: false,
    });
    st.exposure.refreshing.store(false, Ordering::SeqCst);
}

/// 把一个监听地址判断成「只绑回环」。
fn is_loopback_addr(addr: &str) -> bool {
    let host = addr.rsplit_once(':').map(|(h, _)| h).unwrap_or(addr);
    host == "127.0.0.1" || host == "[::1]" || host == "::1" || host == "localhost"
}

/// 后台体检循环：15 秒一次，纯读，不改系统设置。
pub fn spawn(st: Arc<AppState>) {
    std::thread::Builder::new()
        .name("httpcore-exposure".into())
        .spawn(move || {
            cleanup_stale_files();
            loop {
                refresh(&st);
                std::thread::sleep(Duration::from_secs(15));
            }
        })
        .ok();
}

/// 删掉 v1.22 生成的接管脚本和标记（v1.24 直接调 netsh，不再需要它们）。
fn cleanup_stale_files() {
    let dir = crate::config::data_dir();
    for name in ["firewall-takeover.ps1"] {
        let p = dir.join(name);
        if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// 数据目录里的接管规则标记（fingerprint + 结果）。
pub fn marker_path() -> PathBuf {
    crate::config::data_dir().join("firewall-takeover.json")
}

// ---------------------------------------------------------------- Windows 查询

#[cfg(windows)]
fn listening_tcp() -> Result<Vec<(u16, String, u32)>, String> {
    let out = crate::win::command("netstat")
        .args(["-ano", "-p", "tcp"])
        .output()
        .map_err(|e| format!("netstat 启动失败：{e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut v = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // 数据行形如：TCP 0.0.0.0:48620 0.0.0.0:0 LISTENING 12345
        if cols.len() < 5 || !cols[0].eq_ignore_ascii_case("TCP") {
            continue;
        }
        if !cols[3].eq_ignore_ascii_case("LISTENING") {
            continue;
        }
        let addr = cols[1];
        let Some(port) = addr
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok())
        else {
            continue;
        };
        let pid = cols[4].parse::<u32>().unwrap_or(0);
        v.push((port, addr.to_string(), pid));
    }
    Ok(v)
}

#[cfg(not(windows))]
fn listening_tcp() -> Result<Vec<(u16, String, u32)>, String> {
    Ok(Vec::new())
}

#[cfg(windows)]
fn process_names() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let Ok(out) = crate::win::command("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .output()
    else {
        return map;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        // "notepad.exe","1234","Console","1","12,345 K"
        let line = line.trim().trim_matches('"');
        let mut fields = line.split("\",\"");
        let Some(name) = fields.next() else { continue };
        let Some(pid) = fields.next() else { continue };
        if let Ok(pid) = pid.trim().parse::<u32>() {
            map.insert(pid, name.to_string());
        }
    }
    map
}

#[cfg(not(windows))]
fn process_names() -> HashMap<u32, String> {
    HashMap::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_ports_includes_main_and_open_ports() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.local_services.allow_ports = vec![80, 8080];
        let p = allowed_ports(&cfg);
        assert!(p.contains(&48620));
        assert!(p.contains(&80));
        assert!(p.contains(&8080));
        assert_eq!(p.len(), 3);
    }

    #[test]
    fn frp_local_ports_are_not_inbound_allowed() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.tunnel.enabled = true;
        cfg.tunnel.frp.tunnels[0].local_port = 25565;
        cfg.tunnel.frp.tunnels[0].remote_port = 25565;
        let p = allowed_ports(&cfg);
        assert_eq!(p.len(), 1, "frp 是出站连接，本地端口不需要入站放行");
        assert!(p.contains(&48620));
        assert!(!p.contains(&25565));
    }

    #[test]
    fn duplicate_open_ports_are_merged() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.local_services.allow_ports = vec![8080, 8080, 48620];
        let p = allowed_ports(&cfg);
        assert_eq!(p.len(), 2, "主端口 + 8080，重复项要合并");
        assert_eq!(port_owners(&cfg).len(), 2);
        assert_eq!(port_owners(&cfg)[1].0, 8080);
    }

    #[test]
    fn nginx_port_is_auto_allowed_only_when_enabled() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.nginx.port = 443;
        assert!(!allowed_ports(&cfg).contains(&443), "未启用 Nginx 时不应放行 443");

        cfg.nginx.enabled = true;
        let p = allowed_ports(&cfg);
        assert!(p.contains(&443), "启用 DDNS 的 Nginx 转发时自动放行外部端口");
        assert!(p.contains(&48620), "文件服务端口仍由文件服务自己管理");
    }

    #[test]
    fn nginx_custom_port_follows_config() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.nginx.enabled = true;
        cfg.nginx.port = 8443;
        let p = allowed_ports(&cfg);
        assert!(p.contains(&8443));
        assert!(!p.contains(&443));
    }

    #[test]
    fn loopback_address_detection() {
        assert!(is_loopback_addr("127.0.0.1:5173"));
        assert!(is_loopback_addr("[::1]:48620"));
        assert!(!is_loopback_addr("0.0.0.0:80"));
        assert!(!is_loopback_addr("[::]:80"));
    }
}