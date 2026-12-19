use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 运行目录：优先 HTTPCORE_HOME，否则 exe 所在目录（便携式，不写 C 盘）。
pub fn app_dir() -> PathBuf {
    if let Ok(p) = std::env::var("HTTPCORE_HOME") {
        return PathBuf::from(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    app_dir().join("data")
}

pub fn default_share_root() -> PathBuf {
    app_dir().join("share")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub server_id: String,
    pub server_name: String,
    pub port: u16,
    /// 共享根目录（绝对路径）
    pub share_root: String,
    /// 配对码，UI 上展示，可在设置里刷新
    pub pair_code: String,
    /// 开机自启
    #[serde(default)]
    pub autostart: bool,
    /// 开机自启时收进托盘（后台启动）；false = 直接显示窗口（前台启动）
    #[serde(default)]
    pub autostart_hidden: bool,
    /// 视频解码方式：auto / hardware / software
    #[serde(default = "default_video_decoder")]
    pub video_decoder: String,
    /// 是否允许文本编辑
    #[serde(default = "yes")]
    pub allow_edit: bool,
    /// 单次文本读取上限
    #[serde(default = "default_text_max")]
    pub text_max: u64,
    /// 收到文件时弹系统通知
    #[serde(default = "yes")]
    pub notify_upload: bool,
    /// 收到手机发来的消息 / 下发结果（完成/失败/被拒）时弹系统通知。
    /// 只在窗口隐藏进托盘或最小化时弹，窗口可见时用户自己看得到。
    #[serde(default = "yes")]
    pub notify_message: bool,
    /// 安全相关（配对确认、黑名单策略、客户端准入）
    #[serde(default)]
    pub security: SecurityCfg,
    /// 内网穿透（公网直连 / frp）
    #[serde(default)]
    pub tunnel: TunnelCfg,
    /// Nginx 反向代理（测试）：按路径把域名请求转给本机其他服务。
    ///
    /// 只监听 HTTPS（默认 443），证书直接复用文件服务主证书；
    /// **不代理文件服务自己的端口**——文件服务端口仍然由文件服务自己管理。
    #[serde(default)]
    pub nginx: NginxCfg,
    /// 本机其他服务的入站端口白名单 / 防火墙接管（不转发、不反代、不校验身份）
    #[serde(default)]
    pub local_services: LocalServicesCfg,
    /// HTTPS 证书来源
    #[serde(default)]
    pub cert: CertCfg,
    /// 服务端界面密码保护（可选）：开启后每次打开窗口都要先解锁。
    #[serde(default)]
    pub ui_lock: UiLockCfg,
    /// 远程桌面（手机 App 控制这台电脑）。默认开启；真正的准入还要
    /// 每台已配对设备在「设备 → 已配对」里勾选「允许远程控制」。
    #[serde(default)]
    pub remote: RemoteCfg,
    /// 使用条款同意状态（v1.37）：首次启动必须同意，不同意直接退出。
    #[serde(default)]
    pub terms: TermsCfg,
    /// 自动更新开关与镜像（v1.44 起真实检查 GitHub Releases）。
    #[serde(default)]
    pub update: UpdateCfg,
}

// ---------------------------------------------------------------- 证书

/// HTTPS 证书来源。
///
/// - `self_signed`（默认）：首次启动生成并复用一张 ECDSA 自签证书。手机 App 按
///   证书 SHA-256 指纹固定（pinning），公网直连同样安全，只是浏览器会提示不受信任；
///   不需要域名、不需要外部依赖，最省事。
/// - `acme`（可选）：内置 ACME 客户端向 Let's Encrypt 自动申请并续期，浏览器
///   直接信任（不再提示不受信任）。DNS-01 会复用同一页面里配置的 DDNS 服务商
///   （Cloudflare / DuckDNS 可全自动，其余可手动加一条 TXT）；也可以选 HTTP-01。
///   域名还没配好、签发失败或证书过期时自动回退自签证书，绝不裸奔明文 HTTP。
/// - `import`：导入 CA 签发的证书链 + 私钥（例如 acme.sh / certbot 签好的
///   Let's Encrypt 证书），浏览器也能直接信任；保存后热加载，不用重启服务。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CertCfg {
    #[serde(default = "default_cert_mode")]
    pub mode: String,
    /// `data/tls/` 下的文件名（导入模式下使用）
    #[serde(default)]
    pub cert_file: String,
    #[serde(default)]
    pub key_file: String,
    /// 上次导入时间（毫秒），仅用于 UI 展示
    #[serde(default)]
    pub imported_ms: i64,

    // ------------------------------------------------------------ 自动证书
    /// 申请证书用的域名；留空则用 DDNS 配置里的完整域名
    #[serde(default)]
    pub acme_domain: String,
    /// ACME 账户联系邮箱（可空：不填就收不到到期提醒，签发不受影响）
    #[serde(default)]
    pub acme_email: String,
    /// 验证方式：`dns`（自动写 TXT，Cloudflare/DuckDNS 支持）/
    /// `dns_manual`（任意服务商：UI 给出记录，用户自己加）/ `http`（80 端口）
    #[serde(default = "default_acme_challenge")]
    pub acme_challenge: String,
    /// 用 Let's Encrypt 测试环境（不占正式额度，但浏览器不认这张证书）
    #[serde(default)]
    pub acme_staging: bool,
    /// 到期前自动续期（默认开）
    #[serde(default = "yes")]
    pub acme_auto: bool,
    /// 上次签发/续期成功的时间（毫秒）
    #[serde(default)]
    pub acme_last_ms: i64,
    /// 当前证书到期时间（毫秒）
    #[serde(default)]
    pub acme_expire_ms: i64,
    /// 上次失败原因；UI 直接展示，成功后清空
    #[serde(default)]
    pub acme_last_err: String,
    /// frp 连接证书（与上面这张 DDNS/主证书完全分开）。
    ///
    /// frp 出口只服务**本机这条 TLS**，域名/IP 由每条连接自己决定，所以：
    /// - 不复用 DDNS 的自签/导入证书，也不支持 Let's Encrypt（frp 免费域名无法签发）；
    /// - 默认自签，可以手工导入证书 + 私钥；
    /// - 真正的证书按连接落在 [`FrpTunnel::cert`] 里，这里是新连接的默认值。
    #[serde(default)]
    pub frp: FrpCertCfg,
}

/// frp 证书的默认来源（新增连接沿用；也可以一键应用到所有连接）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FrpCertCfg {
    /// self_signed（默认）| import；frp 不支持 acme
    #[serde(default = "default_cert_mode")]
    pub mode: String,
    /// `data/tls/frp/` 下的文件名（导入模式）
    #[serde(default)]
    pub cert_file: String,
    #[serde(default)]
    pub key_file: String,
    /// 上次导入时间（毫秒），仅用于 UI 展示
    #[serde(default)]
    pub imported_ms: i64,
}

impl Default for FrpCertCfg {
    fn default() -> Self {
        Self {
            mode: "self_signed".to_string(),
            cert_file: String::new(),
            key_file: String::new(),
            imported_ms: 0,
        }
    }
}

impl FrpCertCfg {
    /// 规范化：frp 证书只允许自签/导入（**不支持** Let's Encrypt）。
    pub fn normalize_mode(&mut self) {
        self.mode = match self.mode.trim().to_ascii_lowercase().as_str() {
            "import" => "import",
            _ => "self_signed",
        }
        .to_string();
        self.cert_file = file_name_only(&self.cert_file);
        self.key_file = file_name_only(&self.key_file);
        if self.mode == "import" && (self.cert_file.is_empty() || self.key_file.is_empty()) {
            self.mode = "self_signed".to_string();
        }
    }
}

/// 一条 frp 连接自己的证书配置。
///
/// 每条连接一个域名/IP 组合（或至少一个对外入口），共用一张证书会让浏览器/客户端
/// 看到「证书不是签给这个域名」的警告；所以默认每条连接各自自签一张，
/// 域名/IP 变了就按实际值重新生成。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TunnelCertCfg {
    /// self_signed（默认）| import；frp 不支持 acme
    #[serde(default = "default_cert_mode")]
    pub mode: String,
    /// 导入的证书链/私钥**保存**在 `data/tls/frp/<连接 id>/` 下的文件名
    #[serde(default)]
    pub cert_file: String,
    #[serde(default)]
    pub key_file: String,
    /// 上次导入时间（毫秒）
    #[serde(default)]
    pub imported_ms: i64,
}

impl Default for TunnelCertCfg {
    fn default() -> Self {
        Self {
            mode: "self_signed".to_string(),
            cert_file: String::new(),
            key_file: String::new(),
            imported_ms: 0,
        }
    }
}

impl TunnelCertCfg {
    /// 规范化：只允许自签/导入；导入文件名去掉路径只留文件名。
    pub fn normalize(&mut self) {
        self.mode = match self.mode.trim().to_ascii_lowercase().as_str() {
            "import" => "import",
            _ => "self_signed",
        }
        .to_string();
        self.cert_file = file_name_only(&self.cert_file);
        self.key_file = file_name_only(&self.key_file);
        if self.mode == "import" && (self.cert_file.is_empty() || self.key_file.is_empty()) {
            // 导入但没文件 = 回退自签，免得页面上挂个永远加载不出来的证书。
            self.mode = "self_signed".to_string();
        }
    }
}

/// 只保留文件名（不允许用户通过证书文件名跳出 data/tls）。
fn file_name_only(raw: &str) -> String {
    Path::new(raw.trim())
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect()
}

fn default_cert_mode() -> String {
    // 默认自签：不依赖域名/外部服务，开箱即用；需要浏览器信任的用户再自己选
    // 「自动 Let's Encrypt」。
    "self_signed".to_string()
}

fn default_acme_challenge() -> String {
    "dns".to_string()
}

/// 界面密码保护。
///
/// 只保存加盐迭代哈希，不保存明文；`iterations` 让以后可以调高成本而不失效
/// （校验时按记录里的次数算）。忘记密码时可以手动编辑 `data/config.json`
/// 把 `ui_lock.enabled` 改成 false（文件在本机，能改文件的人本来就能读共享目录）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UiLockCfg {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub salt: String,
    #[serde(default)]
    pub hash: String,
    #[serde(default = "default_lock_iters")]
    pub iterations: u32,
}

pub const UI_LOCK_MIN_LEN: usize = 4;
pub const UI_LOCK_MAX_LEN: usize = 128;

fn default_lock_iters() -> u32 {
    60_000
}

impl Default for UiLockCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            salt: String::new(),
            hash: String::new(),
            iterations: default_lock_iters(),
        }
    }
}

impl UiLockCfg {
    /// 设置/修改密码（调用方负责校验长度与两次输入一致）。
    pub fn set_password(&mut self, password: &str) {
        self.salt = uuid::Uuid::new_v4().simple().to_string();
        self.iterations = default_lock_iters();
        self.hash = ui_password_hash(password, &self.salt, self.iterations);
        self.enabled = true;
    }

    pub fn verify(&self, password: &str) -> bool {
        if self.hash.is_empty() || self.salt.is_empty() {
            return false;
        }
        let got = ui_password_hash(password, &self.salt, self.iterations.max(1_000));
        constant_time_eq(got.as_bytes(), self.hash.as_bytes())
    }

    pub fn clear(&mut self) {
        self.enabled = false;
        self.salt.clear();
        self.hash.clear();
        self.iterations = default_lock_iters();
    }
}

/// 迭代 SHA-256 的轻量密码 KDF：不引新依赖，60k 次在 release 下约几十毫秒。
pub fn ui_password_hash(password: &str, salt: &str, iterations: u32) -> String {
    use sha2::{Digest, Sha256};
    let mut d = Sha256::new();
    d.update(salt.as_bytes());
    d.update(b"|");
    d.update(password.as_bytes());
    let mut out = d.finalize();
    for _ in 1..iterations.max(1) {
        let mut d = Sha256::new();
        d.update(out);
        d.update(salt.as_bytes());
        out = d.finalize();
    }
    hex::encode(out)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl Default for CertCfg {
    fn default() -> Self {
        Self {
            mode: default_cert_mode(),
            cert_file: "custom-cert.pem".to_string(),
            key_file: "custom-key.pem".to_string(),
            imported_ms: 0,
            acme_domain: String::new(),
            acme_email: String::new(),
            acme_challenge: default_acme_challenge(),
            acme_staging: false,
            acme_auto: true,
            acme_last_ms: 0,
            acme_expire_ms: 0,
            acme_last_err: String::new(),
            frp: FrpCertCfg::default(),
        }
    }
}

// ---------------------------------------------------------------- 内网穿透

/// 内网穿透总配置。
///
/// - `direct`：公网直连，**只走 IPv6 DDNS**。域名只发布本机 IPv6（AAAA），
///   不需要路由器端口转发；公网 IPv4 直连（CGNAT / 端口转发那一套）v1.23 已移除。
/// - `frp`：自建/公共 frps 服务器，frpc 把本地 HTTPS 端口映射出去。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TunnelCfg {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub direct: DirectCfg,
    #[serde(default)]
    pub frp: FrpCfg,
}

impl Default for TunnelCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            direct: DirectCfg::default(),
            frp: FrpCfg::default(),
        }
    }
}

impl TunnelCfg {
    /// IPv6 DDNS 是否需要跑：只由穿透总开关 + DDNS 开关决定。
    ///
    /// 只由穿透总开关 + DDNS 开关决定。
    pub fn ddns_on(&self) -> bool {
        self.enabled && self.direct.ddns.enabled
    }

    /// frp 是否需要跑：穿透总开关打开、填了 frps 地址，且至少有一条启用的连接。
    pub fn frp_on(&self) -> bool {
        self.enabled
            && !self.frp.server_addr.trim().is_empty()
            && self.frp.tunnels.iter().any(|t| t.enabled)
    }

}

// ---------------------------------------------------------------- 本机服务端口放行

/// Nginx 反向代理配置（测试）。
///
/// 目标场景：DDNS 域名指向本机后，从 `https://域名/路径` 直接访问本机其他服务
/// （例如 `/api` → `http://127.0.0.1:8080`）。限制：
///
/// - 只监听 HTTPS（默认外部端口 443），不接受明文 HTTP；
/// - 证书由文件服务的证书管理（certs 模块）统一负责，这里不保存独立证书；
/// - **不代理文件服务端口**：外部端口和目标端口都不能等于文件服务主端口；
/// - 开启后防火墙自动放行外部端口（默认 443）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NginxCfg {
    /// 是否启用 Nginx 转发
    #[serde(default)]
    pub enabled: bool,
    /// 对外 HTTPS 端口（默认 443；不能与文件服务主端口相同）
    #[serde(default = "default_nginx_port")]
    pub port: u16,
    /// 可选：手动指定 nginx.exe；留空自动查找
    #[serde(default)]
    pub nginx_path: String,
    /// 路径转发规则（只代理启用的规则；文件服务端口禁止作为目标）
    #[serde(default)]
    pub rules: Vec<NginxRule>,
}

fn default_nginx_port() -> u16 {
    443
}

impl Default for NginxCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            port: default_nginx_port(),
            nginx_path: String::new(),
            rules: Vec::new(),
        }
    }
}

/// 一条 Nginx 路径转发规则：`/api` → `http://127.0.0.1:8080`。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NginxRule {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 展示名称（只用于界面，不写进 nginx.conf）
    #[serde(default)]
    pub name: String,
    /// 路径前缀（必须以 `/` 开头，例如 `/api`）
    #[serde(default)]
    pub path: String,
    /// 目标主机（默认 127.0.0.1；不要带 http:// 和端口）
    #[serde(default = "default_nginx_target_host")]
    pub target_host: String,
    /// 目标端口
    #[serde(default)]
    pub target_port: u16,
    /// 转发时去掉路径前缀：`/api/x` → 后端 `/x`
    #[serde(default)]
    pub strip_prefix: bool,
}

fn default_nginx_target_host() -> String {
    "127.0.0.1".to_string()
}

impl Default for NginxRule {
    fn default() -> Self {
        Self {
            enabled: true,
            name: String::new(),
            path: String::new(),
            target_host: default_nginx_target_host(),
            target_port: 0,
            strip_prefix: false,
        }
    }
}

impl NginxRule {
    /// 读盘/保存后的字段规范化（不做端口冲突/必填校验，交给 `nginx::validate_config`）。
    pub fn normalize(&mut self) {
        self.name = self.name.trim().chars().take(40).collect();
        let mut path = self.path.trim().to_string();
        if path.is_empty() {
            path = "/".to_string();
        } else if !path.starts_with('/') {
            path.insert(0, '/');
        }
        while path.len() > 1 && path.ends_with('/') {
            path.pop();
        }
        self.path = path;
        self.target_host = self.target_host.trim().to_string();
        if self.target_host.is_empty() {
            self.target_host = default_nginx_target_host();
        }
    }
}

/// 本机服务的「入口」配置：HTTPcore 只负责**端口放行**，不再做任何反代/鉴权。
///
/// v1.26 取消内置 TCP 转发后只剩两件事：**接管防火墙** + **开放端口**。
/// v1.28 补丁进一步去掉「自定义服务」：不再由本进程监听端口、不做 HTTP 反代、
/// 不保存访问密钥。需要认证的服务（游戏 / 远程桌面 / NAS / 面板…）必须在
/// 它自己的后端配置登录/密钥；HTTPcore 只把它们要用的端口写进防火墙放行清单。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocalServicesCfg {
    /// 接管 Windows 防火墙（默认开启）。
    #[serde(default = "yes")]
    pub takeover: bool,
    /// 开放端口：接管时放行的入站 TCP 端口（不转发、不监听），主端口总会放行。
    #[serde(default)]
    pub allow_ports: Vec<u16>,
    /// 文件服务只认客户端：关闭浏览器入口（`/` 返回 403），
    /// 需要 JSON 的 `/api/info` 和配对接口仍然保留。
    #[serde(default = "yes")]
    pub block_browser: bool,
}

impl Default for LocalServicesCfg {
    fn default() -> Self {
        Self {
            takeover: true,
            allow_ports: Vec::new(),
            block_browser: true,
        }
    }
}

/// 公网直连配置：v1.23 起只剩 IPv6 DDNS。
///
/// 旧的 `kind/external_port/public_ip/detect_ipv4/port_forward_ack` 字段已经删除：
/// 反序列化时未知字段会被忽略，老配置里残留的公网 IPv4 设置不会再起作用。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct DirectCfg {
    #[serde(default)]
    pub ddns: DdnsCfg,
}

/// 动态域名（DDNS）配置。
///
/// 只支持「免费、常用、有公开 HTTP API」的服务商；每家字段含义不同，
/// UI 会随 provider 显示不同的填写提示和注册链接。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DdnsCfg {
    #[serde(default)]
    pub enabled: bool,
    /// duckdns | dynv6 | freedns | dynu | noip | cloudflare
    #[serde(default = "default_ddns_provider")]
    pub provider: String,
    /// 要更新的域名。DuckDNS 填子域名（xxx，不含 .duckdns.org）；
    /// dynv6/Cloudflare 填完整域名；FreeDNS 这项不用填。
    #[serde(default)]
    pub domain: String,
    /// Token / 更新密码 / 更新哈希（各家叫法不同）
    #[serde(default)]
    pub token: String,
    /// dynu / No-IP 的用户名
    #[serde(default)]
    pub username: String,
    /// Cloudflare Zone ID（可选：填了可以少查一次 zone）
    #[serde(default)]
    pub zone_id: String,
    /// Cloudflare 记录名（留空则用 domain）
    #[serde(default)]
    pub record_name: String,
    /// 强制更新周期（秒）：即使地址没变也重发一次，兜底外部丢失记录
    #[serde(default = "default_ddns_interval")]
    pub interval_secs: u64,
    /// 本地 IPv6 轮询周期（毫秒）：地址一变就立刻推送，不等定时任务
    #[serde(default = "default_ddns_poll")]
    pub poll_ms: u64,
    /// 更新请求是否走 HTTPS（默认开；Token/密码放在明文 URL 里等于裸奔）
    #[serde(default = "yes")]
    pub use_https: bool,
    /// 上次成功推送的地址（重启后 UI 仍能显示）
    #[serde(default)]
    pub last_ip: String,
    /// 上次成功时间（毫秒）
    #[serde(default)]
    pub last_ok_ms: i64,
}

fn default_ddns_provider() -> String {
    "duckdns".to_string()
}

fn default_ddns_interval() -> u64 {
    300
}

fn default_ddns_poll() -> u64 {
    2000
}

impl Default for DdnsCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: default_ddns_provider(),
            domain: String::new(),
            token: String::new(),
            username: String::new(),
            zone_id: String::new(),
            record_name: String::new(),
            interval_secs: default_ddns_interval(),
            poll_ms: default_ddns_poll(),
            use_https: true,
            last_ip: String::new(),
            last_ok_ms: 0,
        }
    }
}

/// frp 客户端配置。frpc 已随包内置（`frp/frpc.exe`，也可手选或填空自动找）；程序负责生成配置、
/// 启动/停止进程并展示日志。
///
/// 这里只保存**连接 frps 的共同参数**；具体映射哪些端口在 [`FrpCfg::tunnels`] 里，
/// **一个隧道对应一个本地服务**。HTTPcore 不代理这些服务的流量，也不负责鉴权：
/// 需要密码/密钥的服务必须由服务自己的后端校验。
///
/// 字段对应 frp v0.72.1 的 TOML 配置（见 `docs/FRP.md`）。服务商面板里的「访问密钥 /
/// Token / 用户令牌」通常填 [`FrpCfg::token`]；个别服务商要求放在 [`FrpCfg::user`]，
/// 也有服务商根本不需要 token，留空即可。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FrpCfg {
    /// frps 地址（域名或 IP，不要带 `https://` 和端口）
    #[serde(default)]
    pub server_addr: String,
    /// frps 控制端口，对应 frps.toml 的 bindPort；多数服务商是 7000
    #[serde(default = "default_frp_server_port")]
    pub server_port: u16,
    /// frps 的 `auth.token`；服务商常叫「访问密钥 / Token / 用户令牌」。
    /// 服务端没启用 token（公共 frps / 用 user 认证）时留空，生成的配置不会写 auth 段。
    #[serde(default)]
    pub token: String,
    /// 可选：frpc 的 `user`，frps 会把代理名改成 `{user}.{proxy_name}`；
    /// 部分服务商把用户令牌放这里（例如 LoCyanFrp 的 `user = 用户Token`）。
    #[serde(default)]
    pub user: String,
    /// 控制连接协议：tcp | kcp | quic | websocket | wss
    #[serde(default = "default_frp_protocol")]
    pub protocol: String,
    /// 控制连接是否启用 TLS（frp v0.50+ 默认启用）
    #[serde(default = "yes")]
    pub tls_enable: bool,
    /// 多条 frp 连接。每条映射一个本地端口/服务，可分别启停。
    #[serde(default)]
    pub tunnels: Vec<FrpTunnel>,
    /// frpc.exe 路径（留空自动找 data/frp/frpc.exe、PATH）
    #[serde(default)]
    pub frpc_path: String,
    /// 追加参数（原样拼在命令行末尾）
    #[serde(default)]
    pub extra_args: String,

}

/// 一条 frp 连接：一个本地端口 ↔ 一个公网入口。
///
/// `service_name` 是**用户自定义的展示名称**（例如「我的世界」「NAS 面板」），
/// 只在 HTTPcore 界面显示，不参与鉴权，也不写进 frpc.toml。映射 HTTPcore 主端口时，
/// 服务页固定显示「本机文件服务」，避免用户把它改名成别的服务。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FrpTunnel {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 稳定 id（配置迁移/重新保存都不会变）：证书、UI 状态按它索引，
    /// 用户改「隧道名称」不会把已经导入的证书弄丢。
    #[serde(default)]
    pub id: String,
    /// 是否就是映射「本机文件服务」的那条固定连接。
    ///
    /// 这条连接由程序托管：服务名称固定为「本机文件服务」、类型固定 tcp、
    /// 本地端口永远跟随 HTTPcore 主端口（用户改了主端口也会自动跟过来），
    /// 不允许删除、不允许改成别的类型/端口。其他连接都是用户自定义。
    #[serde(default)]
    pub file_service: bool,
    /// 这条连接自己的证书（每条连接一张，互不共用）
    #[serde(default)]
    pub cert: TunnelCertCfg,
    /// frps 上唯一的代理名；留空按 httpcore 处理
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// 自定义服务名称；只用于界面展示。非文件服务建议填，空则显示「未命名服务」。
    #[serde(default, alias = "category")]
    pub service_name: String,
    /// tcp | udp | http | https | stcp | xtcp
    #[serde(default = "default_frp_proxy_type")]
    pub proxy_type: String,
    /// 本地服务地址（默认 127.0.0.1）
    #[serde(default = "default_frp_local_host")]
    pub local_host: String,
    /// 本地端口；0 = 跟随 HTTPcore 主端口（本机文件服务）
    #[serde(default)]
    pub local_port: u16,
    /// tcp/udp 的远程端口（frps 上对外开放的端口）
    #[serde(default)]
    pub remote_port: u16,
    /// TCP 透传连接按 HTTPS 入口展示（本地服务自己是 HTTPS 站点时勾选）。
    ///
    /// frp 对 tcp 只做端口透传，TLS 由后端服务终止；这个开关只影响界面上
    /// 公网地址的协议与提示，**不写进 frpc.toml**。http/https 类型本身
    /// 就带 TLS 语义，不读这个字段。
    #[serde(default)]
    pub https: bool,
    /// http/https 的内置域名（服务商分配、系统已解析的域名；与自定义域名可同时存在）
    #[serde(default)]
    pub builtin_domain: String,
    /// http/https 的自定义域名（多个用英文逗号分隔）
    #[serde(default)]
    pub custom_domain: String,
    /// http/https 的子域名前缀（与自定义域名二选一）
    #[serde(default)]
    pub subdomain: String,
    /// 子域后缀，仅用于拼展示地址（留空用 server_addr）。
    /// 必须与服务端 frps.toml 的 `subDomainHost` 一致，否则拼出来的地址不对。
    #[serde(default)]
    pub subdomain_host: String,
    /// 代理数据加密（`transport.useEncryption`）
    #[serde(default)]
    pub use_encryption: bool,
    /// 代理数据压缩（`transport.useCompression`）
    #[serde(default)]
    pub use_compression: bool,
    /// http 专用：URL 路由，多个用英文逗号分隔（每项以 `/` 开头）
    #[serde(default)]
    pub locations: String,
    /// http 专用：Host 重写（https 透传改不了 Host）
    #[serde(default)]
    pub host_header_rewrite: String,
    /// 可选：写入 `metadatas.source`，给服务端插件区分请求来源；普通自建 frps 不用填
    #[serde(default)]
    pub source_tag: String,
    /// stcp/xtcp 的访问密码（frp 的 `secretKey`），访客必须填相同值
    #[serde(default)]
    pub secret_key: String,
    /// stcp/xtcp 允许访问的 visitor 用户名，逗号分隔；留空 = 同一 user 下可访问
    #[serde(default)]
    pub allow_users: String,
}

impl FrpTunnel {
    /// 本地实际端口：0 表示跟 HTTPcore 主端口走。
    pub fn effective_local_port(&self, default_port: u16) -> u16 {
        if self.file_service || self.local_port == 0 {
            default_port
        } else {
            self.local_port
        }
    }

    /// 是否映射的是 HTTPcore 自己的文件服务。
    ///
    /// 以 [`Self::file_service`] 标记为准（迁移/保存时保证有且只有一条），
    /// 不再靠「端口恰好等于主端口」猜：用户完全可能把别的服务也放到同一端口
    /// （虽然会冲突），靠端口猜会让界面把那条连接锁死，反而解释不清。
    pub fn is_file_service(&self, default_port: u16) -> bool {
        // 固定标记优先；老配置/新建代码里「本地端口 = 主端口」也视为文件服务——
        // 同一个本地端口再挂第二条连接本来就会在 frps 上互相顶掉。
        self.file_service
            || (default_port > 0 && (self.local_port == 0 || self.local_port == default_port))
    }

    /// 读盘后的字段规范化（不做端口冲突/必填校验，那些在保存和启动前做）。
    ///
    /// **文件服务连接在这里被钉死**：类型 tcp、本地端口 0（= 跟随主端口）、
    /// 回环地址、服务名称留空（界面固定显示「本机文件服务」）。
    pub fn normalize(&mut self) {
        if self.id.trim().is_empty() {
            self.id = new_tunnel_id();
        }
        self.name = self.name.trim().to_string();
        // 自定义名称：去掉首尾空白并限长，避免配置里塞进一屏字。
        self.service_name = self.service_name.trim().chars().take(40).collect();
        self.proxy_type = match self.proxy_type.trim().to_ascii_lowercase().as_str() {
            "udp" => "udp",
            "http" => "http",
            "https" => "https",
            "stcp" => "stcp",
            "xtcp" => "xtcp",
            _ => "tcp",
        }
        .to_string();
        self.local_host = self.local_host.trim().to_string();
        if self.local_host.is_empty() {
            self.local_host = default_frp_local_host();
        }
        self.builtin_domain = self.builtin_domain.trim().to_string();
        self.custom_domain = self.custom_domain.trim().to_string();
        self.subdomain = self.subdomain.trim().to_string();
        self.subdomain_host = self.subdomain_host.trim().trim_start_matches('.').to_string();
        self.locations = self.locations.trim().to_string();
        self.host_header_rewrite = self.host_header_rewrite.trim().to_string();
        self.source_tag = self.source_tag.trim().to_string();
        self.secret_key = self.secret_key.trim().to_string();
        self.allow_users = self.allow_users.trim().to_string();
        self.cert.normalize();
        if self.file_service {
            // 文件服务连接：三个字段钉死，用户改不了（UI 也置灰）。
            self.proxy_type = "tcp".to_string();
            self.local_port = 0; // 0 = 永远等于 HTTPcore 当前主端口
            self.local_host = default_frp_local_host();
            self.service_name.clear();
        }
    }

    /// 构造那条固定的「本机文件服务」连接（只用于迁移/修复，不用于新增）。
    pub fn new_file_service() -> Self {
        Self {
            id: new_tunnel_id(),
            file_service: true,
            name: "httpcore".to_string(),
            proxy_type: "tcp".to_string(),
            local_port: 0,
            local_host: default_frp_local_host(),
            ..Self::default()
        }
    }
}

fn new_tunnel_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

impl Default for FrpTunnel {
    fn default() -> Self {
        Self {
            enabled: true,
            id: String::new(),
            file_service: false,
            cert: TunnelCertCfg::default(),
            name: "httpcore".to_string(),
            service_name: String::new(),
            proxy_type: default_frp_proxy_type(),
            local_host: default_frp_local_host(),
            local_port: 0,
            remote_port: 0,
            https: false,
            builtin_domain: String::new(),
            custom_domain: String::new(),
            subdomain: String::new(),
            subdomain_host: String::new(),
            use_encryption: false,
            use_compression: false,
            locations: String::new(),
            host_header_rewrite: String::new(),
            source_tag: String::new(),
            secret_key: String::new(),
            allow_users: String::new(),
        }
    }
}

impl FrpTunnel {
    /// 服务页展示的名称：映射 HTTPcore 主端口的固定为「本机文件服务」，
    /// 其他服务用用户自定义名称（空则「其他服务」）。
    pub fn service_label(&self, default_port: u16) -> String {
        if self.is_file_service(default_port) {
            return "本机文件服务".to_string();
        }
        let name = self.service_name.trim();
        if name.is_empty() {
            "未命名服务".to_string()
        } else {
            name.to_string()
        }
    }
}

fn default_frp_server_port() -> u16 {
    7000
}

fn default_frp_proxy_type() -> String {
    "tcp".to_string()
}

fn default_frp_protocol() -> String {
    "tcp".to_string()
}

fn default_frp_local_host() -> String {
    "127.0.0.1".to_string()
}

impl FrpCfg {
    /// 「本机文件服务」连接的索引（先看固定标记，再看老的「端口等于主端口」）。
    pub fn file_tunnel_index(&self, default_port: u16) -> Option<usize> {
        if let Some(i) = self.tunnels.iter().position(|t| t.file_service) {
            return Some(i);
        }
        self.tunnels
            .iter()
            .position(|t| t.local_port == 0 || (default_port > 0 && t.local_port == default_port))
    }

    /// 保证配置里**有且只有一条**「本机文件服务」连接，并把它的类型/端口钉死。
    ///
    /// 在读取配置、保存配置、启动 frpc 前都会跑一遍：
    /// - 少了（用户手改/旧配置）→ 补一条在最前面；
    /// - 多了/标记串了 → 只保留第一条，其余按普通连接处理；
    /// - 类型不是 tcp、本地端口不是 0（跟随主端口）→ 改回来。
    ///
    /// 返回是否发生了修改（调用方可以据此决定要不要立刻刷新界面）。
    pub fn ensure_file_tunnel(&mut self, default_port: u16) -> bool {
        let mut changed = false;
        let idx = match self.file_tunnel_index(default_port) {
            Some(i) => i,
            None => {
                self.tunnels.insert(0, FrpTunnel::new_file_service());
                changed = true;
                0
            }
        };
        let fallback_host = default_frp_local_host();
        for (i, t) in self.tunnels.iter_mut().enumerate() {
            let want = i == idx;
            if t.file_service != want {
                t.file_service = want;
                changed = true;
            }
            if !want {
                continue;
            }
            if t.proxy_type != "tcp" {
                t.proxy_type = "tcp".to_string();
                changed = true;
            }
            if t.local_port != 0 {
                t.local_port = 0;
                changed = true;
            }
            if t.local_host != fallback_host {
                t.local_host = fallback_host.clone();
                changed = true;
            }
            if !t.service_name.is_empty() {
                t.service_name.clear();
                changed = true;
            }
        }
        changed
    }
}

impl Default for FrpCfg {
    fn default() -> Self {
        Self {
            server_addr: String::new(),
            server_port: default_frp_server_port(),
            token: String::new(),
            user: String::new(),
            protocol: default_frp_protocol(),
            tls_enable: true,
            tunnels: Vec::new(),
            frpc_path: String::new(),
            extra_args: String::new(),
        }
    }
}

/// 远程桌面配置。默认允许访问（`enabled = true`），但每台设备还需要单独
/// 勾选「允许远程控制」；两层都通过后 App 才能建立会话。
///
/// 服务端只控制并发上限与编码方式；帧率/画面大小/码率由手机端在会话里发起。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoteCfg {
    /// 远程桌面总开关（服务 → 远程桌面）。关闭后所有已配对设备都连不上。
    #[serde(default = "yes")]
    pub enabled: bool,
    /// 是否允许手机注入鼠标/键盘。关闭后只能看画面（只读远控）。
    #[serde(default = "yes")]
    pub input_enabled: bool,
    /// 编码方式：auto（H.264 硬件优先）/ hardware（H.264 硬件）/ software（H.264 软件）/ jpeg（兼容）。
    #[serde(default = "default_remote_codec")]
    pub codec: String,
    /// 同时允许的远程会话数（1~4）。默认 1：一台电脑同时被两个人抢鼠标没有意义。
    #[serde(default = "default_remote_sessions")]
    pub max_sessions: u8,
}

fn default_remote_codec() -> String {
    "auto".to_string()
}
fn default_remote_sessions() -> u8 {
    1
}

/// 使用条款同意状态。
///
/// 条款涉及数据访问、公网暴露、法律与责任划分，必须先让用户看见再放行；
/// 同意记录只存本机（版本号 + 时间），不上传。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TermsCfg {
    /// 是否已同意当前版本条款；false = 界面只显示条款页，必须同意后才进入主界面。
    #[serde(default)]
    pub accepted: bool,
    /// 已同意的条款版本；正文有实质变化时 +1，用户需要重新同意。
    #[serde(default)]
    pub accepted_version: u32,
    /// 同意时间（毫秒，仅本机展示）。
    #[serde(default)]
    pub accepted_ms: i64,
}

impl Default for TermsCfg {
    fn default() -> Self {
        Self {
            accepted: false,
            accepted_version: 0,
            accepted_ms: 0,
        }
    }
}

/// 自动更新配置（检查 GitHub Releases；只提示新版本/下载入口，不自动覆盖安装）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct UpdateCfg {
    /// 自动检查更新。默认关：不少用户在内网/离线环境，程序不应该自己联网。
    #[serde(default)]
    pub auto: bool,
    /// 镜像前缀（例如 `https://ghproxy.example`）。空 = 直连 GitHub。
    #[serde(default)]
    pub mirror: String,
    /// 上次检查时间（毫秒）。
    #[serde(default)]
    pub last_check_ms: i64,
    /// 上次检查到的版本号（空 = 没查过）。
    #[serde(default)]
    pub last_version: String,
}

impl Default for RemoteCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            input_enabled: true,
            codec: default_remote_codec(),
            max_sessions: default_remote_sessions(),
        }
    }
}

impl RemoteCfg {
    /// 读配置时夹到合法区间，避免手改 config.json 写出非法值。
    pub fn normalize(&mut self) {
        if !matches!(self.codec.as_str(), "auto" | "hardware" | "software" | "jpeg") {
            self.codec = default_remote_codec();
        }
        self.max_sessions = self.max_sessions.clamp(1, 4);
    }
}

/// 客户端准入策略。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientGateCfg {
    /// 每个 API 请求都要带设备签名（X-HC-Ts / X-HC-Nonce / X-HC-Sig）。
    /// 开启后局域网里拿扫描器/浏览器乱试的请求连 401 都看不到，直接 403。
    /// 只对「配对时声明支持签名、拿到 client_key」的设备生效；旧 APK 不受影响。
    #[serde(default = "yes")]
    pub require_signature: bool,
    /// 允许的客户端时钟偏差（秒）
    #[serde(default = "default_skew")]
    pub skew_secs: u64,
}

fn default_skew() -> u64 {
    120
}

impl Default for ClientGateCfg {
    fn default() -> Self {
        Self { require_signature: true, skew_secs: default_skew() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecurityCfg {
    /// 配对必须由电脑端弹窗确认（默认开启）
    #[serde(default = "yes")]
    pub confirm_pair: bool,
    /// 确认超时（秒），超时自动拒绝
    #[serde(default = "default_pair_timeout")]
    pub pair_timeout_secs: u64,
    /// 客户端准入（防非客户端连接 / 防令牌被复制后重放）
    #[serde(default)]
    pub client_gate: ClientGateCfg,
    /// 远程访问密钥（异地设备用它直接配对；只在已配对连接后通过 /api/info 下发，
    /// 不写进 mDNS / UDP 广播）。为空时 migrate() 会自动生成。
    #[serde(default)]
    pub remote_key: String,
    /// 是否允许「远程密钥配对」。默认关闭：开启后异地设备不用连局域网，
    /// 拿着电脑上显示的密钥即可直接配对；关闭后密钥仍会下发给已配对设备做展示/分享。
    #[serde(default)]
    pub remote_enabled: bool,
}

fn default_pair_timeout() -> u64 {
    30
}

impl Default for SecurityCfg {
    fn default() -> Self {
        Self {
            confirm_pair: true,
            pair_timeout_secs: 30,
            client_gate: ClientGateCfg::default(),
            remote_key: String::new(),
            remote_enabled: false,
        }
    }
}

/// 生成 128 位远程访问密钥（32 位 hex）。比 6 位配对码强得多，
/// 但只在开启「远程密钥配对」时接受；泄露后在安全页点「重新生成」即可作废。
pub fn gen_remote_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}



/// 规范化用户输入：去掉空格/短横线/引号，只留 hex 并转小写。
/// 密钥固定 32 位 hex，长度不对的输入直接判错，不做前缀匹配。
pub fn normalize_remote_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn yes() -> bool {
    true
}
fn default_video_decoder() -> String {
    "auto".to_string()
}
fn default_text_max() -> u64 {
    1024 * 1024
}

pub fn gen_pair_code() -> String {
    gen_mixed_pair_code()
}

fn gen_mixed_pair_code() -> String {
    // 去掉容易看错的 I/O/0/1，同时保证至少各有一个字母和数字：
    // 纯数字码太容易被肩窥/撞库，纯字母码手机键盘又不方便，混合最省心。
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const DIGITS: &[u8] = b"23456789";
    for _ in 0..32 {
        let b = uuid::Uuid::new_v4();
        let raw = b.as_bytes();
        let mut chars: Vec<u8> = Vec::with_capacity(6);
        for (i, byte) in raw.iter().take(6).enumerate() {
            let pick = if i % 2 == 0 { &LETTERS } else { &DIGITS };
            chars.push(pick[*byte as usize % pick.len()]);
        }
        // 洗牌，避免固定「字母数字字母数字」的规律
        for i in (1..chars.len()).rev() {
            let j = raw[6 + (i % 6)] as usize % (i + 1);
            chars.swap(i, j);
        }
        let s = String::from_utf8(chars).unwrap_or_default();
        if pair_code_mixed_ok(&s) {
            return s;
        }
    }
    "A2B3C4".to_string()
}

/// 配对码固定 6 位大写字母/数字。
pub fn pair_code_shape_ok(s: &str) -> bool {
    s.len() == 6 && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// 至少一个字母 + 至少一个数字（新生成码的约束）。
pub fn pair_code_mixed_ok(s: &str) -> bool {
    pair_code_shape_ok(s)
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && s.chars().any(|c| c.is_ascii_digit())
}

/// 配对码规范：去空格/短横线，转大写；手机上输小写也认。
pub fn normalize_pair_code(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(16)
        .collect()
}

impl Default for Config {
    fn default() -> Self {
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "HTTPcore".to_string());
        // 新装默认带一条「本机文件服务」frp 连接：用户只要填 frps 地址、远程端口
        // 就能用，不需要先理解「多隧道」；映射其他服务时再点「添加连接」。
        let mut tunnel = TunnelCfg::default();
        tunnel.frp.tunnels.push(FrpTunnel::new_file_service());
        Self {
            server_id: uuid::Uuid::new_v4().to_string(),
            server_name: name,
            port: 48620,
            share_root: String::new(),
            pair_code: gen_pair_code(),
            autostart: true,
            autostart_hidden: false,
            video_decoder: default_video_decoder(),
            allow_edit: true,
            text_max: default_text_max(),
            notify_upload: true,
            notify_message: true,
            security: SecurityCfg::default(),
            tunnel,
            nginx: NginxCfg::default(),
            local_services: LocalServicesCfg::default(),
            cert: CertCfg::default(),
            ui_lock: UiLockCfg::default(),
            remote: RemoteCfg::default(),
            terms: TermsCfg::default(),
            update: UpdateCfg::default(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        data_dir().join("config.json")
    }

    /// 提权助手用：只读加载 + 内存迁移，**不写配置**，避免和主进程同时写文件。
    pub fn load_existing() -> Result<Self> {
        std::fs::create_dir_all(data_dir()).context("创建 data 目录失败")?;
        let p = Self::path();
        let mut cfg = if p.exists() {
            Self::read_file(&p).unwrap_or_default()
        } else {
            Config::default()
        };
        cfg.migrate();
        Ok(cfg)
    }

    /// 读配置：先解密密文字段，再反序列化。
    ///
    /// 解密失败的字段（换机器/换用户运行、或密文被改坏）按空串处理并记日志，
    /// 不让一条旧 token 把整份配置卡成「全部默认」。
    fn read_file(p: &std::path::Path) -> Option<Self> {
        let text = std::fs::read_to_string(p).ok()?;
        let mut v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let failed = crate::secret::decrypt_json(&mut v);
        if !failed.is_empty() {
            tracing::warn!(
                "有 {} 个敏感配置字段无法解密（换机器/换用户运行后属正常），已按空值处理: {}",
                failed.len(),
                failed.join(", ")
            );
        }
        serde_json::from_value::<Config>(v).ok()
    }

    pub fn load_or_create() -> Result<Self> {
        std::fs::create_dir_all(data_dir()).context("创建 data 目录失败")?;
        let p = Self::path();
        let mut cfg = if p.exists() {
            // 读文件失败（损坏/无权限）不能悄悄回退成默认配置把用户设置覆盖掉：
            // 先备份一份原文件，再由调用方决定是否重建。
            match Self::read_file(&p) {
                Some(c) => c,
                None => {
                    let s = std::fs::read_to_string(&p).context("读取配置失败")?;
                    if !s.trim().is_empty() {
                        let bak = p.with_extension("json.bad");
                        let _ = std::fs::write(&bak, &s);
                        tracing::warn!(
                            "配置文件解析失败，已备份到 {} 后重新创建",
                            bak.display()
                        );
                    }
                    Config::default()
                }
            }
        } else {
            Config::default()
        };

        if cfg.share_root.trim().is_empty() {
            let root = default_share_root();
            std::fs::create_dir_all(&root).ok();
            cfg.share_root = root.to_string_lossy().to_string();
        }
        std::fs::create_dir_all(&cfg.share_root).ok();
        if !pair_code_mixed_ok(&cfg.pair_code) {
            cfg.pair_code = gen_pair_code();
        }
        cfg.migrate();
        cfg.save()?;
        Ok(cfg)
    }

    /// 读取后的字段校验与规范化（不做文件 IO，方便单元测试）。
    pub fn migrate(&mut self) {
        if !pair_code_mixed_ok(&self.pair_code) {
            self.pair_code = gen_pair_code();
        }
        if !matches!(self.cert.mode.as_str(), "self_signed" | "import" | "acme") {
            self.cert.mode = "self_signed".to_string();
        }
        if !matches!(self.cert.acme_challenge.as_str(), "dns" | "dns_manual" | "http") {
            self.cert.acme_challenge = default_acme_challenge();
        }
        // 界面锁：没有哈希/盐的 enabled 是无效状态，直接当未开启（否则用户永远解不开）。
        if self.ui_lock.enabled
            && (self.ui_lock.hash.trim().is_empty() || self.ui_lock.salt.trim().is_empty())
        {
            self.ui_lock.enabled = false;
        }
        if self.ui_lock.iterations < 1_000 {
            self.ui_lock.iterations = default_lock_iters();
        }
        if self.tunnel.direct.ddns.interval_secs < 30 {
            self.tunnel.direct.ddns.interval_secs = default_ddns_interval();
        }
        if self.tunnel.direct.ddns.poll_ms < 500 {
            self.tunnel.direct.ddns.poll_ms = default_ddns_poll();
        }
        if !matches!(self.video_decoder.as_str(), "auto" | "hardware" | "software") {
            self.video_decoder = default_video_decoder();
        }
        self.remote.normalize();
        // 远程访问密钥：没有就补一个（不改变开关；默认仍是关闭远程配对）。
        let key = normalize_remote_key(&self.security.remote_key);
        if key.len() != 32 {
            self.security.remote_key = gen_remote_key();
        } else if self.security.remote_key != key {
            self.security.remote_key = key;
        }
        // 保证有且只有一条固定的「本机文件服务」连接。
        self.tunnel.frp.ensure_file_tunnel(self.port);
        self.cert.frp.normalize_mode();
        // Nginx 反向代理（测试）：端口夹回合法值、规则规范化，限制规则数量。
        if self.nginx.port == 0 {
            self.nginx.port = default_nginx_port();
        }
        self.nginx.nginx_path = self.nginx.nginx_path.trim().to_string();
        for r in &mut self.nginx.rules {
            r.normalize();
        }
        self.nginx.rules.truncate(64);
        // 开放端口：去掉 0/重复，排个序（主端口即使没写也会由防火墙自动带上）。
        let ports = &mut self.local_services.allow_ports;
        ports.retain(|p| *p > 0);
        ports.sort_unstable();
        ports.dedup();
        ports.truncate(128);
        // frp 连接：字段规范化 + 数量上限。
        for t in &mut self.tunnel.frp.tunnels {
            t.normalize();
        }
        self.tunnel.frp.tunnels.truncate(32);
        // 使用条款：正文版本升级（VERSION +1）后必须重新同意。
        if self.terms.accepted && self.terms.accepted_version < crate::terms::VERSION {
            self.terms.accepted = false;
            self.terms.accepted_version = 0;
            self.terms.accepted_ms = 0;
        }
    }

    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        std::fs::create_dir_all(data_dir()).ok();
        // 敏感字段（令牌/密钥/配对码/界面密码盐与哈希）落盘前逐字段加密：
        // 配置文件本身仍然可读，但拷走 data 目录拿不到能直接用的凭据。
        let mut v = serde_json::to_value(self)?;
        crate::secret::encrypt_json(&mut v);
        let s = serde_json::to_string_pretty(&v)?;
        // 先写临时文件再替换：写到一半断电/被杀不会留下半截配置。
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, s.as_bytes()).context("写入配置失败")?;
        std::fs::rename(&tmp, &p).context("替换配置失败")?;
        Ok(())
    }

    pub fn root(&self) -> PathBuf {
        PathBuf::from(&self.share_root)
    }

    pub fn root_name(&self) -> String {
        self.root()
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "共享".to_string())
    }
}

/// 主网卡 MAC 的哈希，作为设备身份指纹（不用于寻址）。
pub fn mac_hash() -> String {
    use sha2::{Digest, Sha256};
    let mac = mac_address::get_mac_address()
        .ok()
        .flatten()
        .map(|m| m.bytes().to_vec())
        .unwrap_or_default();
    let mut h = Sha256::new();
    h.update(b"httpcore-mac");
    h.update(&mac);
    let d = h.finalize();
    hex::encode(&d[..8])
}

/// 当前局域网 IPv4（优先私有网段）。
pub fn lan_ip() -> String {
    let ips = local_ip_address::list_afinet_netifas().unwrap_or_default();
    let mut best = String::from("127.0.0.1");
    for (name, ip) in ips {
        if let std::net::IpAddr::V4(v4) = ip {
            if v4.is_loopback() || v4.is_link_local() {
                continue;
            }
            let s = v4.to_string();
            let private = v4.is_private();
            let virtual_if = {
                let n = name.to_lowercase();
                n.contains("vmware") || n.contains("virtualbox") || n.contains("vethernet") || n.contains("wsl")
            };
            if private && !virtual_if {
                return s;
            }
            if private && best == "127.0.0.1" {
                best = s;
            } else if best == "127.0.0.1" {
                best = s;
            }
        }
    }
    best
}

pub fn ensure_dir(p: &Path) -> Result<()> {
    std::fs::create_dir_all(p).with_context(|| format!("创建目录失败: {}", p.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_frp_tunnels_survive_round_trip() {
        let mut cfg = Config::default();
        cfg.tunnel.frp.tunnels[0].remote_port = 50000;
        let mut game = FrpTunnel::default();
        game.name = "mc".into();
        game.service_name = "我的世界".into();
        game.local_port = 25565;
        game.remote_port = 25565;
        cfg.tunnel.frp.tunnels.push(game);
        cfg.migrate();
        let s = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(back.tunnel.frp.tunnels.len(), 2);
        assert_eq!(back.tunnel.frp.tunnels[1].service_name, "我的世界");
        assert_eq!(back.tunnel.frp.tunnels[1].local_port, 25565);
        assert!(!back.tunnel.frp.tunnels[1].is_file_service(back.port));
        assert_eq!(back.tunnel.frp.tunnels[1].service_label(back.port), "我的世界");
    }

    #[test]
    fn old_category_field_is_read_as_service_name() {
        let t: FrpTunnel = serde_json::from_str(r#"{"category":"我的世界"}"#).unwrap();
        assert_eq!(t.service_name, "我的世界");
    }

    #[test]
    fn service_name_is_user_defined_and_file_service_is_fixed() {
        // 文件服务连接：名称固定，不能改
        let mut file = FrpTunnel::new_file_service();
        file.service_name = "  我的世界  ".into();
        file.proxy_type = "https".into();
        file.local_port = 25565;
        file.normalize();
        assert!(file.file_service);
        assert_eq!(file.service_label(48620), "本机文件服务", "文件服务连接名称固定");
        assert_eq!(file.proxy_type, "tcp", "文件服务连接固定 tcp");
        assert_eq!(file.local_port, 0, "文件服务连接端口固定跟随主端口");
        assert!(file.service_name.is_empty(), "文件服务连接不保留自定义名称");
        assert_eq!(file.effective_local_port(48620), 48620);
        assert_eq!(file.effective_local_port(50000), 50000, "主端口改了要跟着变");

        // 自定义连接：名称可填，空则兜底
        let mut t = FrpTunnel::default();
        t.local_port = 25565; // 非主端口 → 普通连接
        t.service_name = "  我的世界  ".into();
        t.normalize();
        assert_eq!(t.service_name, "我的世界");
        assert_eq!(t.service_label(48620), "我的世界", "其他服务用自定义名称");
        t.service_name = " ".into();
        t.normalize();
        assert_eq!(t.service_label(48620), "未命名服务", "没填名称也有兜底");
        let mut long = FrpTunnel::default();
        long.local_port = 25565;
        long.service_name = "x".repeat(80);
        long.normalize();
        assert_eq!(long.service_name.chars().count(), 40, "自定义名称限长");
    }

    #[test]
    fn ensure_file_tunnel_is_unique_and_fixed() {
        let mut f = FrpCfg::default();
        assert!(f.ensure_file_tunnel(48620), "没有就补一条");
        assert_eq!(f.tunnels.len(), 1);
        assert!(f.tunnels[0].file_service);

        let mut custom = FrpTunnel::default();
        custom.name = "game".into();
        custom.local_port = 25565;
        f.tunnels.push(custom.clone());
        // 手改出来的「两条都标文件服务」要收敛成一条
        f.tunnels[1].file_service = true;
        f.tunnels[1].proxy_type = "udp".into();
        f.tunnels[1].local_port = 0;
        assert!(f.ensure_file_tunnel(48620));
        assert_eq!(f.tunnels.iter().filter(|t| t.file_service).count(), 1);
        assert!(!f.tunnels[1].file_service, "只保留第一条为文件服务");
        assert_eq!(f.tunnels[1].proxy_type, "udp", "普通连接的类型不动");
        assert_eq!(f.tunnels[0].local_port, 0, "文件服务跟随主端口");
        // 幂等
        assert!(!f.ensure_file_tunnel(48620));
    }

    #[test]
    fn normalizes_remote_key_input() {
        assert_eq!(
            normalize_remote_key("0123-4567 89AB CDEF 0123-4567 89ab cdef"),
            "0123456789abcdef0123456789abcdef",
        );
        let mut cfg = Config::default();
        cfg.security.remote_key = "0123-4567-89ab-cdef-0123-4567-89ab-cdef".into();
        cfg.migrate();
        assert_eq!(cfg.security.remote_key, "0123456789abcdef0123456789abcdef");
    }

    #[test]
    fn pair_code_is_six_mixed_upper_chars() {
        for _ in 0..200 {
            let c = gen_pair_code();
            assert_eq!(c.len(), 6, "配对码固定 6 位：{c}");
            assert!(pair_code_shape_ok(&c));
            assert!(pair_code_mixed_ok(&c), "必须字母数字都有：{c}");
            assert!(c.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit()));
        }
    }

    #[test]
    fn pair_code_normalizes_lowercase_and_separators() {
        assert_eq!(normalize_pair_code(" a2b-3c4 "), "A2B3C4");
        assert!(pair_code_shape_ok("123456"));
        assert!(!pair_code_mixed_ok("123456"));
        assert!(!pair_code_shape_ok("ABC12"), "长度不对");
        assert!(!pair_code_shape_ok("ABC12中"));
    }

    #[test]
    fn ui_lock_hashes_and_rejects_wrong_password() {
        let mut lock = UiLockCfg::default();
        assert!(!lock.enabled);
        lock.set_password("white-rice-2026");
        assert!(lock.enabled);
        assert_ne!(lock.hash, "white-rice-2026", "不能存明文");
        assert!(lock.verify("white-rice-2026"));
        assert!(!lock.verify("white-rice-2025"));
        assert!(!lock.verify(""));
        lock.clear();
        assert!(!lock.enabled);
        assert!(!lock.verify("white-rice-2026"));
    }

    #[test]
    fn remote_defaults_allow_access_and_clamp() {
        // 老配置没有 remote 段：默认开启，且不能变成「关着但 UI 显示开」的怪状态。
        let json = r#"{"server_id":"sid","server_name":"PC","port":48620,"share_root":"C:\\share","pair_code":"A2B3C4"}"#;
        let mut cfg: Config = serde_json::from_str(json).unwrap();
        cfg.migrate();
        assert!(cfg.remote.enabled, "远程桌面默认允许访问");
        assert!(cfg.remote.input_enabled);
        assert_eq!(cfg.remote.codec, "auto");
        assert_eq!(cfg.remote.max_sessions, 1);

        let json = r#"{"server_id":"sid","server_name":"PC","port":48620,"share_root":"C:\\share","pair_code":"A2B3C4",
            "remote":{"enabled":false,"input_enabled":false,"codec":"bogus","max_sessions":99}}"#;
        let mut cfg: Config = serde_json::from_str(json).unwrap();
        cfg.migrate();
        assert!(!cfg.remote.enabled);
        assert!(!cfg.remote.input_enabled);
        assert_eq!(cfg.remote.codec, "auto");
        assert_eq!(cfg.remote.max_sessions, 4);
    }

    #[test]
    fn default_cert_is_self_signed_and_acme_is_opt_in() {
        // 新装：默认自签，不碰域名/外部服务
        assert_eq!(Config::default().cert.mode, "self_signed");

        // 用户手动选 acme：校验不改写
        let mut manual = Config::default();
        manual.cert.mode = "acme".into();
        manual.migrate();
        assert_eq!(manual.cert.mode, "acme");

        // 未知值回退自签
        let mut bogus = Config::default();
        bogus.cert.mode = "bogus".into();
        bogus.migrate();
        assert_eq!(bogus.cert.mode, "self_signed");
    }

    #[test]
    fn acme_fields_survive_round_trip() {
        let mut cfg = Config::default();
        cfg.cert.mode = "acme".into();
        cfg.cert.acme_email = "me@example.com".into();
        cfg.cert.acme_domain = "home.example.com".into();
        cfg.cert.acme_challenge = "dns_manual".into();
        cfg.cert.acme_staging = true;
        cfg.cert.acme_expire_ms = 1234;
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.cert.mode, "acme");
        assert_eq!(back.cert.acme_challenge, "dns_manual");
        assert!(back.cert.acme_staging);
        assert_eq!(back.cert.acme_expire_ms, 1234);
    }
}
