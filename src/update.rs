//! 自动更新检查（GitHub Releases）。
//!
//! 发布包上传到 GitHub Releases；国内网络直连 GitHub 经常失败，所以检查/下载地址
//! 支持「镜像前缀」：`mirror` 非空时把 `https://github.com/...` 或
//! `https://api.github.com/...` 改写成 `<mirror>/https://...`（兼容 ghproxy 一类反代）。
//!
//! 这里只做「检查新版本 + 给下载入口」，不自动覆盖正在运行的 exe / 安装 APK：
//! - 桌面端：显示新版本号、发布说明和 Windows 安装包地址（点按钮交给浏览器下载）；
//! - Android 端：`UpdateApi.kt` 用同一套规则解析同一份 GitHub API 响应。
//!
//! 网络请求复用系统 `curl.exe`（Windows 10 1803+ 自带），和 DDNS / ACME 保持一致，
//! 不额外引入 HTTP 客户端依赖。

use serde::{Deserialize, Serialize};

/// GitHub 仓库（发布包上传目标）。
///
/// 写成常量而不是配置项，避免用户误改后把「检查更新」指向乱七八糟的地址。
pub const REPO: &str = "shiruiyi/HTTPcore";

/// 自动检查更新的最短间隔：24 小时。
pub const AUTO_INTERVAL_MS: i64 = 24 * 60 * 60 * 1000;

/// GitHub Releases 最新版本 API。
pub fn latest_api_url() -> String {
    format!("https://api.github.com/repos/{REPO}/releases/latest")
}

/// 仓库的 Releases 页面（没有发布版本 / API 受限时给用户一个兜底入口）。
pub fn releases_page_url() -> String {
    format!("https://github.com/{REPO}/releases")
}

/// 给任意 GitHub 地址套上镜像前缀。
///
/// - `mirror` 为空：原样返回（直连）。
/// - `mirror` = `https://ghproxy.example/`：返回 `https://ghproxy.example/https://github.com/...`，
///   这是多数 GitHub 反代镜像约定的形式。
/// - 已经以 mirror 开头的地址不重复套（幂等）。
/// - mirror 自带 `https://github.com/` 时按镜像域名替换（少见，但不要拼出双前缀）。
pub fn with_mirror(mirror: &str, url: &str) -> String {
    let m = mirror.trim().trim_end_matches('/');
    if m.is_empty() || url.starts_with(m) {
        return url.to_string();
    }
    format!("{m}/{url}")
}

/// 语义版本比较：`latest` 是否比 `current` 新。
///
/// 只比较前 3 段数字，忽略 `v` 前缀、预发布后缀（`-beta.1`）和构建元数据。
/// 服务端版本固定在 Cargo.toml，App 端版本在 Gradle，格式都是 `1.36.0`，够用。
pub fn is_newer(current: &str, latest: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim()
            .trim_start_matches(&['v', 'V'][..])
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.trim().parse::<u32>().unwrap_or(0))
            .collect()
    };
    let a = parse(current);
    let b = parse(latest);
    for i in 0..3 {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        if y != x {
            return y > x;
        }
    }
    false
}

/// 一次「检查更新」的结果。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UpdateCheck {
    pub current: String,
    /// 最新版本号（去掉 `v` 前缀）。
    pub latest: String,
    /// 最新版本是否比当前版本新。
    pub newer: bool,
    /// 实际请求的检查地址（已按镜像改写）；UI 展示用，不含令牌等敏感信息。
    pub url: String,
    /// 发布页地址（已按镜像改写），给用户手动下载兜底。
    pub release_url: String,
    /// Windows 主程序地址（已按镜像改写，找不到则为空）。
    pub exe_url: String,
    /// Windows 主程序发布方提供的 SHA-256（`sha256:...`，没有则为空）。
    pub exe_digest: String,
    /// Android 安装包地址（已按镜像改写，找不到则为空）。
    pub apk_url: String,
    pub apk_digest: String,
    /// 更新子进程（无界面）地址（`HTTPcore-Updater-<版本>.exe`；找不到则为空）。
    pub manager_url: String,
    pub manager_digest: String,
    /// 发布说明（截断，避免把界面撑爆）。
    pub notes: String,
    /// 给用户看的说明。
    pub note: String,
}

/// 更新子进程 `--check` 的输出（主程序解析 stdout 最后一行 JSON）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CheckReply {
    pub ok: bool,
    pub data: Option<UpdateCheck>,
    pub error: String,
}

/// 更新子进程 `--install` 的输出（下载完成时会先打印一条 ok=true，失败打印 ok=false）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OpReply {
    pub ok: bool,
    pub message: String,
    pub error: String,
}

/// 更新程序子进程的命令行参数名与发布资产命名约定。
pub const UPDATER_EXE: &str = "httpcore-updater.exe";
pub const UPDATER_ASSET_PREFIX: &str = "HTTPcore-Updater";

/// 自动检查是否到期：上次没查过，或距上次检查已满 24 小时。
pub fn auto_due(auto: bool, last_check_ms: i64, now_ms: i64) -> bool {
    auto && (last_check_ms <= 0 || now_ms.saturating_sub(last_check_ms) >= AUTO_INTERVAL_MS)
}

/// 解析 GitHub `releases/latest` 的 JSON（纯函数，方便单测）。
pub fn parse_release(
    current: &str,
    mirror: &str,
    api_url: &str,
    release: &serde_json::Value,
) -> Result<UpdateCheck, String> {
    let tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if tag.is_empty() {
        return Err("发布信息里没有版本号（tag_name）".into());
    }
    let latest = tag.trim_start_matches(&['v', 'V'][..]).to_string();
    let release_url = release
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(releases_page_url);
    let mut exe_url = String::new();
    let mut exe_digest = String::new();
    let mut apk_url = String::new();
    let mut apk_digest = String::new();
    let mut manager_url = String::new();
    let mut manager_digest = String::new();
    if let Some(assets) = release.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let url = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if url.is_empty() {
                continue;
            }
            let digest = a.get("digest").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let lower = name.to_ascii_lowercase();
            if (lower.contains("manager") || lower.contains("updater")) && lower.ends_with(".exe") {
                if manager_url.is_empty() {
                    manager_url = with_mirror(mirror, url);
                    manager_digest = digest;
                }
            } else if exe_url.is_empty() && lower.ends_with(".exe") {
                exe_url = with_mirror(mirror, url);
                exe_digest = digest;
            } else if apk_url.is_empty() && lower.ends_with(".apk") {
                apk_url = with_mirror(mirror, url);
                apk_digest = digest;
            }
        }
    }
    let notes: String = release
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(600)
        .collect();
    let newer = is_newer(current, &latest);
    let note = if newer {
        format!("发现新版本 v{latest}（当前 v{current}）")
    } else {
        format!("已是最新版本 v{current}")
    };
    Ok(UpdateCheck {
        current: current.to_string(),
        latest,
        newer,
        url: api_url.to_string(),
        release_url: with_mirror(mirror, &release_url),
        exe_url,
        exe_digest,
        apk_url,
        apk_digest,
        manager_url,
        manager_digest,
        notes,
        note,
    })
}

/// 读 Releases Atom 源做兜底：没有任何 entry 时返回「尚未发布」，解析失败返回 None。
fn atom_check(
    current: &str,
    mirror: &str,
    api_url: &str,
) -> Option<Result<UpdateCheck, String>> {
    let feed_url = with_mirror(
        mirror,
        &format!("https://github.com/{REPO}/releases.atom"),
    );
    match curl_get(&feed_url) {
        Ok((200, feed)) => {
            if !feed.contains("<entry>") {
                Some(Err(format!(
                    "仓库 {} 还没有发布任何版本；发布页：{}",
                    REPO,
                    releases_page_url()
                )))
            } else {
                parse_atom_release(current, mirror, api_url, &feed).map(Ok)
            }
        }
        _ => None,
    }
}

/// 解析 GitHub Releases Atom 源里的最新一条（没有 entry 返回 None）。
///
/// Atom 不占 API 配额，但只给版本 tag、链接和说明，不给资产列表。这里按本项目
/// 发布包固定命名 `HTTPcore-<版本>.exe` / `.apk` 拼下载地址（发布时需遵守这个命名）。
pub fn parse_atom_release(
    current: &str,
    mirror: &str,
    api_url: &str,
    feed: &str,
) -> Option<UpdateCheck> {
    let start = feed.find("<entry>")?;
    let entry = &feed[start..];
    let entry = entry.find("</entry>").map(|e| &entry[..e]).unwrap_or(entry);
    // <title>v1.44.0</title> 或 <title type="text">v1.44.0</title>
    let raw_title = between(entry, "<title", "</title>")?;
    let title = raw_title.split_once('>').map(|(_, v)| v).unwrap_or(raw_title).trim();
    let title = title
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
        .unwrap_or(title)
        .trim();
    if title.is_empty() {
        return None;
    }
    let latest = title.trim_start_matches(&['v', 'V'][..]).to_string();
    // 找 entry 里包含 /releases/tag/ 的 href
    let mut href = String::new();
    let mut from = 0usize;
    while let Some(i) = entry[from..].find("href=\"") {
        let st = from + i + 6;
        let Some(e) = entry[st..].find('"') else { break };
        let u = &entry[st..st + e];
        if u.contains("/releases/tag/") {
            href = u.to_string();
            break;
        }
        from = st + e + 1;
    }
    if href.is_empty() {
        href = format!("https://github.com/{REPO}/releases/tag/{title}");
    }
    let asset = |ext: &str| {
        with_mirror(
            mirror,
            &format!(
                "https://github.com/{REPO}/releases/download/{title}/HTTPcore-{latest}.{ext}"
            ),
        )
    };
    let newer = is_newer(current, &latest);
    Some(UpdateCheck {
        current: current.to_string(),
        latest: latest.clone(),
        newer,
        url: api_url.to_string(),
        release_url: with_mirror(mirror, &href),
        exe_url: asset("exe"),
        exe_digest: String::new(),
        apk_url: asset("apk"),
        apk_digest: String::new(),
        manager_url: with_mirror(
            mirror,
            &format!(
                "https://github.com/{REPO}/releases/download/{title}/{UPDATER_ASSET_PREFIX}-{latest}.exe"
            ),
        ),
        manager_digest: String::new(),
        notes: String::new(),
        note: if newer {
            format!("发现新版本 v{latest}（当前 v{current}）")
        } else {
            format!("已是最新版本 v{current}")
        },
    })
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = s.find(start)? + start.len();
    let j = s[i..].find(end)?;
    Some(&s[i..i + j])
}

/// 真正联网检查一次（阻塞，调用方应放在后台线程）。
pub fn check(mirror: &str) -> Result<UpdateCheck, String> {
    if !has_curl() {
        return Err("系统缺少 curl.exe（Windows 10 1803+ 自带），无法访问 GitHub Releases".into());
    }
    let api_url = with_mirror(mirror, &latest_api_url());
    let (code, body) = match curl_get(&api_url) {
        Ok(v) => v,
        Err(e) => {
            // api.github.com 不通（国内直连常见）时，仍试一次 github.com 的 Atom 源。
            if let Some(r) = atom_check(env!("CARGO_PKG_VERSION"), mirror, &api_url) {
                return r;
            }
            return Err(e);
        }
    };
    if code == 404 {
        return Err(format!(
            "仓库 {} 还没有发布任何版本（HTTP 404）；发布页：{}",
            REPO,
            releases_page_url()
        ));
    }
    if code == 403 || code == 429 || !(200..300).contains(&code) {
        // GitHub API 未认证每小时只有 60 次，部分网络还会直接拦掉纯 API 请求：
        // 退回 Releases Atom 源（不占 API 配额，能拿到最新 tag 和发布页地址；
        // 安装包地址按发布命名约定拼）。
        if let Some(r) = atom_check(env!("CARGO_PKG_VERSION"), mirror, &api_url) {
            return r;
        }
        if code == 403 || code == 429 {
            return Err(format!(
                "GitHub API 限流或拒绝访问（HTTP {code}）：匿名接口每小时 60 次，稍后再试；也可以填写可访问 api.github.com 的镜像"
            ));
        }
        let detail = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(|s| s.to_string()))
            .unwrap_or_default();
        return Err(format!(
            "检查更新失败（HTTP {code}）{}",
            if detail.is_empty() { String::new() } else { format!("：{detail}") }
        ));
    }
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("GitHub 返回的不是合法 JSON：{e}"))?;
    parse_release(env!("CARGO_PKG_VERSION"), mirror, &api_url, &v)
}

/// 用系统 curl 做一次 GET，返回 (HTTP 状态码, 响应体)。
fn curl_get(url: &str) -> Result<(u16, String), String> {
    let mut cmd = std::process::Command::new(curl_exe());
    cmd.args([
        "-sS",
        "--location",
        "--max-time",
        "15",
        "--connect-timeout",
        "8",
        "-A",
        "HTTPcore-Updater",
        "-H",
        "Accept: application/vnd.github+json",
        "-w",
        "\\n%{http_code}",
    ]);
    cmd.arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("启动 curl 失败：{e}"))?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let (body, code) = match raw.rfind('\n') {
        Some(i) => (&raw[..i], raw[i + 1..].trim().parse::<u16>().unwrap_or(0)),
        None => (raw.as_ref(), 0),
    };
    if code == 0 {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.lines().next().unwrap_or("").trim();
        return Err(format!(
            "访问 GitHub 失败：{}",
            if err.is_empty() { "网络不可用或请求超时" } else { err }
        ));
    }
    Ok((code, body.to_string()))
}

/// 下载一个发布资产到 `dest`：先写 `dest.part`，校验（发布方给了 digest 时）通过后再改名。
pub fn download_file(
    url: &str,
    dest: &std::path::Path,
    expected_digest: &str,
) -> Result<u64, String> {
    if !has_curl() {
        return Err("系统缺少 curl.exe（Windows 10 1803+ 自带），无法下载更新".into());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建下载目录 {} 失败：{e}", parent.display()))?;
    }
    let mut part_os = dest.as_os_str().to_os_string();
    part_os.push(".part");
    let part = std::path::PathBuf::from(part_os);
    let _ = std::fs::remove_file(&part);
    let mut cmd = std::process::Command::new(curl_exe());
    cmd.args([
        "-sS",
        "--location",
        "--fail",
        "--connect-timeout",
        "10",
        "--max-time",
        "600",
        "-A",
        "HTTPcore-Updater",
        "-o",
    ]);
    cmd.arg(&part);
    cmd.args(["-w", "\\n%{http_code}"]);
    cmd.arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| format!("启动 curl 失败：{e}"))?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let code = raw
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .trim()
        .parse::<u16>()
        .unwrap_or(0);
    if !out.status.success() || !(200..300).contains(&code) {
        let _ = std::fs::remove_file(&part);
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.lines().next().unwrap_or("").trim();
        return Err(format!(
            "下载失败（HTTP {code}）：{}",
            if err.is_empty() { "网络不可用或请求超时" } else { err }
        ));
    }
    let bytes = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let expected = expected_digest.trim();
    if !expected.is_empty() {
        let want = expected
            .strip_prefix("sha256:")
            .unwrap_or(expected)
            .to_ascii_lowercase();
        match sha256_file(&part) {
            Ok(got) if got.eq_ignore_ascii_case(&want) => {}
            Ok(got) => {
                let _ = std::fs::remove_file(&part);
                return Err(format!(
                    "更新包校验失败：期望 {}，实际 {}；已删除下载文件",
                    &want[..want.len().min(16)],
                    &got[..got.len().min(16)]
                ));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                return Err(format!("读取下载文件计算 SHA-256 失败：{e}"));
            }
        }
    }
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&part, dest).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("保存下载文件 {} 失败：{e}", dest.display())
    })?;
    Ok(bytes)
}

fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

fn has_curl() -> bool {
    if cfg!(windows) {
        return std::path::Path::new(&curl_exe()).is_file();
    }
    std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path).any(|d| {
                let p = d.join("curl");
                p.is_file()
            })
        })
        .unwrap_or(false)
}

fn curl_exe() -> String {
    if cfg!(windows) {
        let sysroot = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\\\Windows".into());
        let p = format!("{sysroot}\\\\System32\\\\curl.exe");
        if std::path::Path::new(&p).is_file() {
            return p;
        }
    }
    "curl".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_points_to_real_project() {
        assert_eq!(REPO, "shiruiyi/HTTPcore");
        assert_eq!(
            latest_api_url(),
            "https://api.github.com/repos/shiruiyi/HTTPcore/releases/latest"
        );
        assert_eq!(releases_page_url(), "https://github.com/shiruiyi/HTTPcore/releases");
    }

    #[test]
    fn mirror_prefix_is_applied_once() {
        assert_eq!(with_mirror("", "https://github.com/a/b"), "https://github.com/a/b");
        assert_eq!(
            with_mirror("https://ghproxy.example/", "https://github.com/a/b"),
            "https://ghproxy.example/https://github.com/a/b"
        );
        // 幂等：已经是镜像地址不再叠加
        let m = "https://ghproxy.example";
        let once = with_mirror(m, "https://github.com/a/b");
        assert_eq!(with_mirror(m, &once), once);
    }

    #[test]
    fn version_compare_handles_prefix_and_prerelease() {
        assert!(is_newer("1.35.0", "1.36.0"));
        assert!(is_newer("1.35.0", "v1.36.0"));
        assert!(!is_newer("1.36.0", "1.35.9"));
        assert!(!is_newer("1.36.0", "1.36"));
        assert!(is_newer("1.9.0", "1.10.0"), "不能按字符串比较");
        // 预发布后缀不参与比较：1.37.0-beta 当作 1.37.0，大于 1.36.0
        assert!(is_newer("1.36.0", "1.37.0-beta.1"));
        assert!(!is_newer("1.36.0", "1.36.0"));
        assert!(!is_newer("1.36.0", ""));
    }

    #[test]
    fn parse_release_picks_assets_and_applies_mirror() {
        let v: serde_json::Value = serde_json::json!({
            "tag_name": "v1.44.0",
            "html_url": "https://github.com/shiruiyi/HTTPcore/releases/tag/v1.44.0",
            "body": "新版本说明",
            "assets": [
                {"name": "HTTPcore-1.44.0.exe", "browser_download_url": "https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-1.44.0.exe", "size": 1, "digest": "sha256:abc123"},
                {"name": "HTTPcore-1.44.0.apk", "browser_download_url": "https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-1.44.0.apk", "size": 2, "digest": "sha256:def456"},
                {"name": "HTTPcore-Updater-1.44.0.exe", "browser_download_url": "https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-Updater-1.44.0.exe", "size": 4, "digest": "sha256:mgrdigest"},
                {"name": "README.md", "browser_download_url": "https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/README.md", "size": 3}
            ]
        });
        let r = parse_release("1.43.0", "https://ghproxy.example", "https://api.github.com/x", &v).unwrap();
        assert_eq!(r.latest, "1.44.0");
        assert!(r.newer);
        assert_eq!(
            r.exe_url,
            "https://ghproxy.example/https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-1.44.0.exe"
        );
        assert!(r.apk_url.ends_with("HTTPcore-1.44.0.apk"));
        assert_eq!(r.exe_digest, "sha256:abc123");
        assert!(r.manager_url.ends_with("HTTPcore-Updater-1.44.0.exe"));
        assert_eq!(r.manager_digest, "sha256:mgrdigest");
        assert_eq!(r.notes, "新版本说明");
        assert!(r.note.contains("发现新版本 v1.44.0"));
        assert_eq!(
            parse_release("1.44.0", "", "u", &v).unwrap().note,
            "已是最新版本 v1.44.0"
        );
        assert!(parse_release("1.44.0", "", "u", &serde_json::json!({})).is_err());
    }

    #[test]
    fn parse_atom_release_falls_back_when_api_limited() {
        let feed = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Release notes from HTTPcore</title>
  <entry>
    <title>v1.45.0</title>
    <link type="text/html" rel="alternate" href="https://github.com/shiruiyi/HTTPcore/releases/tag/v1.45.0"/>
    <updated>2026-12-20T00:00:00Z</updated>
  </entry>
</feed>"#;
        let r = parse_atom_release(
            "1.44.0",
            "https://ghproxy.example",
            "https://api.github.com/x",
            feed,
        )
        .unwrap();
        assert_eq!(r.latest, "1.45.0");
        assert!(r.newer);
        assert_eq!(
            r.release_url,
            "https://ghproxy.example/https://github.com/shiruiyi/HTTPcore/releases/tag/v1.45.0"
        );
        assert!(r.exe_url.ends_with("/releases/download/v1.45.0/HTTPcore-1.45.0.exe"));
        assert!(r.manager_url.ends_with("/releases/download/v1.45.0/HTTPcore-Updater-1.45.0.exe"));
        assert!(parse_atom_release("1.44.0", "", "u", "<feed></feed>").is_none());
    }

    /// 诊断：真实访问 GitHub（需要网络）。运行：
    /// `cargo test --bin httpcore update::tests::check_real_github -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn check_real_github() {
        match check("") {
            Ok(r) => println!("检查成功：{} latest={} exe={} apk={}", r.note, r.latest, r.exe_url, r.apk_url),
            Err(e) => println!("检查结果：{e}"),
        }
    }

    #[test]
    fn auto_check_is_due_once_a_day() {
        let now = 1_000_000_000_000i64;
        assert!(!auto_due(false, 0, now));
        assert!(auto_due(true, 0, now));
        assert!(!auto_due(true, now - 1000, now));
        assert!(auto_due(true, now - AUTO_INTERVAL_MS, now));
    }
}