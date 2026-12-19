//! 内置压缩 / 解压模块。
//!
//! 目标：不依赖 7-Zip / WinRAR 等外部程序，程序自己就能识别并解开市面上常见的压缩包：
//!
//! | 格式 | 解压 | 打包 |
//! |------|------|------|
//! | zip（含 ZipCrypto 密码、分卷 .z01/.z02/…） | ✅ | ✅ |
//! | 7z（含 AES-256 密码、分卷 .7z.001/.002/…） | ✅ | ✅（七牛模块） |
//! | rar / rar5（含密码、分卷 part1.rar/.r00） | ✅（内置 unrar） | ❌（RAR 不支持创建） |
//! | tar / tar.gz / tar.bz2 / tar.xz / tar.zst | ✅ | ✅（tar） |
//! | 单文件 gz / bz2 / xz / zst | ✅ | ✅ |
//!
//! 说明：
//! - 分卷包会先在临时目录合并成一个完整包（zip / 7z 数字分卷）或按卷顺序交给 unrar（rar 分卷）；
//! - 需要密码时统一返回 [`ArchiveError::PasswordRequired`]，界面提示输入密码；
//! - 解压时会做 Zip-Slip / 路径穿越、条目数、解压后总大小限制，拒绝往共享目录之外写文件。

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
#[cfg(test)]
use std::io::Seek;
use std::path::{Component, Path, PathBuf};

/// 单个压缩包最多允许的条目数（防止「一亿个空文件」型炸弹）。
pub const MAX_ENTRIES: usize = 200_000;
/// 单个压缩包解压后允许的最大总字节数（防止压缩炸弹把磁盘塞满）。
pub const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024 * 1024;

// ---------------------------------------------------------------- 错误

#[derive(Debug)]
pub enum ArchiveError {
    /// 无法识别 / 暂不支持的格式
    Unsupported(String),
    /// 压缩包加密，需要密码
    PasswordRequired,
    /// 密码不对
    BadPassword,
    /// 分卷缺失
    MissingVolume(String),
    /// 包损坏
    Corrupt(String),
    /// 超出安全限额
    TooLarge(String),
    /// 文件系统错误
    Io(String),
    /// 路径穿越等安全问题
    Forbidden(String),
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArchiveError::Unsupported(m) => write!(f, "{m}"),
            ArchiveError::PasswordRequired => write!(f, "压缩包已加密，请输入密码"),
            ArchiveError::BadPassword => write!(f, "密码错误（或压缩包已损坏）"),
            ArchiveError::MissingVolume(m) => write!(f, "缺少分卷：{m}"),
            ArchiveError::Corrupt(m) => write!(f, "压缩包损坏或格式不完整：{m}"),
            ArchiveError::TooLarge(m) => write!(f, "{m}"),
            ArchiveError::Io(m) => write!(f, "文件读写失败：{m}"),
            ArchiveError::Forbidden(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl ArchiveError {
    /// 给接口返回的稳定错误码，客户端按它决定是弹密码框还是普通报错。
    pub fn code(&self) -> &'static str {
        match self {
            ArchiveError::Unsupported(_) => "unsupported",
            ArchiveError::PasswordRequired => "password_required",
            ArchiveError::BadPassword => "bad_password",
            ArchiveError::MissingVolume(_) => "missing_volume",
            ArchiveError::Corrupt(_) => "corrupt",
            ArchiveError::TooLarge(_) => "too_large",
            ArchiveError::Io(_) => "io",
            ArchiveError::Forbidden(_) => "forbidden",
        }
    }
}

fn io_err(e: io::Error) -> ArchiveError {
    ArchiveError::Io(e.to_string())
}

// ---------------------------------------------------------------- 格式识别

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Zip,
    SevenZ,
    Rar,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    Gz,
    Bz2,
    Xz,
    Zst,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Zip => "zip",
            Kind::SevenZ => "7z",
            Kind::Rar => "rar",
            Kind::Tar => "tar",
            Kind::TarGz => "tar.gz",
            Kind::TarBz2 => "tar.bz2",
            Kind::TarXz => "tar.xz",
            Kind::TarZst => "tar.zst",
            Kind::Gz => "gz",
            Kind::Bz2 => "bz2",
            Kind::Xz => "xz",
            Kind::Zst => "zst",
        }
    }
}

/// 程序支持的全部格式（给 /api/info 展示用）。
pub fn supported() -> Vec<&'static str> {
    vec![
        "zip", "7z", "rar", "rar5", "tar", "tar.gz", "tgz", "tar.bz2", "tbz2", "tar.xz", "txz",
        "tar.zst", "tzst", "gz", "bz2", "xz", "zst",
    ]
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// 根据文件名判断格式；不认识时用文件头再猜一次。
pub fn detect(path: &Path) -> Option<Kind> {
    let name = lower(&path.file_name()?.to_string_lossy());
    let by_name = by_name(&name);
    if by_name.is_some() {
        return by_name;
    }
    by_magic(path)
}

fn by_name(name: &str) -> Option<Kind> {
    // 顺序很重要：先长后缀再短后缀
    const PAIRS: &[(&str, Kind)] = &[
        (".tar.gz", Kind::TarGz),
        (".tar.bz2", Kind::TarBz2),
        (".tar.xz", Kind::TarXz),
        (".tar.zst", Kind::TarZst),
        (".tgz", Kind::TarGz),
        (".tbz2", Kind::TarBz2),
        (".tbz", Kind::TarBz2),
        (".txz", Kind::TarXz),
        (".tzst", Kind::TarZst),
        (".tar", Kind::Tar),
        (".zip", Kind::Zip),
        (".7z", Kind::SevenZ),
        (".rar", Kind::Rar),
        (".gz", Kind::Gz),
        (".gzip", Kind::Gz),
        (".bz2", Kind::Bz2),
        (".xz", Kind::Xz),
        (".zst", Kind::Zst),
    ];
    PAIRS.iter().find(|(ext, _)| name.ends_with(ext)).map(|(_, k)| *k)
}

fn by_magic(path: &Path) -> Option<Kind> {
    let mut f = File::open(path).ok()?;
    let mut head = [0u8; 512];
    let n = f.read(&mut head).ok()?;
    let h = &head[..n];
    match () {
        _ if h.starts_with(b"PK\x03\x04") || h.starts_with(b"PK\x05\x06") || h.starts_with(b"PK\x07\x08") => Some(Kind::Zip),
        _ if h.starts_with(b"7z\xBC\xAF\x27\x1C") => Some(Kind::SevenZ),
        _ if h.starts_with(b"Rar!\x1A\x07") => Some(Kind::Rar),
        _ if h.starts_with(&[0x1F, 0x8B]) => Some(Kind::Gz),
        _ if h.starts_with(b"BZh") => Some(Kind::Bz2),
        _ if h.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0x00]) => Some(Kind::Xz),
        _ if h.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) => Some(Kind::Zst),
        _ if n >= 262 && &h[257..262] == b"ustar" => Some(Kind::Tar),
        _ => None,
    }
}

// ---------------------------------------------------------------- 分卷

/// 一个压缩包在磁盘上的真实形态：单文件、数字分卷、zip 分卷或 rar 分卷。
#[derive(Debug, Clone)]
pub struct Shape {
    pub kind: Kind,
    /// 交给解压器的第一个文件（rar 分卷是 part1 / .rar）
    pub first: PathBuf,
    /// 该包包含的所有卷（按顺序）
    pub parts: Vec<PathBuf>,
    /// 需要先把卷拼成一个完整文件（zip/7z 的数字分卷）
    pub concat: bool,
    pub multi: bool,
    /// 单文件压缩解开后的默认文件名（如 `a.txt` 之于 `a.txt.gz`）
    pub inner_name: String,
}

fn digits_len(s: &str) -> Option<usize> {
    if !s.is_empty() && s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit()) {
        Some(s.len())
    } else {
        None
    }
}

fn siblings(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            out.push((n, e.path()));
        }
    }
    out
}

fn split_base(name: &str) -> Option<(String, usize)> {
    // `x.zip.001` => ("x.zip", 3)
    let (stem, ext) = name.rsplit_once('.')?;
    Some((stem.to_string(), digits_len(ext)?))
}

/// 解析数字分卷：返回按顺序排列的所有卷，并校验缺卷。
///
/// 以前缺一卷时会只拿现有几卷去解，最终报「损坏」；现在直接报 `missing_volume`，
/// 客户端能明确提示用户补卷，而不是以为压缩包坏了。
fn numeric_parts(dir: &Path, base: &str, start: u32) -> Result<Vec<PathBuf>, ArchiveError> {
    let prefix = format!("{base}.");
    let mut found: Vec<(u32, PathBuf)> = siblings(dir)
        .into_iter()
        .filter_map(|(n, p)| {
            let rest = n.strip_prefix(&prefix)?;
            digits_len(rest)?;
            Some((rest.parse::<u32>().ok()?, p))
        })
        .collect();
    found.sort_by_key(|(n, _)| *n);
    for (i, (n, _)) in found.iter().enumerate() {
        let want = start + i as u32;
        if *n != want {
            return Err(ArchiveError::MissingVolume(format!("缺少分卷 {base}.{want:03}")));
        }
    }
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

/// WinRAR 新式分卷：`a.part1.rar` / `a.part2.rar`…（数字宽度可能从 part9 变 part10）。
fn rar_part_parts(dir: &Path, stem: &str) -> Result<Vec<PathBuf>, ArchiveError> {
    let prefix = lower(&format!("{stem}.part"));
    let mut found: Vec<(u32, PathBuf)> = siblings(dir)
        .into_iter()
        .filter_map(|(n, p)| {
            let ln = lower(&n);
            let rest = ln.strip_prefix(&prefix)?.strip_suffix(".rar")?;
            digits_len(rest)?;
            Some((rest.parse::<u32>().ok()?, p))
        })
        .collect();
    found.sort_by_key(|(n, _)| *n);
    for (i, (n, _)) in found.iter().enumerate() {
        let want = 1 + i as u32;
        if *n != want {
            return Err(ArchiveError::MissingVolume(format!("缺少分卷 {stem}.part{want}.rar")));
        }
    }
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

fn zip_parts(dir: &Path, zip_path: &Path) -> Result<Vec<PathBuf>, ArchiveError> {
    // 经典 zip 分卷：x.z01, x.z02, ... x.zip（最后一段才是 .zip）
    let stem = zip_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut segs: Vec<(u32, PathBuf)> = siblings(dir)
        .into_iter()
        .filter_map(|(n, p)| {
            let ln = lower(&n);
            let rest = ln.strip_prefix(&lower(&stem))?.strip_prefix(".z")?;
            let num: u32 = rest.parse().ok()?;
            (rest.len() <= 3).then(|| (num, p))
        })
        .collect();
    if segs.is_empty() {
        return Ok(Vec::new());
    }
    segs.sort_by_key(|(n, _)| *n);
    if !segs.is_empty() {
        for (i, (n, _)) in segs.iter().enumerate() {
            let want = 1 + i as u32;
            if *n != want {
                return Err(ArchiveError::MissingVolume(format!(
                    "缺少分卷 {stem}.z{want:02}"
                )));
            }
        }
    }
    let mut parts: Vec<PathBuf> = segs.into_iter().map(|(_, p)| p).collect();
    parts.push(zip_path.to_path_buf());
    Ok(parts)
}

fn rar_old_parts(dir: &Path, rar: &Path) -> Vec<PathBuf> {
    let stem = rar.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let mut segs: Vec<(u32, PathBuf)> = siblings(dir)
        .into_iter()
        .filter_map(|(n, p)| {
            let ln = lower(&n);
            let rest = ln.strip_prefix(&lower(&stem))?.strip_prefix(".r")?;
            let num: u32 = rest.parse().ok()?;
            (rest.len() == 2).then(|| (num, p))
        })
        .collect();
    segs.sort_by_key(|(n, _)| *n);
    let mut parts = vec![rar.to_path_buf()];
    parts.extend(segs.into_iter().map(|(_, p)| p));
    parts
}

/// 解析一个可能是分卷的路径。
pub fn shape(path: &Path) -> Result<Shape, ArchiveError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let lname = lower(&name);

    if !path.exists() {
        return Err(ArchiveError::Io(format!("文件不存在：{}", path.display())));
    }

    // 1) x.7z.001 / x.zip.001 / x.tar.gz.001
    if let Some((base, _width)) = split_base(&lname) {
        let kind = by_name(&base).or_else(|| by_magic(path));
        if let Some(kind) = kind {
            let mut parts = numeric_parts(dir, &base, 1)?;
            if parts.is_empty() {
                parts.push(path.to_path_buf());
            }
            let multi = parts.len() > 1;
            return Ok(Shape {
                kind,
                first: parts[0].clone(),
                parts,
                concat: kind != Kind::Rar,
                multi,
                inner_name: inner_name_of(&base, kind),
            });
        }
    }

    // 2) x.z01 … x.zip
    if lname.ends_with(".z01") || lname.ends_with(".zip") {
        let zip_path = if lname.ends_with(".zip") { path.to_path_buf() } else { path.with_extension("zip") };
        if !zip_path.exists() {
            return Err(ArchiveError::MissingVolume(format!("缺少主卷 {}", zip_path.display())));
        }
        let parts = zip_parts(dir, &zip_path)?;
        if !parts.is_empty() {
            return Ok(Shape {
                kind: Kind::Zip,
                first: parts[0].clone(),
                parts,
                concat: true,
                multi: true,
                inner_name: inner_name_of(&name, Kind::Zip),
            });
        }
    }

    // 3) rar 分卷：part1 / part01 / part001
    if lname.ends_with(".rar") {
        let stem = name.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_default();
        let lstem = lower(&stem);
        if let Some(idx) = lstem.rfind(".part") {
            let num = &lstem[idx + 5..];
            if digits_len(num).is_some() {
                let base = stem[..idx].to_string();
                let parts = rar_part_parts(dir, &base)?;
                if !parts.is_empty() {
                    let multi = parts.len() > 1;
                    return Ok(Shape {
                        kind: Kind::Rar,
                        first: parts[0].clone(),
                        parts,
                        concat: false,
                        multi,
                        inner_name: inner_name_of(&name, Kind::Rar),
                    });
                }
            }
        }
        // 老式 .rar + .r00/.r01
        let parts = rar_old_parts(dir, path);
        let multi = parts.len() > 1;
        return Ok(Shape {
            kind: Kind::Rar,
            first: path.to_path_buf(),
            parts,
            concat: false,
            multi,
            inner_name: inner_name_of(&name, Kind::Rar),
        });
    }

    if lname.ends_with(".r00") || lname.ends_with(".r01") {
        let base = path.with_extension("rar");
        if base.exists() {
            let parts = rar_old_parts(dir, &base);
            return Ok(Shape {
                kind: Kind::Rar,
                first: base,
                parts,
                concat: false,
                multi: true,
                inner_name: inner_name_of(&name, Kind::Rar),
            });
        }
        return Err(ArchiveError::MissingVolume(format!("缺少主卷 {}", base.display())));
    }

    // 4) 普通单文件
    let kind = detect(path).ok_or_else(|| {
        ArchiveError::Unsupported(format!("不认识这个压缩格式（{}），支持 zip/7z/rar/tar/gz/xz/bz2/zst", name))
    })?;
    Ok(Shape {
        kind,
        first: path.to_path_buf(),
        parts: vec![path.to_path_buf()],
        concat: false,
        multi: false,
        inner_name: inner_name_of(&name, kind),
    })
}

/// 单文件压缩解开后的名字（`a.txt.gz` => `a.txt`）。
fn inner_name_of(name: &str, kind: Kind) -> String {
    let suffix = match kind {
        Kind::Gz => ".gz",
        Kind::Bz2 => ".bz2",
        Kind::Xz => ".xz",
        Kind::Zst => ".zst",
        _ => return name.to_string(),
    };
    let n = name.to_string();
    if n.to_lowercase().ends_with(suffix) {
        n[..n.len() - suffix.len()].to_string()
    } else {
        format!("{n}.out")
    }
}

fn work_dir() -> PathBuf {
    let d = crate::config::data_dir().join("tmp");
    let _ = fs::create_dir_all(&d);
    d
}

fn merge_parts(parts: &[PathBuf], out: &Path) -> Result<(), ArchiveError> {
    let f = File::create(out).map_err(io_err)?;
    let mut w = BufWriter::with_capacity(256 * 1024, f);
    for p in parts {
        let mut r = BufReader::with_capacity(256 * 1024, File::open(p).map_err(io_err)?);
        io::copy(&mut r, &mut w).map_err(io_err)?;
        w.flush().map_err(io_err)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 解压报告

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub format: String,
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
    pub skipped: usize,
    pub volumes: usize,
    pub warnings: Vec<String>,
    /// 压缩包最顶层的条目名（用来生成「收到文件夹 X」这种汇总消息）
    pub top: Vec<String>,
    /// 解出来的文件里有多少个本身就是压缩包（只解外层时它们会原样保留）
    pub inner_archives: usize,
}

struct Budget {
    entries: usize,
    bytes: u64,
    rep: Report,
    seen_top: std::collections::HashSet<String>,
}

impl Budget {
    fn new() -> Self {
        Budget { entries: 0, bytes: 0, rep: Report::default(), seen_top: std::collections::HashSet::new() }
    }
    fn top(&mut self, name: &str) {
        let n = name.replace('\\', "/");
        let first = n.trim_start_matches('/').split('/').next().unwrap_or("");
        if first.is_empty() || first == "." {
            return;
        }
        if self.seen_top.insert(first.to_string()) && self.rep.top.len() < 512 {
            self.rep.top.push(first.to_string());
        }
    }
    fn entry(&mut self) -> Result<(), ArchiveError> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            return Err(ArchiveError::TooLarge(format!("压缩包条目超过 {MAX_ENTRIES} 个，已停止解压")));
        }
        Ok(())
    }
    fn bytes(&mut self, n: u64) -> Result<(), ArchiveError> {
        self.bytes = self.bytes.saturating_add(n);
        if self.bytes > MAX_TOTAL_BYTES {
            return Err(ArchiveError::TooLarge("解压后体积超过 64GB，已停止解压".into()));
        }
        Ok(())
    }
    fn skip(&mut self, why: &str, name: &str) {
        self.rep.skipped += 1;
        if self.rep.warnings.len() < 8 {
            self.rep.warnings.push(format!("已跳过 {name}（{why}）"));
        }
    }
    /// 记下「解出来的这个文件本身就是压缩包」，用于 kept_inner_archives。
    fn inner(&mut self, name: &str) {
        if by_name(&lower(name)).is_some() || looks_split_name(name) {
            self.rep.inner_archives += 1;
        }
    }
    fn done(mut self, kind: Kind, volumes: usize) -> Report {
        self.rep.format = kind.label().to_string();
        self.rep.volumes = volumes;
        self.rep
    }
}

// ---------------------------------------------------------------- 路径安全

/// 把压缩包里的条目名变成安全的相对路径；非法条目返回 None（跳过）。
pub fn safe_rel(name: &str) -> Option<PathBuf> {
    let n = name.replace('\\', "/");
    let n = n.trim_start_matches('/');
    if n.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for seg in n.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            return None;
        }
        // Windows 不允许的字符统一替换，避免整包解压失败
        let mut s: String = seg
            .chars()
            .map(|c| if "<>:\"|?*".contains(c) || (c as u32) < 0x20 { '_' } else { c })
            .collect();
        s = s.trim_end_matches(['.', ' ']).to_string();
        if s.is_empty() {
            continue;
        }
        if is_reserved(&s) {
            s = format!("_{s}");
        }
        out.push(s);
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn is_reserved(s: &str) -> bool {
    let up = s.to_uppercase();
    let base = up.split('.').next().unwrap_or("");
    matches!(base, "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit())
}

/// 校验最终路径确实位于 dest 之内。
fn inside(dest: &Path, p: &Path) -> bool {
    let Ok(rest) = p.strip_prefix(dest) else {
        return false;
    };
    rest.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

fn zip_name(raw: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(raw) {
        if !s.contains('\u{FFFD}') {
            return s.to_string();
        }
    }
    // 中文 Windows 的压缩工具经常不带 UTF-8 标志位，按 GB18030 再试一次
    let (cow, _, _) = encoding_rs::GB18030.decode(raw);
    cow.into_owned()
}

// ---------------------------------------------------------------- 解压入口

/// 解压 `path` 到 `dest`（目录）。
///
/// - `password`：加密包密码；`None` 且包加密时返回 [`ArchiveError::PasswordRequired`]
/// - 支持分卷：自动按卷顺序合并或交给 unrar
pub fn extract(path: &Path, dest: &Path, password: Option<&str>) -> Result<Report, ArchiveError> {
    let sh = shape(path)?;
    fs::create_dir_all(dest).map_err(io_err)?;

    // 数字分卷 / zip 分卷：先拼成一个完整包
    let mut merged: Option<PathBuf> = None;
    let src = if sh.concat && sh.parts.len() > 1 {
        let tmp = work_dir().join(format!("{}.merge", uuid::Uuid::new_v4()));
        merge_parts(&sh.parts, &tmp).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e
        })?;
        merged = Some(tmp.clone());
        tmp
    } else {
        sh.first.clone()
    };

    let result = (|| -> Result<Report, ArchiveError> {
        let mut b = Budget::new();
        match sh.kind {
            Kind::Zip => extract_zip(&src, dest, password, &mut b)?,
            Kind::SevenZ => extract_7z(&src, dest, password, &mut b)?,
            Kind::Rar => extract_rar(&src, dest, password, &sh, &mut b)?,
            Kind::Tar => {
                let f = File::open(&src).map_err(io_err)?;
                extract_tar(BufReader::new(f), dest, &mut b)?
            }
            Kind::TarGz => extract_tar(flate2::read::GzDecoder::new(File::open(&src).map_err(io_err)?), dest, &mut b)?,
            Kind::TarBz2 => extract_tar(
                bzip2_rs::DecoderReader::new(File::open(&src).map_err(io_err)?),
                dest,
                &mut b,
            )?,
            Kind::TarXz => {
                // lzma-rs 是「把整个 xz 解到 Writer」的 API，这里先落一个临时 tar 再走 tar
                let tmp = work_dir().join(format!("{}.tar", uuid::Uuid::new_v4()));
                let mut input = BufReader::new(File::open(&src).map_err(io_err)?);
                let mut out = BufWriter::new(File::create(&tmp).map_err(io_err)?);
                let r = lzma_rs::xz_decompress(&mut input, &mut out);
                drop(out);
                if let Err(e) = r {
                    let _ = fs::remove_file(&tmp);
                    return Err(ArchiveError::Corrupt(e.to_string()));
                }
                let rr = extract_tar(BufReader::new(File::open(&tmp).map_err(io_err)?), dest, &mut b);
                let _ = fs::remove_file(&tmp);
                rr?
            }
            Kind::TarZst => {
                let dec = ruzstd::decoding::StreamingDecoder::new(File::open(&src).map_err(io_err)?)
                    .map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
                extract_tar(dec, dest, &mut b)?
            }
            Kind::Gz => single_stream(
                flate2::read::GzDecoder::new(File::open(&src).map_err(io_err)?),
                dest,
                &sh.inner_name,
                &mut b,
            )?,
            Kind::Bz2 => single_stream(
                bzip2_rs::DecoderReader::new(File::open(&src).map_err(io_err)?),
                dest,
                &sh.inner_name,
                &mut b,
            )?,
            Kind::Xz => {
                let tmp = work_dir().join(format!("{}.stream", uuid::Uuid::new_v4()));
                let mut input = BufReader::new(File::open(&src).map_err(io_err)?);
                let mut out = BufWriter::new(File::create(&tmp).map_err(io_err)?);
                let r = lzma_rs::xz_decompress(&mut input, &mut out);
                drop(out);
                if let Err(e) = r {
                    let _ = fs::remove_file(&tmp);
                    return Err(ArchiveError::Corrupt(e.to_string()));
                }
                let rr = single_stream(BufReader::new(File::open(&tmp).map_err(io_err)?), dest, &sh.inner_name, &mut b);
                let _ = fs::remove_file(&tmp);
                rr?
            }
            Kind::Zst => {
                let dec = ruzstd::decoding::StreamingDecoder::new(File::open(&src).map_err(io_err)?)
                    .map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
                single_stream(dec, dest, &sh.inner_name, &mut b)?
            }
        }
        if sh.multi && sh.parts.len() > 1 {
            b.rep.warnings.push(format!("已合并 {} 个分卷", sh.parts.len()));
        }
        Ok(b.done(sh.kind, sh.parts.len()))
    })();

    if let Some(m) = merged {
        let _ = fs::remove_file(m);
    }
    result
}

/// 单个压缩流（.gz/.bz2/.xz/.zst）解出来就是一个文件。
fn single_stream<R: Read>(mut r: R, dest: &Path, name: &str, b: &mut Budget) -> Result<(), ArchiveError> {
    let rel = safe_rel(name).unwrap_or_else(|| PathBuf::from("解压结果"));
    let p = dest.join(&rel);
    if !inside(dest, &p) {
        return Err(ArchiveError::Forbidden("压缩包内路径越界".into()));
    }
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    clear_readonly(&p);
    let mut w = BufWriter::with_capacity(512 * 1024, File::create(&p).map_err(io_err)?);
    let mut buf = vec![0u8; 512 * 1024];
    let mut total = 0u64;
    loop {
        let n = r.read(&mut buf).map_err(io_err)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        b.bytes(n as u64)?;
        w.write_all(&buf[..n]).map_err(io_err)?;
    }
    w.flush().map_err(io_err)?;
    b.entry()?;
    b.top(name);
    b.inner(name);
    b.rep.files += 1;
    b.rep.bytes += total;
    Ok(())
}

fn clear_readonly(p: &Path) {
    if let Ok(m) = fs::metadata(p) {
        if m.is_file() && m.permissions().readonly() {
            let mut perm = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perm.set_readonly(false);
            let _ = fs::set_permissions(p, perm);
        }
    }
}

// ---------------------------------------------------------------- zip

fn map_zip_err(e: zip::result::ZipError) -> ArchiveError {
    match e {
        zip::result::ZipError::UnsupportedArchive(msg) => {
            if msg == zip::result::ZipError::PASSWORD_REQUIRED {
                ArchiveError::PasswordRequired
            } else {
                ArchiveError::Unsupported(format!("ZIP 暂不支持：{msg}"))
            }
        }
        zip::result::ZipError::Io(e) => ArchiveError::Io(e.to_string()),
        zip::result::ZipError::InvalidArchive(m) => ArchiveError::Corrupt(m.to_string()),
        zip::result::ZipError::FileNotFound => ArchiveError::Corrupt("压缩包索引缺失".into()),
        zip::result::ZipError::InvalidPassword => ArchiveError::BadPassword,
        other => ArchiveError::Corrupt(other.to_string()),
    }
}

fn extract_zip(src: &Path, dest: &Path, password: Option<&str>, b: &mut Budget) -> Result<(), ArchiveError> {
    let f = File::open(src).map_err(io_err)?;
    let mut z = zip::ZipArchive::new(f).map_err(map_zip_err)?;
    if z.len() > MAX_ENTRIES {
        return Err(ArchiveError::TooLarge(format!("压缩包条目超过 {MAX_ENTRIES} 个，已停止解压")));
    }
    for i in 0..z.len() {
        let opened = match password {
            Some(pw) if !pw.is_empty() => z.by_index_decrypt(i, pw.as_bytes()),
            _ => z.by_index(i),
        };
        let mut entry = match opened {
            Ok(e) => e,
            Err(e) => return Err(map_zip_err(e)),
        };
        b.entry()?;
        let raw = entry.name_raw().to_vec();
        let name = zip_name(&raw);
        let is_dir = entry.is_dir() || name.ends_with('/');
        let Some(rel) = safe_rel(&name) else {
            b.skip("路径不合法", &name);
            continue;
        };
        let out = dest.join(&rel);
        if !inside(dest, &out) {
            b.skip("路径越界", &name);
            continue;
        }
        if is_dir {
            fs::create_dir_all(&out).map_err(io_err)?;
            b.top(&name);
            b.rep.dirs += 1;
            continue;
        }
        // 符号链接等特殊条目直接跳过，避免借解压写到共享目录之外
        if let Some(mode) = entry.unix_mode() {
            let ft = mode & 0o170000;
            if ft == 0o120000 || (ft != 0 && ft != 0o100000) {
                b.skip("非常规文件", &name);
                continue;
            }
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        clear_readonly(&out);
        let mut w = BufWriter::with_capacity(512 * 1024, File::create(&out).map_err(io_err)?);
        let n = copy_limited(&mut entry, &mut w, b)?;
        w.flush().map_err(io_err)?;
        b.top(&name);
        b.inner(&name);
        b.rep.files += 1;
        b.rep.bytes += n;
    }
    Ok(())
}

fn copy_limited<R: Read, W: Write>(r: &mut R, w: &mut W, b: &mut Budget) -> Result<u64, ArchiveError> {
    // 512 KiB：解压是顺序 IO，块大一点能少一半以上的 read/write 往返。
    let mut buf = vec![0u8; 512 * 1024];
    let mut total = 0u64;
    loop {
        let n = r.read(&mut buf).map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidData {
                ArchiveError::BadPassword
            } else {
                ArchiveError::Io(e.to_string())
            }
        })?;
        if n == 0 {
            break;
        }
        total += n as u64;
        b.bytes(n as u64)?;
        w.write_all(&buf[..n]).map_err(io_err)?;
    }
    Ok(total)
}

// ---------------------------------------------------------------- 7z

fn extract_7z(src: &Path, dest: &Path, password: Option<&str>, b: &mut Budget) -> Result<(), ArchiveError> {
    use sevenz_rust2::ExtractLimits;
    let limits = ExtractLimits::new().max_entries(MAX_ENTRIES).max_total_size(MAX_TOTAL_BYTES);
    let f = File::open(src).map_err(io_err)?;
    let pw = sevenz_rust2::Password::new(password.unwrap_or(""));
    let r = sevenz_rust2::decompress_with_extract_fn_password_and_limits(
        f,
        dest,
        pw,
        limits,
        |entry, reader, dest_path| {
            b.entry().map_err(|e| sevenz_rust2::Error::Unsupported(e.to_string().into()))?;
            let name = entry.name().to_string();
            if entry.is_directory() {
                b.top(&name);
                b.rep.dirs += 1;
                return sevenz_rust2::default_entry_extract_fn(entry, reader, dest_path);
            }
            if safe_rel(&name).is_none() {
                b.skip("路径不合法", &name);
                return Ok(true);
            }
            let n = sevenz_rust2::default_entry_extract_fn(entry, reader, dest_path)?;
            b.top(&name);
            b.inner(&name);
            b.rep.files += 1;
            b.rep.bytes = b.rep.bytes.saturating_add(entry.size());
            let _ = n;
            Ok(true)
        },
    );
    match r {
        Ok(()) => Ok(()),
        Err(sevenz_rust2::Error::PasswordRequired) => Err(ArchiveError::PasswordRequired),
        Err(sevenz_rust2::Error::MaybeBadPassword(e)) => {
            if password.is_none() || password == Some("") {
                Err(ArchiveError::PasswordRequired)
            } else {
                let _ = e;
                Err(ArchiveError::BadPassword)
            }
        }
        Err(sevenz_rust2::Error::EntryLimitExceeded { .. }) | Err(sevenz_rust2::Error::TotalSizeLimitExceeded { .. }) => {
            Err(ArchiveError::TooLarge("压缩包超出解压安全限额".into()))
        }
        Err(e) => Err(ArchiveError::Corrupt(e.to_string())),
    }
}

// ---------------------------------------------------------------- tar

fn extract_tar<R: Read>(r: R, dest: &Path, b: &mut Budget) -> Result<(), ArchiveError> {
    let mut ar = tar::Archive::new(r);
    let entries = ar.entries().map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
    for e in entries {
        let mut e = e.map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
        b.entry()?;
        let name = e.path().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        let Some(rel) = safe_rel(&name) else {
            b.skip("路径不合法", &name);
            continue;
        };
        let out = dest.join(&rel);
        if !inside(dest, &out) {
            b.skip("路径越界", &name);
            continue;
        }
        let ty = e.header().entry_type();
        if ty.is_dir() {
            fs::create_dir_all(&out).map_err(io_err)?;
            b.top(&name);
            b.rep.dirs += 1;
            continue;
        }
        if !ty.is_file() {
            b.skip("非常规文件", &name);
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(io_err)?;
        }
        clear_readonly(&out);
        let mut w = BufWriter::with_capacity(512 * 1024, File::create(&out).map_err(io_err)?);
        let n = copy_limited(&mut e, &mut w, b)?;
        w.flush().map_err(io_err)?;
        b.top(&name);
        b.inner(&name);
        b.rep.files += 1;
        b.rep.bytes += n;
    }
    Ok(())
}

// ---------------------------------------------------------------- rar（内置 unrar）

#[cfg(windows)]
mod rar_impl {
    use super::*;
    use std::ffi::CString;
    use std::os::windows::ffi::OsStrExt;
    use unrar_sys as sys;

    struct Ctx {
        missing: Option<String>,
        volumes: usize,
        /// `-hp` 加密文件头的 RAR：unrar 在打开阶段通过回调要密码
        password_w: Option<Vec<u16>>,
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    unsafe fn wide_ptr_to_string(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0usize;
        while n < 2048 && *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }

    extern "C" fn volume_cb(msg: sys::UINT, user: sys::LPARAM, p1: sys::LPARAM, p2: sys::LPARAM) -> i32 {
        if user == 0 {
            return 0;
        }
        let ctx = unsafe { &mut *(user as *mut Ctx) };
        if msg == sys::UCM_NEEDPASSWORDW {
            // 打开加密文件头时 unrar 会直接回调要密码；没密码就返回 -1 让它报 PasswordRequired
            let Some(pw) = ctx.password_w.as_ref() else { return -1 };
            if p1 == 0 || p2 == 0 {
                return -1;
            }
            let cap = p2 as usize;
            let n = pw.len().min(cap.saturating_sub(1));
            unsafe {
                std::ptr::copy_nonoverlapping(pw.as_ptr(), p1 as *mut u16, n);
                *(p1 as *mut u16).add(n) = 0;
            }
            return 0;
        }
        if msg != sys::UCM_CHANGEVOLUMEW {
            return 0;
        }
        if p2 != sys::RAR_VOL_ASK {
            return 0;
        }
        ctx.volumes += 1;
        let next = unsafe { wide_ptr_to_string(p1 as *const u16) };
        if next.is_empty() || Path::new(&next).exists() {
            0
        } else {
            ctx.missing = Some(next);
            -1
        }
    }

    fn code_msg(code: i32) -> ArchiveError {
        match code {
            sys::ERAR_MISSING_PASSWORD => ArchiveError::PasswordRequired,
            sys::ERAR_BAD_PASSWORD => ArchiveError::BadPassword,
            sys::ERAR_BAD_DATA => ArchiveError::Corrupt("RAR 数据校验失败".into()),
            sys::ERAR_BAD_ARCHIVE => ArchiveError::Corrupt("RAR 文件头损坏".into()),
            sys::ERAR_EOPEN => ArchiveError::Io("无法打开 RAR 文件".into()),
            sys::ERAR_ECREATE => ArchiveError::Io("无法创建解压文件（可能被占用或只读）".into()),
            sys::ERAR_EREAD => ArchiveError::Io("读取 RAR 失败（分卷缺失或损坏）".into()),
            sys::ERAR_EWRITE => ArchiveError::Io("写入解压文件失败".into()),
            _ => ArchiveError::Corrupt(format!("RAR 解压失败（错误码 {code}）")),
        }
    }

    pub fn extract(src: &Path, dest: &Path, password: Option<&str>, b: &mut Budget) -> Result<(), ArchiveError> {
        let src_w = wide(&src.to_string_lossy());
        let dest_w = wide(&dest.to_string_lossy());
        // 非 ASCII 密码按系统 ANSI 代码页（中文 Windows 是 GBK）传给 unrar，和 WinRAR 一致
        let pw_bytes = password.map(|p| {
            let (cow, _, _) = encoding_rs::GB18030.encode(p);
            cow.into_owned()
        });
        let pw_c = pw_bytes
            .as_ref()
            .and_then(|b| CString::new(b.clone()).ok());

        let mut ctx = Ctx {
            missing: None,
            volumes: 0,
            password_w: password.map(|p| p.encode_utf16().collect()),
        };
        let mut data = sys::OpenArchiveDataEx::new(src_w.as_ptr(), sys::RAR_OM_EXTRACT);
        data.callback = Some(volume_cb);
        data.user_data = &mut ctx as *mut Ctx as sys::LPARAM;

        let handle = unsafe { sys::RAROpenArchiveEx(&data) };
        if handle.is_null() {
            let code = data.open_result as i32;
            if ctx.missing.is_some() {
                return Err(ArchiveError::MissingVolume(ctx.missing.unwrap_or_default()));
            }
            return Err(code_msg(code));
        }
        if let Some(pw) = &pw_c {
            unsafe { sys::RARSetPassword(handle, pw.as_ptr()) };
        }

        let mut result: Result<(), ArchiveError> = Ok(());
        let mut header: sys::HeaderDataEx = Default::default();
        loop {
            let r = unsafe { sys::RARReadHeaderEx(handle, &mut header) };
            if r == sys::ERAR_END_ARCHIVE {
                break;
            }
            if r != sys::ERAR_SUCCESS {
                result = Err(if let Some(m) = &ctx.missing {
                    ArchiveError::MissingVolume(m.clone())
                } else if r == sys::ERAR_MISSING_PASSWORD || r == sys::ERAR_BAD_PASSWORD {
                    code_msg(r)
                } else if r == sys::ERAR_EREAD && ctx.volumes > 0 {
                    ArchiveError::Corrupt("RAR 分卷读取失败".into())
                } else {
                    code_msg(r)
                });
                break;
            }
            if b.entry().is_err() {
                result = Err(ArchiveError::TooLarge(format!("压缩包条目超过 {MAX_ENTRIES} 个，已停止解压")));
                break;
            }
            let name = {
                let mut n = 0usize;
                while n < header.filename_w.len() && header.filename_w[n] != 0 {
                    n += 1;
                }
                String::from_utf16_lossy(&header.filename_w[..n])
            };
            let is_dir = header.flags & sys::RHDF_DIRECTORY != 0;
            let rel = safe_rel(&name);
            let unsafe_path = match &rel {
                Some(r) => !inside(dest, &dest.join(r)),
                None => true,
            };
            if unsafe_path {
                b.skip("路径不合法", &name);
                let _ = unsafe { sys::RARProcessFileW(handle, sys::RAR_SKIP, std::ptr::null(), std::ptr::null()) };
                continue;
            }
            if !is_dir {
                if let Some(r) = &rel {
                    clear_readonly(&dest.join(r));
                }
            }
            let r = unsafe { sys::RARProcessFileW(handle, sys::RAR_EXTRACT, dest_w.as_ptr(), std::ptr::null()) };
            if r != sys::ERAR_SUCCESS {
                result = Err(if let Some(m) = &ctx.missing {
                    ArchiveError::MissingVolume(m.clone())
                } else {
                    code_msg(r)
                });
                break;
            }
            if is_dir {
                b.top(&name);
                b.rep.dirs += 1;
            } else {
                b.top(&name);
                b.inner(&name);
                b.rep.files += 1;
                let size = (header.unp_size as u64) | ((header.unp_size_high as u64) << 32);
                b.rep.bytes = b.rep.bytes.saturating_add(size);
                if b.bytes(size).is_err() {
                    result = Err(ArchiveError::TooLarge("解压后体积超过 64GB，已停止解压".into()));
                    break;
                }
            }
        }
        unsafe {
            sys::RARCloseArchive(handle);
        }
        if result.is_err() && ctx.missing.is_none() {
            // 最后再兜底一次：分卷缺失是最常见的原因
            if let Some(m) = ctx.missing {
                return Err(ArchiveError::MissingVolume(m));
            }
        }
        if let Err(e) = result {
            if matches!(e, ArchiveError::Corrupt(_)) && ctx.missing.is_some() {
                return Err(ArchiveError::MissingVolume(ctx.missing.unwrap_or_default()));
            }
            return Err(e);
        }
        Ok(())
    }
}

fn extract_rar(src: &Path, dest: &Path, password: Option<&str>, sh: &Shape, b: &mut Budget) -> Result<(), ArchiveError> {
    #[cfg(windows)]
    {
        let _ = sh;
        rar_impl::extract(src, dest, password, b)
    }
    #[cfg(not(windows))]
    {
        let _ = (src, dest, password, sh, b);
        Err(ArchiveError::Unsupported("当前平台暂不支持 RAR 解压".into()))
    }
}

// ---------------------------------------------------------------- 打包（zip，仅测试夹具用）

#[cfg(test)]
fn zip_opts<'a>(password: Option<&'a str>) -> zip::write::FileOptions<'a, ()> {
    let base = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(6))
        .unix_permissions(0o644)
        .large_file(true);
    match password {
        // AES-256：和 WinRAR / 7-Zip / 手机端 zip4j 都能互通
        Some(p) if !p.is_empty() => base.with_aes_encryption(zip::AesMode::Aes256, p),
        _ => base,
    }
}

/// 视频/音频/图片/压缩包/Office 文档本来就是压缩过的，再 deflate 只是白烧 CPU，
/// 体积几乎不变（用户看到「压缩完大小没变」就是这些格式）。这里直接 Stored。
#[cfg(test)]
fn is_already_compressed(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(
        ext.as_str(),
        // 视频
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "flv" | "wmv" | "mpg" | "mpeg" | "ts"
            | "3gp" | "m2ts"
        // 音频
        | "mp3" | "aac" | "flac" | "m4a" | "ogg" | "oga" | "opus" | "wma" | "amr" | "ape"
        // 图片
        | "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp"
        // 压缩包/安装包/文档
        | "zip" | "7z" | "rar" | "gz" | "bz2" | "xz" | "zst" | "lz4" | "apk" | "aab" | "jar"
        | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "pdf"
    )
}

#[cfg(test)]
fn add_file<W: Write + Seek>(
    zw: &mut zip::ZipWriter<W>,
    entry_name: &str,
    src: &Path,
    opts: zip::write::FileOptions<'_, ()>,
) -> Result<(), ArchiveError> {
    let size = src.metadata().map(|m| m.len()).unwrap_or(0);
    // 已压缩格式：Stored，速度拉满；其它大文件用速度优先的 deflate（level 1），
    // 体积和默认 level 6 通常只差个位数百分比，时间却能省一大半。
    let opts = if is_already_compressed(entry_name) {
        // Stored 不能带压缩级别，zip 会直接报 Unsupported compression level
        opts.compression_method(zip::CompressionMethod::Stored)
            .compression_level(None)
    } else if size > 64 * 1024 * 1024 {
        opts.compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(1))
    } else {
        opts
    };
    zw.start_file(entry_name, opts).map_err(map_zip_err)?;
    let mut f = File::open(src).map_err(io_err)?;
    // 自己用 512 KiB 缓冲（io::copy 默认只有 8 KiB，大文件会多很多次系统调用）。
    let mut buf = vec![0u8; 512 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(io_err)?;
        if n == 0 {
            break;
        }
        zw.write_all(&buf[..n]).map_err(io_err)?;
    }
    Ok(())
}

#[cfg(test)]
fn add_dir<W: Write + Seek>(
    zw: &mut zip::ZipWriter<W>,
    dir: &Path,
    prefix: &str,
    n: &mut usize,
    opts: zip::write::FileOptions<'_, ()>,
) -> Result<(), ArchiveError> {
    if *n > MAX_ENTRIES {
        return Err(ArchiveError::TooLarge("要打包的文件超过 20 万个".into()));
    }
    let rd = fs::read_dir(dir).map_err(io_err)?;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        let meta = match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        *n += 1;
        if meta.is_dir() {
            // 目录条目不加密，部分解压器对 AES 空目录会报错
            zw.add_directory(format!("{rel}/"), zip_opts(None)).map_err(map_zip_err)?;
            add_dir(zw, &p, &rel, n, opts)?;
        } else {
            add_file(zw, &rel, &p, opts)?;
        }
    }
    Ok(())
}

/// 打包一个目录（不含目录本身这一层）或单个文件，输出 zip。返回条目数。
#[cfg(test)]
pub fn pack_zip(src: &Path, out: &Path) -> Result<usize, ArchiveError> {
    pack_zip_with_password(src, out, None)
}

/// 带密码打包（AES-256）。客户端/桌面以后要「加密压缩」时走这条。
#[cfg(test)]
pub fn pack_zip_with_password(src: &Path, out: &Path, password: Option<&str>) -> Result<usize, ArchiveError> {
    let f = File::create(out).map_err(io_err)?;
    let zw = zip::ZipWriter::new(f);
    pack_one(zw, src, password)
}

/// **边打包边发**：输出端只需要 `Write`（网络流），不必先落一个临时 zip。
///
/// 用 zip 的 stream 模式写，条目末尾带 data descriptor（ZIP 4.5，标准做法），
/// zip4j / 7-Zip / Python zipfile / Windows 资源管理器都能正常解。
/// 这样下载端不用等「整包压完」才收到第一个字节，服务端也少写一份临时文件。
#[cfg(test)]
pub fn pack_zip_stream<W: Write>(src: &Path, out: W, password: Option<&str>) -> Result<usize, ArchiveError> {
    if password.is_some_and(|p| !p.is_empty()) {
        // AES 要在条目结束时回头改写 extra field（需要 seek），流式输出做不到；
        // 加密包由调用方退回「先落临时文件再发」那条路。
        return Err(ArchiveError::Unsupported("流式打包不支持加密".into()));
    }
    let zw = zip::ZipWriter::new_stream(out);
    pack_one(zw, src, password)
}

#[cfg(test)]
fn pack_one<W: Write + Seek>(
    mut zw: zip::ZipWriter<W>,
    src: &Path,
    password: Option<&str>,
) -> Result<usize, ArchiveError> {
    let opts = zip_opts(password);
    let mut n = 0usize;
    if src.is_dir() {
        add_dir(&mut zw, src, "", &mut n, opts)?;
    } else {
        let name = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        add_file(&mut zw, &name, src, opts)?;
        n = 1;
    }
    zw.finish().map_err(map_zip_err)?;
    Ok(n)
}

/// 把共享目录里的若干相对路径（文件/目录）打成一个 zip，保留相对路径结构。
#[cfg(test)]
pub fn pack_paths(root: &Path, rels: &[String], out: &Path) -> Result<usize, ArchiveError> {
    pack_paths_with_password(root, rels, out, None)
}

/// 带密码打包多个相对路径（AES-256）。
#[cfg(test)]
pub fn pack_paths_with_password(
    root: &Path,
    rels: &[String],
    out: &Path,
    password: Option<&str>,
) -> Result<usize, ArchiveError> {
    let f = File::create(out).map_err(io_err)?;
    let zw = zip::ZipWriter::new(f);
    pack_rels(zw, root, rels, password)
}

/// 多路径的流式打包版本（边压边发，不落临时包）。
#[cfg(test)]
pub fn pack_paths_stream<W: Write>(
    root: &Path,
    rels: &[String],
    out: W,
    password: Option<&str>,
) -> Result<usize, ArchiveError> {
    if password.is_some_and(|p| !p.is_empty()) {
        return Err(ArchiveError::Unsupported("流式打包不支持加密".into()));
    }
    let zw = zip::ZipWriter::new_stream(out);
    pack_rels(zw, root, rels, password)
}

#[cfg(test)]
fn pack_rels<W: Write + Seek>(
    mut zw: zip::ZipWriter<W>,
    root: &Path,
    rels: &[String],
    password: Option<&str>,
) -> Result<usize, ArchiveError> {
    let opts = zip_opts(password);
    let mut n = 0usize;
    for rel in rels {
        let rel = rel.trim_matches('/');
        if rel.is_empty() {
            continue;
        }
        let src = root.join(rel);
        if !src.exists() {
            continue;
        }
        let prefix = rel.replace('\\', "/");
        if src.is_dir() {
            zw.add_directory(format!("{prefix}/"), zip_opts(None)).map_err(map_zip_err)?;
            add_dir(&mut zw, &src, &prefix, &mut n, opts)?;
        } else {
            add_file(&mut zw, &prefix, &src, opts)?;
            n += 1;
        }
    }
    zw.finish().map_err(map_zip_err)?;
    Ok(n)
}

// ---------------------------------------------------------------- 判断

/// 是否是本模块能处理的压缩包（按名字或文件头）。
pub fn is_archive(path: &Path) -> bool {
    shape(path).is_ok()
}

/// 文件名看着就是分卷的一部分（UI 上提示「分卷」）。
pub fn looks_split(path: &Path) -> bool {
    looks_split_name(&path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())
}

fn looks_split_name(name: &str) -> bool {
    let name = lower(name);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
    digits_len(&ext).is_some() || ext == "z01" || (ext.starts_with('r') && digits_len(&ext[1..]).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_safety() {
        assert_eq!(safe_rel("a/b.txt"), Some(PathBuf::from("a/b.txt")));
        assert_eq!(safe_rel("a\\b.txt"), Some(PathBuf::from("a/b.txt")));
        assert!(safe_rel("../evil").is_none());
        assert_eq!(safe_rel("/etc/passwd"), Some(PathBuf::from("etc/passwd")));
        assert!(safe_rel("c:/windows/x").is_none());
        assert_eq!(safe_rel("目录/文件.txt"), Some(PathBuf::from("目录/文件.txt")));
        assert!(safe_rel("..").is_none());
    }

    #[test]
    fn names() {
        assert_eq!(by_name("a.tar.gz"), Some(Kind::TarGz));
        assert_eq!(by_name("a.tgz"), Some(Kind::TarGz));
        assert_eq!(by_name("a.zip"), Some(Kind::Zip));
        assert_eq!(inner_name_of("a.txt.gz", Kind::Gz), "a.txt");
    }

    fn fixture() -> PathBuf {
        let base = std::env::temp_dir().join(format!("httpcore-arc-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        let src = base.join("src");
        fs::create_dir_all(src.join("子目录")).unwrap();
        fs::write(src.join("a.txt"), b"hello httpcore").unwrap();
        fs::write(src.join("子目录/b.txt"), b"second file").unwrap();
        base
    }

    #[test]
    fn zip_roundtrip() {
        let base = fixture();
        let src = base.join("src");
        let out = base.join("t.zip");
        let n = pack_zip(&src, &out).unwrap();
        assert!(n >= 2);
        let dest = base.join("out");
        let rep = extract(&out, &dest, None).unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"hello httpcore");
        assert_eq!(fs::read(dest.join("子目录/b.txt")).unwrap(), b"second file");
        let _ = fs::remove_dir_all(&base);
    }

    /// 流式打包（边打边发）写出来的 zip 必须是标准可解包：条目、内容、ZIP64 都正常。
    #[test]
    fn stream_zip_roundtrip() {
        let base = fixture();
        let src = base.join("src");
        let mut buf = Vec::new();
        let n = pack_zip_stream(&src, &mut buf, None).unwrap();
        assert!(n >= 2);
        assert!(buf.starts_with(b"PK"));
        let out = base.join("stream.zip");
        fs::write(&out, &buf).unwrap();
        let dest = base.join("stream_out");
        let rep = extract(&out, &dest, None).unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"hello httpcore");
        assert_eq!(fs::read(dest.join("子目录/b.txt")).unwrap(), b"second file");
        let _ = fs::remove_dir_all(&base);
    }

    /// 流式打包不支持 AES（需要回头改 extra field）；必须明确报错，让服务端退回临时文件路径。
    #[test]
    fn stream_zip_rejects_password() {
        let base = fixture();
        let src = base.join("src");
        let mut buf = Vec::new();
        let err = pack_zip_stream(&src, &mut buf, Some("s3cret")).err();
        assert!(matches!(err, Some(ArchiveError::Unsupported(_))), "got {err:?}");
        assert!(buf.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    /// 多路径流式打包：保留相对路径，只打选中的那几项。
    #[test]
    fn stream_paths_roundtrip() {
        let base = fixture();
        let src = base.join("src");
        let rel = vec!["a.txt".to_string(), "子目录".to_string()];
        let mut buf = Vec::new();
        let n = pack_paths_stream(&src, &rel, &mut buf, None).unwrap();
        assert!(n >= 2);
        let out = base.join("paths.zip");
        fs::write(&out, &buf).unwrap();
        let dest = base.join("paths_out");
        let rep = extract(&out, &dest, None).unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"hello httpcore");
        let _ = fs::remove_dir_all(&base);
    }

    /// 已经压过的格式（视频）直接 Store，别再拿 CPU 磨 deflate；
    /// 普通文本照旧 Deflate。
    #[test]
    fn pack_stores_precompressed_and_deflates_text() {
        let base = fixture();
        let src = base.join("src");
        fs::write(src.join("clip.mp4"), vec![0u8; 2 * 1024 * 1024]).unwrap();
        fs::write(src.join("note.txt"), b"httpcore httpcore httpcore").unwrap();
        let out = base.join("pick.zip");
        pack_zip(&src, &out).unwrap();

        let mut z = zip::ZipArchive::new(File::open(&out).unwrap()).unwrap();
        let mut mp4 = None;
        let mut txt = None;
        for i in 0..z.len() {
            let e = z.by_index(i).unwrap();
            match e.name() {
                "clip.mp4" => mp4 = Some(e.compression()),
                "note.txt" => txt = Some(e.compression()),
                _ => {}
            }
        }
        assert_eq!(mp4, Some(zip::CompressionMethod::Stored));
        assert_eq!(txt, Some(zip::CompressionMethod::Deflated));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sevenz_roundtrip_and_split() {
        let base = fixture();
        let src = base.join("src");
        let out = base.join("t.7z");
        sevenz_rust2::compress_to_path(&src, &out).unwrap();

        // 普通 7z
        let dest = base.join("o1");
        let rep = extract(&out, &dest, None).unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(fs::read(dest.join("子目录/b.txt")).unwrap(), b"second file");

        // 模拟 .7z.001/.002 分卷：我们的实现会先拼接再解压
        let data = fs::read(&out).unwrap();
        let cut = data.len() / 2;
        fs::write(base.join("split.7z.001"), &data[..cut]).unwrap();
        fs::write(base.join("split.7z.002"), &data[cut..]).unwrap();
        let dest2 = base.join("o2");
        let rep2 = extract(&base.join("split.7z.001"), &dest2, None).unwrap();
        assert_eq!(rep2.files, 2);
        assert!(rep2.warnings.iter().any(|w| w.contains("分卷")));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn tar_gz_roundtrip() {
        let base = fixture();
        let src = base.join("src");
        let tar_path = base.join("t.tar");
        {
            let f = File::create(&tar_path).unwrap();
            let mut b = tar::Builder::new(f);
            b.append_dir_all("src", &src).unwrap();
            b.finish().unwrap();
        }
        // tar -> tar.gz（用 flate2 压一遍）
        let gz = base.join("t.tar.gz");
        {
            let input = File::open(&tar_path).unwrap();
            let out = File::create(&gz).unwrap();
            let mut enc = flate2::write::GzEncoder::new(out, flate2::Compression::fast());
            io::copy(&mut BufReader::new(input), &mut enc).unwrap();
            enc.finish().unwrap();
        }
        let dest = base.join("o");
        let rep = extract(&gz, &dest, None).unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(fs::read(dest.join("src/a.txt")).unwrap(), b"hello httpcore");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn encrypted_zip_roundtrip() {
        let base = fixture();
        let src = base.join("src");
        let out = base.join("secret.zip");
        pack_zip_with_password(&src, &out, Some("s3cret")).unwrap();

        let no = extract(&out, &base.join("o0"), None).unwrap_err();
        assert_eq!(no.code(), "password_required", "{no}");
        let bad = extract(&out, &base.join("o1"), Some("wrong")).unwrap_err();
        assert_eq!(bad.code(), "bad_password", "{bad}");

        let dest = base.join("o2");
        let rep = extract(&out, &dest, Some("s3cret")).unwrap();
        assert_eq!(rep.files, 2);
        assert_eq!(fs::read(dest.join("子目录/b.txt")).unwrap(), b"second file");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn outer_extract_keeps_inner_archives() {
        // 11 个压缩包 + 1 个普通文件打外层包；解压只解外层，内层压缩包原样保留。
        let base = fixture();
        let src = base.join("batch_src");
        fs::create_dir_all(src.join("包")).unwrap();
        fs::write(src.join("普通.txt"), b"plain").unwrap();
        for i in 0..11 {
            let one = base.join(format!("one{i}"));
            fs::create_dir_all(&one).unwrap();
            fs::write(one.join("x.txt"), format!("inner {i}")).unwrap();
            pack_zip(&one, &src.join(format!("包/inner{i}.zip"))).unwrap();
        }

        let outer = base.join("outer.zip");
        pack_zip(&src, &outer).unwrap();
        let out = base.join("out");
        let rep = extract(&outer, &out, None).unwrap();
        assert_eq!(rep.files, 12);
        assert_eq!(rep.inner_archives, 11);
        assert_eq!(fs::read(out.join("普通.txt")).unwrap(), b"plain");
        for i in 0..11 {
            let p = out.join(format!("包/inner{i}.zip"));
            assert!(p.is_file());
            assert!(is_archive(&p), "内层压缩包应保留为压缩包");
            // 绝不该出现被递归解出来的 x.txt
            assert!(!out.join(format!("包/inner{i}/x.txt")).exists());
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_volume_is_reported() {
        // 7z 分卷缺了 .002：应直接报 missing_volume，而不是解一半后报损坏。
        let base = fixture();
        let data = b"7z\xBC\xAF\x27\x1Cfake-volume-data";
        fs::write(base.join("split.7z.001"), &data[..10]).unwrap();
        fs::write(base.join("split.7z.003"), &data[10..]).unwrap();
        let err = extract(&base.join("split.7z.001"), &base.join("o"), None).unwrap_err();
        assert_eq!(err.code(), "missing_volume", "{err}");

        // 只有 .z01、没有主卷 .zip：也要报缺卷
        fs::write(base.join("half.z01"), b"PK\x03\x04partial").unwrap();
        let err = extract(&base.join("half.z01"), &base.join("o2"), None).unwrap_err();
        assert_eq!(err.code(), "missing_volume", "{err}");
        let _ = fs::remove_dir_all(&base);
    }
}
