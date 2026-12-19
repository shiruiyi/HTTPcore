//! Windows 防火墙接管（v1.25）。
//!
//! 目标：
//! - 只改**入站**：放行主端口 + 手动开放端口，其余入站 TCP 阻断；
//!   出站始终 `allowoutbound`（Windows 默认，也是这里显式保证的）。frp 是出站连接，不加入站规则。
//! - 不接管出站、不改无关规则；接管前**备份**防火墙状态，取消接管时**恢复**：
//!   原来 Private 是关的就恢复成关——不能把用户关着的防火墙给“接管”成开着的。
//! - v1.27 起发布版清单直接 `requireAdministrator`：启动即管理员，规则在进程内直接执行，
//!   不再有「保存 → 请求授权 → 重启」的中间步骤。调试构建保持 asInvoker，方便测试。
//! - 所有子进程 `CREATE_NO_WINDOW`，不闪黑框；规则状态用 COM 读取，不解析本地化的 netsh 文本。
//!
//! 备份文件：
//! - `data/firewall-backup.json`：三个配置文件的启用状态 / 默认入站 / 默认出站动作；
//! - `data/firewall-backup.wfw`：`netsh advfirewall export` 的完整导出（手动兜底用）。

use crate::config::Config;
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

pub const RULE_ALLOW: &str = "HTTPcore Takeover Allow TCP";
pub const RULE_ALLOW_UDP: &str = "HTTPcore Takeover Allow UDP";
pub const RULE_BLOCK: &str = "HTTPcore Takeover Block TCP";
/// Nginx 反代（测试）的专用入站放行规则：**不依赖防火墙接管**，启用 Nginx 转发
/// 时自动创建/更新，关闭时删除。接管开启时 RULE_ALLOW 里也会带上同一个端口。
pub const RULE_NGINX: &str = "HTTPcore Nginx Allow TCP";
const UDP_PORTS: &str = "48621,5353";
const FINGERPRINT_TAG: &str = "httpcore-firewall-takeover-v4|";

#[derive(Clone, Debug, Default, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct FirewallStatus {
    pub desired: bool,
    pub applied: bool,
    pub effective: bool,
    /// applied | pending | error | off | inactive | unverified
    pub state: String,
    pub message: String,
    pub fingerprint: String,
    pub allow_ports: Vec<u16>,
    pub block_ranges: String,
    pub profiles: String,
    pub current_profile_on: bool,
    pub outbound_allowed: bool,
    pub elevated: bool,
    pub backup_present: bool,
    pub checks: Vec<Check>,
    pub checked_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Marker {
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    applied_ms: i64,
    #[serde(default)]
    allow_ports: String,
    #[serde(default)]
    block_ranges: String,
    #[serde(default)]
    error: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ProfileSnap {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    inbound: i32,
    #[serde(default)]
    outbound: i32,
    /// 接管前「新应用联网通知」是不是关着的（true = 关）。退出接管时按这个还原。
    /// 老备份文件没有这个字段 → false（默认开着），restore 时会被打开，和 Windows 默认一致。
    #[serde(default)]
    notify_off: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Backup {
    #[serde(default)]
    saved_ms: i64,
    #[serde(default)]
    current_profile: i64,
    #[serde(default)]
    profiles: Vec<ProfileSnap>,
}

#[derive(Default)]
struct Live {
    verified_ms: i64,
    rules_ok: bool,
    profiles: String,
    current_on: bool,
    outbound_allowed: bool,
    checks: Vec<Check>,
}

pub struct FirewallManager {
    status: RwLock<FirewallStatus>,
    live: Mutex<Live>,
    last_auto_ms: AtomicI64,
}

impl FirewallManager {
    pub fn new() -> Self {
        Self {
            status: RwLock::new(FirewallStatus::default()),
            live: Mutex::new(Live::default()),
            last_auto_ms: AtomicI64::new(0),
        }
    }

    pub fn status(&self) -> FirewallStatus {
        self.status
            .read()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    fn set(&self, s: FirewallStatus) {
        *self.status.write().unwrap_or_else(|e| e.into_inner()) = s;
    }
}

fn now_ms() -> i64 {
    crate::state::now_ms()
}

fn backup_json_path() -> PathBuf {
    crate::config::data_dir().join("firewall-backup.json")
}

fn backup_wfw_path() -> PathBuf {
    crate::config::data_dir().join("firewall-backup.wfw")
}

fn marker_path() -> PathBuf {
    crate::exposure::marker_path()
}

fn read_backup() -> Option<Backup> {
    std::fs::read_to_string(backup_json_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Backup>(&s).ok())
        .filter(|b| !b.profiles.is_empty())
}

fn read_marker() -> Marker {
    std::fs::read_to_string(marker_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Marker>(&s).ok())
        .unwrap_or_default()
}

fn write_json<T: Serialize>(path: &PathBuf, v: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    std::fs::write(path, s).map_err(|e| format!("写 {} 失败：{e}", path.display()))
}

/// 当前应放行的 TCP 端口：HTTPcore 主端口 + 手动开放端口 + 启用中的 Nginx 反代端口。
///
/// Nginx 转发开启时自动把它的外部端口（默认 443）加进来，所以接管模式下无需
/// 用户再手动填 443；未接管时由 [`sync_nginx_rule`] 单独放行该端口。
/// frp 是**出站**连接（frpc → frps），本机防火墙只负责入站，所以 frp 不需要
/// 额外入站规则；接管后出站仍全部允许，frp 照常工作。
pub fn allowed_ports(cfg: &Config) -> BTreeSet<u16> {
    crate::exposure::allowed_ports(cfg)
}

pub fn block_ranges(allowed: &BTreeSet<u16>) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut start: u32 = 1;
    for &p in allowed {
        let p = p as u32;
        if p < start {
            continue;
        }
        if p > start {
            out.push(if p - 1 == start {
                start.to_string()
            } else {
                format!("{start}-{}", p - 1)
            });
        }
        start = p + 1;
    }
    if start <= 65535 {
        out.push(if start == 65535 {
            start.to_string()
        } else {
            format!("{start}-65535")
        });
    }
    out.join(",")
}

fn allow_list(allowed: &BTreeSet<u16>) -> String {
    allowed
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn fingerprint(cfg: &Config) -> String {
    let allowed = allowed_ports(cfg);
    let mut h = Sha256::new();
    h.update(FINGERPRINT_TAG.as_bytes());
    for p in &allowed {
        h.update(p.to_le_bytes());
    }
    h.update(b"|");
    h.update(if cfg.local_services.takeover { b"1" } else { b"0" });
    hex::encode(&h.finalize()[..16])
}

/// 是否应当接管：只看这个开关（v1.26 起不再和穿透/转发耦合）。
pub fn desired(cfg: &Config) -> bool {
    cfg.local_services.takeover
}

// ---------------------------------------------------------------- 系统命令

fn netsh(args: &[&str]) -> Result<String, String> {
    let out = crate::win::command("netsh")
        .args(args)
        .output()
        .map_err(|e| format!("netsh 启动失败：{e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        return Err(if msg.is_empty() {
            "netsh 执行失败".into()
        } else {
            msg
        });
    }
    Ok(stdout)
}

fn delete_rule(name: &str) {
    let _ = crate::win::command("netsh")
        .args([
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            &format!("name={name}"),
        ])
        .output();
}

/// 删除规则并要求成功（删不存在的规则会返回非 0，这里只用于“必须删掉”的恢复路径）。
fn delete_rule_checked(name: &str) -> Result<(), String> {
    let out = crate::win::command("netsh")
        .args([
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            &format!("name={name}"),
        ])
        .output()
        .map_err(|e| format!("netsh 启动失败：{e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    // 规则本来就不存在 = 目标已达成。
    if text.contains("No rules match") || text.contains("没有与指定标准匹配") {
        Ok(())
    } else {
        Err(text.trim().to_string())
    }
}

fn powershell(script: &str) -> Result<String, String> {
    let out = crate::win::command("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .output()
        .map_err(|e| format!("PowerShell 启动失败：{e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

// ---------------------------------------------------------------- 状态读取（只读，不需要管理员）

#[derive(Clone, Debug, Default)]
struct ProfilesInfo {
    current_profile: i64,
    domain: bool,
    private: bool,
    public: bool,
}

impl ProfilesInfo {
    fn summary(&self) -> String {
        let on = [self.domain, self.private, self.public]
            .iter()
            .filter(|b| **b)
            .count();
        match on {
            0 => "全部关闭".into(),
            3 => "全部开启".into(),
            n => format!("部分开启（{n}/3）"),
        }
    }

    fn current_on(&self) -> bool {
        match self.current_profile {
            1 => self.domain,
            2 => self.private,
            4 => self.public,
            _ => self.domain && self.private && self.public,
        }
    }
}

fn profile_info() -> Option<ProfilesInfo> {
    let script = r#"$p = New-Object -ComObject HNetCfg.FwPolicy2
Write-Output ('P|' + [int]$p.CurrentProfileTypes + '|' + $p.FirewallEnabled(1) + '|' + $p.FirewallEnabled(2) + '|' + $p.FirewallEnabled(4))"#;
    let text = powershell(script).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("P|") {
            let f: Vec<&str> = rest.split('|').collect();
            if f.len() >= 4 {
                return Some(ProfilesInfo {
                    current_profile: f[0].trim().parse().unwrap_or(0),
                    domain: f[1].trim().eq_ignore_ascii_case("true"),
                    private: f[2].trim().eq_ignore_ascii_case("true"),
                    public: f[3].trim().eq_ignore_ascii_case("true"),
                });
            }
        }
    }
    None
}

/// 系统防火墙三个配置文件的开关概况（供 UI/体检展示）。
pub fn profiles_state() -> String {
    profile_info()
        .map(|p| p.summary())
        .unwrap_or_else(|| "未知".into())
}

#[derive(Clone, Debug, Default)]
struct RuleInfo {
    enabled: bool,
    action: String,
    local_port: String,
    outbound: bool,
}

fn rules_snapshot() -> Result<HashMap<String, RuleInfo>, String> {
    let script = r#"$p = New-Object -ComObject HNetCfg.FwPolicy2
$p.Rules | Where-Object { $_.Name -like 'HTTPcore Takeover*' } | ForEach-Object {
  Write-Output ('R|' + $_.Name + '|' + $_.Enabled + '|' + [int]$_.Action + '|' + $_.LocalPorts + '|' + [int]$_.Direction)
}"#;
    let text = powershell(script)?;
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("R|") else {
            continue;
        };
        let f: Vec<&str> = rest.split('|').collect();
        if f.len() < 5 {
            continue;
        }
        map.insert(
            f[0].to_string(),
            RuleInfo {
                enabled: f[1].trim().eq_ignore_ascii_case("true"),
                action: match f[2].trim() {
                    "0" => "block".into(),
                    "1" => "allow".into(),
                    other => other.to_string(),
                },
                local_port: normalize_ports(f[3]),
                // NET_FW_RULE_DIR_IN = 1, OUT = 2
                outbound: f[4].trim() == "2",
            },
        );
    }
    Ok(map)
}

fn normalize_ports(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect::<String>()
}

fn snapshot_profiles() -> Result<Backup, String> {
    let script = r#"$p = New-Object -ComObject HNetCfg.FwPolicy2
$fp = 'HKLM:\SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy'
function NotifyOff([string]$k) {
  $v = Get-ItemProperty -Path (Join-Path $fp $k) -Name DisableNotifications -ErrorAction SilentlyContinue
  if ($null -ne $v) { return [bool]$v.DisableNotifications }
  return $false
}
$o = [ordered]@{
  current = [int]$p.CurrentProfileTypes
  profiles = @(
    [ordered]@{ id = 1; enabled = $p.FirewallEnabled(1); inbound = [int]$p.DefaultInboundAction(1); outbound = [int]$p.DefaultOutboundAction(1); notify_off = (NotifyOff 'DomainProfile') },
    [ordered]@{ id = 2; enabled = $p.FirewallEnabled(2); inbound = [int]$p.DefaultInboundAction(2); outbound = [int]$p.DefaultOutboundAction(2); notify_off = (NotifyOff 'PrivateProfile') },
    [ordered]@{ id = 4; enabled = $p.FirewallEnabled(4); inbound = [int]$p.DefaultInboundAction(4); outbound = [int]$p.DefaultOutboundAction(4); notify_off = (NotifyOff 'PublicProfile') }
  )
}
$o | ConvertTo-Json -Compress -Depth 4"#;
    let text = powershell(script)?;
    let v: serde_json::Value =
        serde_json::from_str(text.trim()).map_err(|e| format!("解析防火墙快照失败：{e}"))?;
    let mut b = Backup {
        saved_ms: now_ms(),
        current_profile: v["current"].as_i64().unwrap_or(0),
        profiles: Vec::new(),
    };
    if let Some(arr) = v["profiles"].as_array() {
        for x in arr {
            b.profiles.push(ProfileSnap {
                id: x["id"].as_i64().unwrap_or(0),
                enabled: x["enabled"].as_bool().unwrap_or(false),
                inbound: x["inbound"].as_i64().unwrap_or(0) as i32,
                outbound: x["outbound"].as_i64().unwrap_or(1) as i32,
                notify_off: x["notify_off"].as_bool().unwrap_or(false),
            });
        }
    }
    if b.profiles.is_empty() {
        return Err("防火墙状态为空".into());
    }
    Ok(b)
}

fn profile_name(id: i64) -> Option<&'static str> {
    match id {
        1 => Some("domainprofile"),
        2 => Some("privateprofile"),
        4 => Some("publicprofile"),
        _ => None,
    }
}

fn action_name(allow_if_one: i32, inbound: bool) -> &'static str {
    if inbound {
        if allow_if_one == 1 {
            "allowinbound"
        } else {
            "blockinbound"
        }
    } else if allow_if_one == 1 {
        "allowoutbound"
    } else {
        "blockoutbound"
    }
}

// ---------------------------------------------------------------- 提权助手执行的操作

fn ensure_backup() -> Result<(), String> {
    // 能读出完整快照就直接复用；老文件损坏/为空时重新备份，避免还原时才发现没备份可用。
    if read_backup().is_some() {
        return Ok(());
    }
    let b = snapshot_profiles()?;
    write_json(&backup_json_path(), &b)?;
    // 完整导出做兜底；失败不阻断接管（JSON 快照已能精确恢复）。
    let p = backup_wfw_path();
    let _ = netsh(&["advfirewall", "export", &p.to_string_lossy()]);
    Ok(())
}

/// 应用接管（**要求已提权**）。失败时写一条错误标记，UI 不会误显示“已生效”。
pub fn op_apply(cfg: &Config) -> Result<String, String> {
    let r = apply_impl(cfg);
    if let Err(e) = &r {
        let _ = write_json(
            &marker_path(),
            &Marker {
                fingerprint: String::new(),
                applied_ms: 0,
                allow_ports: String::new(),
                block_ranges: String::new(),
                error: e.clone(),
            },
        );
    }
    r
}

fn apply_impl(cfg: &Config) -> Result<String, String> {
    if !crate::win::is_elevated() {
        return Err("需要管理员权限".into());
    }
    if !desired(cfg) {
        return op_remove(cfg);
    }
    let allowed = allowed_ports(cfg);
    let allow = allow_list(&allowed);
    let block = block_ranges(&allowed);
    ensure_backup()?;

    for name in [RULE_ALLOW, RULE_ALLOW_UDP, RULE_BLOCK] {
        delete_rule(name);
    }
    netsh(&[
        "advfirewall",
        "firewall",
        "add",
        "rule",
        &format!("name={RULE_ALLOW}"),
        "dir=in",
        "action=allow",
        "protocol=TCP",
        &format!("localport={allow}"),
        "profile=any",
    ])?;
    netsh(&[
        "advfirewall",
        "firewall",
        "add",
        "rule",
        &format!("name={RULE_ALLOW_UDP}"),
        "dir=in",
        "action=allow",
        "protocol=UDP",
        &format!("localport={UDP_PORTS}"),
        "profile=any",
    ])?;
    netsh(&[
        "advfirewall",
        "firewall",
        "add",
        "rule",
        &format!("name={RULE_BLOCK}"),
        "dir=in",
        "action=block",
        "protocol=TCP",
        &format!("localport={block}"),
        "profile=any",
    ])?;
    // 只保证入站阻断/出站放行；真正需要拦截的是当前网络配置文件。
    netsh(&[
        "advfirewall",
        "set",
        "currentprofile",
        "firewallpolicy",
        "blockinbound,allowoutbound",
    ])?;
    let info = profile_info();
    if !info.as_ref().map(|i| i.current_on()).unwrap_or(false) {
        netsh(&["advfirewall", "set", "currentprofile", "state", "on"])?;
    }
    // 不再动「防火墙阻止新应用时通知我」：这是用户自己的系统设置，接管只改
    // 入站规则和当前配置文件策略，不能顺手把通知关掉。
    write_json(
        &marker_path(),
        &Marker {
            fingerprint: fingerprint(cfg),
            applied_ms: now_ms(),
            allow_ports: allow.clone(),
            block_ranges: block.clone(),
            error: String::new(),
        },
    )?;
    Ok(format!(
        "已接管：放行 TCP {allow}（文件服务 + 开放端口 + Nginx 反代）；阻断其余未放行入站 TCP；出站全部允许（frp 不受影响）"
    ))
}

/// 取消接管：删除规则并**恢复接管前的防火墙状态**（原先关着的会重新关掉）。
pub fn op_remove(cfg: &Config) -> Result<String, String> {
    if !crate::win::is_elevated() {
        return Err("需要管理员权限".into());
    }
    let _ = cfg;
    let mut errors: Vec<String> = Vec::new();
    for name in [RULE_ALLOW, RULE_ALLOW_UDP, RULE_BLOCK] {
        if let Err(e) = delete_rule_checked(name) {
            errors.push(format!("删除 {name} 失败：{e}"));
        }
    }
    let mut restored = Vec::new();
    if let Some(b) = read_backup() {
        for p in &b.profiles {
            let Some(name) = profile_name(p.id) else {
                continue;
            };
            let policy = format!(
                "{},{}",
                action_name(p.inbound, true),
                action_name(p.outbound, false)
            );
            if let Err(e) = netsh(&["advfirewall", "set", name, "firewallpolicy", &policy]) {
                errors.push(format!("恢复 {name} 策略失败：{e}"));
            }
            let state = if p.enabled { "on" } else { "off" };
            if let Err(e) = netsh(&["advfirewall", "set", name, "state", state]) {
                errors.push(format!("恢复 {name} 开关失败：{e}"));
            }
            // 「新应用联网通知」按接管前的状态还原（接管期间被强制关掉了）。
            let notify = if p.notify_off { "disable" } else { "enable" };
            if let Err(e) = netsh(&[
                "advfirewall",
                "set",
                name,
                "settings",
                "inboundusernotification",
                notify,
            ]) {
                errors.push(format!("恢复 {name} 联网通知失败：{e}"));
            }
            restored.push(format!("{name}={state}"));
        }
        // 只有全部恢复成功才删备份，失败时保留，用户可重试。
        if errors.is_empty() {
            let _ = std::fs::remove_file(backup_json_path());
            let _ = std::fs::remove_file(backup_wfw_path());
        }
    }
    if errors.is_empty() {
        let _ = std::fs::remove_file(marker_path());
    }
    if !errors.is_empty() {
        return Err(format!("恢复未完成（备份已保留）：{}", errors.join("；")));
    }
    Ok(if restored.is_empty() {
        "已移除接管规则（没有找到接管前备份：只删规则，未改防火墙开关）".into()
    } else {
        format!("已移除接管规则，并恢复接管前状态：{}", restored.join("，"))
    })
}

// ---------------------------------------------------------------- Nginx 专用放行规则

/// 同步 Nginx 反代端口的专用入站放行规则（需要管理员权限）。
///
/// - 启用 Nginx 转发：删除旧规则并新建一条只放行 `cfg.nginx.port`（默认 443）的
///   入站 TCP 规则；即使没有开启「防火墙接管」也能从外网访问；
/// - 关闭 Nginx 转发：删除这条规则。
///
/// 返回空串表示没有需要提示的内容；未提权且需要放行时返回错误（调用方会展示）。
pub fn sync_nginx_rule(st: &Arc<AppState>) -> Result<String, String> {
    let cfg = st.cfg();
    let on = crate::nginx::AVAILABLE && cfg.nginx.enabled;
    if !crate::win::is_elevated() {
        if on {
            return Err("需要管理员权限才能自动放行端口".into());
        }
        return Ok(String::new());
    }
    // 先删旧规则：端口改过时不会留下两条规则，也能避免「规则已存在」报错。
    delete_rule(RULE_NGINX);
    if !on {
        return Ok("已移除 Nginx 转发端口规则".into());
    }
    let port = cfg.nginx.port.max(1);
    netsh(&[
        "advfirewall",
        "firewall",
        "add",
        "rule",
        &format!("name={RULE_NGINX}"),
        "dir=in",
        "action=allow",
        "protocol=TCP",
        &format!("localport={port}"),
        "profile=any",
    ])?;
    Ok(format!("防火墙已自动放行 Nginx 端口 TCP {port}"))
}

// ---------------------------------------------------------------- UI 侧：请求 / 状态刷新

fn run_op(st: &Arc<AppState>, op: &str) {
    if !crate::win::is_elevated() {
        let mut s = st.firewall.status();
        s.state = "error".into();
        s.message = "写防火墙规则需要管理员权限：请点「以管理员身份重启」或从桌面快捷方式打开".into();
        s.elevated = false;
        st.firewall.set(s);
        st.log("防火墙操作失败：当前进程没有管理员权限（调试构建请用管理员终端）");
        return;
    }
    let st2 = st.clone();
    let op = op.to_string();
    std::thread::spawn(move || {
        let cfg = st2.cfg();
        let res = match op.as_str() {
            "apply" => op_apply(&cfg),
            _ => op_remove(&cfg),
        };
        match res {
            Ok(m) => st2.log(format!("防火墙：{m}")),
            Err(e) => st2.log(format!("防火墙操作失败：{e}")),
        }
        verify(&st2);
        refresh(&st2);
    });
    refresh(st);
}

/// UI 调用的「立即应用/恢复」：进程已提权时后台线程执行，未提权则明确报错。
pub fn apply_now(st: &Arc<AppState>) {
    run_op(st, "apply");
}

pub fn remove_now(st: &Arc<AppState>) {
    run_op(st, "remove");
}

/// 当前配置与已应用状态是否不一致（需要（重新）应用）。
pub fn needs_apply(st: &Arc<AppState>) -> bool {
    let cfg = st.cfg();
    if !desired(&cfg) {
        return false;
    }
    let marker = read_marker();
    if marker.fingerprint != fingerprint(&cfg) {
        return true;
    }
    let live = st
        .firewall
        .live
        .lock()
        .map(|g| (g.verified_ms, g.rules_ok))
        .unwrap_or((0, false));
    live.0 > 0 && !live.1
}

/// 已关闭接管但还留着规则（需要恢复）。
pub fn needs_remove(st: &Arc<AppState>) -> bool {
    !desired(&st.cfg()) && !read_marker().fingerprint.is_empty()
}

// ---------------------------------------------------------------- 状态刷新 / 自检

pub fn refresh(st: &Arc<AppState>) {
    let cfg = st.cfg();
    let desired = desired(&cfg);
    let fp = fingerprint(&cfg);
    let allowed = allowed_ports(&cfg);
    let block = block_ranges(&allowed);
    let marker = read_marker();
    let backup_present = backup_json_path().is_file();
    let live = {
        let g = st
            .firewall
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        Live {
            verified_ms: g.verified_ms,
            rules_ok: g.rules_ok,
            profiles: g.profiles.clone(),
            current_on: g.current_on,
            outbound_allowed: g.outbound_allowed,
            checks: g.checks.clone(),
        }
    };
    let elevated = crate::win::is_elevated();

    let mut status = FirewallStatus {
        desired,
        fingerprint: fp.clone(),
        allow_ports: allowed.into_iter().collect(),
        block_ranges: block,
        profiles: live.profiles.clone(),
        current_profile_on: live.current_on,
        outbound_allowed: live.outbound_allowed,
        elevated,
        backup_present,
        checks: live.checks.clone(),
        checked_ms: now_ms(),
        ..Default::default()
    };

    if !desired {
        if marker.fingerprint.is_empty() {
            status.state = "off".into();
            status.message = "未接管防火墙：HTTPcore 只负责自己的端口".into();
            status.applied = true;
        } else {
            status.state = "pending".into();
            status.message = "已关闭接管，但上一轮规则仍在；点「保存并应用」自动清理并恢复".into();
        }
    } else if marker.error.is_empty() && marker.fingerprint == fp && live.verified_ms == 0 {
        // 刚启动/刚重启：规则指纹对得上，先按“已写入”显示，后台马上会复核。
        status.applied = true;
        status.state = "applied".into();
        status.message = "规则已写入，等待后台复核…".into();
    } else if marker.error.is_empty() && marker.fingerprint == fp && live.rules_ok && live.verified_ms > 0 {
        status.applied = true;
        status.effective = live.rules_ok && live.current_on;
        status.state = if status.effective { "applied" } else { "unverified" }.into();
        status.message = if status.effective {
            format!(
                "已接管：放行 TCP {}（文件服务 / 开放端口）；阻断其余未放行入站 TCP；出站全部允许（frp 走本机出站，无需额外规则）；系统防火墙 {}",
                status
                    .allow_ports
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                live.profiles
            )
        } else if !live.current_on {
            "规则已写入，但当前网络配置文件防火墙是关闭的，实际不拦截".into()
        } else {
            "规则已写入，但自检发现规则缺失或被改写；点「保存并应用」".into()
        };
    } else {
        status.state = "pending".into();
        status.message = if elevated {
            "配置已变，点「保存并应用」后立即生效".into()
        } else {
            "当前不是管理员：点「以管理员身份重启」后再保存应用".into()
        };
    }
    st.firewall.set(status);
}

pub fn verify(st: &Arc<AppState>) {
    let cfg = st.cfg();
    let allowed = allowed_ports(&cfg);
    let allow = allow_list(&allowed);
    let block = block_ranges(&allowed);
    let mut checks: Vec<Check> = Vec::new();
    let elevated = crate::win::is_elevated();
    checks.push(Check {
        name: "管理员权限".into(),
        ok: elevated,
        detail: if elevated {
            "已提权，可写规则".into()
        } else {
            "未提权（规则不会写入；请以管理员身份重启）".into()
        },
    });

    let mut rules_ok = true;
    let expect = [
        (RULE_ALLOW, "allow", allow.clone()),
        (RULE_ALLOW_UDP, "allow", normalize_ports(UDP_PORTS)),
        (RULE_BLOCK, "block", normalize_ports(&block)),
    ];
    match rules_snapshot() {
        Ok(rules) => {
            for (name, action, ports) in expect {
                match rules.get(name) {
                    Some(r) => {
                        let action_ok = r.action.eq_ignore_ascii_case(action);
                        let ports_ok = r.local_port == ports;
                        let inbound_only = !r.outbound;
                        let ok = r.enabled && action_ok && ports_ok && inbound_only;
                        rules_ok &= ok;
                        checks.push(Check {
                            name: format!("规则：{name}"),
                            ok,
                            detail: format!(
                                "Enabled={} Action={} LocalPort={}{}",
                                r.enabled,
                                r.action,
                                r.local_port,
                                if ok { String::new() } else { "（与预期不符）".to_string() }
                            ),
                        });
                    }
                    None => {
                        rules_ok = false;
                        checks.push(Check {
                            name: format!("规则：{name}"),
                            ok: false,
                            detail: "规则不存在".into(),
                        });
                    }
                }
            }
        }
        Err(e) => {
            rules_ok = false;
            for (name, _, _) in expect {
                checks.push(Check {
                    name: format!("规则：{name}"),
                    ok: false,
                    detail: format!("查询失败：{e}"),
                });
            }
        }
    }

    let info = profile_info();
    let current_on = info.as_ref().map(|p| p.current_on()).unwrap_or(false);
    let profiles = info
        .as_ref()
        .map(|p| p.summary())
        .unwrap_or_else(|| "未知".into());
    checks.push(Check {
        name: "当前配置文件防火墙".into(),
        ok: current_on,
        detail: if current_on {
            "ON：阻断规则生效".into()
        } else {
            "OFF：规则不生效（应用时会临时开启，取消接管会恢复）".into()
        },
    });
    // 出站动作：接管只放入站，出站必须允许。
    let outbound_allowed = powershell(
        "$p = New-Object -ComObject HNetCfg.FwPolicy2; Write-Output ('O|' + [int]$p.DefaultOutboundAction([int]$p.CurrentProfileTypes))",
    )
    .ok()
    .and_then(|t| {
        t.lines()
            .find_map(|l| l.trim().strip_prefix("O|"))
            .and_then(|v| v.trim().parse::<i32>().ok())
    })
    .map(|v| v == 1)
    .unwrap_or(true);
    checks.push(Check {
        name: "出站策略".into(),
        ok: outbound_allowed,
        detail: if outbound_allowed {
            "allowoutbound（全部允许）".into()
        } else {
            "blockoutbound：接管只改入站，建议手动改回允许".into()
        },
    });

    let failures: Vec<String> = checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| format!("{}：{}", c.name, c.detail))
        .collect();
    if !failures.is_empty() {
        st.log(format!("防火墙自检未通过：{}", failures.join("；")));
    }
    let verified_ms = now_ms();
    {
        let mut g = st
            .firewall
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        g.verified_ms = verified_ms;
        g.rules_ok = rules_ok && current_on;
        g.profiles = profiles;
        g.current_on = current_on;
        g.outbound_allowed = outbound_allowed;
        g.checks = checks;
    }
    refresh(st);
}

// ---------------------------------------------------------------- 后台线程

/// 后台线程：刷新状态；已提权时按配置自动应用/修复。发布版一直提权，所以规则始终有人管。
pub fn spawn(st: Arc<AppState>) {
    std::thread::Builder::new()
        .name("httpcore-firewall".into())
        .spawn(move || {
            let mut last_verify = 0i64;
            loop {
                let cfg = st.cfg();
                let desired = desired(&cfg);
                let marker = read_marker();
                let elevated = crate::win::is_elevated();
                let live = st
                    .firewall
                    .live
                    .lock()
                    .map(|g| (g.verified_ms, g.rules_ok, g.current_on))
                    .unwrap_or((0, false, false));

                if elevated {
                    let need = desired
                        && (marker.fingerprint != fingerprint(&cfg)
                            || (marker.fingerprint == fingerprint(&cfg)
                                && live.0 > 0
                                && !live.1));
                    if need && now_ms() - st.firewall.last_auto_ms.load(Ordering::SeqCst) >= 10_000 {
                        st.firewall.last_auto_ms.store(now_ms(), Ordering::SeqCst);
                        st.log("防火墙自动同步：配置变化或规则缺失");
                        apply_now(&st);
                    }
                    if !desired && !marker.fingerprint.is_empty() {
                        if now_ms() - st.firewall.last_auto_ms.load(Ordering::SeqCst) >= 10_000 {
                            st.firewall.last_auto_ms.store(now_ms(), Ordering::SeqCst);
                            st.log("防火墙自动恢复：接管已关闭");
                            remove_now(&st);
                        }
                    }
                }

                // 规则已写入（或已提权）才复核；没应用时只显示“待应用”，不刷失败日志。
                if (!marker.fingerprint.is_empty() || elevated)
                    && now_ms() - last_verify >= 20_000
                {
                    last_verify = now_ms();
                    verify(&st);
                }
                refresh(&st);
                std::thread::sleep(Duration::from_secs(5));
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complement_skips_allowed_ports() {
        let mut allowed = BTreeSet::new();
        allowed.insert(48620);
        allowed.insert(8080);
        let s = block_ranges(&allowed);
        assert!(s.contains("1-8079"));
        assert!(s.contains("8081-48619"));
        assert!(s.contains("48621-65535"));
        assert!(!s.contains("48620"));
    }

    #[test]
    fn complement_blocks_80_and_443_by_default() {
        let mut allowed = BTreeSet::new();
        allowed.insert(48620);
        let s = block_ranges(&allowed);
        assert!(s.starts_with("1-48619"));
    }

    #[test]
    fn allow_ports_open_the_gap() {
        let mut cfg = crate::config::Config::default();
        cfg.port = 48620;
        cfg.local_services.allow_ports = vec![80];
        let p = allowed_ports(&cfg);
        let s = block_ranges(&p);
        assert!(!s.contains("80") || !s.starts_with("1-79"));
        // 精确检查 80 不在任何阻断区间里
        for part in s.split(',') {
            if let Some((a, b)) = part.split_once('-') {
                let (a, b): (u16, u16) = (a.parse().unwrap(), b.parse().unwrap());
                assert!(!(a <= 80 && 80 <= b), "80 不应被阻断：{s}");
            } else if let Ok(v) = part.parse::<u16>() {
                assert_ne!(v, 80);
            }
        }
    }

    #[test]
    fn desired_is_just_the_takeover_switch() {
        let mut cfg = crate::config::Config::default();
        cfg.local_services.takeover = true;
        cfg.tunnel.enabled = false;
        assert!(desired(&cfg), "v1.26 起不再要求穿透/转发也启用");
        cfg.local_services.takeover = false;
        assert!(!desired(&cfg));
    }

    #[test]
    fn fingerprint_changes_with_ports() {
        let mut cfg = crate::config::Config::default();
        cfg.local_services.takeover = true;
        cfg.tunnel.enabled = true;
        let a = fingerprint(&cfg);
        cfg.local_services.allow_ports = vec![8080];
        let b = fingerprint(&cfg);
        assert_ne!(a, b, "开放端口变化必须换指纹，触发重新应用");
        cfg.local_services.allow_ports = vec![80];
        assert_ne!(b, fingerprint(&cfg));
    }

    #[test]
    fn backup_json_roundtrips_and_legacy_notify_defaults_to_enabled() {
        let raw = r#"{"saved_ms":1,"current_profile":2,"profiles":[
            {"id":1,"enabled":true,"inbound":0,"outbound":1,"notify_off":true},
            {"id":2,"enabled":true,"inbound":1,"outbound":1},
            {"id":4,"enabled":false,"inbound":0,"outbound":0,"notify_off":false}]}"#;
        let b: Backup = serde_json::from_str(raw).unwrap();
        assert_eq!(b.profiles.len(), 3);
        assert_eq!(profile_name(b.profiles[0].id), Some("domainprofile"));
        assert!(b.profiles[0].notify_off, "老备份里关着通知的配置必须保留");
        assert!(!b.profiles[1].notify_off, "缺字段按默认开着处理");
        assert_eq!(action_name(b.profiles[0].inbound, true), "blockinbound");
        assert_eq!(action_name(b.profiles[0].outbound, false), "allowoutbound");
        assert_eq!(action_name(b.profiles[2].outbound, false), "blockoutbound");
        let text = serde_json::to_string_pretty(&b).unwrap();
        let back: Backup = serde_json::from_str(&text).unwrap();
        assert_eq!(back.profiles.len(), 3);
        assert_eq!(back.current_profile, 2);
        assert!(back.profiles[0].notify_off);
    }

    #[test]
    fn frp_tunnel_ports_do_not_change_the_firewall_fingerprint() {
        let mut cfg = crate::config::Config::default();
        let a = fingerprint(&cfg);
        cfg.tunnel.frp.tunnels[0].local_port = 25565;
        cfg.tunnel.frp.tunnels[0].remote_port = 25565;
        let b = fingerprint(&cfg);
        assert_eq!(a, b, "frp 是出站连接，改本地端口不该重写入站规则");
    }
}