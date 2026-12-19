use crate::config::Config;
use anyhow::Result;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// 去掉 Windows canonicalize 产生的 `\\?\` 前缀，便于和普通路径比较。
fn normalize(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

/// 共享根目录的路径安全解析：所有输入都必须是相对路径且不能逃出根目录。
pub fn resolve(root: &Path, rel: &str) -> Result<PathBuf, FsError> {
    let rel = rel.replace('\\', "/");
    if rel.len() > 1024 {
        return Err(FsError::Bad("路径过长".into()));
    }
    if rel.starts_with('/') {
        return Err(FsError::Forbidden);
    }
    for seg in rel.split('/') {
        if seg == ".." || seg.contains(':') {
            return Err(FsError::Forbidden);
        }
    }
    let canon_root = normalize(&root.canonicalize().unwrap_or_else(|_| root.to_path_buf()));
    let joined = if rel.is_empty() {
        canon_root.clone()
    } else {
        canon_root.join(&rel)
    };
    // 找到最近的已存在祖先并校验它确实位于共享根之内（防符号链接逃逸）
    let mut probe = joined.clone();
    loop {
        if let Ok(c) = probe.canonicalize() {
            let c = normalize(&c);
            if !c.starts_with(&canon_root) {
                return Err(FsError::Forbidden);
            }
            break;
        }
        match probe.parent() {
            Some(p) if p != probe => probe = p.to_path_buf(),
            _ => return Err(FsError::Forbidden),
        }
    }
    Ok(joined)
}

/// 规范化给客户端看的相对路径（统一 `/`，去掉首尾分隔符）。
pub fn rel_of(root: &Path, p: &Path) -> String {
    let r = p.strip_prefix(root).unwrap_or(p);
    r.to_string_lossy().replace('\\', "/")
}

#[derive(Debug)]
pub enum FsError {
    Bad(String),
    Forbidden,
    NotFound,
    Conflict(String),
    Io(String),
}

pub fn kind_of(p: &Path) -> &'static str {
    if p.is_dir() {
        return "dir";
    }
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "ico" | "svg" | "avif" | "heic" => "image",
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "ts" => "video",
        "mp3" | "flac" | "wav" | "m4a" | "ogg" | "aac" | "opus" | "wma" => "audio",
        "pdf" => "pdf",
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" => "archive",
        "apk" | "msi" | "exe" | "dmg" | "pkg" | "deb" | "rpm" | "appx" | "ipa" => "package",
        "txt" | "md" | "markdown" | "json" | "jsonc" | "json5" | "toml" | "yaml" | "yml" | "xml"
        | "html" | "htm" | "css" | "scss" | "less" | "js" | "mjs" | "cjs" | "ts" | "jsx"
        | "tsx" | "rs" | "py" | "java" | "kt" | "kts" | "go" | "c" | "h" | "cc" | "cpp"
        | "hpp" | "cs" | "php" | "rb" | "sh" | "bash" | "bat" | "ps1" | "cmd" | "log"
        | "ini" | "cfg" | "conf" | "csv" | "tsv" | "srt" | "ass" | "vtt" | "sql" | "vue"
        | "svelte" | "gradle" | "properties" | "env" | "diff" | "patch"
        | "tex" | "rst" | "m3u" | "m3u8" | "plist" | "lua" | "dart" | "swift" | "scala"
        | "groovy" | "dockerfile" | "gitignore" | "editorconfig" => "text",
        _ => "other",
    }
}

pub fn etag_of(meta: &std::fs::Metadata) -> String {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut h = sha2::Sha256::new();
    use sha2::Digest;
    h.update(mtime.to_le_bytes());
    h.update(meta.len().to_le_bytes());
    let d = h.finalize();
    hex::encode(&d[..8])
}

#[derive(Serialize, Clone)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// 修改时间（毫秒）。编辑过的文件靠它排到前面。
    pub mtime: i64,
    /// 创建时间（毫秒；文件系统不支持时为 0）。从别处复制进来的旧文件 mtime 可能很旧，
    /// 但创建时间是「刚放进共享目录」的时间，用它兜底才能排到最前。
    #[serde(default)]
    pub created: i64,
    pub kind: String,
    #[serde(default)]
    pub readonly: bool,
}

/// 最近分类的时间窗口：7 天。以前「最近」等于全量文件按时间排，永远都最近。
pub const RECENT_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// 排序用的「新鲜度」：修改时间和创建时间取较大值。
/// 上传/编辑 → mtime 新；从旧目录复制进来 → created 新。
pub fn fresh_ms(e: &Entry) -> i64 {
    e.mtime.max(e.created)
}

/// 是否属于「最近」分类（窗口内部按新鲜度算）。
pub fn is_recent(e: &Entry, now: i64) -> bool {
    fresh_ms(e) >= now - RECENT_WINDOW_MS
}

pub fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn entry_of(root: &Path, p: &Path, meta: &std::fs::Metadata) -> Entry {
    let is_dir = meta.is_dir();
    Entry {
        name: p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
        path: rel_of(root, p),
        is_dir,
        size: if is_dir { 0 } else { meta.len() },
        mtime: mtime_ms(meta),
        created: meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0),
        kind: if is_dir { "dir".to_string() } else { kind_of(p).to_string() },
        readonly: meta.permissions().readonly(),
    }
}

/// 自然序：数字片段按数值比较，其余按字典序。是否目录优先由 [SortMode] 决定。
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek(), bi.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) => {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let mut an = String::new();
                    while let Some(c) = ai.peek() {
                        if c.is_ascii_digit() {
                            an.push(*c);
                            ai.next();
                        } else {
                            break;
                        }
                    }
                    let mut bn = String::new();
                    while let Some(c) = bi.peek() {
                        if c.is_ascii_digit() {
                            bn.push(*c);
                            bi.next();
                        } else {
                            break;
                        }
                    }
                    let av: u128 = an.trim_start_matches('0').parse().unwrap_or(0);
                    let bv: u128 = bn.trim_start_matches('0').parse().unwrap_or(0);
                    if av != bv {
                        return av.cmp(&bv);
                    }
                } else {
                    let xl = x.to_lowercase().next().unwrap_or(*x);
                    let yl = y.to_lowercase().next().unwrap_or(*y);
                    if xl != yl {
                        return xl.cmp(&yl);
                    }
                    ai.next();
                    bi.next();
                }
            }
        }
    }
}

/// 文件列表排序方式（双端共用，也是 `/api/fs/list?sort=` 的取值）。
///
/// 默认 [SortMode::New]：纯按修改时间从新到旧，**目录不置顶**。
/// 这样刚放进去的图片/文件总在最前面，不会被一排老文件夹挡住。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SortMode {
    /// 新旧：mtime 倒序（新的在前）
    #[default]
    New,
    /// 大小：字节数倒序（大的在前）；文件夹 size 为 0，自然落在后面
    Size,
    /// 名称：自然序升序（1、2、10 而不是 1、10、2）
    Name,
}

impl SortMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "size" | "大小" => SortMode::Size,
            "name" | "名称" => SortMode::Name,
            _ => SortMode::New,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            SortMode::New => "新旧",
            SortMode::Size => "大小",
            SortMode::Name => "名称",
        }
    }
}

/// 就地排序。同值（相同 mtime / 大小 / 名称）用自然序兜底，保证分页顺序稳定。
pub fn sort_entries(items: &mut [Entry], mode: SortMode) {
    let tie = |a: &Entry, b: &Entry| natural_cmp(&a.name, &b.name);
    match mode {
        SortMode::New => items.sort_by(|a, b| {
            fresh_ms(b)
                .cmp(&fresh_ms(a))
                .then_with(|| b.mtime.cmp(&a.mtime))
                .then_with(|| tie(a, b))
        }),
        SortMode::Size => items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| tie(a, b))),
        SortMode::Name => items.sort_by(|a, b| tie(a, b)),
    }
}

/// 把共享目录里的某项移入回收站。
///
/// Windows 固定磁盘上优先放进**系统回收站**（资源管理器里可「还原」）；
/// 网络盘 / U 盘 / 回收站不可用时回退到共享目录内的 `.httpcore-trash/<时间戳>/`，
/// 保证「删除」永远不是永久删除。同名项自动加 ` (n)` 后缀，避免同一批删除互相覆盖。
pub fn move_to_trash(root: &Path, rel: &str) -> std::io::Result<bool> {
    move_to_trash_opts(root, rel, true)
}

/// `use_system_bin = false`：跳过系统回收站，只用共享目录内部回收站。
/// 单元测试用它，避免测试真的往开发机的回收站里塞临时文件。
pub fn move_to_trash_opts(root: &Path, rel: &str, use_system_bin: bool) -> std::io::Result<bool> {
    if rel.is_empty() {
        return Ok(false);
    }
    let src = resolve(root, rel)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::PermissionDenied, "路径不合法"))?;
    if !src.exists() {
        return Ok(false);
    }
    if use_system_bin
        && std::env::var_os("HTTPCORE_TRASH_INTERNAL").is_none()
        && crate::win::move_to_recycle_bin(&[src.clone()]).is_ok()
    {
        return Ok(true);
    }
    move_to_internal_trash(root, &src)
}

/// 共享目录内部回收站：`.httpcore-trash/<毫秒时间戳>/<原名>`。
fn move_to_internal_trash(root: &Path, src: &Path) -> std::io::Result<bool> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let trash = root.join(".httpcore-trash").join(stamp.to_string());
    std::fs::create_dir_all(&trash)?;
    let name = src
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut dst = trash.join(&name);
    let mut i = 1;
    while dst.exists() {
        let p = Path::new(&name);
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone());
        let ext = p
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        dst = trash.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    // Windows 上目标偶尔被杀毒/索引/资源管理器短暂占用（ERROR_SHARING_VIOLATION）：
    // 只 rename 一次就放弃会表现成「点了删除但文件还在」。重试几次；
    // 还失败就明确把错误抛给调用方，别静默当成已删除。
    let mut last: Option<std::io::Error> = None;
    for attempt in 0..4u64 {
        match std::fs::rename(src, &dst) {
            Ok(()) => return Ok(true),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(40 + attempt * 80));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("移动失败")))
}

/// 读取文本：优先 UTF-8，失败则 GB18030 兜底。
pub fn read_text(p: &Path, max: u64) -> std::io::Result<(String, String, bool)> {
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let meta = f.metadata()?;
    let mut buf = Vec::new();
    let truncated = meta.len() > max;
    f.take(max).read_to_end(&mut buf)?;
    match String::from_utf8(buf.clone()) {
        Ok(s) => Ok((s, "utf-8".into(), truncated)),
        Err(_) => {
            let (cow, enc, _) = encoding_rs::GB18030.decode(&buf);
            Ok((cow.into_owned(), enc.name().to_string(), truncated))
        }
    }
}

/// 原子写：先写 .tmp 再 rename。
pub fn write_atomic(p: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = p.with_extension(format!(
        "{}.hctmp",
        p.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default()
    ));
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

/// 重命名：路径安全解析后 fs::rename。
pub fn rename(root: &Path, from: &str, to: &str) -> Result<(), FsError> {
    let a = resolve(root, from)?;
    let b = resolve(root, to)?;
    if !a.exists() {
        return Err(FsError::NotFound);
    }
    if b.exists() {
        return Err(FsError::Conflict("目标已存在".into()));
    }
    if let Some(parent) = b.parent() {
        std::fs::create_dir_all(parent).map_err(|e| FsError::Io(e.to_string()))?;
    }
    std::fs::rename(&a, &b).map_err(|e| FsError::Io(e.to_string()))?;
    Ok(())
}

/// 文件 SHA-256（流式读，1MB 缓冲）。上传校验、下载校验、`/api/fs/hash` 都用它。
pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// 同名冲突时另找一个名字：`名字 (1).扩展名`、`名字 (2).扩展名`……
/// 绝不覆盖已有文件；实在找不到就退回带时间戳的名字。
pub fn unique_path(dest: &Path) -> PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "文件".into());
    let ext = dest
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..1000u32 {
        let cand = parent.join(format!("{stem} ({i}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    parent.join(format!("{stem}-{}{ext}", crate::state::now_ms()))
}

pub fn share_root(cfg: &Config) -> PathBuf {
    cfg.root()
}

#[cfg(test)]
mod hash_and_conflict_tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hc_{tag}_{}", crate::state::now_ms()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sha256_matches_known_vector() {
        let d = tmpdir("sha");
        let p = d.join("a.txt");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 空文件
        let e = d.join("empty");
        std::fs::write(&e, b"").unwrap();
        assert_eq!(
            sha256_file(&e).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn unique_path_keeps_extension_and_bumps_counter() {
        let d = tmpdir("uniq");
        let a = d.join("报告.pdf");
        std::fs::write(&a, b"1").unwrap();
        let b = unique_path(&a);
        assert_eq!(b.file_name().unwrap(), "报告 (1).pdf");
        std::fs::write(&b, b"2").unwrap();
        let c = unique_path(&a);
        assert_eq!(c.file_name().unwrap(), "报告 (2).pdf");
        // 没有扩展名的文件
        let n = d.join("无扩展名");
        std::fs::write(&n, b"").unwrap();
        assert_eq!(unique_path(&n).file_name().unwrap(), "无扩展名 (1)");
        // 不冲突时原样返回
        let free = d.join("新文件.txt");
        assert_eq!(unique_path(&free), free);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn entry(name: &str, is_dir: bool, size: u64, mtime: i64) -> Entry {
        Entry {
            name: name.to_string(),
            path: name.to_string(),
            is_dir,
            size,
            mtime,
            created: 0,
            kind: if is_dir { "dir".into() } else { "text".into() },
            readonly: false,
        }
    }

    fn names(items: &[Entry]) -> Vec<&str> {
        items.iter().map(|e| e.name.as_str()).collect()
    }

    /// 同一次删除里，不同目录下同名文件要都进回收站，不能第二个 rename 失败后原地不动。
    #[test]
    fn trash_keeps_same_named_files_from_different_dirs() {
        let base = std::env::temp_dir().join(format!("httpcore-trash-{}", uuid::Uuid::new_v4()));
        let root = base.join("root");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::write(root.join("a/same.txt"), b"a").unwrap();
        std::fs::write(root.join("b/same.txt"), b"b").unwrap();
        assert!(move_to_trash_opts(&root, "a/same.txt", false).unwrap());
        assert!(move_to_trash_opts(&root, "b/same.txt", false).unwrap());
        assert!(!root.join("a/same.txt").exists());
        assert!(!root.join("b/same.txt").exists());
        let mut found = 0;
        for d in std::fs::read_dir(root.join(".httpcore-trash")).unwrap().flatten() {
            for f in std::fs::read_dir(d.path()).unwrap().flatten() {
                if f.file_name().to_string_lossy().starts_with("same") {
                    found += 1;
                }
            }
        }
        assert_eq!(found, 2);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sort_new_puts_fresh_image_before_old_folder() {
        // 场景：目录里先有一个老文件夹，后来塞进一张新图片 —— 图片必须排在文件夹前面
        let mut v = vec![
            entry("老文件夹", true, 0, 100),
            entry("旧图片.jpg", false, 50, 200),
            entry("新图片.jpg", false, 10, 300),
            entry("A.txt", false, 30, 250),
        ];
        sort_entries(&mut v, SortMode::New);
        assert_eq!(
            names(&v),
            vec!["新图片.jpg", "A.txt", "旧图片.jpg", "老文件夹"]
        );
    }

    /// 从别处复制进来的文件 mtime 可能很旧，但 created 是新的：
    /// 「新旧」排序必须让它排到最前，而不是沉底。
    #[test]
    fn sort_new_uses_created_for_copied_old_files() {
        let mut old = entry("老素材.jpg", false, 10, 100);
        old.created = 100;
        let mut copied = entry("刚复制进来.jpg", false, 10, 100);
        copied.created = 900;
        let recent = entry("刚改过的.txt", false, 10, 800);
        let mut v = vec![old, copied, recent];
        sort_entries(&mut v, SortMode::New);
        assert_eq!(names(&v), vec!["刚复制进来.jpg", "刚改过的.txt", "老素材.jpg"]);
        assert!(is_recent(&v[0], 900 + RECENT_WINDOW_MS));
        assert!(is_recent(&v[2], 100 + RECENT_WINDOW_MS));
        assert!(!is_recent(&v[2], 100 + RECENT_WINDOW_MS + 1));
    }

    #[test]
    fn sort_size_puts_biggest_first() {
        let mut v = vec![
            entry("小.txt", false, 1, 10),
            entry("大.txt", false, 900, 1),
            entry("中.txt", false, 50, 100),
            entry("文件夹", true, 0, 50),
        ];
        sort_entries(&mut v, SortMode::Size);
        assert_eq!(names(&v), vec!["大.txt", "中.txt", "小.txt", "文件夹"]);
    }

    #[test]
    fn sort_name_is_natural_and_ignores_dir_flag() {
        let mut v = vec![
            entry("图10.png", false, 1, 1),
            entry("图2.png", false, 1, 1),
            entry("A.txt", false, 1, 1),
            entry("文件夹", true, 0, 1),
        ];
        sort_entries(&mut v, SortMode::Name);
        assert_eq!(
            names(&v),
            vec!["A.txt", "图2.png", "图10.png", "文件夹"]
        );
        // 解析：未知值回默认，兼容前端传中文
        assert_eq!(SortMode::parse("size"), SortMode::Size);
        assert_eq!(SortMode::parse("名称"), SortMode::Name);
        assert_eq!(SortMode::parse(""), SortMode::New);
    }
}
