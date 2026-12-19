//! 证书编排：DDNS 主证书 + 每条 frp 连接自己的证书。
//!
//! 为什么要在证书上分两套：
//!
//! - **DDNS 主证书**（`data/tls/server-cert.pem` 等）是「这台电脑」的身份：局域网、
//!   DDNS 域名、frp 的裸 IP 入口都用它，App 配对时固定的也是它的指纹。
//! - **frp 每条连接的证书**（`data/tls/frp/<连接 id>/`）是「这个公网入口」的身份：
//!   每条连接对外是不同域名（`abc.provider.com`、`home.example.com`……），
//!   共用一张证书浏览器就会报「证书不是签给这个域名」。frp 域名通常也签不了
//!   公共证书，所以这里固定只用 **自签** 或 **手工导入**，不支持 Let's Encrypt。
//! - 两者互不覆盖：删/换 frp 证书不影响 DDNS 主证书，反之亦然。
//!
//! 证书按「实际域名/IP」生成：DDNS 域名、当前 IPv6、每条连接的域名/节点地址都会
//! 写进 SAN；配置一改就重签并**热加载**（不用重启、不断已建立连接）。
//! 判断「要不要重签」只看稳定配置（域名、节点地址），IP 变化不重签——否则 IPv6
//! 前缀一变指纹就变，已配对设备会被要求反复重新配对。

use crate::config::{Config, FrpTunnel};
use crate::state::AppState;
use crate::tls;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// 一条 frp 连接当前的证书状态（UI 直接读，不落盘）。
#[derive(Clone, Debug, Default, Serialize)]
pub struct TunnelCertState {
    pub id: String,
    /// 界面上的连接名（本机文件服务 / 自定义名称）
    pub label: String,
    /// frps 代理名（隧道名称）
    pub tunnel_name: String,
    pub enabled: bool,
    /// self_signed | import
    pub mode: String,
    pub fingerprint: String,
    pub names: Vec<String>,
    pub ok: bool,
    pub error: String,
    /// 证书文件所在目录
    pub dir: String,
    pub updated_ms: i64,
}

/// 主证书（DDNS）状态。
#[derive(Clone, Debug, Default, Serialize)]
pub struct DdnsCertState {
    /// self_signed | acme | import（配置里的期望值）
    pub mode: String,
    /// 实际在用的来源：self_signed / acme / import（acme 未就绪时会显示 self_signed）
    pub actual: String,
    pub fingerprint: String,
    pub names: Vec<String>,
    pub ok: bool,
    /// 「自动证书还没签发，暂用自签」之类的说明
    pub note: String,
    pub updated_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CertState {
    pub ddns: DdnsCertState,
    pub frp: Vec<TunnelCertState>,
    pub frp_mode: String,
    pub updated_ms: i64,
}

static STATE: OnceLock<Mutex<CertState>> = OnceLock::new();
/// 当前真正在用的主证书（DDNS）：启动日志、/api/info、UI 都读这个。
static DEFAULT_IDENTITY: OnceLock<Mutex<Option<tls::TlsIdentity>>> = OnceLock::new();
static SYNC: Mutex<()> = Mutex::new(());
static DIRTY: AtomicBool = AtomicBool::new(true);
static WAKE: OnceLock<Arc<(Mutex<bool>, Condvar)>> = OnceLock::new();

pub fn state() -> CertState {
    STATE
        .get_or_init(|| Mutex::new(CertState::default()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn store_state(s: CertState) {
    if let Ok(mut g) = STATE.get_or_init(|| Mutex::new(CertState::default())).lock() {
        *g = s;
    }
}

fn now_ms() -> i64 {
    crate::tunnel::now_ms()
}

// ---------------------------------------------------------------- 触发

/// 配置变了 / DDNS 地址变了：让后台线程尽快重算一次证书。
///
/// 只置标记 + 唤醒，不阻塞调用方（UI 每帧都可能在保存配置）。
pub fn poke() {
    DIRTY.store(true, Ordering::SeqCst);
    if let Some(w) = WAKE.get() {
        let (m, cv) = &**w;
        if let Ok(mut g) = m.lock() {
            *g = true;
            cv.notify_all();
        }
    }
}

/// 启动证书后台线程（服务端只调用一次）。
pub fn spawn(st: Arc<AppState>) {
    let wake = WAKE
        .get_or_init(|| Arc::new((Mutex::new(false), Condvar::new())))
        .clone();
    std::thread::Builder::new()
        .name("httpcore-certs".into())
        .spawn(move || loop {
            // 500ms 兜底轮询 + 立即唤醒：保存配置后最多半秒就能看到新证书。
            let (m, cv) = &*wake;
            let Ok(g) = m.lock() else { continue };
            // 等待期间被 poke 唤醒或超时；**必须把标志复位**，否则下一轮会立刻返回、
            // 变成空转（CPU 100%）。
            match cv.wait_timeout_while(g, std::time::Duration::from_millis(500), |v| !*v) {
                Ok((mut g, _)) => *g = false,
                Err(e) => {
                    let (mut g, _) = e.into_inner();
                    *g = false;
                }
            }
            if !DIRTY.swap(false, Ordering::SeqCst) {
                continue;
            }
            if let Err(e) = sync(&st, false) {
                st.log(format!("证书刷新失败：{e}"));
                // 失败要保留「脏」标记，5 秒后重试（磁盘占用之类的问题通常能自己好）；
                // 退避是为了别把日志刷满。
                DIRTY.store(true, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_secs(5));
            }
        })
        .ok();
}

/// 启动时同步跑一遍：证书必须在监听端口之前就准备好。
pub fn sync_initial(st: &Arc<AppState>) -> anyhow::Result<tls::TlsIdentity> {
    sync_impl(st, false)?;
    certified_default(st)
}

/// 用户在证书页点「刷新」：按当前配置重算 + 热加载（不强制重签）。
pub fn refresh(st: &Arc<AppState>) -> Result<(), String> {
    sync(st, false).map_err(|e| format!("{e:#}"))
}

/// 用户在证书页点「重新生成」：**强制**重签自签证书（指纹会变，需要重新配对）。
pub fn regenerate(st: &Arc<AppState>) -> Result<(), String> {
    sync(st, true).map_err(|e| format!("{e:#}"))
}

fn sync(st: &Arc<AppState>, force: bool) -> anyhow::Result<()> {
    sync_impl(st, force)?;
    DIRTY.store(false, Ordering::SeqCst);
    Ok(())
}

fn certified_default(_st: &AppState) -> anyhow::Result<tls::TlsIdentity> {
    DEFAULT_IDENTITY
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| g.as_ref().cloned())
        .ok_or_else(|| anyhow::anyhow!("主证书还没准备好"))
}

fn store_default_identity(id: tls::TlsIdentity) {
    if let Ok(mut g) = DEFAULT_IDENTITY.get_or_init(|| Mutex::new(None)).lock() {
        *g = Some(id);
    }
}

/// 当前文件服务正在使用的主证书身份（证书/私钥文件路径 + 指纹 + SAN）。
///
/// Nginx 反代要复用文件服务的域名证书，但不能绕开这里的证书管理：
/// 它只能读取这里选出的**当前生效**证书（self_signed / acme / import），
/// 主证书刷新后由 Nginx 后台线程重新导出并重启。
pub fn active_identity() -> Option<tls::TlsIdentity> {
    DEFAULT_IDENTITY
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| g.as_ref().cloned())
}

// ---------------------------------------------------------------- 同步主流程

fn sync_impl(st: &Arc<AppState>, force: bool) -> anyhow::Result<()> {
    let _guard = SYNC.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = st.cfg();
    let mut next = CertState {
        updated_ms: now_ms(),
        frp_mode: cfg.cert.frp.mode.clone(),
        ..Default::default()
    };

    // ------------------------------------------------ DDNS 主证书
    let ddns = &cfg.tunnel.direct.ddns;
    let ddns_domain = crate::ddns::full_domain(ddns).trim().trim_end_matches('.').to_ascii_lowercase();
    let ipv6 = ddns.last_ip.trim().to_string();
    // SAN = 本机默认名 + DDNS 域名 + 当前 IPv6（有就带上）
    let mut ddns_names = tls::default_sans();
    if !ddns_domain.is_empty() {
        ddns_names.push(ddns_domain.clone());
    }
    if !ipv6.is_empty() {
        ddns_names.push(ipv6.clone());
    }
    // 但是否重签只看「稳定部分」：域名 + 本机名 + 「有没有公网 IPv6」这个开关。
    // IP 值变了不重签（见文件头注释），但第一次拿到 IPv6 时会补签一次，
    // 让证书 SAN 里真的带上当前公网地址。
    let mut ddns_marker = tls::names_signature(&stable_names(&ddns_names));
    if !ipv6.is_empty() {
        ddns_marker.push_str("\n#v6");
    }

    let self_signed = match tls::ensure_self_signed_at(
        &tls::tls_dir(),
        "HTTPcore",
        &ddns_names,
        &ddns_marker,
        force,
    ) {
        Ok(v) => v,
        Err(e) => {
            // 域名里塞了非法字符之类的问题，不能把整个 HTTPS 服务拖起来：
            // 退回「本机默认名字」这张，保证服务能起，页面上仍然能看到提示。
            st.log(format!("按实际域名生成自签证书失败，改用本机默认名字：{e:#}"));
            tls::ensure_self_signed_at(
                &tls::tls_dir(),
                "HTTPcore",
                &tls::default_sans(),
                "#fallback",
                false,
            )?
        }
    };

    let cert = &cfg.cert;
    let mut ddns_entry = DdnsCertState {
        mode: cert.mode.clone(),
        ..Default::default()
    };
    let mut active_ck = tls::certified_from_files(&self_signed.cert_path, &self_signed.key_path)?;
    let mut active_cert = self_signed.cert_path.clone();
    let mut active_key = self_signed.key_path.clone();
    let mut actual = "self_signed".to_string();
    match cert.mode.as_str() {
        "acme" => {
            let c = tls::acme_cert_path();
            let k = tls::acme_key_path();
            if c.is_file() && k.is_file() {
                let pem = crate::secret::read_sealed(&c).unwrap_or_default();
                let expired = tls::cert_not_after_ms(&pem)
                    .map(|ms| ms > 0 && ms <= now_ms())
                    .unwrap_or(false);
                match tls::certified_from_files(&c, &k) {
                    Ok(ck) if !expired => {
                        active_ck = ck;
                        active_cert = c;
                        active_key = k;
                        actual = "acme".to_string();
                        ddns_entry.note = "Let's Encrypt 自动证书".into();
                    }
                    Ok(_) => ddns_entry.note = "自动证书已过期，暂用自签并等待续期".into(),
                    Err(e) => ddns_entry.note = format!("自动证书加载失败，暂用自签：{e:#}"),
                }
            } else {
                ddns_entry.note = if ddns_domain.is_empty() {
                    "还没配置域名，自动证书无法申请；当前用自签".into()
                } else {
                    "自动证书还没签发；当前用自签，后台会尝试申请".into()
                };
            }
        }
        "import" => {
            let c = tls::custom_cert_path(&cert.cert_file);
            let k = tls::custom_key_path(&cert.key_file);
            if c.is_file() && k.is_file() {
                match tls::certified_from_files(&c, &k) {
                    Ok(ck) => {
                        active_ck = ck;
                        active_cert = c;
                        active_key = k;
                        actual = "import".to_string();
                        ddns_entry.note = "手工导入的证书".into();
                    }
                    Err(e) => {
                        ddns_entry.note = format!("导入证书加载失败，暂用自签：{e:#}")
                    }
                }
            } else {
                ddns_entry.note = "配置为导入证书但文件不存在，暂用自签".into();
            }
        }
        _ => {
            ddns_entry.note = "自签证书（默认）".into();
        }
    }
    let ddns_fp = tls::fingerprint_of(&active_ck);
    ddns_entry.actual = actual;
    ddns_entry.fingerprint = ddns_fp.clone();
    ddns_entry.names = ddns_names;
    ddns_entry.ok = true;
    ddns_entry.updated_ms = now_ms();
    next.ddns = ddns_entry;
    tls::resolver().set_default(active_ck);
    store_default_identity(tls::TlsIdentity {
        cert_path: active_cert,
        key_path: active_key,
        fingerprint: ddns_fp.clone(),
        names: next.ddns.names.clone(),
    });
    let prev_fp = st.tls_fingerprint();
    if prev_fp != ddns_fp {
        st.set_tls_fingerprint(ddns_fp.clone());
        // 第一次生成（启动时指纹还为空）不算「换证书」，不用吓用户重新配对。
        if !prev_fp.is_empty() {
            st.log(format!(
                "主证书已更新（{}，指纹 {}）；已配对设备需要重新配对",
                next.ddns.actual, ddns_fp
            ));
        }
    }

    // ------------------------------------------------ frp 每条连接
    let mut named: Vec<(String, Arc<rustls::sign::CertifiedKey>)> = Vec::new();
    for t in &cfg.tunnel.frp.tunnels {
        let mut entry = syncing_one_tunnel(&cfg, t, force, &mut named);
        entry.updated_ms = now_ms();
        next.frp.push(entry);
    }
    tls::resolver().set_named(named);
    store_state(next);
    Ok(())
}

/// 单条 frp 连接的证书：确保落盘 → 加载 → 登记它对外域名。
fn syncing_one_tunnel(
    cfg: &Config,
    t: &FrpTunnel,
    force: bool,
    named: &mut Vec<(String, Arc<rustls::sign::CertifiedKey>)>,
) -> TunnelCertState {
    let dir = tls::frp_tunnel_dir(&t.id);
    let hosts = tunnel_hosts(&cfg.tunnel.frp.server_addr, t);
    // SAN 里带上节点地址/本机名（自签证书看着更「对」），但**只有连接自己的域名**
    // 才用来做 SNI 匹配：所有连接都挂在同一个 frps 节点上，拿节点域名去匹配
    // 会让几条连接抢同一张证书，裸 IP/节点域名入口也会因此换指纹、把已配对设备打掉。
    let mut names = hosts.clone();
    let addr = cfg.tunnel.frp.server_addr.trim().trim_end_matches('.');
    if !addr.is_empty() {
        names.push(addr.to_ascii_lowercase());
    }
    names.extend(tls::default_sans());
    let marker = tls::names_signature(&stable_names(&names));
    let mut entry = TunnelCertState {
        id: t.id.clone(),
        label: t.service_label(cfg.port),
        tunnel_name: if t.name.trim().is_empty() {
            "httpcore".to_string()
        } else {
            t.name.trim().to_string()
        },
        enabled: t.enabled,
        mode: t.cert.mode.clone(),
        dir: dir.display().to_string(),
        ..Default::default()
    };

    let mut cert_path = dir.join("server-cert.pem");
    let mut key_path = dir.join("server-key.pem");
    let mut loaded: Option<Arc<rustls::sign::CertifiedKey>> = None;
    // 实际生效的来源：导入文件缺失/损坏时回退自签，界面要如实显示。
    let mut effective_mode = if t.cert.mode == "import" {
        "import"
    } else {
        "self_signed"
    };

    if t.cert.mode == "import" {
        let c = dir.join(sanitize_name(&t.cert.cert_file));
        let k = dir.join(sanitize_name(&t.cert.key_file));
        if c.is_file() && k.is_file() {
            match tls::certified_from_files(&c, &k) {
                Ok(ck) => {
                    loaded = Some(ck);
                    cert_path = c;
                    key_path = k;
                }
                Err(e) => entry.error = format!("导入证书加载失败，改用自签：{e:#}"),
            }
        } else {
            entry.error = "导入的证书文件不存在，改用自签".into();
        }
        if loaded.is_none() {
            effective_mode = "self_signed";
        }
    }

    if loaded.is_none() {
        match tls::ensure_self_signed_at(&dir, &entry.tunnel_name, &names, &marker, force) {
            Ok(id) => {
                cert_path = id.cert_path;
                key_path = id.key_path;
                match tls::certified_from_files(&cert_path, &key_path) {
                    Ok(ck) => loaded = Some(ck),
                    Err(e) => entry.error = format!("自签证书加载失败：{e:#}"),
                }
            }
            Err(e) => entry.error = format!("生成自签证书失败：{e:#}"),
        }
    }

    if let Some(ck) = loaded {
        entry.fingerprint = tls::fingerprint_of(&ck);
        entry.ok = true;
        for h in &hosts {
            let h = h.trim().trim_end_matches('.').to_ascii_lowercase();
            // SNI 只会是域名；IP 放进去也没意义，还容易和 DDNS 主证书的匹配打架。
            if is_dns_name(&h) {
                named.push((h, ck.clone()));
            }
        }
    }
    entry.mode = effective_mode.to_string();
    entry.names = hosts;
    entry
}

/// 一条 frp 连接**自己声明**的域名：自定义域名、内置域名、子域名拼出来的。
///
/// 故意不包含 frps 节点地址：节点是公用的，所有连接都填同一个域名，用它做 SNI
/// 匹配等于「几条连接抢一张证书」，还会把裸 IP/节点域名入口的指纹换掉。
pub fn tunnel_hosts(server_addr: &str, t: &FrpTunnel) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in [t.custom_domain.as_str(), t.builtin_domain.as_str()] {
        for d in raw.split([',', '，']) {
            let d = d.trim().trim_end_matches('.');
            if !d.is_empty() {
                out.push(d.to_ascii_lowercase());
            }
        }
    }
    let sub = t.subdomain.trim().trim_matches('.');
    if !sub.is_empty() {
        let suffix = if !t.subdomain_host.trim().is_empty() {
            t.subdomain_host.trim().trim_start_matches('.').trim_end_matches('.')
        } else {
            server_addr.trim().trim_end_matches('.')
        };
        if !suffix.is_empty() {
            out.push(format!("{sub}.{suffix}").to_ascii_lowercase());
        }
    }
    let mut dedup: Vec<String> = Vec::new();
    for d in out {
        if !dedup.iter().any(|x| x == &d) {
            dedup.push(d);
        }
    }
    dedup
}

fn is_dns_name(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(' ')
        && !s.contains(':')
        && s.parse::<std::net::IpAddr>().is_err()
        && s.chars().any(|c| c.is_ascii_alphabetic())
}

/// 过滤掉 IP 地址，只留稳定的域名/主机名（用来判断「需不需要重签」）。
fn stable_names(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| n.parse::<std::net::IpAddr>().is_err())
        .cloned()
        .collect()
}

fn sanitize_name(raw: &str) -> String {
    let n = Path::new(raw.trim())
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let n: String = n
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if n.is_empty() {
        "custom-cert.pem".to_string()
    } else {
        n
    }
}

// ---------------------------------------------------------------- 导入

/// 只重签某一条 frp 连接的自签证书（导入模式不受影响）。
pub fn regenerate_tunnel(st: &Arc<AppState>, tunnel_id: &str) -> Result<(), String> {
    let cfg = st.cfg();
    let Some(t) = cfg.tunnel.frp.tunnels.iter().find(|t| t.id == tunnel_id) else {
        return Err("找不到这条 frp 连接".into());
    };
    if t.cert.mode == "import" {
        return Err("这条连接用的是导入证书：要重签请先切回自签".into());
    }
    let dir = tls::frp_tunnel_dir(&t.id);
    let hosts = tunnel_hosts(&cfg.tunnel.frp.server_addr, t);
    let mut names = hosts.clone();
    let addr = cfg.tunnel.frp.server_addr.trim().trim_end_matches('.');
    if !addr.is_empty() {
        names.push(addr.to_ascii_lowercase());
    }
    names.extend(tls::default_sans());
    let cn = if t.name.trim().is_empty() { "httpcore" } else { t.name.trim() };
    tls::ensure_self_signed_at(&dir, cn, &names, &tls::names_signature(&stable_names(&hosts)), true)
        .map_err(|e| format!("{e:#}"))?;
    sync(st, false).map_err(|e| format!("{e:#}"))?;
    st.log(format!("frp 连接「{}」的证书已重新生成", t.service_label(cfg.port)));
    Ok(())
}

/// 给某条 frp 连接导入证书（手工输入/选择文件 → 保存到 `data/tls/frp/<id>/`）。
///
/// 先解析校验证书链与私钥是否配对，再封存落盘；失败不动原证书。
pub fn import_tunnel_cert(
    st: &Arc<AppState>,
    tunnel_id: &str,
    cert_pem: &[u8],
    key_pem: &[u8],
) -> Result<String, String> {
    if tunnel_id.trim().is_empty() {
        return Err("这条连接还没有稳定 id，先保存一次配置".into());
    }
    let dir = tls::frp_tunnel_dir(tunnel_id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建证书目录失败: {e}"))?;
    let cert_path = dir.join("custom-cert.pem");
    let key_path = dir.join("custom-key.pem");
    let fp = tls::write_pem_pair(cert_pem, key_pem, &cert_path, &key_path)
        .map_err(|e| format!("导入失败（证书与私钥不匹配？）: {e:#}"))?;

    let mut cfg = st.cfg();
    if let Some(t) = cfg.tunnel.frp.tunnels.iter_mut().find(|t| t.id == tunnel_id) {
        t.cert.mode = "import".to_string();
        t.cert.cert_file = "custom-cert.pem".to_string();
        t.cert.key_file = "custom-key.pem".to_string();
        t.cert.imported_ms = now_ms();
    } else {
        return Err("找不到这条 frp 连接（可能刚被删除）".into());
    }
    cfg.save().map_err(|e| format!("保存配置失败: {e:#}"))?;
    st.set_cfg(cfg);
    sync(st, false).map_err(|e| format!("{e:#}"))?;
    st.log(format!("frp 连接证书已导入并热加载（指纹 {fp}）"));
    Ok(fp)
}

/// 把某条连接切回自签（会按当前域名/IP 重新生成）。
pub fn set_tunnel_self_signed(st: &Arc<AppState>, tunnel_id: &str) -> Result<(), String> {
    let mut cfg = st.cfg();
    let Some(t) = cfg.tunnel.frp.tunnels.iter_mut().find(|t| t.id == tunnel_id) else {
        return Err("找不到这条 frp 连接".into());
    };
    t.cert = crate::config::TunnelCertCfg::default();
    cfg.save().map_err(|e| format!("保存配置失败: {e:#}"))?;
    st.set_cfg(cfg);
    sync(st, false).map_err(|e| format!("{e:#}"))?;
    Ok(())
}

/// 把「frp 默认来源」应用给所有连接（批量操作）。
pub fn apply_frp_default(st: &Arc<AppState>, mode: &str) -> Result<(), String> {
    let mut cfg = st.cfg();
    cfg.cert.frp.mode = if mode == "import" { "import" } else { "self_signed" }.to_string();
    // 「导入」没法批量（每条连接的文件不同），只记录默认值；
    // 「自签」是真批量动作：所有连接都回到自签（导入的文件留在目录里不删）。
    if cfg.cert.frp.mode == "self_signed" {
        for t in &mut cfg.tunnel.frp.tunnels {
            t.cert = crate::config::TunnelCertCfg::default();
        }
    }
    cfg.save().map_err(|e| format!("保存配置失败: {e:#}"))?;
    st.set_cfg(cfg);
    sync(st, false).map_err(|e| format!("{e:#}"))?;
    Ok(())
}

/// 证书页要展示的目录（「打开证书目录」按钮）。
pub fn frp_cert_root() -> PathBuf {
    tls::frp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_hosts_only_use_connection_declared_domains() {
        let mut t = FrpTunnel::default();
        t.custom_domain = "home.example.com, frp2.example.com".into();
        t.builtin_domain = "abc.provider.com".into();
        t.subdomain = "game".into();
        t.subdomain_host = "frp.example.com".into();
        let hosts = tunnel_hosts("node.provider.com", &t);
        for want in [
            "home.example.com",
            "frp2.example.com",
            "abc.provider.com",
            "game.frp.example.com",
        ] {
            assert!(hosts.iter().any(|h| h == want), "缺少 {want}: {hosts:?}");
        }
        assert!(
            !hosts.iter().any(|h| h == "node.provider.com"),
            "公共节点地址不能参与 SNI 匹配（几条连接会抢同一张证书）"
        );
        // 无域名时为空，裸 IP 入口就继续用主证书
        let plain = FrpTunnel::default();
        assert!(tunnel_hosts("node.provider.com", &plain).is_empty());
    }

    #[test]
    fn stable_names_drop_volatile_ips() {
        let names = vec![
            "home.duckdns.org".to_string(),
            "2001:db8::1".to_string(),
            "192.168.1.9".to_string(),
            "PC".to_string(),
        ];
        let stable = stable_names(&names);
        assert_eq!(stable, vec!["home.duckdns.org".to_string(), "PC".to_string()]);
        assert!(is_dns_name("home.example.com"));
        assert!(!is_dns_name("2001:db8::1"));
    }
}