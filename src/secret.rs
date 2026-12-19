//! 敏感数据落盘加密：配置里的令牌/密钥、证书私钥、设备签名密钥。
//!
//! 目标很直接：**把 data 目录整个拷走也不应该拿到可直接用的凭据**。
//!
//! 做法分层：
//!
//! 1. 字符串凭据（`config.json` 里的 frp token、DDNS token、远程密钥、STCP 密码、
//!    界面密码盐/哈希……）：保存时逐个字段换成 `hcenc1:<hex>`，读取时解回明文。
//!    这样配置文件仍然可读（端口、目录、开关都是明文），但把所有「拿到就能用」的
//!    值藏起来；只有本机、本用户的 Windows 凭据才能解开。
//! 2. 文件（`data/tls/**.pem`、ACME 账户私钥）：整体封存，文件头是 `HCS1`。
//!    读取时透明识别：没有文件头的（老版本遗留、用户手工放进来的明文 PEM）
//!    照常当明文读，下次写回时自动封存。
//! 3. 数据库里的设备签名密钥：Device 落库前封存，读出后解封，接口层看到的仍是明文。
//!
//! 用的都是 Windows DPAPI（`CryptProtectData`，用户作用域）：密钥由系统托管，
//! 换机器或换用户拷走 data 目录都解不开。代价是：**换用户运行程序需要重新生成证书
//! 并重新配对**——这本来就是换凭据的正常结果，UI/文档会写清楚。

use anyhow::{Context, Result};
use std::path::Path;

/// 封存文件的文件头（4 字节）。明文 PEM 不会有这个头。
const FILE_MAGIC: &[u8] = b"HCS1";
/// 配置字符串的加密前缀。
const STR_PREFIX: &str = "hcenc1:";
/// DPAPI 附加熵：让「同用户下的其他程序」不能直接解我们的 blob。
const ENTROPY: &[u8] = b"HTTPcore/data/v1";

// ---------------------------------------------------------------- 配置字符串

/// 是否已经加密（避免重复加密，也用于判断是不是老配置的明文）。
pub fn is_sealed_str(s: &str) -> bool {
    s.starts_with(STR_PREFIX)
}

/// 加密一个字符串；DPAPI 不可用时原样返回（宁可明文也不能把配置写坏）。
pub fn seal_str(plain: &str) -> String {
    if plain.is_empty() || is_sealed_str(plain) {
        return plain.to_string();
    }
    match seal_bytes(plain.as_bytes()) {
        Ok(blob) => format!("{STR_PREFIX}{}", hex::encode(blob)),
        Err(e) => {
            tracing::warn!("配置字段加密失败，将以明文保存: {e:#}");
            plain.to_string()
        }
    }
}

/// 解密一个字符串；失败返回空串并记日志（调用方按「凭据失效」处理，让用户重填）。
pub fn open_str(s: &str) -> String {
    if !is_sealed_str(s) {
        return s.to_string();
    }
    let hexpart = &s[STR_PREFIX.len()..];
    let blob = match hex::decode(hexpart) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("敏感配置不是合法密文（已损坏）: {e}");
            return String::new();
        }
    };
    match open_bytes(&blob) {
        Ok(plain) => String::from_utf8(plain).unwrap_or_default(),
        Err(e) => {
            tracing::warn!(
                "敏感配置解密失败（换机器/换用户运行，或文件被改动）: {e:#}；该字段按空处理"
            );
            String::new()
        }
    }
}

/// 需要落盘加密的 JSON 字段名（不区分大小写）。
///
/// 只放「拿到就能冒充/登录」的值：令牌、密码、密钥、配对码、界面密码盐与哈希。
/// 端口、域名、目录、开关这些保持明文，方便用户自己排查。
const SECRET_KEYS: &[&str] = &[
    "token",
    "user",
    "username",
    "secret_key",
    "remote_key",
    "pair_code",
    "salt",
    "hash",
    "extra_args",
    "acme_email",
    // 兜底：将来新增的配置字段只要叫这些名字，也会自动加密落盘。
    "client_key",
    "password",
    "secret",
    "api_key",
    "access_key",
];

fn is_secret_key(k: &str) -> bool {
    SECRET_KEYS.iter().any(|s| s.eq_ignore_ascii_case(k))
}

/// 递归加密 JSON 里的敏感字段（幂等：已加密的跳过）。
pub fn encrypt_json(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                if is_secret_key(k) {
                    if let serde_json::Value::String(s) = val {
                        if !s.is_empty() {
                            *s = seal_str(s);
                        }
                        continue;
                    }
                }
                encrypt_json(val);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                encrypt_json(item);
            }
        }
        _ => {}
    }
}

/// 递归解密 JSON 里的敏感字段。返回解不出来的字段名（给启动日志用）。
pub fn decrypt_json(v: &mut serde_json::Value) -> Vec<String> {
    let mut failed = Vec::new();
    decrypt_json_into(v, "", &mut failed);
    failed
}

fn decrypt_json_into(v: &mut serde_json::Value, path: &str, failed: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                let here = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                if is_secret_key(k) {
                    if let serde_json::Value::String(s) = val {
                        if is_sealed_str(s) {
                            let plain = open_str(s);
                            if plain.is_empty() {
                                failed.push(here.clone());
                            }
                            *s = plain;
                        }
                        continue;
                    }
                }
                decrypt_json_into(val, &here, failed);
            }
        }
        serde_json::Value::Array(items) => {
            for (i, item) in items.iter_mut().enumerate() {
                decrypt_json_into(item, &format!("{path}[{i}]"), failed);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- 文件

/// 把明文封存成「文件头 + DPAPI 密文」。
pub fn seal_bytes(plain: &[u8]) -> Result<Vec<u8>> {
    let blob = protect(plain, ENTROPY)?;
    let mut out = Vec::with_capacity(FILE_MAGIC.len() + blob.len());
    out.extend_from_slice(FILE_MAGIC);
    out.extend_from_slice(&blob);
    Ok(out)
}

/// 解封；不是封存格式就原样返回（兼容老版本的明文 PEM）。
pub fn open_bytes(raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() > FILE_MAGIC.len() && raw.starts_with(FILE_MAGIC) {
        unprotect(&raw[FILE_MAGIC.len()..], ENTROPY)
    } else {
        Ok(raw.to_vec())
    }
}

/// 读一个可能被封存的文件（证书/私钥）。
pub fn read_sealed(path: &Path) -> Result<Vec<u8>> {
    let raw = std::fs::read(path).with_context(|| format!("读取文件失败: {}", path.display()))?;
    open_bytes(&raw).with_context(|| format!("解密文件失败: {}", path.display()))
}

/// 写一个封存文件；父目录自动创建。写之前先删旧文件，避免写一半留下可读明文。
pub fn write_sealed(path: &Path, plain: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let sealed = seal_bytes(plain)?;
    let tmp = path.with_extension("tmp-seal");
    std::fs::write(&tmp, &sealed)
        .with_context(|| format!("写入临时文件失败: {}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .with_context(|| format!("替换文件失败: {}", path.display()))?;
    restrict_permissions(path);
    Ok(())
}

/// 兼容旧安装：把目录下还没封存的 `*.pem` 就地封存。
///
/// 只处理 PEM：老版本写的都是 PEM，用户手工放进来的明文证书也一起收进来。
/// 解不开的原样跳过（不删、不改），避免把用户的文件弄坏。
pub fn seal_pem_tree(dir: &Path) -> usize {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let is_pem = p
                .extension()
                .map(|x| x.eq_ignore_ascii_case("pem") || x.eq_ignore_ascii_case("key"))
                .unwrap_or(false);
            if !is_pem {
                continue;
            }
            let Ok(raw) = std::fs::read(&p) else { continue };
            if raw.starts_with(FILE_MAGIC) {
                continue;
            }
            if let Ok(sealed) = seal_bytes(&raw) {
                if std::fs::write(&p, sealed).is_ok() {
                    restrict_permissions(&p);
                    n += 1;
                }
            }
        }
    }
    n
}

/// 顺手把封存文件收紧到「当前用户 + SYSTEM + Administrators」。
///
/// 真正的防护是 DPAPI（别的用户拿到字节也解不开）；这里只是别让同机器的
/// 其他普通用户顺手 `type` 到密文/明文文件。**任何一步失败都放弃**：
/// 宁保留继承来的 ACL，也不能把当前用户自己锁在门外。
fn restrict_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        let Some(sid) = current_user_sid() else { return };
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // 先确认能授予当前用户，再移除继承：顺序反了会有一瞬间谁都读不了。
        let grant = std::process::Command::new("icacls")
            .arg(path)
            .arg("/grant:r")
            .arg(format!("*{sid}:(F)"))
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if !matches!(&grant, Ok(o) if o.status.success()) {
            return;
        }
        let _ = std::process::Command::new("icacls")
            .arg(path)
            .args(["/inheritance:r", "/grant:r", "*S-1-5-18:(F)", "*S-1-5-32-544:(F)"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
}

#[cfg(windows)]
fn current_user_sid() -> Option<String> {
    static SID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    SID.get_or_init(|| {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        // 输出形如："desktop\\user","S-1-5-21-..."，取最后一个带引号的 SID。
        s.trim()
            .split(',')
            .map(|x| x.trim().trim_matches('"'))
            .find(|x| x.starts_with("S-1-") && x.len() > 8)
            .map(|x| x.to_string())
    })
    .clone()
}

// ---------------------------------------------------------------- DPAPI

#[cfg(windows)]
fn crp_blob(data: &[u8]) -> windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
    windows::Win32::Security::Cryptography::CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    }
}

#[cfg(windows)]
fn protect(plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = crp_blob(plain);
        let ent = crp_blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &input,
            windows::core::PCWSTR::null(),
            Some(&ent),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .context("DPAPI 加密失败")?;
        if out.pbData.is_null() {
            anyhow::bail!("DPAPI 返回空结果");
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut std::ffi::c_void,
        ));
        Ok(bytes)
    }
}

#[cfg(windows)]
fn unprotect(blob: &[u8], entropy: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    if blob.is_empty() {
        anyhow::bail!("密文为空");
    }
    unsafe {
        let input = crp_blob(blob);
        let ent = crp_blob(entropy);
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &input,
            None,
            Some(&ent),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .context("DPAPI 解密失败")?;
        if out.pbData.is_null() {
            anyhow::bail!("DPAPI 返回空结果");
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut std::ffi::c_void,
        ));
        Ok(bytes)
    }
}

// 非 Windows：DPAPI 不存在。为了不让测试/交叉编译直接崩，退化成明文（并明确日志），
// 本程序的目标平台只有 Windows，真实运行永远走上面的 DPAPI 分支。
#[cfg(not(windows))]
fn protect(plain: &[u8], _entropy: &[u8]) -> Result<Vec<u8>> {
    tracing::warn!("非 Windows 平台没有 DPAPI：敏感数据不加密");
    Ok(plain.to_vec())
}

#[cfg(not(windows))]
fn unprotect(blob: &[u8], _entropy: &[u8]) -> Result<Vec<u8>> {
    Ok(blob.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_json_roundtrip_hides_tokens() {
        let mut v = serde_json::json!({
            "server_name": "PC",
            "port": 48620,
            "pair_code": "A2B3C4",
            "security": {"remote_key": "00112233445566778899aabbccddeeff"},
            "tunnel": {"frp": {"token": "tok-123", "user": "u-9", "tunnels": [
                {"name": "httpcore", "secret_key": "stcp-key"}
            ]}},
            "ui_lock": {"salt": "aa", "hash": "bb"}
        });
        encrypt_json(&mut v);
        // 明文不能出现在序列化结果里
        let s = serde_json::to_string(&v).unwrap();
        for plain in ["tok-123", "u-9", "stcp-key", "A2B3C4", "00112233445566778899aabbccddeeff"] {
            assert!(!s.contains(plain), "字段 {plain} 必须加密");
        }
        assert!(s.contains("PC"), "非敏感字段保持可读");
        // 幂等
        encrypt_json(&mut v);
        let failed = decrypt_json(&mut v);
        assert!(failed.is_empty(), "应全部解密成功: {failed:?}");
        assert_eq!(v["tunnel"]["frp"]["token"], "tok-123");
        assert_eq!(v["pair_code"], "A2B3C4");
        assert_eq!(v["ui_lock"]["hash"], "bb");
        assert_eq!(v["tunnel"]["frp"]["tunnels"][0]["secret_key"], "stcp-key");
    }

    #[test]
    fn plaintext_pem_passes_through_and_seal_marks_it() {
        let pem = b"-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----\n";
        assert_eq!(open_bytes(pem).unwrap(), pem);
        let sealed = seal_bytes(pem).unwrap();
        assert!(sealed.starts_with(FILE_MAGIC));
        assert_ne!(&sealed[..], &pem[..]);
        assert_eq!(open_bytes(&sealed).unwrap(), pem);
    }

    #[test]
    fn sealed_file_roundtrip_and_tree_migration() {
        let dir = std::env::temp_dir().join(format!("hc-secret-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let p = dir.join("sub").join("server-key.pem");
        std::fs::write(&p, b"plain-key").unwrap();
        assert!(read_sealed(&p).unwrap() == b"plain-key");
        assert!(seal_pem_tree(&dir) >= 1, "应封存明文 PEM");
        // 封存后文件本身读不出明文，但 read_sealed 能拿回
        let raw = std::fs::read(&p).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("plain-key"));
        assert_eq!(read_sealed(&p).unwrap(), b"plain-key");
        let _ = std::fs::remove_dir_all(&dir);
    }
}