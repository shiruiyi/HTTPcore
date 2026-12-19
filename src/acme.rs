//! 内置 ACME 客户端（Let's Encrypt）：自动申请 + 自动续期 HTTPS 证书。
//!
//! 目标很具体：让浏览器不再弹「证书不受信任」。实现上不引一整套 TLS 客户端
//! 依赖（HTTPS 出站继续复用系统 `curl.exe`），签名用 rcgen 已经带进来的
//! ring ECDSA P-256；ACME 要求的 ES256 JWS、JWK 指纹、CSR 都在这里拼好。
//!
//! 验证方式三选一：
//! - `dns`：自动把 `_acme-challenge` TXT 写到 Cloudflare / DuckDNS（复用 DDNS
//!   配置里的 Token）；写完会用 DoH 查一遍，确实解析到才继续，避免「闷头重试」；
//! - `dns_manual`：任意服务商。UI 给出记录名和值，用户加到 DNS 后点「继续」，
//!   程序同样用 DoH 轮询直到生效；
//! - `http`：临时监听 80 端口应答 `/.well-known/acme-challenge/...`，适合有公网
//!   IPv4 / 已把 80 映射出去的场景。
//!
//! 失败或还没配域名时**不改变现有服务**：仍在用自签证书提供 HTTPS，只是浏览器
//! 会提示不受信任；成功签发后通过 `tls::import_certificate()` 热加载，不用重启。

use crate::config::{Config, DdnsCfg};
use rcgen::{CertificateParams, DnType, KeyPair, SigningKey, PKCS_ECDSA_P256_SHA256};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::Duration;

const LE_PROD: &str = "https://acme-v02.api.letsencrypt.org/directory";
const LE_STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";
const UA: &str = "HTTPcore (Windows; ACME)";
/// 离到期不到 30 天就续期：Let's Encrypt 证书 90 天有效，留足重试余量。
pub const RENEW_AHEAD_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// 失败后至少隔 1 小时再自动重试，避免刷爆 Let's Encrypt 的失败限流。
const RETRY_GAP_MS: i64 = 60 * 60 * 1000;
const TXT_PREFIX: &str = "_acme-challenge";

// ---------------------------------------------------------------- 进度

/// 手动 TXT 验证时给 UI 的提示。
#[derive(Clone, Debug, Default)]
pub struct Manual {
    /// 完整记录名：`_acme-challenge.<域名>`（自检/DoH 查询用）
    pub host: String,
    /// 相对记录名：多数 DNS 面板的 Name/Host 字段要填这个
    pub relative: String,
    pub value: String,
    pub hint: String,
}

/// 签发进度（UI 每帧读一次，都是极小结构体）。
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub running: bool,
    pub stage: String,
    pub manual: Option<Manual>,
    pub last: Option<(bool, String)>,
    pub expire_ms: i64,
}

static PROG: OnceLock<RwLock<Progress>> = OnceLock::new();

fn prog() -> &'static RwLock<Progress> {
    PROG.get_or_init(|| RwLock::new(Progress::default()))
}

pub fn progress() -> Progress {
    prog().read().map(|g| g.clone()).unwrap_or_default()
}

fn set_stage(msg: &str) {
    if let Ok(mut g) = prog().write() {
        g.stage = msg.to_string();
    }
}

fn set_manual(m: Option<Manual>) {
    if let Ok(mut g) = prog().write() {
        g.manual = m;
    }
}

fn finish(ok: bool, msg: String, expire_ms: i64) {
    if let Ok(mut g) = prog().write() {
        g.running = false;
        g.manual = None;
        g.stage.clear();
        g.last = Some((ok, msg));
        if ok && expire_ms > 0 {
            g.expire_ms = expire_ms;
        }
    }
}

// ---------------------------------------------------------------- 手动确认

#[derive(Default)]
struct ManualState {
    confirmed: bool,
    cancelled: bool,
}

static MANUAL: OnceLock<(Mutex<ManualState>, Condvar)> = OnceLock::new();

fn manual_slot() -> &'static (Mutex<ManualState>, Condvar) {
    MANUAL.get_or_init(|| (Mutex::new(ManualState::default()), Condvar::new()))
}

/// UI 上点「我已添加 TXT，继续验证」。
pub fn confirm_manual() {
    let (m, cv) = manual_slot();
    if let Ok(mut g) = m.lock() {
        g.confirmed = true;
        cv.notify_all();
    }
}

/// UI 上点「取消」：不只管手动确认，整个签发流程都停。
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
    set_stage("正在取消…");
    kill_curl();
    let (m, cv) = manual_slot();
    if let Ok(mut g) = m.lock() {
        g.cancelled = true;
        cv.notify_all();
    }
}

fn reset_manual() {
    let (m, _) = manual_slot();
    if let Ok(mut g) = m.lock() {
        g.confirmed = false;
        g.cancelled = false;
    }
}

fn wait_manual(timeout: Duration) -> bool {
    let (m, cv) = manual_slot();
    let deadline = std::time::Instant::now() + timeout;
    let mut g = match m.lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    loop {
        if g.cancelled || cancel_requested() {
            return false;
        }
        if g.confirmed {
            return true;
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return false;
        }
        let wait = (deadline - now).min(Duration::from_millis(500));
        g = match cv.wait_timeout(g, wait) {
            Ok((g, _)) => g,
            Err(_) => return false,
        };
    }
}

// ---------------------------------------------------------------- 对外入口

#[derive(Clone, Debug)]
pub struct Issued {
    pub fingerprint: String,
    pub expire_ms: i64,
    pub staging: bool,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 证书要签给哪个域名：优先用证书页填的，否则用 DDNS 的完整域名。
pub fn target_domain(cfg: &Config) -> String {
    let raw = if !cfg.cert.acme_domain.trim().is_empty() {
        cfg.cert.acme_domain.trim().to_string()
    } else {
        crate::ddns::full_domain(&cfg.tunnel.direct.ddns)
    };
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// 域名合法性：ACME 不接受 IP / 通配符（这里不提供通配符 UI），也不接受空格。
pub fn domain_ok(domain: &str) -> bool {
    if domain.is_empty() || domain.len() > 253 || !domain.contains('.') {
        return false;
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return false;
    }
    domain
        .split('.')
        .all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// DNS-01 是否全自动：只有 Cloudflare / DuckDNS 能由本程序直接写 TXT。
pub fn auto_dns_provider(ddns: &DdnsCfg) -> bool {
    // 不要求 DDNS 开关打开：用户可能只想用这个 Token 签证书，不想推 AAAA。
    crate::ddns::supports_txt_auto(&ddns.provider) && !ddns.token.trim().is_empty()
}

/// 后台申请/续期：同一时间只允许一个任务（UI 按钮和自动续期共用）。
pub fn start(st: Arc<crate::state::AppState>, reason: &str) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        st.log("自动证书：已有申请任务在跑，稍等");
        return;
    }
    {
        let mut g = match prog().write() {
            Ok(g) => g,
            Err(_) => {
                RUNNING.store(false, Ordering::SeqCst);
                return;
            }
        };
        g.running = true;
        g.stage = "准备中…".to_string();
        g.manual = None;
    }
    reset_manual();
    reset_cancel();
    LAST_TRY.store(now_ms(), Ordering::SeqCst);

    let cfg = st.cfg();
    let st2 = st.clone();
    let reason = reason.to_string();
    let log = move |msg: &str| {
        st2.log(format!("自动证书：{msg}"));
    };
    std::thread::spawn(move || {
        // 签发线程里万一 panic，不能把「正在申请」永远挂住：转成一条失败结果。
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            issue(&cfg, &|m: &str| log(m))
        }))
        .unwrap_or_else(|_| Err("内部错误（panic），本次申请已中止，请查看运行日志".to_string()));
        match result {
            Ok(r) => {
                let mute = if r.staging {
                    "（测试环境证书，浏览器不信任）"
                } else {
                    ""
                };
                // notAfter 解析失败（极少数格式）时按 60 天估算：宁可提前续，
                // 也不能让「到期时间未知」变成每 30 分钟重签一次的限流炸弹。
                let expire_ms = if r.expire_ms > 0 {
                    r.expire_ms
                } else {
                    now_ms() + 60 * 24 * 60 * 60 * 1000
                };
                let expire = fmt_date(expire_ms);
                let mut c = st.cfg();
                c.cert.mode = "acme".to_string();
                c.cert.cert_file = "acme-cert.pem".to_string();
                c.cert.key_file = "acme-key.pem".to_string();
                c.cert.acme_last_ms = now_ms();
                c.cert.acme_expire_ms = expire_ms;
                c.cert.acme_last_err.clear();
                if let Err(e) = c.save() {
                    st.log(format!("自动证书：配置保存失败（证书已生效）: {e:#}"));
                }
                st.set_cfg(c);
                st.set_tls_fingerprint(r.fingerprint.clone());
                st.log(format!(
                    "自动证书{reason}成功：{}{mute}，到期 {expire}，指纹 {}（已热加载）",
                    if r.staging { "Let's Encrypt 测试证书" } else { "Let's Encrypt 证书" },
                    &r.fingerprint[..12.min(r.fingerprint.len())]
                ));
                finish(
                    true,
                    format!("签发成功{mute}，证书到期 {expire}"),
                    expire_ms,
                );
            }
            Err(e) if e == "已取消" => {
                st.log(format!("自动证书{reason}已取消"));
                finish(false, "已取消".into(), 0);
            }
            Err(e) => {
                st.log(format!("自动证书{reason}失败：{e}"));
                let mut c = st.cfg();
                c.cert.acme_last_err = e.clone();
                let _ = c.save();
                st.set_cfg(c);
                finish(false, e.clone(), 0);
            }
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
}

/// 启动后台续期线程：每 30 分钟看一次，离到期 30 天内就自动续。
pub fn spawn_renewer(st: Arc<crate::state::AppState>) {
    std::thread::spawn(move || {
        // 启动阶段先让端口/UI 稳定，再考虑签发；首次签发失败也不会卡启动。
        std::thread::sleep(Duration::from_secs(20));
        loop {
            let cfg = st.cfg();
            let acme = cfg.cert.mode == "acme";
            if acme && cfg.cert.acme_auto {
                let domain = target_domain(&cfg);
                let due = cfg.cert.acme_expire_ms <= 0
                    || cfg.cert.acme_expire_ms - now_ms() < RENEW_AHEAD_MS;
                let gap_ok = now_ms() - LAST_TRY.load(Ordering::SeqCst) > RETRY_GAP_MS;
                // 「手动 TXT」不能无人值守：后台线程只负责能自己完成的验证方式，
                // 否则每次都要空等 15 分钟、失败后再循环。
                let needs_manual = cfg.cert.acme_challenge == "dns_manual"
                    || (cfg.cert.acme_challenge == "dns"
                        && !auto_dns_provider(&cfg.tunnel.direct.ddns));
                if due && gap_ok && domain_ok(&domain) && !progress().running {
                    if needs_manual {
                        static WARNED: AtomicBool = AtomicBool::new(false);
                        if !WARNED.swap(true, Ordering::SeqCst) {
                            st.log(format!(
                                "自动证书：{} 的验证方式需要手动添加 TXT，后台不会自动申请；请到「穿透 → 证书」点「立即申请」",
                                domain
                            ));
                        }
                    } else {
                        start(st.clone(), "续期");
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(30 * 60));
        }
    });
}

static LAST_TRY: AtomicI64 = AtomicI64::new(0);

/// 全局取消标记：DNS 等待、授权轮询、订单轮询、手动确认、curl 请求都看它。
/// 以前只有一个「手动确认」的取消，点了别的阶段的取消按钮等于没点。
static CANCEL: AtomicBool = AtomicBool::new(false);
/// 正在跑的 curl 子进程 PID：取消时直接结束它，不用等 45 秒网络超时。
static CURL_PID: AtomicU64 = AtomicU64::new(0);

fn cancel_requested() -> bool {
    CANCEL.load(Ordering::SeqCst)
}

fn check_cancel() -> Result<(), String> {
    if cancel_requested() {
        Err("已取消".to_string())
    } else {
        Ok(())
    }
}

fn reset_cancel() {
    CANCEL.store(false, Ordering::SeqCst);
}

fn kill_curl() {
    let pid = CURL_PID.swap(0, Ordering::SeqCst);
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F", "/T"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

// ---------------------------------------------------------------- 主流程

fn issue(cfg: &Config, log: &dyn Fn(&str)) -> Result<Issued, String> {
    let domain = target_domain(cfg);
    if !domain_ok(&domain) {
        return Err(
            "没有可用的域名：先在「穿透 → IPv6 DDNS」填域名和 Token（Cloudflare/DuckDNS），\
             或在证书页单独填一个已解析到本机的域名"
                .into(),
        );
    }
    if !crate::ddns::has_curl() {
        return Err("系统缺少 curl.exe（Windows 10 1803+ 自带），无法访问 Let's Encrypt".into());
    }
    check_cancel()?;

    let staging = cfg.cert.acme_staging;
    let dir_url = directory_url(staging);
    note(log, &format!("读取 ACME 目录（{}）", if staging { "测试环境" } else { "正式环境" }));
    let (dir_code, dir_json) = http_json("GET", &dir_url, &[], None, 25).map_err(|e| {
        if e == "已取消" {
            e
        } else {
            format!("访问 Let's Encrypt 失败（检查网络/DNS）：{e}")
        }
    })?;
    if dir_code != 200 {
        return Err(format!(
            "访问 Let's Encrypt 目录失败 HTTP {dir_code}（可能被网络/代理拦截）"
        ));
    }
    let dir = dir_json.ok_or_else(|| "ACME 目录不是 JSON".to_string())?;
    check_cancel()?;
    let url = |k: &str| {
        dir.get(k)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| format!("ACME 目录缺少 {k}"))
    };

    let account_key = load_or_create_key(&acme_dir().join("account-key.pem"))?;
    let mut acme = Acme {
        key: account_key,
        kid: None,
        nonce: String::new(),
        dir: dir.clone(),
    };
    acme.nonce = acme.fetch_nonce()?;

    // 1) 账户：同一个密钥重复注册会返回同一个账户（200），不会重复建号。
    let mut payload = json!({ "termsOfServiceAgreed": true });
    if let Some(mail) = contact_email(cfg) {
        payload["contact"] = json!([format!("mailto:{mail}")]);
    }
    note(log, "注册/登录 ACME 账户");
    let resp = acme.post(&url("newAccount")?, Some(&payload))?;
    if !(200..300).contains(&resp.code) {
        return Err(acme_error(&resp, "注册 ACME 账户失败"));
    }
    let kid = header(&resp, "location")
        .ok_or_else(|| "ACME 账户响应没带 Location，无法继续".to_string())?;
    acme.kid = Some(kid);
    check_cancel()?;

    // 2) 下单
    note(log, &format!("申请证书：{domain}"));
    let order_payload = json!({ "identifiers": [{ "type": "dns", "value": domain }] });
    let resp = acme.post(&url("newOrder")?, Some(&order_payload))?;
    if !(200..300).contains(&resp.code) {
        return Err(acme_error(&resp, "创建 ACME 订单失败"));
    }
    let order: Value =
        serde_json::from_slice(&resp.body).map_err(|e| format!("订单响应不是 JSON: {e}"))?;
    let order_url = header(&resp, "location").unwrap_or_default();
    if order.get("status").and_then(|v| v.as_str()) == Some("invalid") {
        return Err(format!(
            "订单被 Let's Encrypt 直接拒绝：{}",
            order_error(&order)
        ));
    }
    let finalize = order
        .get("finalize")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "订单缺少 finalize 地址".to_string())?
        .to_string();
    let authz: Vec<String> = order
        .get("authorizations")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if authz.is_empty() {
        return Err("订单没有待验证的授权（域名可能已无效）".into());
    }

    // 3) 逐个授权验证
    let want = match cfg.cert.acme_challenge.as_str() {
        "http" => "http-01",
        _ => "dns-01",
    };
    for az_url in authz {
        check_cancel()?;
        let az = acme.post_as_get(&az_url)?;
        if az.get("status").and_then(|v| v.as_str()) == Some("valid") {
            continue;
        }
        let ch = az
            .get("challenges")
            .and_then(|v| v.as_array())
            .and_then(|a| {
                a.iter()
                    .find(|c| c.get("type").and_then(|t| t.as_str()) == Some(want))
            })
            .ok_or_else(|| {
                format!(
                    "Let's Encrypt 没有提供 {want} 验证方式（域名可能不支持该方式）"
                )
            })?;
        let ch_url = ch
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "验证挑战缺少 url".to_string())?
            .to_string();
        let token = ch
            .get("token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "验证挑战缺少 token".to_string())?
            .to_string();
        let key_auth = format!("{token}.{}", acme.thumbprint()?);

        let mut http_guard = None;
        let mut cleanup: Option<TxtCleanup> = None;
        if want == "dns-01" {
            let value = b64u(Sha256::digest(key_auth.as_bytes()).as_slice());
            let host = format!("{TXT_PREFIX}.{domain}");
            let ddns = cfg.tunnel.direct.ddns.clone();
            if cfg.cert.acme_challenge == "dns" && auto_dns_provider(&ddns) {
                note(
                    log,
                    &format!(
                        "写入 DNS TXT（{}）：{host}",
                        crate::ddns::provider(&ddns.provider)
                            .map(|p| p.name)
                            .unwrap_or(ddns.provider.as_str())
                    ),
                );
                cleanup = Some(publish_txt(&ddns, &domain, &value)?);
                // 公共 DoH 有缓存，可能暂时看不到刚写的 TXT；确认不到也继续提交，
                // 让 Let's Encrypt 直接问权威 DNS（真没写进去它会给出明确失败原因）。
                if !wait_txt(&host, &value, 90, log) {
                    check_cancel()?;
                    note(
                        log,
                        "公共 DNS 还没查到 TXT（可能是缓存），仍提交给 Let's Encrypt 验证",
                    );
                }
            } else {
                let manual = Manual {
                    host: host.clone(),
                    relative: TXT_PREFIX.to_string(),
                    value: value.clone(),
                    hint: manual_hint(&ddns, &domain),
                };
                set_manual(Some(manual.clone()));
                note(log, "等待手动添加 DNS TXT…");
                if !wait_manual(Duration::from_secs(15 * 60)) {
                    set_manual(None);
                    return Err("等待手动添加 TXT 超时/已取消".into());
                }
                set_manual(None);
                note(log, "检查 TXT 是否生效…");
                if !wait_txt(&host, &value, 150, log) {
                    check_cancel()?;
                    note(
                        log,
                        "公共 DNS 还没查到 TXT，仍提交验证；如果失败请对照上面的记录名和值再检查一次",
                    );
                }
            }
        } else {
            note(log, "启动 80 端口验证服务…");
            http_guard = Some(HttpChallenge::start(&token, &key_auth)?);
        }

        check_cancel()?;
        note(log, "让 Let's Encrypt 来验证…");
        let resp = acme.post(&ch_url, Some(&json!({})))?;
        if !(200..300).contains(&resp.code) {
            drop(http_guard);
            if let Some(c) = cleanup.take() {
                let _ = unpublish_txt(&cfg.tunnel.direct.ddns, c);
            }
            return Err(acme_error(&resp, "提交验证失败"));
        }
        // 轮询授权状态（失败的挑战里带 detail，直接转成人话）。
        let mut valid = false;
        let mut detail = String::new();
        for _ in 0..60 {
            std::thread::sleep(Duration::from_secs(3));
            check_cancel()?;
            let az = acme.post_as_get(&az_url)?;
            let status = az.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if status == "valid" {
                valid = true;
                break;
            }
            if status == "invalid" {
                detail = az
                    .get("challenges")
                    .and_then(|v| v.as_array())
                    .and_then(|a| {
                        a.iter()
                            .find(|c| c.get("status").and_then(|s| s.as_str()) == Some("invalid"))
                    })
                    .and_then(|c| c.get("error"))
                    .map(|e| {
                        format!(
                            "{} {}",
                            e.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                            e.get("detail").and_then(|v| v.as_str()).unwrap_or("")
                        )
                    })
                    .unwrap_or_else(|| "验证失败（没有详细原因）".into());
                break;
            }
        }
        drop(http_guard);
        if let Some(c) = cleanup.take() {
            let _ = unpublish_txt(&cfg.tunnel.direct.ddns, c);
        }
        if !valid {
            return Err(format!(
                "{}；{}",
                if want == "http-01" {
                    "80 端口验证失败：确认公网能访问本机 80（路由器映射 / frp），且没有别的程序占用"
                } else {
                    "DNS 验证失败"
                },
                detail
            ));
        }
    }

    // 4) 生成 CSR 并 finalize
    let cert_key = load_or_generate_cert_key()?;
    check_cancel()?;
    let csr = csr_der(&domain, &cert_key)?;
    note(log, "提交 CSR…");
    let resp = acme.post(&finalize, Some(&json!({ "csr": b64u(&csr) })))?;
    if !(200..300).contains(&resp.code) {
        return Err(acme_error(&resp, "提交 CSR 失败"));
    }

    // 5) 等订单 valid，再下载证书
    let mut cert_url = String::new();
    for _ in 0..40 {
        check_cancel()?;
        let order2 = acme.post_as_get(&order_url)?;
        match order2.get("status").and_then(|v| v.as_str()).unwrap_or("") {
            "valid" => {
                cert_url = order2
                    .get("certificate")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                break;
            }
            "invalid" => {
                return Err(format!(
                    "订单被 Let's Encrypt 判定失败：{}",
                    order_error(&order2)
                ))
            }
            _ => std::thread::sleep(Duration::from_secs(3)),
        }
    }
    if cert_url.is_empty() {
        return Err("等待证书签发超时（订单一直没到 valid）".into());
    }

    note(log, "下载证书…");
    let resp = acme.post_as_get_with(&cert_url, Some("application/pem-certificate-chain"))?;
    if !(200..300).contains(&resp.code) {
        return Err(acme_error(&resp, "下载证书失败"));
    }
    if !String::from_utf8_lossy(&resp.body).contains("BEGIN CERTIFICATE") {
        return Err("证书下载内容不是 PEM（可能被代理拦截）".into());
    }

    // 6) 落盘 + 热加载（失败时旧证书原样保留）
    check_cancel()?;
    let key_pem = cert_key.serialize_pem();
    let fp = crate::tls::import_certificate(&resp.body, key_pem.as_bytes(), "acme-cert.pem", "acme-key.pem")
        .map_err(|e| format!("保存/加载证书失败: {e:#}"))?;
    let expire_ms = crate::tls::cert_not_after_ms(&resp.body).unwrap_or(0);
    note(log, "证书已热加载");
    Ok(Issued {
        fingerprint: fp,
        expire_ms,
        staging,
    })
}

fn contact_email(cfg: &Config) -> Option<String> {
    let m = cfg.cert.acme_email.trim();
    if m.is_empty() {
        return None;
    }
    // 只做最基本的形状检查：ACME 服务器会再校验一次。
    if m.contains('@') && !m.contains(' ') && m.len() <= 254 {
        Some(m.to_string())
    } else {
        None
    }
}

fn note(log: &dyn Fn(&str), msg: &str) {
    set_stage(msg);
    log(msg);
}

pub fn fmt_date(ms: i64) -> String {
    if ms <= 0 {
        return "未知".into();
    }
    let days = (ms / 1000).div_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn manual_hint(ddns: &DdnsCfg, domain: &str) -> String {
    match ddns.provider.as_str() {
        "dynv6" => format!(
            "dynv6：My Zones → 选中 zone → Add record；Type 选 TXT，Name 只填 `_acme-challenge`\
             （相对名）。填完整域名 {domain} 会被再拼一次 zone，验证必然失败。"
        ),
        "dynu" => "Dynu：DNS Records → Add → TXT，Host/Name 填 `_acme-challenge`（相对名）。".into(),
        "noip" => "No-IP：免费动态域名通常没有 TXT 记录（需要 Enhanced/Plus 或自己的域名）。\
             面板里找不到 TXT 就改用「80 端口」验证，或换一个服务商。"
            .into(),
        "freedns" => "FreeDNS：域名 → 编辑记录 → 添加 TXT，Subdomain 填 `_acme-challenge`。".into(),
        "cloudflare" => {
            "Cloudflare：DNS → Records → Add record → TXT，Name 填 `_acme-challenge`\
             （面板会自动补上域名后缀）。"
                .into()
        }
        "duckdns" => "DuckDNS：TXT 记录作用于该子域及其所有子子域，按面板要求填相对名即可。".into(),
        _ => format!(
            "请到域名 DNS 面板新增 TXT：Name/Host 填相对名 `_acme-challenge`；\
             完整名 {domain} 只用于自检查询（nslookup/dig）。"
        ),
    }
}

// ---------------------------------------------------------------- ACME 会话

struct Acme {
    key: KeyPair,
    kid: Option<String>,
    nonce: String,
    dir: Value,
}

impl Acme {
    fn fetch_nonce(&mut self) -> Result<String, String> {
        let url = self
            .dir
            .get("newNonce")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "ACME 目录缺少 newNonce".to_string())?;
        let resp = http("HEAD", url, &[], None, 15)?;
        header(&resp, "replay-nonce").ok_or_else(|| "ACME 服务器没有返回 nonce".to_string())
    }

    fn jwk(&self) -> Result<Value, String> {
        let raw = self.key.public_key_raw();
        if raw.len() != 65 || raw[0] != 0x04 {
            return Err("ACME 账户密钥不是 P-256（无法生成 JWK）".into());
        }
        Ok(json!({
            "crv": "P-256",
            "kty": "EC",
            "x": b64u(&raw[1..33]),
            "y": b64u(&raw[33..65]),
        }))
    }

    /// RFC 7638 指纹：固定字段顺序，不能依赖 serde 的 map 顺序。
    fn thumbprint(&self) -> Result<String, String> {
        let raw = self.key.public_key_raw();
        if raw.len() != 65 || raw[0] != 0x04 {
            return Err("ACME 账户密钥不是 P-256".into());
        }
        let canon = format!(
            "{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{}\",\"y\":\"{}\"}}",
            b64u(&raw[1..33]),
            b64u(&raw[33..65])
        );
        Ok(b64u(Sha256::digest(canon.as_bytes()).as_slice()))
    }

    /// ACME 要求 **flattened JSON** 序列化的 JWS（不是 compact 三段串）：
    /// RFC 8555 §6.2。返回 (protected, payload, signature) 三段，由调用方拼 JSON。
    fn jws(&self, url: &str, payload: Option<&Value>) -> Result<(String, String, String), String> {
        let nonce = self.nonce.trim();
        if nonce.is_empty() {
            return Err("ACME nonce 为空".into());
        }
        let protected = if let Some(kid) = &self.kid {
            json!({ "alg": "ES256", "kid": kid, "nonce": nonce, "url": url })
        } else {
            json!({ "alg": "ES256", "jwk": self.jwk()?, "nonce": nonce, "url": url })
        };
        let p64 = b64u(serde_json::to_string(&protected)
            .map_err(|e| format!("序列化 JWS 头失败: {e}"))?
            .as_bytes());
        let body64 = match payload {
            Some(v) => b64u(
                serde_json::to_string(v)
                    .map_err(|e| format!("序列化 JWS 载荷失败: {e}"))?
                    .as_bytes(),
            ),
            None => String::new(),
        };
        let signing_input = format!("{p64}.{body64}");
        let sig = self
            .key
            .sign(signing_input.as_bytes())
            .map_err(|e| format!("ACME 签名失败: {e}"))?;
        let raw = der_ecdsa_to_raw(&sig)?;
        Ok((p64, body64, b64u(&raw)))
    }

    fn post(&mut self, url: &str, payload: Option<&Value>) -> Result<Resp, String> {
        self.post_with(url, payload, None)
    }

    fn post_with(
        &mut self,
        url: &str,
        payload: Option<&Value>,
        accept: Option<&str>,
    ) -> Result<Resp, String> {
        // badNonce 是 ACME 的正常现象（服务器轮换 nonce），刷新后重试一次即可。
        let mut last = String::new();
        for _ in 0..2 {
            if self.nonce.trim().is_empty() {
                self.nonce = self.fetch_nonce()?;
            }
            let (protected, payload64, signature) = self.jws(url, payload)?;
            let body = format!(
                "{{\"protected\":\"{protected}\",\"payload\":\"{payload64}\",\"signature\":\"{signature}\"}}"
            );
            let mut headers: Vec<(&str, String)> =
                vec![("Content-Type", "application/jose+json".to_string())];
            if let Some(a) = accept {
                headers.push(("Accept", a.to_string()));
            }
            let refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let resp = http("POST", url, &refs, Some(body.as_bytes()), 45)?;
            self.nonce = header(&resp, "replay-nonce").unwrap_or_default();
            if resp.code >= 200 && resp.code < 300 {
                return Ok(resp);
            }
            let text = String::from_utf8_lossy(&resp.body).to_string();
            if text.contains("badNonce") {
                last = text;
                self.nonce = self.fetch_nonce()?;
                continue;
            }
            return Ok(resp);
        }
        Err(format!("ACME nonce 一直不被接受：{last}"))
    }

    /// POST-as-GET：ACME 规定读资源也要签名，不能直接 GET。
    fn post_as_get(&mut self, url: &str) -> Result<Value, String> {
        let resp = self.post_with(url, None, None)?;
        if !(200..300).contains(&resp.code) {
            return Err(format!(
                "读取 ACME 资源失败 HTTP {}：{}",
                resp.code,
                short(&String::from_utf8_lossy(&resp.body))
            ));
        }
        serde_json::from_slice(&resp.body).map_err(|e| format!("ACME 返回不是 JSON: {e}"))
    }

    fn post_as_get_with(&mut self, url: &str, accept: Option<&str>) -> Result<Resp, String> {
        self.post_with(url, None, accept)
    }
}

/// 订单/授权里的 error 对象转成人话（Boulder 的格式是 {type, detail, subproblems}）。
fn order_error(v: &Value) -> String {
    let e = &v["error"];
    let detail = e.get("detail").and_then(|x| x.as_str()).unwrap_or("");
    let typ = e.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let mut msg = if detail.is_empty() {
        e.to_string()
    } else {
        detail.to_string()
    };
    if typ.contains("rejectedIdentifier") {
        msg.push_str("（域名格式/后缀被 Let's Encrypt 拒绝，或属于禁止签发的保留域名）");
    }
    if let Some(subs) = e.get("subproblems").and_then(|x| x.as_array()) {
        for s in subs {
            if let Some(d) = s.get("detail").and_then(|x| x.as_str()) {
                msg.push_str(&format!("；{d}"));
            }
        }
    }
    msg
}

fn acme_error(resp: &Resp, prefix: &str) -> String {
    let text = String::from_utf8_lossy(&resp.body).to_string();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let detail = v.get("detail").and_then(|x| x.as_str()).unwrap_or("");
    let hint = if typ.contains("rateLimited") {
        "（Let's Encrypt 限流：同一域名 7 天内最多 5 张重复证书，等一周或先用测试环境）"
    } else if typ.contains("unauthorized") {
        "（域名解析还没指向本机，或 TXT/80 端口验证没通过）"
    } else if typ.contains("invalidContact") || typ.contains("malformed") {
        "（检查邮箱/域名格式）"
    } else {
        ""
    };
    format!(
        "{prefix} HTTP {} {typ}{hint}：{}",
        resp.code,
        short(if detail.is_empty() { &text } else { detail })
    )
}

// ---------------------------------------------------------------- DNS-01

enum TxtCleanup {
    Cloudflare { zone: String, id: String },
    DuckDns { sub: String },
}

fn publish_txt(ddns: &DdnsCfg, domain: &str, value: &str) -> Result<TxtCleanup, String> {
    match ddns.provider.as_str() {
        "cloudflare" => {
            let zone = cf_zone(ddns, domain)?;
            let name = format!("{TXT_PREFIX}.{domain}");
            let id = cf_create_txt(ddns, &zone, &name, value)?;
            Ok(TxtCleanup::Cloudflare { zone, id })
        }
        "duckdns" => {
            let sub = crate::ddns::duckdns_sub(domain);
            let url = format!(
                "https://www.duckdns.org/update?domains={}&token={}&txt={}&verbose=true",
                crate::ddns::enc(&sub),
                crate::ddns::enc(ddns.token.trim()),
                crate::ddns::enc(value)
            );
            let resp = http("GET", &url, &[], None, 25)?;
            let body = String::from_utf8_lossy(&resp.body).to_string();
            if !body.trim().eq_ignore_ascii_case("OK") {
                return Err(format!(
                    "DuckDNS 写入 TXT 失败：{}（检查 Token）",
                    short(&body)
                ));
            }
            Ok(TxtCleanup::DuckDns { sub })
        }
        other => Err(format!(
            "{other} 不支持自动写 TXT，请把验证方式改成「手动 TXT」或「80 端口」"
        )),
    }
}

fn unpublish_txt(ddns: &DdnsCfg, c: TxtCleanup) {
    match c {
        TxtCleanup::Cloudflare { zone, id } => {
            let _ = cf_delete_txt(ddns, &zone, &id);
        }
        TxtCleanup::DuckDns { sub } => {
            let url = format!(
                "https://www.duckdns.org/update?domains={}&token={}&txt=&clear=true",
                crate::ddns::enc(&sub),
                crate::ddns::enc(ddns.token.trim())
            );
            let _ = http("GET", &url, &[], None, 15);
        }
    }
}

fn cf_zone(ddns: &DdnsCfg, domain: &str) -> Result<String, String> {
    if !ddns.zone_id.trim().is_empty() {
        return Ok(ddns.zone_id.trim().to_string());
    }
    for cand in crate::ddns::zone_suffixes(domain) {
        let url = format!(
            "https://api.cloudflare.com/client/v4/zones?name={}",
            crate::ddns::enc(&cand)
        );
        let v = cf_call(ddns, "GET", &url, None)?;
        if let Some(id) = v["result"][0]["id"].as_str() {
            return Ok(id.to_string());
        }
    }
    Err("找不到 Cloudflare Zone：确认域名托管在 Cloudflare，或填 Zone ID".into())
}

fn cf_create_txt(ddns: &DdnsCfg, zone: &str, name: &str, value: &str) -> Result<String, String> {
    let list_url = format!(
        "https://api.cloudflare.com/client/v4/zones/{zone}/dns_records?type=TXT&name={}",
        crate::ddns::enc(name)
    );
    let same_value = |v: &Value| -> Option<String> {
        v["result"].as_array().and_then(|arr| {
            arr.iter()
                .find(|r| {
                    r["content"]
                        .as_str()
                        .map(|c| c.trim().trim_matches('"') == value)
                        .unwrap_or(false)
                })
                .and_then(|r| r["id"].as_str().map(|s| s.to_string()))
        })
    };

    // 优先复用「已经存在且值相同」的记录（上次异常退出留下的），不碰别的 TXT；
    // 否则新建一条，验证完只删自己这条。
    if let Ok(v) = cf_call(ddns, "GET", &list_url, None) {
        if let Some(id) = same_value(&v) {
            return Ok(id);
        }
    }
    let body = json!({
        "type": "TXT",
        "name": name,
        "content": value,
        "ttl": 60,
    })
    .to_string();
    let created = cf_call(
        ddns,
        "POST",
        &format!("https://api.cloudflare.com/client/v4/zones/{zone}/dns_records"),
        Some(&body),
    );
    match created {
        Ok(v) => v["result"]["id"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| format!("Cloudflare 没返回记录 id：{v}")),
        Err(e) => {
            // 并发/重复请求会被 Cloudflare 以 4xx 拒绝：再查一次同值记录。
            if let Ok(v) = cf_call(ddns, "GET", &list_url, None) {
                if let Some(id) = same_value(&v) {
                    return Ok(id);
                }
            }
            Err(e)
        }
    }
}

fn cf_delete_txt(ddns: &DdnsCfg, zone: &str, id: &str) -> Result<(), String> {
    cf_call(
        ddns,
        "DELETE",
        &format!("https://api.cloudflare.com/client/v4/zones/{zone}/dns_records/{id}"),
        None,
    )
    .map(|_| ())
}

fn cf_call(ddns: &DdnsCfg, method: &str, url: &str, body: Option<&str>) -> Result<Value, String> {
    let auth = format!("Bearer {}", ddns.token.trim());
    let headers = [("Authorization", auth.as_str()), ("Content-Type", "application/json")];
    let resp = http(method, url, &headers, body.map(|b| b.as_bytes()), 25)?;
    if resp.code == 401 || resp.code == 403 {
        return Err("Cloudflare Token 无权限（需要 Zone.DNS:Edit）".into());
    }
    if !(200..300).contains(&resp.code) {
        return Err(format!(
            "Cloudflare HTTP {}：{}",
            resp.code,
            short(&String::from_utf8_lossy(&resp.body))
        ));
    }
    if resp.body.is_empty() {
        return Ok(Value::Null);
    }
    let v: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| format!("Cloudflare 返回不是 JSON: {e}"))?;
    if v.get("success").and_then(|x| x.as_bool()) == Some(false) {
        return Err(format!("Cloudflare 返回失败：{v}"));
    }
    Ok(v)
}

/// 用公共 DoH 查 TXT，确认记录真的生效再让 LE 验证（避免「DNS 还没传播」型失败）。
fn wait_txt(host: &str, value: &str, secs: u64, log: &dyn Fn(&str)) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    let mut round = 0u32;
    while std::time::Instant::now() < deadline {
        if cancel_requested() {
            return false;
        }
        round += 1;
        if txt_records(host).iter().any(|t| t == value) {
            note(log, &format!("TXT 已生效（第 {round} 次查询）"));
            return true;
        }
        if round % 5 == 0 {
            note(log, &format!("等待 DNS 传播… 已查 {round} 次"));
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    false
}

fn txt_records(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    for base in [
        "https://cloudflare-dns.com/dns-query",
        "https://dns.google/resolve",
    ] {
        let url = format!(
            "{base}?name={}&type=TXT",
            crate::ddns::enc(name)
        );
        let headers = [("Accept", "application/dns-json")];
        let Ok(resp) = http("GET", &url, &headers, None, 12) else {
            continue;
        };
        if resp.code != 200 {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&resp.body) else {
            continue;
        };
        for a in v["Answer"].as_array().cloned().unwrap_or_default() {
            if let Some(d) = a["data"].as_str() {
                let t = d.trim().trim_matches('"').to_string();
                if !t.is_empty() && !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------- HTTP-01

/// 临时 80 端口应答器：只回一个 token，验证完立刻关闭。
struct HttpChallenge {
    stop: Arc<AtomicBool>,
}

impl HttpChallenge {
    fn start(token: &str, key_auth: &str) -> Result<Self, String> {
        let port = http_challenge_port();
        let listener = TcpListener::bind(("0.0.0.0", port)).map_err(|e| {
            format!(
                "绑定 {port} 端口失败：{e}（HTTP-01 需要公网能访问 {port}；被占用或需要管理员权限，\
                 可改用 DNS 验证）"
            )
        })?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("设置 80 端口非阻塞失败: {e}"))?;
        let path = format!("/.well-known/acme-challenge/{token}");
        let body = key_auth.as_bytes().to_vec();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        std::thread::spawn(move || {
            while !stop2.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((s, _)) => {
                        let _ = answer(s, &path, &body);
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(200)),
                }
            }
        });
        Ok(Self { stop })
    }
}

impl Drop for HttpChallenge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn answer(mut s: TcpStream, path: &str, body: &[u8]) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    s.set_write_timeout(Some(Duration::from_secs(3))).ok();
    let mut buf = [0u8; 2048];
    let n = s.read(&mut buf)?;
    let head = String::from_utf8_lossy(&buf[..n]).to_string();
    let got = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("");
    let (code, ctype, payload): (&str, &str, &[u8]) = if got == path {
        ("200 OK", "text/plain", body)
    } else {
        ("404 Not Found", "text/plain", b"not found")
    };
    let resp = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    s.write_all(resp.as_bytes())?;
    s.write_all(payload)?;
    Ok(())
}

// ---------------------------------------------------------------- CSR / 密钥

fn csr_der(domain: &str, key: &KeyPair) -> Result<Vec<u8>, String> {
    let mut params =
        CertificateParams::new(vec![domain.to_string()]).map_err(|e| format!("生成 CSR 参数失败: {e}"))?;
    params.distinguished_name.push(DnType::CommonName, domain);
    let req = params
        .serialize_request(key)
        .map_err(|e| format!("生成 CSR 失败: {e}"))?;
    Ok(req.der().as_ref().to_vec())
}

fn acme_dir() -> PathBuf {
    crate::config::data_dir().join("tls").join("acme")
}

/// ACME 目录地址。默认 Let's Encrypt 正式/测试环境；`HTTPCORE_ACME_DIRECTORY`
/// 可指向自建 ACME（Boulder/Pebble）或自动化测试用的假目录。
fn directory_url(staging: bool) -> String {
    if let Ok(u) = std::env::var("HTTPCORE_ACME_DIRECTORY") {
        let u = u.trim();
        if u.starts_with("http://") || u.starts_with("https://") {
            let u = u.trim_end_matches('/');
            return if u.ends_with("/directory") {
                u.to_string()
            } else {
                format!("{u}/directory")
            };
        }
    }
    if staging {
        LE_STAGING.to_string()
    } else {
        LE_PROD.to_string()
    }
}

/// HTTP-01 临时监听端口，默认 80。`HTTPCORE_ACME_HTTP_PORT` 仅供本地联调
/// （真实 ACME 服务器只会连 80，正常使用不要改）。
fn http_challenge_port() -> u16 {
    std::env::var("HTTPCORE_ACME_HTTP_PORT")
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|p| *p > 0)
        .unwrap_or(80)
}

/// 证书私钥：正常每次新生成；`HTTPCORE_ACME_CERT_KEY` 允许指定一把固定私钥
/// （自动测试里配合假 ACME 服务器签发证书用，正常使用不要设）。
fn load_or_generate_cert_key() -> Result<KeyPair, String> {
    if let Ok(p) = std::env::var("HTTPCORE_ACME_CERT_KEY") {
        let p = p.trim();
        if !p.is_empty() {
            let text = fs::read_to_string(p)
                .map_err(|e| format!("读取证书私钥 {p} 失败: {e}"))?;
            return KeyPair::from_pem(&text)
                .map_err(|e| format!("解析证书私钥 {p} 失败: {e}"));
        }
    }
    KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|e| format!("生成证书私钥失败: {e}"))
}

fn load_or_create_key(path: &PathBuf) -> Result<KeyPair, String> {
    // ACME 账户私钥等同于「这个 Let's Encrypt 账户的身份」，和证书私钥一样封存落盘。
    if let Ok(bytes) = crate::secret::read_sealed(path) {
        if let Ok(text) = String::from_utf8(bytes) {
            if let Ok(k) = KeyPair::from_pem(&text) {
                if k.public_key_raw().len() == 65 {
                    return Ok(k);
                }
            }
        }
    }
    let dir = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("创建 ACME 目录失败: {e}"))?;
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|e| format!("生成 ACME 账户密钥失败: {e}"))?;
    write_secret(path, key.serialize_pem().as_bytes())?;
    Ok(key)
}

fn write_secret(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    crate::secret::write_sealed(path, bytes).map_err(|e| format!("写入 {} 失败: {e:#}", path.display()))
}

// ---------------------------------------------------------------- HTTP（curl）

struct Resp {
    code: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn header(r: &Resp, name: &str) -> Option<String> {
    r.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

fn http_json(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: u64,
) -> Result<(u16, Option<Value>), String> {
    let r = http(method, url, headers, body, timeout)?;
    let v = if r.body.is_empty() {
        None
    } else {
        serde_json::from_slice(&r.body).ok()
    };
    Ok((r.code, v))
}

fn http(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: u64,
) -> Result<Resp, String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tag = format!("{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed));
    let hdr_path = std::env::temp_dir().join(format!("httpcore-acme-{tag}.hdr"));

    let mut cmd = Command::new(curl_exe());
    let timeout_s = timeout.to_string();
    cmd.args([
        "-sS",
        "--max-time",
        &timeout_s,
        "--connect-timeout",
        "10",
        "-X",
        method,
        "-D",
        &hdr_path.to_string_lossy(),
        "-A",
        UA,
        "-w",
        "\n%{http_code}",
    ]);
    for (k, v) in headers {
        cmd.args(["-H", &format!("{k}: {v}")]);
    }
    if body.is_some() {
        cmd.args(["--data-binary", "@-"]);
    }
    cmd.arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    if body.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().map_err(|e| format!("启动 curl 失败: {e}"))?;
    CURL_PID.store(child.id() as u64, Ordering::SeqCst);
    if let Some(b) = body {
        if let Some(mut si) = child.stdin.take() {
            si.write_all(b).map_err(|e| format!("向 curl 写请求体失败: {e}"))?;
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("等待 curl 失败: {e}"))?;
    CURL_PID.store(0, Ordering::SeqCst);
    if cancel_requested() {
        let _ = fs::remove_file(&hdr_path);
        return Err("已取消".to_string());
    }

    let headers_text = fs::read_to_string(&hdr_path).unwrap_or_default();
    let _ = fs::remove_file(&hdr_path);

    if !out.status.success() && out.stdout.is_empty() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("curl 失败：{}", short(err.trim())));
    }
    let raw = out.stdout;
    let split = raw
        .iter()
        .rposition(|b| *b == b'\n')
        .map(|i| (i, true))
        .unwrap_or((raw.len(), false));
    let code = if split.1 {
        String::from_utf8_lossy(&raw[split.0 + 1..])
            .trim()
            .parse::<u16>()
            .unwrap_or(0)
    } else {
        0
    };
    let body_bytes = if split.1 {
        raw[..split.0].to_vec()
    } else {
        raw
    };
    if code == 0 {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "curl 没有拿到 HTTP 状态码：{}",
            short(err.trim())
        ));
    }
    Ok(Resp {
        code,
        headers: parse_headers(&headers_text),
        body: body_bytes,
    })
}

/// curl -D 会把重定向的多个响应块都写进文件；取最后一块（真正生效的那次响应）。
fn parse_headers(text: &str) -> Vec<(String, String)> {
    let mut blocks: Vec<Vec<(String, String)>> = Vec::new();
    let mut cur: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.starts_with("HTTP/") {
            if !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            if !k.is_empty() && !k.contains(' ') {
                cur.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    blocks.pop().unwrap_or_default()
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

fn short(s: &str) -> String {
    let one = s.lines().next().unwrap_or("").trim();
    one.chars().take(220).collect()
}

// ---------------------------------------------------------------- 编码 / 签名

/// base64url（无填充），ACME/JWS 全用它。
pub fn b64u(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((data.len() * 4 + 2) / 3);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(T[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(T[n as usize & 63] as char);
        }
    }
    out
}

/// ES256 的 JWS 要求 R||S 各 32 字节；ring 签出来是 DER，这里拆掉 ASN.1 外壳。
fn der_ecdsa_to_raw(der: &[u8]) -> Result<Vec<u8>, String> {
    let mut i = 0usize;
    let read_len = |b: &[u8], i: &mut usize| -> Result<usize, String> {
        if *i >= b.len() {
            return Err("ECDSA 签名太短".into());
        }
        let mut l = b[*i] as usize;
        *i += 1;
        if l & 0x80 != 0 {
            let n = l & 0x7f;
            if n == 0 || n > 2 || *i + n > b.len() {
                return Err("ECDSA 签名长度非法".into());
            }
            l = 0;
            for _ in 0..n {
                l = (l << 8) | b[*i] as usize;
                *i += 1;
            }
        }
        Ok(l)
    };
    if der.len() < 8 || der[0] != 0x30 {
        return Err("ECDSA 签名不是 DER SEQUENCE".into());
    }
    i += 1;
    let _seq_len = read_len(der, &mut i)?;
    let mut parts: Vec<Vec<u8>> = Vec::with_capacity(2);
    for _ in 0..2 {
        if i >= der.len() || der[i] != 0x02 {
            return Err("ECDSA 签名缺少 INTEGER".into());
        }
        i += 1;
        let l = read_len(der, &mut i)?;
        if i + l > der.len() || l == 0 {
            return Err("ECDSA 签名 INTEGER 越界".into());
        }
        let mut v = der[i..i + l].to_vec();
        i += l;
        while v.len() > 1 && v[0] == 0 {
            v.remove(0);
        }
        if v.len() > 32 {
            return Err("ECDSA 签名分量超过 32 字节".into());
        }
        let mut fixed = vec![0u8; 32 - v.len()];
        fixed.extend_from_slice(&v);
        parts.push(fixed);
    }
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&parts[0]);
    out.extend_from_slice(&parts[1]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64url_basic() {
        assert_eq!(b64u(b""), "");
        assert_eq!(b64u(b"f"), "Zg");
        assert_eq!(b64u(b"fo"), "Zm8");
        assert_eq!(b64u(b"foo"), "Zm9v");
        assert_eq!(b64u(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn domain_shape() {
        assert!(domain_ok("home.example.com"));
        assert!(domain_ok("a-b.dynv6.net"));
        assert!(!domain_ok(""));
        assert!(!domain_ok("localhost"));
        assert!(!domain_ok("-x.example.com"));
        assert!(!domain_ok("a..b"));
        assert!(!domain_ok("*.example.com"));
    }

    #[test]
    fn es256_signature_is_64_bytes() {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let der = key.sign(b"hello").unwrap();
        let raw = der_ecdsa_to_raw(&der).unwrap();
        assert_eq!(raw.len(), 64);
    }

    #[test]
    fn jws_shape() {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let a = Acme {
            key,
            kid: None,
            nonce: "n".into(),
            dir: Value::Null,
        };
        let (p, pl, sig) = a.jws("https://example.com/x", Some(&json!({"a":1}))).unwrap();
        assert!(p.starts_with("eyJ"));
        assert_eq!(b64s(&pl), br#"{"a":1}"#);
        assert_eq!(b64s(&sig).len(), 64);
        assert_eq!(a.thumbprint().unwrap().len(), 43);
    }

    #[test]
    fn header_parse_takes_last_block() {
        let text = "HTTP/1.1 301 Moved\r\nLocation: a\r\n\r\nHTTP/1.1 200 OK\r\nReplay-Nonce: xyz\r\n";
        let h = parse_headers(text);
        assert_eq!(header(&Resp { code: 200, headers: h, body: vec![] }, "replay-nonce").as_deref(), Some("xyz"));
    }

    fn b64s(s: &str) -> Vec<u8> {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = Vec::new();
        let mut buf = 0u32;
        let mut bits = 0u32;
        for c in s.bytes() {
            let v = T.iter().position(|x| *x == c).unwrap_or(0) as u32;
            buf = (buf << 6) | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
        out
    }

    /// 真实网络下的最小联调：访问 Let's Encrypt **测试环境**目录、取 nonce、
    /// 注册一个匿名账户。只验证 JWS/ES256/JWK 这一层能被 ACME 服务器接受，
    /// 不发订单、不需要域名，也不会消耗正式环境额度。
    /// 默认不跑（`cargo test` 在离线/无网环境也能全绿）：需要时手动
    /// `cargo test live_staging_new_account -- --ignored --nocapture`。
    #[test]
    #[ignore]
    fn live_staging_new_account() {
        let (code, dir) = match http_json("GET", LE_STAGING, &[], None, 30) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("跳过：网络不可用（{e}）");
                return;
            }
        };
        assert_eq!(code, 200, "ACME 目录应返回 200");
        let dir = dir.expect("目录应为 JSON");
        let mut a = Acme {
            key: KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap(),
            kid: None,
            nonce: String::new(),
            dir,
        };
        a.nonce = a.fetch_nonce().unwrap();
        let url = a.dir["newAccount"].as_str().unwrap().to_string();
        let r = a
            .post(&url, Some(&json!({"termsOfServiceAgreed": true})))
            .unwrap();
        assert!(
            r.code == 200 || r.code == 201,
            "newAccount HTTP {}：{}",
            r.code,
            String::from_utf8_lossy(&r.body)
        );
        let kid = header(&r, "location").expect("newAccount 必须返回账户 URL");
        eprintln!("staging newAccount OK：HTTP {} kid={kid}", r.code);

        // 再用 kid 签名下一单（域名不存在也没关系：newOrder 本身会成功，
        // 这一步验证的是「带 kid 的 JWS」和服务端对订单结构的校验）。
        a.kid = Some(kid);
        let order_url = a.dir["newOrder"].as_str().unwrap().to_string();
        let r = a
            .post(
                &order_url,
                Some(&json!({
                    "identifiers": [{ "type": "dns", "value": "httpcore-acme-selftest-8f3a2.com" }]
                })),
            )
            .unwrap();
        assert!(
            r.code == 201,
            "newOrder HTTP {}：{}",
            r.code,
            String::from_utf8_lossy(&r.body)
        );
        let order: Value = serde_json::from_slice(&r.body).unwrap();
        assert!(
            order["authorizations"].as_array().map(|a| !a.is_empty()).unwrap_or(false),
            "订单应带授权：{order}"
        );
        eprintln!("staging newOrder OK：{}", header(&r, "location").unwrap_or_default());

        // 拉一次授权：确认 dns-01 / http-01 都在，并验证 POST-as-GET（空载荷）能过。
        let az_url = order["authorizations"][0].as_str().unwrap().to_string();
        let az = a.post_as_get(&az_url).unwrap();
        let types: Vec<String> = az["challenges"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c["type"].as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        assert!(types.iter().any(|t| t == "dns-01"), "应有 dns-01：{types:?}");
        assert!(types.iter().any(|t| t == "http-01"), "应有 http-01：{types:?}");
        let token = az["challenges"]
            .as_array()
            .and_then(|a| a.iter().find(|c| c["type"] == "dns-01"))
            .and_then(|c| c["token"].as_str())
            .unwrap()
            .to_string();
        let key_auth = format!("{token}.{}", a.thumbprint().unwrap());
        assert!(!b64u(Sha256::digest(key_auth.as_bytes()).as_slice()).is_empty());
        eprintln!("staging authz OK：challenges={types:?}");
    }


    #[test]
    fn http_helper_sends_body_and_parses_status() {
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let h = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            let text = String::from_utf8_lossy(&buf[..n]).to_string();
            s.write_all(b"HTTP/1.1 201 Created\r\nReplay-Nonce: abc\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
            text
        });
        let r = http(
            "POST",
            &format!("http://127.0.0.1:{}/x", addr.port()),
            &[("Content-Type", "application/jose+json")],
            Some(b"HELLO-JWS"),
            10,
        )
        .unwrap();
        let captured = h.join().unwrap();
        assert!(captured.contains("HELLO-JWS"), "请求体没送到：{captured}");
        assert_eq!(r.code, 201);
        assert_eq!(header(&r, "replay-nonce").as_deref(), Some("abc"));
        assert_eq!(r.body, b"ok");
    }


    #[test]
    fn csr_carries_domain() {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let der = csr_der("home.example.com", &key).unwrap();
        assert!(
            der.windows("home.example.com".len())
                .any(|w| w == b"home.example.com"),
            "CSR 的 SAN 里应包含域名（DER 以 ASCII 保存）"
        );
        assert!(der.len() > 150, "CSR DER 长度异常：{}", der.len());
    }


    // ------------------------------------------------ 本地假 ACME：全流程联调

    struct FakeState {
        valid: bool,
        invalid: bool,
        finalized: bool,
        key_auth: String,
    }

    fn b64d(s: &str) -> Vec<u8> {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = Vec::new();
        let mut buf = 0u32;
        let mut bits = 0u32;
        for c in s.bytes() {
            let Some(v) = T.iter().position(|x| *x == c) else { continue };
            buf = (buf << 6) | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
            }
        }
        out
    }

    fn jws_json(body: &str) -> Option<(Value, Value)> {
        let v: Value = serde_json::from_str(body).ok()?;
        let prot: Value = serde_json::from_slice(&b64d(v.get("protected")?.as_str()?)).ok()?;
        let payload: Value =
            serde_json::from_slice(&b64d(v.get("payload")?.as_str()?)).ok()?;
        Some((prot, payload))
    }

    fn thumbprint_of(jwk: &Value) -> Option<String> {
        let x = jwk.get("x")?.as_str()?;
        let y = jwk.get("y")?.as_str()?;
        let canon = format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{x}\",\"y\":\"{y}\"}}");
        Some(b64u(Sha256::digest(canon.as_bytes()).as_slice()))
    }

    fn local_get(port: u16, path: &str) -> Option<String> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(2))).ok();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).ok()?;
        let text = String::from_utf8_lossy(&buf).to_string();
        Some(
            text.split_once("\r\n\r\n")
                .map(|(_, b)| b.to_string())
                .unwrap_or_default(),
        )
    }

    fn read_req(s: &mut std::net::TcpStream) -> Option<(String, String, Vec<u8>)> {
        use std::io::Read;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                let clen = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                if buf.len() >= pos + 4 + clen {
                    let body = buf[pos + 4..pos + 4 + clen].to_vec();
                    let mut it = head.lines();
                    let first = it.next().unwrap_or("");
                    let method = first.split_whitespace().next().unwrap_or("").to_string();
                    let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                    return Some((method, path, body));
                }
            }
            let n = s.read(&mut tmp).ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
    }

    fn write_resp(
        s: &mut std::net::TcpStream,
        code: u16,
        headers: &[(String, String)],
        body: &[u8],
    ) {
        use std::io::Write;
        let reason = match code {
            200 => "OK",
            201 => "Created",
            400 => "Bad Request",
            403 => "Forbidden",
            404 => "Not Found",
            _ => "OK",
        };
        let mut head = format!(
            "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (k, v) in headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        let _ = s.write_all(head.as_bytes());
        let _ = s.write_all(body);
    }

    fn fake_route(
        method: &str,
        path: &str,
        body: &[u8],
        st: &mut FakeState,
        base: &str,
        cert_pem: &str,
        http_port: u16,
    ) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let nonce = || vec![("Replay-Nonce".to_string(), "e2e-nonce".to_string())];
        let body_str = String::from_utf8_lossy(body).to_string();
        match (method, path) {
            ("HEAD", "/nonce") => (200, nonce(), Vec::new()),
            ("GET", "/directory") => {
                let v = json!({
                    "newNonce": format!("{base}/nonce"),
                    "newAccount": format!("{base}/acct"),
                    "newOrder": format!("{base}/new-order"),
                });
                (200, nonce(), v.to_string().into_bytes())
            }
            ("POST", "/acct") => {
                if let Some((prot, _)) = jws_json(&body_str) {
                    if let Some(t) = prot.get("jwk").and_then(thumbprint_of) {
                        st.key_auth = format!("tok-e2e.{t}");
                    }
                }
                let mut h = nonce();
                h.push(("Location".into(), format!("{base}/acct/1")));
                (201, h, b"{}".to_vec())
            }
            ("POST", "/new-order") => {
                let mut h = nonce();
                h.push(("Location".into(), format!("{base}/order/1")));
                let v = json!({
                    "status": "pending",
                    "authorizations": [format!("{base}/authz/1")],
                    "finalize": format!("{base}/finalize/1"),
                });
                (201, h, v.to_string().into_bytes())
            }
            ("POST", "/order/1") => {
                let v = if st.finalized {
                    json!({"status": "valid", "certificate": format!("{base}/cert/1")})
                } else {
                    json!({"status": if st.valid { "ready" } else { "pending" }})
                };
                (200, nonce(), v.to_string().into_bytes())
            }
            ("POST", "/authz/1") => {
                let status = if st.invalid {
                    "invalid"
                } else if st.valid {
                    "valid"
                } else {
                    "pending"
                };
                let mut ch = json!({
                    "type": "http-01",
                    "url": format!("{base}/chall/1"),
                    "token": "tok-e2e",
                    "status": status,
                });
                if st.invalid {
                    ch["error"] = json!({
                        "type": "urn:ietf:params:acme:error:connection",
                        "detail": "e2e：回连 80 端口拿不到正确的 keyAuthorization",
                    });
                }
                let v = json!({"status": status, "challenges": [ch]});
                (200, nonce(), v.to_string().into_bytes())
            }
            ("POST", "/chall/1") => {
                if !st.valid {
                    let expected = st.key_auth.clone();
                    let mut ok = false;
                    for _ in 0..50 {
                        if local_get(http_port, "/.well-known/acme-challenge/tok-e2e")
                            .map(|b| b.trim_end() == expected)
                            .unwrap_or(false)
                        {
                            ok = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if ok {
                        st.valid = true;
                    } else {
                        st.invalid = true;
                    }
                }
                (200, nonce(), b"{}".to_vec())
            }
            ("POST", "/finalize/1") => {
                let ok = jws_json(&body_str)
                    .and_then(|(_, p)| p.get("csr").and_then(|c| c.as_str()).map(|s| !s.is_empty()))
                    .unwrap_or(false);
                if !ok {
                    return (
                        400,
                        nonce(),
                        json!({"type": "urn:ietf:params:acme:error:badCSR", "detail": "缺少 CSR"})
                            .to_string()
                            .into_bytes(),
                    );
                }
                st.finalized = true;
                (200, nonce(), json!({"status": "valid"}).to_string().into_bytes())
            }
            ("POST", "/cert/1") => {
                if !st.finalized {
                    return (403, nonce(), b"not ready".to_vec());
                }
                let mut h = nonce();
                h.push(("Content-Type".into(), "application/pem-certificate-chain".into()));
                (200, h, cert_pem.as_bytes().to_vec())
            }
            _ => (404, nonce(), b"not found".to_vec()),
        }
    }

    /// 完整 ACME 流程的本地联调（**不联网**）：目录 → 账户 JWS/JWK → 订单 →
    /// 授权 → http-01（假服务器真的回连我们临时监听的端口）→ CSR finalize →
    /// 下载证书 → 落盘 + 指纹/到期时间校验。默认 ignored，需要时手动跑：
    /// `cargo test local_fake_acme_full_flow -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn local_fake_acme_full_flow() {
        use std::net::TcpListener;
        if !crate::ddns::has_curl() {
            eprintln!("跳过：系统没有 curl");
            return;
        }
        // 找一个空闲端口当 HTTP-01 监听端口（真实环境固定 80）
        let probe = TcpListener::bind("0.0.0.0:0").unwrap();
        let http_port = probe.local_addr().unwrap().port();
        drop(probe);

        let home = std::env::temp_dir().join(format!("httpcore-acme-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("data/tls")).unwrap();
        std::env::set_var("HTTPCORE_HOME", &home);
        std::env::set_var("HTTPCORE_ACME_HTTP_PORT", http_port.to_string());

        // 固定证书私钥：假服务器要用它签一张「和客户端私钥匹配」的证书
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let key_path = home.join("e2e-key.pem");
        fs::write(&key_path, key.serialize_pem()).unwrap();
        std::env::set_var("HTTPCORE_ACME_CERT_KEY", &key_path);

        let mut params = CertificateParams::new(vec!["e2e.example.com".to_string()]).unwrap();
        params.distinguished_name.push(DnType::CommonName, "e2e.example.com");
        let cert = params.self_signed(&key).unwrap();
        let cert_pem = cert.pem();
        let expect_fp = crate::tls::sha256_hex(cert.der().as_ref());
        let expect_expire = crate::tls::cert_not_after_ms(cert_pem.as_bytes()).unwrap();

        // 假 ACME 服务器（HTTP，仅本机）
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::env::set_var("HTTPCORE_ACME_DIRECTORY", &base);
        let base2 = base.clone();
        let pem2 = cert_pem.clone();
        std::thread::spawn(move || {
            let mut st = FakeState {
                valid: false,
                invalid: false,
                finalized: false,
                key_auth: String::new(),
            };
            for conn in listener.incoming() {
                let Ok(mut s) = conn else { continue };
                let Some((method, path, body)) = read_req(&mut s) else { continue };
                let (code, headers, out) =
                    fake_route(&method, &path, &body, &mut st, &base2, &pem2, http_port);
                write_resp(&mut s, code, &headers, &out);
            }
        });

        let mut cfg = Config::default();
        cfg.cert.mode = "acme".into();
        cfg.cert.acme_domain = "e2e.example.com".into();
        cfg.cert.acme_challenge = "http".into();

        let issued = issue(&cfg, &|_| {}).expect("完整 ACME 流程应成功");
        assert_eq!(issued.fingerprint, expect_fp, "落盘证书指纹应等于假证书");
        assert!(
            (issued.expire_ms - expect_expire).abs() < 1000,
            "到期时间解析应一致：{} vs {}",
            issued.expire_ms,
            expect_expire
        );
        assert!(home.join("data/tls/acme-cert.pem").is_file(), "证书应落盘");
        assert!(home.join("data/tls/acme-key.pem").is_file(), "私钥应落盘");
        let saved = crate::secret::read_sealed(&home.join("data/tls/acme-cert.pem")).unwrap();
        assert_eq!(saved, cert_pem.as_bytes(), "落盘内容（解密后）应等于下载的证书链");
        eprintln!(
            "本地假 ACME 全流程 OK：指纹 {} 到期 {}",
            &issued.fingerprint[..12],
            fmt_date(issued.expire_ms)
        );

        std::env::remove_var("HTTPCORE_ACME_DIRECTORY");
        std::env::remove_var("HTTPCORE_ACME_HTTP_PORT");
        std::env::remove_var("HTTPCORE_ACME_CERT_KEY");
        std::env::remove_var("HTTPCORE_HOME");
        let _ = fs::remove_dir_all(&home);
    }


    #[test]
    fn cancel_breaks_manual_wait_immediately() {
        reset_manual();
        reset_cancel();
        set_manual(Some(Manual {
            host: "_acme-challenge.example.com".into(),
            relative: "_acme-challenge".into(),
            value: "v".into(),
            hint: "test".into(),
        }));
        let started = std::time::Instant::now();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(120));
            cancel();
        });
        assert!(!wait_manual(Duration::from_secs(10)), "取消后不应继续等待");
        assert!(started.elapsed() < Duration::from_secs(2), "取消应立即生效");
        set_manual(None);
        reset_cancel();
    }

    /// 取消要能打断正在跑的 curl（不用等 45 秒超时）。用本地「只 accept 不响应」
    /// 的假目录来模拟卡住的网络请求。
    #[test]
    #[ignore]
    fn local_cancel_during_network() {
        use std::net::TcpListener;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(s) = conn else { continue };
                // 拿着连接不响应，模拟网络卡住
                std::thread::sleep(Duration::from_secs(30));
                drop(s);
            }
        });
        std::env::set_var("HTTPCORE_ACME_DIRECTORY", &base);
        reset_cancel();
        let t = std::thread::spawn(|| {
            let mut cfg = Config::default();
            cfg.cert.mode = "acme".into();
            cfg.cert.acme_domain = "cancel.example.com".into();
            issue(&cfg, &|_| {})
        });
        std::thread::sleep(Duration::from_millis(500));
        cancel();
        let started = std::time::Instant::now();
        let r = t.join().unwrap();
        let err = r.err();
        assert!(
            err.as_deref().map(|e| e.contains("已取消")).unwrap_or(false),
            "取消应作为取消返回：{err:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(5), "取消应立即中断请求");
        std::env::remove_var("HTTPCORE_ACME_DIRECTORY");
        reset_cancel();
    }

}
