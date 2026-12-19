//! HTTPS 证书：自签证书（局域网/公网直连 + 客户端指纹固定）与导入的 CA 证书。
//!
//! - 自签证书只在第一次启动时生成，之后一直复用；安卓端按叶证书 SHA-256 指纹固定。
//! - 公网访问如果希望浏览器也认，可以导入 acme.sh / certbot 等签好的证书链和私钥；
//!   保存后通过自定义 `ResolvesServerCert` **热加载**，不需要重启服务，也不丢已建立连接。
//! - 换证书会改变指纹，已配对设备需要重新配对——这是指纹固定（pinning）的必然结果，
//!   UI 会明确提示。

use anyhow::{Context, Result};
use rcgen::{
    CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose,
};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

#[derive(Clone, Debug)]
pub struct TlsIdentity {
    pub cert_path: PathBuf,
    pub key_path: PathBuf,
    /// 叶子证书 DER 的 SHA-256，小写 hex
    pub fingerprint: String,
    /// 这张证书覆盖的名字（DNS/IP），UI 直接展示「证书签给了谁」
    pub names: Vec<String>,
}

/// rustls 0.23 要求安装一个进程级 CryptoProvider。重复安装会返回 Err，
/// 这里当成“已经装过”忽略即可。
#[allow(deprecated)]
pub fn init_crypto() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// `data/tls` 目录（启动时会把里面的明文 PEM 就地加密）。
pub fn tls_dir() -> PathBuf {
    crate::config::data_dir().join("tls")
}

pub fn cert_path() -> PathBuf {
    tls_dir().join("server-cert.pem")
}

pub fn key_path() -> PathBuf {
    tls_dir().join("server-key.pem")
}

/// 导入证书的固定落盘位置（`CertCfg.cert_file` 只是文件名，永远限制在 data/tls 内）。
pub fn custom_cert_path(name: &str) -> PathBuf {
    tls_dir().join(sanitize_file(name, "custom-cert.pem"))
}

pub fn custom_key_path(name: &str) -> PathBuf {
    tls_dir().join(sanitize_file(name, "custom-key.pem"))
}

/// 自动签发（ACME）证书的固定落盘位置：和「手动导入」分开，谁也不会覆盖谁。
pub fn acme_cert_path() -> PathBuf {
    tls_dir().join("acme-cert.pem")
}

pub fn acme_key_path() -> PathBuf {
    tls_dir().join("acme-key.pem")
}

/// frp 证书的根目录：**和 DDNS 主证书分开放**，互不覆盖。
pub fn frp_dir() -> PathBuf {
    tls_dir().join("frp")
}

/// 某条 frp 连接自己的证书目录（按稳定 id 命名，改隧道名称不丢证书）。
pub fn frp_tunnel_dir(id: &str) -> PathBuf {
    let id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(40)
        .collect();
    let id = if id.is_empty() { "default".to_string() } else { id };
    frp_dir().join(id)
}

pub fn frp_cert_path(id: &str) -> PathBuf {
    frp_tunnel_dir(id).join("server-cert.pem")
}

pub fn frp_key_path(id: &str) -> PathBuf {
    frp_tunnel_dir(id).join("server-key.pem")
}

/// 「这张自签证书是按哪些名字生成的」签名文件：名字集合变了才重新生成，
/// 避免每次启动都把证书换一遍（换证书 = 已配对设备要重新配对）。
fn names_marker_path(dir: &Path) -> PathBuf {
    dir.join("names.txt")
}

/// 当前自签证书覆盖的名字签名（换行连接，已排序去重小写）。
pub fn names_signature(names: &[String]) -> String {
    let mut v: Vec<String> = names
        .iter()
        .map(|n| n.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    v.sort();
    v.dedup();
    v.join("\n")
}

fn read_names_marker(dir: &Path) -> String {
    fs::read_to_string(names_marker_path(dir)).unwrap_or_default()
}

fn sanitize_file(name: &str, fallback: &str) -> String {
    let n = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let n: String = n
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if n.is_empty() || n == "." || n == ".." {
        fallback.to_string()
    } else {
        n
    }
}

/// 本机默认的证书名字（自签时用；DDNS 域名/当前 IPv6 由 `certs` 模块补进来）。
pub fn default_sans() -> Vec<String> {
    let mut sans = vec![
        "localhost".to_string(),
        "httpcore.local".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    let lan = crate::config::lan_ip();
    if !lan.is_empty() && !sans.iter().any(|s| s == &lan) {
        sans.push(lan);
    }
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        let host: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.')
            .collect::<String>()
            .to_ascii_lowercase();
        if !host.is_empty() && !sans.iter().any(|s| s.eq_ignore_ascii_case(&host)) {
            sans.push(host);
        }
    }
    sans
}

/// 读取已有证书，或在首次启动时生成一张（只覆盖本机默认名字）。
pub fn ensure_identity() -> Result<TlsIdentity> {
    let names = default_sans();
    ensure_self_signed_at(&tls_dir(), "HTTPcore", &names, &names_signature(&names), false)
}

/// 在指定目录里保证有一张自签证书。
///
/// - `names`：真正写进证书 SAN 的域名/IP（DDNS 主证书含当前 IPv6，frp 连接含它自己的域名）；
/// - `marker_key`：**决定要不要重签**的稳定部分。为什么要分开：IPv6 前缀会随运营商
///   变化，如果每次都因为 IP 变了就重签，指纹也跟着变，已配对设备会不停要求重新配对。
///   域名、frp 域名/节点地址这类用户配置才是「该重签」的信号；IP 只在生成时取一次当前值。
/// - `force`：用户点「重新生成」时忽略 marker。
pub fn ensure_self_signed_at(
    dir: &Path,
    cn: &str,
    names: &[String],
    marker_key: &str,
    force: bool,
) -> Result<TlsIdentity> {
    fs::create_dir_all(dir).with_context(|| format!("创建 TLS 目录失败: {}", dir.display()))?;
    let cert_path = dir.join("server-cert.pem");
    let key_path = dir.join("server-key.pem");
    let marker = names_marker_path(dir);
    let have = read_names_marker(dir);

    if !force && cert_path.is_file() && key_path.is_file() {
        match load_identity(&cert_path, &key_path, names) {
            Ok(id) => {
                // 老版本（没有 marker 文件）的证书：先沿用，不因为升级就换指纹
                // 把所有已配对设备踢下线；把当前配置记成 marker，之后域名再变才重签。
                if have.is_empty() {
                    if !marker_key.is_empty() {
                        let _ = fs::write(&marker, marker_key.as_bytes());
                    }
                    return Ok(id);
                }
                if have == marker_key {
                    return Ok(id);
                }
                eprintln!(
                    "[HTTPcore] 证书覆盖的域名/IP 已变化，重新生成自签证书: {}",
                    dir.display()
                );
            }
            Err(e) => {
                eprintln!("[HTTPcore] TLS 证书读取失败，将重新生成: {e:#}");
            }
        }
    }
    let id = generate_self_signed(&cert_path, &key_path, cn, names)?;
    if !marker_key.is_empty() {
        let _ = fs::write(&marker, marker_key.as_bytes());
    }
    Ok(id)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 从 PEM 证书链里读出叶证书的 notAfter（毫秒时间戳）。
///
/// 只解析 DER 里 tbsCertificate 的 validity（两个 ASN.1 时间），不引 x509 依赖；
/// 解析失败返回 None，调用方按「未知」处理（不因此拒绝启动）。
pub fn cert_not_after_ms(pem: &[u8]) -> Option<i64> {
    let der = pem_first_der(pem)?;
    let der = der.as_slice();
    let (tag, seq_start, _, _) = der_tlv(der, 0)?;
    if tag != 0x30 {
        return None;
    }
    let (t2, tbs_start, tbs_len, _) = der_tlv(der, seq_start)?;
    if t2 != 0x30 {
        return None;
    }
    let tbs_end = tbs_start + tbs_len;
    let mut i = tbs_start;
    while i < tbs_end {
        let (t, cs, cl, next) = der_tlv(der, i)?;
        if t == 0x30 {
            // validity 是唯一「正好两个孩子、且都是时间类型」的 SEQUENCE。
            let mut j = cs;
            let mut times: Vec<(u8, &[u8])> = Vec::new();
            while j < cs + cl {
                let Some((tt, ts, tl, tn)) = der_tlv(der, j) else {
                    break;
                };
                if tt == 0x17 || tt == 0x18 {
                    times.push((tt, &der[ts..ts + tl]));
                }
                j = tn;
            }
            if times.len() == 2 {
                return asn1_time_to_unix(times[1].0, times[1].1);
            }
        }
        i = next;
    }
    None
}

fn pem_first_der(pem: &[u8]) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(pem);
    let mut b64 = String::new();
    let mut inside = false;
    for line in text.lines() {
        let l = line.trim();
        if l.contains("BEGIN CERTIFICATE") {
            inside = true;
            continue;
        }
        if l.contains("END CERTIFICATE") {
            if inside {
                break;
            }
            continue;
        }
        if inside {
            b64.push_str(l);
        }
    }
    if b64.is_empty() {
        return None;
    }
    b64_decode(&b64)
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in bytes {
        buf = (buf << 6) | val(b)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

/// (tag, content_start, content_len, next_index)
fn der_tlv(b: &[u8], start: usize) -> Option<(u8, usize, usize, usize)> {
    if start >= b.len() {
        return None;
    }
    let tag = b[start];
    let mut i = start + 1;
    if i >= b.len() {
        return None;
    }
    let mut len = b[i] as usize;
    i += 1;
    if len & 0x80 != 0 {
        let n = len & 0x7f;
        if n == 0 || n > 4 || i + n > b.len() {
            return None;
        }
        len = 0;
        for _ in 0..n {
            len = (len << 8) | b[i] as usize;
            i += 1;
        }
    }
    if i + len > b.len() {
        return None;
    }
    Some((tag, i, len, i + len))
}

fn asn1_time_to_unix(tag: u8, v: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(v).ok()?;
    let digits = |a: usize, n: usize| -> Option<i64> { s.get(a..a + n)?.parse().ok() };
    let (year, month, day, hh, mm, ss) = if tag == 0x17 {
        // UTCTime: YYMMDDHHMMSSZ
        if !s.ends_with('Z') || s.len() < 12 {
            return None;
        }
        let yy = digits(0, 2)?;
        let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
        (year, digits(2, 2)?, digits(4, 2)?, digits(6, 2)?, digits(8, 2)?, digits(10, 2)?)
    } else if tag == 0x18 {
        // GeneralizedTime: YYYYMMDDHHMMSSZ
        if !s.ends_with('Z') || s.len() < 14 {
            return None;
        }
        (digits(0, 4)?, digits(4, 2)?, digits(6, 2)?, digits(8, 2)?, digits(10, 2)?, digits(12, 2)?)
    } else {
        return None;
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let days = days_from_civil(year, month as u32, day as u32);
    Some((days * 86400 + hh * 3600 + mm * 60 + ss) * 1000)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 }.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m as i64 - 3 } else { m as i64 + 9 };
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn load_identity(cert_path: &Path, key_path: &Path, names: &[String]) -> Result<TlsIdentity> {
    let cert_pem = crate::secret::read_sealed(cert_path).context("读取证书失败")?;
    let mut reader = BufReader::new(cert_pem.as_slice());
    let certs: Vec<_> = rustls_pemfile::certs(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("解析证书 PEM 失败")?;
    let leaf = certs.first().context("证书文件里没有证书")?;
    let fingerprint = sha256_hex(leaf.as_ref());

    // 私钥也要能解析，否则 rustls 起不来；提前在这里发现并重建。
    let key_pem = crate::secret::read_sealed(key_path).context("读取私钥失败")?;
    let mut key_reader = BufReader::new(key_pem.as_slice());
    let key = rustls_pemfile::private_key(&mut key_reader).context("解析私钥 PEM 失败")?;
    if key.is_none() {
        anyhow::bail!("私钥文件里没有私钥");
    }

    // 顺带确认证书链和私钥是配套的，避免启动后才在握手阶段报错。
    certified_from_bytes(&cert_pem, &key_pem)?;

    Ok(TlsIdentity {
        cert_path: cert_path.to_path_buf(),
        key_path: key_path.to_path_buf(),
        fingerprint,
        names: names.to_vec(),
    })
}

/// 生成一张自签证书并封存落盘。`cn` 是证书的 CommonName（展示用）。
///
/// SAN 会先清洗：用户可能把带路径/空格/端口的「域名」直接粘贴进连接配置，
/// 直接丢给 rcgen 会让整次证书生成失败，进而拖垮启动。非法项丢掉，全丢光了
/// 再用本机默认名字兜底。
pub fn generate_self_signed(
    cert_path: &Path,
    key_path: &Path,
    cn: &str,
    names: &[String],
) -> Result<TlsIdentity> {
    let sans = clean_sans(names);
    let cn = if cn.trim().is_empty() { "HTTPcore" } else { cn.trim() };
    let (cert, key, used) = match build_self_signed(cn, &sans) {
        Ok((c, k)) => (c, k, sans),
        Err(first) => {
            let fallback = default_sans();
            match build_self_signed(cn, &fallback) {
                Ok((c, k)) => (c, k, fallback),
                // 兜底也失败，返回第一个错误（更有诊断价值）
                Err(_) => return Err(first),
            }
        }
    };

    write_private(key_path, key.serialize_pem().as_bytes())?;
    write_private(cert_path, cert.pem().as_bytes())?;

    Ok(TlsIdentity {
        cert_path: cert_path.to_path_buf(),
        key_path: key_path.to_path_buf(),
        fingerprint: sha256_hex(cert.der().as_ref()),
        names: used,
    })
}

/// 只保留「像域名或 IP」的项（去重、去掉端口/路径/空格）。
fn clean_sans(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in names {
        let n = raw.trim().trim_end_matches('.').to_string();
        if n.is_empty() {
            continue;
        }
        let ok = if n.parse::<std::net::IpAddr>().is_ok() {
            true
        } else {
            // DNS 名（允许通配符）：长度、字符集都要合法
            n.len() <= 253
                && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '*'))
                && !n.starts_with('-')
                && !n.ends_with('-')
        };
        if ok && !out.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
            out.push(n);
        }
    }
    if out.is_empty() {
        default_sans()
    } else {
        out
    }
}

fn build_self_signed(
    cn: &str,
    sans: &[String],
) -> Result<(rcgen::Certificate, KeyPair)> {
    let mut params = CertificateParams::new(sans.to_vec())?;
    params.distinguished_name.push(DnType::CommonName, cn);
    params
        .distinguished_name
        .push(DnType::OrganizationName, "HTTPcore");
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    // 保持 rcgen 默认的 1975..4096 有效期，避免系统时间/时区造成“证书尚未生效”。

    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).context("生成 ECDSA 私钥失败")?;
    let cert = params.self_signed(&key).context("生成自签证书失败")?;
    Ok((cert, key))
}

/// 证书/私钥一律封存落盘（DPAPI），data 目录被拷走也读不出私钥。
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::secret::write_sealed(path, bytes)
}

fn certified_from_bytes(cert_pem: &[u8], key_pem: &[u8]) -> Result<Arc<CertifiedKey>> {
    let certs: Vec<_> = rustls_pemfile::certs(&mut BufReader::new(cert_pem))
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("解析证书链失败")?;
    if certs.is_empty() {
        anyhow::bail!("证书文件里没有 PEM 证书");
    }
    let key = rustls_pemfile::private_key(&mut BufReader::new(key_pem))
        .context("解析私钥失败")?
        .context("私钥文件里没有私钥")?;
    let provider = rustls::crypto::ring::default_provider();
    CertifiedKey::from_der(certs, key, &provider)
        .map(Arc::new)
        .context("证书与私钥不匹配，或私钥格式不受支持")
}

// ---------------------------------------------------------------- 热加载

/// 可在运行时替换的证书解析器。
///
/// 两类证书：
/// - `default`：DDNS/主证书（默认入口，也是 App 配对时固定下来的那张）；
/// - `named`：每条 frp 连接自己的证书，按它实际对外的域名（SNI）匹配。
#[derive(Debug, Default)]
pub struct CertReload {
    default: RwLock<Option<Arc<CertifiedKey>>>,
    named: RwLock<Vec<(String, Arc<CertifiedKey>)>>,
}

impl CertReload {
    /// 设置主证书（DDNS）。返回指纹。
    pub fn set_default(&self, ck: Arc<CertifiedKey>) -> String {
        let fp = fingerprint_of(&ck);
        if let Ok(mut g) = self.default.write() {
            *g = Some(ck);
        }
        fp
    }

    /// 替换「按域名匹配」的那批证书（每条 frp 连接一张）。
    ///
    /// 传进来的域名统一小写，允许 `*.example.com` 通配一级子域；
    /// 同域名后写入的覆盖先写入的（配置里本来就不允许同域名挂两条连接）。
    pub fn set_named(&self, list: Vec<(String, Arc<CertifiedKey>)>) {
        let mut clean: Vec<(String, Arc<CertifiedKey>)> = Vec::new();
        for (host, ck) in list {
            let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
            if h.is_empty() {
                continue;
            }
            if let Some(slot) = clean.iter_mut().find(|(k, _)| *k == h) {
                slot.1 = ck;
            } else {
                clean.push((h, ck));
            }
        }
        if let Ok(mut g) = self.named.write() {
            *g = clean;
        }
    }

    /// 域名 -> 证书：先精确匹配，再匹配一条 `*.父域`（只吃一级子域）。
    fn pick_named(&self, host: &str) -> Option<Arc<CertifiedKey>> {
        let g = self.named.read().ok()?;
        if let Some((_, ck)) = g.iter().find(|(k, _)| k == host) {
            return Some(ck.clone());
        }
        for (pattern, ck) in g.iter() {
            if let Some(suffix) = pattern.strip_prefix("*.") {
                if let Some(rest) = host.strip_suffix(suffix) {
                    if rest.is_empty() {
                        continue;
                    }
                    // rest 形如 "home."；只匹配一级（home.example.com）
                    if rest.ends_with('.') && !rest[..rest.len() - 1].contains('.') {
                        return Some(ck.clone());
                    }
                }
            }
        }
        None
    }
}

impl ResolvesServerCert for CertReload {
    /// 按 SNI 选证书：
    /// - 客户端给了域名，且命中某条 frp 连接登记的域名 → 该连接自己的证书；
    /// - 其余（DDNS 域名、裸 IP、局域网、没给 SNI）→ DDNS/主证书。
    ///
    /// 裸 IP 访问 frp（`https://节点IP:远程端口`）没有 SNI，只能拿主证书；
    /// 这也保证了 App 用 IP 走 frp 时指纹仍与配对时一致。
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.select(hello.server_name())
    }
}

impl CertReload {
    /// SNI → 证书的选择逻辑（单独抽出来方便单元测试）。
    pub fn select(&self, server_name: Option<&str>) -> Option<Arc<CertifiedKey>> {
        if let Some(name) = server_name {
            let host = name.trim().trim_end_matches('.').to_ascii_lowercase();
            if !host.is_empty() {
                if let Some(ck) = self.pick_named(&host) {
                    return Some(ck);
                }
            }
        }
        self.default.read().ok().and_then(|g| g.clone())
    }
}

static RELOADER: OnceLock<Arc<CertReload>> = OnceLock::new();

pub fn reloader() -> Option<Arc<CertReload>> {
    RELOADER.get().cloned()
}

/// 拿到（必要时创建）全局证书解析器。第一次拿到时里面还没有证书，
/// 由 `certs` 模块在启动时填入 default/named。
pub fn resolver() -> Arc<CertReload> {
    RELOADER
        .get_or_init(|| Arc::new(CertReload::default()))
        .clone()
}

/// 给 axum-server 用的 rustls 配置：只允许 TLS 1.2/1.3，ALPN 只开 HTTP/1.1
/// （OkHttp 的 WebSocket 走 HTTP/1.1 Upgrade，开 h2 反而会让实时通道握手变复杂）。
///
/// 证书由 [`resolver`] 在运行时提供：换证书/改域名热加载，不需要重启服务。
#[allow(deprecated)]
pub async fn rustls_config() -> Result<axum_server::tls_rustls::RustlsConfig> {
    let reload = resolver();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("初始化 TLS 协议版本失败")?
        .with_no_client_auth()
        .with_cert_resolver(reload);
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    // 关闭 TLS 1.3 会话票据 + TLS 1.2 会话缓存：不留下可被重放的会话恢复凭据。
    // 局域网 RTT 很低，重新握手（约 1~2 ms）比复用票据更划算。
    cfg.send_tls13_tickets = 0;
    cfg.session_storage = rustls::server::ServerSessionMemoryCache::new(0);

    Ok(axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(cfg)))
}

pub fn fingerprint_of(ck: &CertifiedKey) -> String {
    ck.cert
        .first()
        .map(|c| sha256_hex(c.as_ref()))
        .unwrap_or_default()
}

/// 从封存文件里读出一对证书/私钥（证书链 + 私钥）。
pub fn certified_from_files(cert_path: &Path, key_path: &Path) -> Result<Arc<CertifiedKey>> {
    let cert_pem = crate::secret::read_sealed(cert_path).context("读取证书失败")?;
    let key_pem = crate::secret::read_sealed(key_path).context("读取私钥失败")?;
    certified_from_bytes(&cert_pem, &key_pem)
}

// ---------------------------------------------------------------- 导入 / 回退

/// 验证并封存一对证书文件，返回叶证书指纹。**不碰当前正在用的证书**：
/// 调用方（certs 模块）决定写到哪个目录、什么时候热加载。
pub fn write_pem_pair(
    cert_pem: &[u8],
    key_pem: &[u8],
    cert_path: &Path,
    key_path: &Path,
) -> Result<String> {
    // 先只解析、不落盘：证书链/私钥不匹配时直接报错，旧证书原样保留。
    let ck = certified_from_bytes(cert_pem, key_pem)?;
    write_private(key_path, key_pem)?;
    crate::secret::write_sealed(cert_path, cert_pem)?;
    Ok(fingerprint_of(&ck))
}

/// 验证并导入证书链 + 私钥，写入 `data/tls/custom-*.pem`，热加载为主证书（DDNS）。
/// 返回新的叶证书指纹。任何一步失败都不会替换当前证书。
pub fn import_certificate(
    cert_pem: &[u8],
    key_pem: &[u8],
    cert_name: &str,
    key_name: &str,
) -> Result<String> {
    fs::create_dir_all(tls_dir()).context("创建 TLS 目录失败")?;
    let cert_path = custom_cert_path(cert_name);
    let key_path = custom_key_path(key_name);
    let fp = write_pem_pair(cert_pem, key_pem, &cert_path, &key_path)?;
    let ck = certified_from_files(&cert_path, &key_path)?;
    resolver().set_default(ck);
    Ok(fp)
}

/// 切回自签证书（读取启动时那张，不重新生成）。返回指纹。
pub fn use_self_signed() -> Result<String> {
    let ck = certified_from_files(&cert_path(), &key_path())?;
    let fp = fingerprint_of(&ck);
    resolver().set_default(ck);
    Ok(fp)
}

/// 切到已签发的自动证书（ACME 落盘的那张），不重新申请。返回指纹。
/// 文件不存在/损坏时返回错误，调用方保持当前证书不动。
pub fn use_acme() -> Result<String> {
    let ck = certified_from_files(&acme_cert_path(), &acme_key_path())?;
    let fp = fingerprint_of(&ck);
    resolver().set_default(ck);
    Ok(fp)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asn1_time_matches_known_epoch() {
        // 2024-01-01T00:00:00Z
        assert_eq!(asn1_time_to_unix(0x17, b"240101000000Z"), Some(1_704_067_200_000));
        // 2050-01-01T00:00:00Z（UTCTime 的 50 分界：50~99 是 19xx）
        assert_eq!(asn1_time_to_unix(0x18, b"20500101000000Z"), Some(2_524_608_000_000));
        assert_eq!(asn1_time_to_unix(0x17, b"991231235959Z"), Some(946_684_799_000));
        // 非法月份/缺 Z 一律当成解析失败，不要把证书判成「永久有效」
        assert_eq!(asn1_time_to_unix(0x17, b"240101000000"), None);
        assert_eq!(asn1_time_to_unix(0x17, b"241301000000Z"), None);
    }

    #[test]
    fn cert_not_after_reads_rcgen_certificate() {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let params = rcgen::CertificateParams::new(vec!["t.example".to_string()]).unwrap();
        let cert = params.self_signed(&key).unwrap();
        let ms = cert_not_after_ms(cert.pem().as_bytes()).expect("应能解析 notAfter");
        assert!(ms > now_ms(), "证书到期时间应在未来");
        // 90 天证书的模拟：手写 DER 太长，这里只保证「解析失败不 panic」。
        assert_eq!(cert_not_after_ms(b"-----BEGIN CERTIFICATE-----\nnope\n"), None);
    }

    #[test]
    fn pem_base64_roundtrip_shape() {
        assert_eq!(b64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(b64_decode("aGk").unwrap(), b"hi");
    }

    /// 生成一对临时证书并加载成 rustls 的 CertifiedKey。
    fn test_ck(tag: &str, dns: &str) -> Arc<CertifiedKey> {
        let dir = std::env::temp_dir().join(format!("hc-tls-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let id = generate_self_signed(
            &dir.join("c.pem"),
            &dir.join("k.pem"),
            "test",
            &[dns.to_string()],
        )
        .unwrap();
        let ck = certified_from_files(&id.cert_path, &id.key_path).unwrap();
        let _ = fs::remove_dir_all(&dir);
        ck
    }

    #[test]
    fn sni_selects_tunnel_cert_and_falls_back_to_default() {
        init_crypto();
        let main = test_ck("main", "pc.example.com");
        let tunnel = test_ck("tunnel", "frp1.example.com");
        let r = CertReload::default();
        r.set_default(main.clone());
        r.set_named(vec![
            ("frp1.example.com".to_string(), tunnel.clone()),
            ("*.wild.example.com".to_string(), tunnel.clone()),
        ]);

        assert_eq!(
            fingerprint_of(&r.select(Some("FRP1.example.com.")).unwrap()),
            fingerprint_of(&tunnel),
            "命中的域名（忽略大小写/尾点）用连接自己的证书"
        );
        assert_eq!(
            fingerprint_of(&r.select(Some("home.wild.example.com")).unwrap()),
            fingerprint_of(&tunnel),
            "通配一张也只吃一级子域"
        );
        assert_eq!(
            fingerprint_of(&r.select(Some("a.b.wild.example.com")).unwrap()),
            fingerprint_of(&main),
            "两级子域不能命中 *.wild"
        );
        assert_eq!(
            fingerprint_of(&r.select(None).unwrap()),
            fingerprint_of(&main),
            "没有 SNI（裸 IP）用主证书"
        );
        assert_eq!(
            fingerprint_of(&r.select(Some("pc.example.com")).unwrap()),
            fingerprint_of(&main),
            "DDNS 域名仍用主证书"
        );
    }

    #[test]
    fn self_signed_follows_configured_names_without_ip_churn() {
        let dir = std::env::temp_dir().join(format!("hc-tls-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let names = vec!["home.example.com".to_string(), "1.2.3.4".to_string()];
        let first = ensure_self_signed_at(
            &dir,
            "HTTPcore",
            &names,
            &names_signature(&["home.example.com".to_string()]),
            false,
        )
        .unwrap();
        // 同一套域名、IPv6 变了：不重签（fingerprint 不变），避免配对被反复打断
        let again = ensure_self_signed_at(
            &dir,
            "HTTPcore",
            &[
                "home.example.com".to_string(),
                "2001:db8::1".to_string(),
            ],
            &names_signature(&["home.example.com".to_string()]),
            false,
        )
        .unwrap();
        assert_eq!(first.fingerprint, again.fingerprint, "IP 变化不应重签");
        // 域名变了才重签
        let changed = ensure_self_signed_at(
            &dir,
            "HTTPcore",
            &["new.example.com".to_string()],
            &names_signature(&["new.example.com".to_string()]),
            false,
        )
        .unwrap();
        assert_ne!(first.fingerprint, changed.fingerprint, "域名变化要重签");
        // force 一定重签
        let forced = ensure_self_signed_at(
            &dir,
            "HTTPcore",
            &["new.example.com".to_string()],
            &names_signature(&["new.example.com".to_string()]),
            true,
        )
        .unwrap();
        assert_ne!(changed.fingerprint, forced.fingerprint, "强制重签");
        // 落盘的是密文，不是明文 PEM
        let raw = fs::read(cert_path_of(&dir)).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("BEGIN CERTIFICATE"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn cert_path_of(dir: &Path) -> PathBuf {
        dir.join("server-cert.pem")
    }
}
