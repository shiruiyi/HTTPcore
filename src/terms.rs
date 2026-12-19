//! 使用条款（v1.37）。
//!
//! 正文只有一份，放在仓库根目录 `docs/TERMS.md`：Rust 服务端用 `include_str!` 编进 exe，
//! 安卓端通过 Gradle 的 assets 目录引用同一个文件。这样改条款只需要改一处，
//! 不会出现「电脑上写的是这版、手机上显示的是那版」。
//!
//! 首启 / 条款版本升级后必须同意；不同意直接退出（UI 层负责），
//! 本模块只提供纯文本与分段解析，不涉及任何交互。

/// 条款版本：正文有实质变化时 +1，双端据此要求用户重新同意。
pub const VERSION: u32 = 1;

/// 完整条款正文（纯文本，便于双端直接展示）。
pub const TEXT: &str = include_str!("../docs/TERMS.md");

/// 把正文切成 `(小节标题, 正文行)`，方便 UI 用小标题 + 段落排版。
///
/// 首行是总标题，第二个非空行是版本信息，这两行由 UI 单独画；
/// 其余以 `【…】` 开头的行作为小节标题，空行跳过。
pub fn sections() -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for line in TEXT.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(title) = t.strip_prefix('【').and_then(|s| s.strip_suffix('】')) {
            out.push((title.to_string(), Vec::new()));
            continue;
        }
        if out.is_empty() {
            // 总标题之前的行（“HTTPcore 使用条款…”）不单独成节。
            continue;
        }
        out.last_mut().unwrap().1.push(t.to_string());
    }
    out
}

/// 第一行（总标题）与第二行（版本/日期）供 UI 顶部展示。
pub fn heading() -> (String, String) {
    let mut it = TEXT.lines().map(str::trim).filter(|s| !s.is_empty());
    let title = it.next().unwrap_or("HTTPcore 使用条款").to_string();
    let version = it.next().unwrap_or("").to_string();
    (title, version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_has_title_version_and_trust_warning() {
        let (title, version) = heading();
        assert!(title.contains("使用条款"), "标题缺失：{title}");
        assert!(version.contains("版本"), "版本行缺失：{version}");
        assert!(TEXT.contains("请确保服务端为您信任的环境"));
        assert!(TEXT.contains("不同意并退出"));
        assert!(TEXT.contains("MIT License"));
        assert!(TEXT.contains("Apache License 2.0"));
    }

    #[test]
    fn sections_split_on_bracket_titles() {
        let secs = sections();
        assert!(secs.len() >= 6, "条款小节太少：{}", secs.len());
        assert_eq!(secs[0].0, "请确保服务端为您信任的环境");
        assert!(secs[0].1.join(" ").contains("信任"));
        // 每节至少有一行正文，避免只剩标题
        assert!(secs.iter().all(|(_, body)| !body.is_empty()));
    }
}