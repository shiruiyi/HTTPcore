//! 运行日志：落盘、崩溃记录与「设置页导出」。
//!
//! 设计目标：
//! - **完整**：`st.log(...)`、HTTP 请求、panic 崩溃都进同一份日志文件；
//! - **安静**：只在 `data/logs` 下写文件，不在界面上展示日志正文；
//! - **可控**：按天滚动、单文件超限再滚动，默认保留 14 天 / 最多 64 MiB；
//! - **可带走**：设置页一键导出 zip（日志 + 环境信息 + 配置摘要），方便排查 bug。
//!
//! 为什么不用 `tracing_appender`：不想为了一行文件写入多引一个依赖，
//! 这里用 `MakeWriter` 自己实现按天/按大小的滚动写入，失败也只影响日志，不影响主流程。

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// 日志保留天数。
const KEEP_DAYS: u64 = 14;
/// 整个日志目录的保留上限（超出先删最旧的）。
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// 单个日志文件的滚动阈值。
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// 崩溃记录单独一份，避免被普通日志的滚动/清理带走。
const CRASH_FILE: &str = "crash.log";

pub fn log_dir() -> PathBuf {
    crate::config::data_dir().join("logs")
}

/// 初始化日志：控制台 + 文件双写，并挂上 panic 钩子。
pub fn init() -> anyhow::Result<()> {
    let dir = log_dir();
    if let Err(e) = fs::create_dir_all(&dir) {
        // 文件日志起不来时至少保住控制台，别让程序因为日志目录权限直接退。
        eprintln!("[HTTPcore] 日志目录创建失败 {}: {e}", dir.display());
    } else {
        cleanup(&dir);
    }

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        // 默认 info；HTTPcore 自己的模块放开到 debug，第三方库的 debug 太吵不打开。
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,httpcore=debug"));
    let stdout_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_timer(LocalTimer)
        .with_thread_names(true);
    let file = DailyFile::new(dir.clone());
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(file)
        .with_timer(LocalTimer)
        .with_thread_names(true);

    tracing_subscriber::registry()
        .with(filter)
        .with(stdout_layer)
        .with(file_layer)
        .try_init()
        .map_err(|e| anyhow::anyhow!("日志订阅初始化失败: {e}"))?;

    install_panic_hook();
    tracing::info!(
        "运行日志已启用：{}（保留 {} 天 / 上限 {} MiB）",
        dir.display(),
        KEEP_DAYS,
        MAX_TOTAL_BYTES / 1024 / 1024
    );
    Ok(())
}

/// 本地时区时间戳（带毫秒），日志里的时间和界面上的消息时间保持一致。
struct LocalTimer;

impl FormatTime for LocalTimer {
    fn format_time(&self, w: &mut Writer<'_>) -> fmt::Result {
        let ms = crate::state::now_ms();
        write!(
            w,
            "{}.{:03}",
            crate::state::fmt_local(ms, true, true),
            ms.rem_euclid(1000)
        )
    }
}

// ---------------------------------------------------------------- 文件写入

#[derive(Clone)]
struct DailyFile {
    dir: PathBuf,
    cur: Arc<Mutex<Option<OpenFile>>>,
}

struct OpenFile {
    day: String,
    file: File,
    bytes: u64,
}

impl DailyFile {
    fn new(dir: PathBuf) -> Self {
        Self { dir, cur: Arc::new(Mutex::new(None)) }
    }

    fn write_line(&self, line: &[u8]) {
        let mut guard = self.cur.lock().unwrap_or_else(|e| e.into_inner());
        // 目录被删/盘被拔：重新 create 一次，失败就静默丢弃这条日志。
        if let Err(e) = fs::create_dir_all(&self.dir) {
            let _ = e;
            return;
        }
        let today = day_key();
        let action = match guard.as_ref() {
            None => Some(None),
            // 跨天：旧的一整天日志原样保留，直接开新文件。
            Some(f) if f.day != today => Some(None),
            // 同一天但超过单文件上限：先把当前文件改名存档，再开一个同名新文件。
            Some(f) if f.bytes >= MAX_FILE_BYTES => Some(Some(f.day.clone())),
            Some(_) => None,
        };
        if let Some(archive_day) = action {
            if let Some(old) = guard.take() {
                drop(old);
            }
            if let Some(day) = archive_day {
                archive_current(&self.dir, &day);
                // 长时间不重启时也要把总占用压回上限（只会在滚动时触发，开销可忽略）。
                cleanup(&self.dir);
            }
            match open_day(&self.dir, &today) {
                Ok(f) => *guard = Some(f),
                Err(_) => return,
            }
        }
        if let Some(f) = guard.as_mut() {
            if f.file.write_all(line).is_ok() {
                let _ = f.file.flush();
                f.bytes += line.len() as u64;
            }
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for DailyFile {
    type Writer = LineWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        LineWriter { sink: self, buf: Vec::with_capacity(256) }
    }
}

/// 一条 tracing 事件可能分多次 `write`；先攒在内存里，Drop 时整行落盘，
/// 避免文件大小刚好卡在阈值时把一行日志切成两半。
struct LineWriter<'a> {
    sink: &'a DailyFile,
    buf: Vec<u8>,
}

impl Write for LineWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for LineWriter<'_> {
    fn drop(&mut self) {
        if !self.buf.is_empty() {
            self.sink.write_line(&self.buf);
        }
    }
}

fn day_key() -> String {
    let stamp = crate::state::fmt_local(crate::state::now_ms(), true, true);
    stamp.chars().take(10).collect::<String>().replace('-', "")
}

fn open_day(dir: &Path, day: &str) -> io::Result<OpenFile> {
    let path = dir.join(format!("httpcore-{day}.log"));
    let file = OpenOptions::new().create(true).append(true).open(&path)?;
    let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(OpenFile { day: day.to_string(), file, bytes })
}

/// 当前日志超过单文件上限：把它改成带时间后缀的档案，主文件重新开一个。
fn archive_current(dir: &Path, day: &str) {
    let cur = dir.join(format!("httpcore-{day}.log"));
    if !cur.exists() {
        return;
    }
    let hm = crate::state::fmt_local(crate::state::now_ms(), false, true)
        .replace(':', "")
        .replace(' ', "");
    for i in 0.. {
        let suffix = if i == 0 { String::new() } else { format!("-{i}") };
        let target = dir.join(format!("httpcore-{day}-{hm}{suffix}.log"));
        if target.exists() {
            continue;
        }
        let _ = fs::rename(&cur, target);
        break;
    }
}

// ---------------------------------------------------------------- 清理

fn cleanup(dir: &Path) {
    let mut files = collect_files(dir);
    let now = SystemTime::now();
    let mut total = 0u64;
    for f in &files {
        total += f.1;
        let expired = now
            .duration_since(f.2)
            .map(|d| d > Duration::from_secs(KEEP_DAYS * 24 * 3600))
            .unwrap_or(false);
        if expired {
            let _ = fs::remove_file(&f.0);
            total = total.saturating_sub(f.1);
        }
    }
    files.retain(|f| f.0.exists());
    if total <= MAX_TOTAL_BYTES {
        return;
    }
    files.sort_by_key(|f| f.2);
    for (path, len, _) in files {
        if total <= MAX_TOTAL_BYTES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

/// 目录里的日志文件：(路径, 字节, 修改时间)，按名字升序。
fn collect_files(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|x| x.to_str()) != Some("log") {
            continue;
        }
        let meta = e.metadata().ok();
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = meta
            .and_then(|m| m.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        out.push((path, len, mtime));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

// ---------------------------------------------------------------- 崩溃

fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let mut msg = String::from("程序崩溃（panic）\n");
        if let Some(loc) = info.location() {
            msg.push_str(&format!("位置: {}:{}:{}\n", loc.file(), loc.line(), loc.column()));
        }
        let payload = info.payload();
        let text = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "（无法读取 panic 信息）".to_string());
        msg.push_str(&format!("原因: {text}\n"));
        // force_capture 不依赖 RUST_BACKTRACE，发布版也能带调用栈。
        let bt = std::backtrace::Backtrace::force_capture();
        msg.push_str(&format!("调用栈:\n{bt}\n"));

        let line = format!(
            "{} [PANIC] {}\n",
            crate::state::fmt_local(crate::state::now_ms(), true, true),
            msg
        );
        // 直接写 crash.log：此时可能正崩在日志写入路径上，不能再依赖 tracing 的锁。
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_dir().join(CRASH_FILE))
        {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
        // 控制台也打一份（发布版没有控制台时只是写失败，不影响主流程）。
        eprint!("{line}");
        default(info);
    }));
}

// ---------------------------------------------------------------- 导出

/// 保存对话框里的默认文件名。
pub fn default_export_name() -> String {
    let stamp = crate::state::fmt_local(crate::state::now_ms(), true, true)
        .replace(['-', ':', ' '], "");
    format!("HTTPcore-logs-{stamp}.zip")
}

/// 保存对话框的初始目录：优先「下载」，没有就放程序目录。
pub fn default_export_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let dl = PathBuf::from(home).join("Downloads");
        if dl.is_dir() {
            return dl;
        }
    }
    crate::config::app_dir()
}

/// 把日志 + 环境信息打成一个 zip。
///
/// 只包含日志和诊断信息：不导出配对令牌、内网穿透 token，配对码也会打码。
pub fn export(st: &crate::state::AppState, dest: &Path) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let result = write_zip(st, dest);
    if result.is_err() {
        // 别留半截 zip：用户拿到坏包会更迷惑。
        let _ = fs::remove_file(dest);
    }
    result
}

fn write_zip(st: &crate::state::AppState, dest: &Path) -> anyhow::Result<()> {
    use anyhow::Context as _;

    let file = File::create(dest).context("创建导出文件失败")?;
    let mut zw = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    zw.start_file("README.txt", opts).context("写入 README 失败")?;
    zw.write_all(export_readme().as_bytes()).context("写入 README 失败")?;

    zw.start_file("system-info.txt", opts)
        .context("写入环境信息失败")?;
    zw.write_all(system_info(st).as_bytes())
        .context("写入环境信息失败")?;

    let logs = collect_files(&log_dir());
    for (path, _, _) in logs {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Ok(data) = fs::read(&path) else {
            continue;
        };
        zw.start_file(format!("logs/{name}"), opts)
            .context("写入日志文件失败")?;
        zw.write_all(&data).context("写入日志文件失败")?;
    }
    zw.finish().context("完成压缩包失败")?;
    Ok(())
}

fn export_readme() -> String {
    format!(
        "HTTPcore v{} 运行日志\n\
         ============================================================\n\
         这个 zip 由设置页「导出运行日志」生成，仅包含本机的运行日志和诊断信息，\n\
         不会自动上传到任何服务器。\n\n\
         内容说明：\n\
         - logs/httpcore-*.log  按天滚动的完整运行日志（含 HTTP 请求、配对、传输、错误）\n\
         - logs/crash.log       程序崩溃记录（如果有）\n\
         - system-info.txt      系统/程序/配置摘要（令牌与配对码已打码）\n\n\
         排查问题时把整个 zip 发给开发者即可。\n\
         日志目录：{}\n\
         导出时间：{}\n",
        env!("CARGO_PKG_VERSION"),
        log_dir().display(),
        crate::state::fmt_local(crate::state::now_ms(), true, true)
    )
}

fn system_info(st: &crate::state::AppState) -> String {
    let cfg = st.cfg();
    let mut redacted = cfg.clone();
    // 令牌和配对码属于短期凭据，导出时一律打码。
    if !redacted.tunnel.frp.token.is_empty() {
        redacted.tunnel.frp.token = "***".to_string();
    }
    // 有些服务商（LoCyanFrp 等）把用户令牌放在 user 里，导出时同样要打码。
    if !redacted.tunnel.frp.user.is_empty() {
        redacted.tunnel.frp.user = "***".to_string();
    }
    // STCP/XTCP 的访问密码也是凭据：每条 frp 连接各有一份。
    for t in &mut redacted.tunnel.frp.tunnels {
        if !t.secret_key.is_empty() {
            t.secret_key = "***".to_string();
        }
    }
    if !redacted.tunnel.direct.ddns.token.is_empty() {
        redacted.tunnel.direct.ddns.token = "***".to_string();
    }
    // 远程密钥等同于「异地配对通行证」，绝不能跟着日志离开本机。
    redacted.security.remote_key = "***".to_string();
    redacted.pair_code = "***".to_string();
    // 界面密码只导出加盐哈希也等于给了离线爆破材料，一律抹掉。
    redacted.ui_lock.salt = "***".to_string();
    redacted.ui_lock.hash = "***".to_string();
    // 邮箱/DDNS 用户名/额外参数里也可能塞着凭据：一起打码。
    redacted.cert.acme_email = "***".to_string();
    redacted.tunnel.direct.ddns.username = "***".to_string();
    redacted.tunnel.frp.extra_args = "***".to_string();
    for t in &mut redacted.tunnel.frp.tunnels {
        if !t.allow_users.is_empty() {
            t.allow_users = t
                .allow_users
                .split(',')
                .map(|_| "***")
                .collect::<Vec<_>>()
                .join(",");
        }
    }
    
    let up = st.up.load(std::sync::atomic::Ordering::SeqCst);
    let logs = collect_files(&log_dir());
    let log_total: u64 = logs.iter().map(|f| f.1).sum();
    // 兜底：即便某个敏感字段忘了手动打码，导出前也过一遍加密（DPAPI 用户绑定），
    // 拿到 zip 的人在别的机器上解不开。
    let cfg_json = serde_json::to_value(&redacted)
        .map(|mut v| {
            crate::secret::encrypt_json(&mut v);
            v
        })
        .map(|v| serde_json::to_string_pretty(&v).unwrap_or_default())
        .unwrap_or_else(|e| format!("序列化失败: {e}"));

    format!(
        "HTTPcore 运行环境\n\
         ============================================================\n\
         程序版本    : {}\n\
         协议版本    : {}\n\
         操作系统    : {} {}\n\
         可执行文件  : {}\n\
         运行目录    : {}\n\
         数据目录    : {}\n\
         日志目录    : {}\n\
         日志文件    : {} 个 / {} 字节\n\
         HTTPS 服务  : {}\n\
         局域网 IP   : {}\n\
         端口        : {}\n\
         共享目录    : {}（{}）\n\
         已运行      : {} 秒\n\
         消息条数    : {}\n\
         设备台数    : {}\n\
         日志保留    : {} 天，目录上限 {} MiB\n\
         导出时间    : {}\n\n\
         ---- 配置摘要（令牌/配对码已打码）----\n{}\n",
        env!("CARGO_PKG_VERSION"),
        crate::net::PROTO,
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|e| format!("读取失败: {e}")),
        crate::config::app_dir().display(),
        crate::config::data_dir().display(),
        log_dir().display(),
        logs.len(),
        log_total,
        if up { "已监听" } else { "未就绪/绑定失败" },
        crate::config::lan_ip(),
        cfg.port,
        cfg.share_root,
        if Path::new(&cfg.share_root).is_dir() { "目录正常" } else { "目录不存在" },
        st.started.elapsed().as_secs(),
        st.messages().len(),
        st.devices().len(),
        KEEP_DAYS,
        MAX_TOTAL_BYTES / 1024 / 1024,
        crate::state::fmt_local(crate::state::now_ms(), true, true),
        cfg_json,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    /// HTTPCORE_HOME 是进程级环境变量；导出测试改它时别和别的测试并行。
    static ENV_LOCK: StdMutex<()> = StdMutex::new(());

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "hc_log_{tag}_{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn writes_lines_to_daily_file() {
        let dir = temp_dir("write");
        let sink = DailyFile::new(dir.clone());
        sink.write_line(b"hello\n");
        sink.write_line(b"world\n");
        let path = dir.join(format!("httpcore-{}.log", day_key()));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("hello"));
        assert!(text.contains("world"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn archives_oversized_file_without_losing_content() {
        let dir = temp_dir("archive");
        let day = "20260101";
        let cur = dir.join(format!("httpcore-{day}.log"));
        fs::write(&cur, b"old-data").unwrap();
        archive_current(&dir, day);
        assert!(!cur.exists(), "滚动后主文件应被改名为档案");
        let archived = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with(&format!("httpcore-{day}-")) && n.ends_with(".log"))
                    .unwrap_or(false)
            })
            .expect("应存在带时间后缀的档案日志");
        assert_eq!(fs::read(&archived).unwrap(), b"old-data");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_zip_contains_logs_and_system_info() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = temp_dir("export");
        let old_home = std::env::var_os("HTTPCORE_HOME");
        std::env::set_var("HTTPCORE_HOME", &base);

        fs::create_dir_all(log_dir()).unwrap();
        fs::write(log_dir().join("httpcore-20260101.log"), b"line-1\n").unwrap();

        let mut cfg = crate::config::Config::default();
        cfg.share_root = base.join("share").to_string_lossy().to_string();
        cfg.tunnel.frp.token = "secret-token".to_string();
        cfg.tunnel.frp.user = "secret-user-token".to_string();
        cfg.tunnel.frp.tunnels[0].secret_key = "secret-stcp-key".to_string();
        cfg.tunnel.direct.ddns.token = "secret-ddns".to_string();
        cfg.security.remote_key = "secret-remote-key".to_string();
        fs::create_dir_all(&cfg.share_root).unwrap();
        let st = crate::state::AppState::open(cfg, &base.join("test.db")).unwrap();

        let dest = base.join("logs-export.zip");
        export(&st, &dest).unwrap();
        let zip_file = File::open(&dest).unwrap();
        let mut archive = zip::ZipArchive::new(zip_file).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert!(names.iter().any(|n| n == "logs/httpcore-20260101.log"));
        assert!(names.iter().any(|n| n == "system-info.txt"));
        assert!(names.iter().any(|n| n == "README.txt"));

        let mut info = String::new();
        {
            use std::io::Read as _;
            archive
                .by_name("system-info.txt")
                .unwrap()
                .read_to_string(&mut info)
                .unwrap();
        }
        assert!(info.contains("HTTPcore 运行环境"));
        assert!(!info.contains("secret-token"), "导出配置必须打码 token");
        assert!(!info.contains("secret-user-token"), "导出配置必须打码 frp user 里的用户令牌");
        assert!(!info.contains("secret-stcp-key"), "导出配置必须打码 STCP/XTCP 访问密码");
        assert!(!info.contains("secret-ddns"), "导出配置必须打码 DDNS token");
        assert!(!info.contains("secret-remote-key"), "导出配置必须打码远程访问密钥");

        match old_home {
            Some(v) => std::env::set_var("HTTPCORE_HOME", v),
            None => std::env::remove_var("HTTPCORE_HOME"),
        }
        let _ = fs::remove_dir_all(&base);
    }
}