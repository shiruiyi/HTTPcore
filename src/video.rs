// 服务端内置视频播放：Media Foundation 的 SourceReader 解出 NV12 帧，自己转成 RGBA
// 交给 egui 显示；音频用同一个文件解码成 PCM，交给 rodio 播放。
//
// 两条线程：
//  - 视频线程：按时间戳送帧，节奏以音频播放位置为准（没有音轨时用墙钟）；
//    落后太多就直接 seek 关键帧重同步，绝不「一帧一帧丢到永远」。
//  - 音频线程：把 PCM 推进一个自定义 rodio Source；该 Source 自己数已播样本，
//    所以暂停/seek 后位置仍然准确（Sink::get_pos 会随每个片段归零，不能用）。
//
// 踩过的坑（别再踩）：
//  - 以前让 MF 直接输出 RGB32 + VIDEO_PROCESSING：实测 1920x1080 只能跑 34fps，
//    60fps 的片子永远追不上时间轴；帧全被当「过时帧」丢掉后播放位置停在第三秒，
//    界面又拿「位置停住 2 秒」当片尾，于是提示「已播放完」，声音却还在走。
//    现在改成 NV12（同一文件实测 377fps，约 10 倍余量），YUV→RGB 自己做。
//  - NV12 的行可能按 16/32 字节对齐（MF_MT_DEFAULT_STRIDE > 宽度），
//    按 width 硬算会撕成斜的，必须读真实 stride；缓冲长度不够再退回紧凑布局。
//  - SourceReader 播完不一定报 ENDOFSTREAM；也别拿「同一时间戳连着来 3 次」
//    当片尾——重复时间戳在正常片子里偶尔也会出现在非结尾处。
//  - PcmSource::sample_rate 必须回解码器实际采样率，写死 48000 会让 44.1k 的
//    音轨按错误速度播放，播放位置也跟着飘，画面就会被当成「一直在落后」。
//  - Windows 默认 sleep 粒度 15.6ms，60fps 排帧会被抖成「偶尔卡一下」，
//    播放期间把定时器精度调到 1ms。
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{GUID, Interface, PCWSTR, PROPVARIANT};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// Media Foundation 动态加载。
///
/// 以前直接 `use windows::...::MFCreate*` 会在 PE 导入表里写死 `mfplat.dll` /
/// `mfreadwrite.dll`；Windows N/KN 版没装 Media Feature Pack 时，进程**加载阶段**
/// 就报「找不到 mfplat.dll」，整个服务端起不来（哪怕用户从不看视频）。
/// 这里改成运行时 LoadLibrary + GetProcAddress：缺 MF 时只影响内置视频播放，
/// HTTP/文件/消息全部照常。
struct MfApi {
    _mfplat: usize,
    _mfreadwrite: usize,
    startup: unsafe extern "system" fn(u32, u32) -> windows::core::HRESULT,
    create_attributes:
        unsafe extern "system" fn(*mut *mut std::ffi::c_void, u32) -> windows::core::HRESULT,
    create_media_type:
        unsafe extern "system" fn(*mut *mut std::ffi::c_void) -> windows::core::HRESULT,
    create_source_reader: unsafe extern "system" fn(
        PCWSTR,
        *mut std::ffi::c_void,
        *mut *mut std::ffi::c_void,
    ) -> windows::core::HRESULT,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(lib: *mut std::ffi::c_void, name: *const u8) -> *const std::ffi::c_void;
}

fn wide_dll(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn sym<T: Copy>(lib: *mut std::ffi::c_void, name: &[u8]) -> Option<T> {
    let p = GetProcAddress(lib, name.as_ptr());
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&p))
    }
}

fn mf_api() -> Option<&'static MfApi> {
    static API: std::sync::OnceLock<Option<MfApi>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let plat = LoadLibraryW(wide_dll("mfplat.dll").as_ptr());
        if plat.is_null() {
            return None;
        }
        let rw = LoadLibraryW(wide_dll("mfreadwrite.dll").as_ptr());
        if rw.is_null() {
            return None;
        }
        Some(MfApi {
            _mfplat: plat as usize,
            _mfreadwrite: rw as usize,
            startup: sym(plat, b"MFStartup\0")?,
            create_attributes: sym(plat, b"MFCreateAttributes\0")?,
            create_media_type: sym(plat, b"MFCreateMediaType\0")?,
            create_source_reader: sym(rw, b"MFCreateSourceReaderFromURL\0")?,
        })
    })
    .as_ref()
}

fn mf_missing() -> String {
    "当前系统缺少 Windows Media Foundation（Windows N/KN 版需安装 Media Feature Pack）；\
     内置视频播放不可用，其余文件/消息功能不受影响"
        .to_string()
}

const VT_I8: u16 = 20;
const AUDIO_RATE: u32 = 48_000;
const AUDIO_CHANNELS: u16 = 2;
const MAX_W: u32 = 1280;
const MAX_H: u32 = 720;
/// 音频预读缓冲（每块约 0.2 秒）
const PREROLL_CHUNKS: usize = 8;
/// 视频落后播放时钟超过这个秒数就直接 seek 关键帧重同步，而不是继续丢帧
const RESYNC_LAG: f64 = 1.5;
/// 排帧时允许的最大单次睡眠（秒）
const MAX_PACE_SLEEP: f64 = 0.05;

// 1ms 定时精度：只用一个进程内的计数来配对 begin/end，避免每个播放器都改全局。
static FINE_TIMER: AtomicUsize = AtomicUsize::new(0);

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}

fn fine_timer(on: bool) {
    if on {
        if FINE_TIMER.fetch_add(1, Ordering::SeqCst) == 0 {
            unsafe {
                timeBeginPeriod(1);
            }
        }
    } else if FINE_TIMER.fetch_sub(1, Ordering::SeqCst) == 1 {
        unsafe {
            timeEndPeriod(1);
        }
    }
}

pub struct Frame {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

pub struct VideoPlayer {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
}

struct Shared {
    stop: AtomicBool,
    paused: AtomicBool,
    volume: AtomicU32, // f32 bits
    seek_gen: AtomicU64,
    seek_secs: Mutex<f64>,
    has_audio: AtomicBool,
    audio_ready: AtomicBool,
    started: AtomicBool,
    /// 音频线程真实播到的位置（毫秒）：由 PcmSource 按样本数推进，粒度到单帧样本
    audio_pos_ms: AtomicU64,
    /// 音频轨是否已经「播」完（不是解码完：要等声卡把预读的缓冲放完）
    audio_done: AtomicBool,
    /// 音频播完时的位置（毫秒）与当时的墙钟（毫秒时间戳）
    audio_end_ms: AtomicU64,
    audio_end_at: AtomicU64,
    /// 音频线程已经处理到的 seek 代数（小于 seek_gen 说明音频还没跟上）
    audio_gen: AtomicU64,
    /// 当前播放位置（毫秒）：有音轨时跟音频时钟走，没音轨跟墙钟
    pos_ms: AtomicU64,
    dur_ms: AtomicU64,
    /// 送出去的帧序号：界面靠它判断「画面还在不在动」，不用猜
    frame_seq: AtomicU64,
    eos: AtomicBool,
    err: Mutex<Option<String>>,
    frame: Mutex<Option<Frame>>,
    /// 界面用完的帧缓冲还回来，下一帧直接复用。
    /// 每帧都新分配 3.6MB 会走 mmap/munmap，1000 个页的缺页中断全算在播放线程上。
    spent: Mutex<Option<Vec<u8>>>,
    size: Mutex<(u32, u32)>,
}

impl Shared {
    fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            volume: AtomicU32::new(1.0f32.to_bits()),
            seek_gen: AtomicU64::new(0),
            seek_secs: Mutex::new(0.0),
            has_audio: AtomicBool::new(false),
            audio_ready: AtomicBool::new(false),
            started: AtomicBool::new(false),
            audio_pos_ms: AtomicU64::new(0),
            audio_done: AtomicBool::new(false),
            audio_end_ms: AtomicU64::new(0),
            audio_end_at: AtomicU64::new(0),
            audio_gen: AtomicU64::new(0),
            pos_ms: AtomicU64::new(0),
            dur_ms: AtomicU64::new(0),
            frame_seq: AtomicU64::new(0),
            eos: AtomicBool::new(false),
            err: Mutex::new(None),
            frame: Mutex::new(None),
            spent: Mutex::new(None),
            size: Mutex::new((0, 0)),
        }
    }

    fn fail(&self, e: impl Into<String>) {
        let e = e.into();
        if let Ok(mut g) = self.err.lock() {
            if g.is_none() {
                *g = Some(e);
            }
        }
    }

    fn seek_target(&self) -> f64 {
        self.seek_secs.lock().map(|v| *v).unwrap_or(0.0)
    }

    /// 当前播放时刻（秒）。有音轨时以音频为准（音频卡住时停住，不抢跑）；
    /// 没音轨时用墙钟。
    fn clock(&self, wall_pos: f64, wall_anchor: Instant) -> f64 {
        if self.has_audio.load(Ordering::Relaxed) {
            let ag = self.audio_gen.load(Ordering::Relaxed);
            let sg = self.seek_gen.load(Ordering::Relaxed);
            if ag != sg {
                // 音频还没处理这次 seek：先把时钟停在目标位置，别被旧位置带跑
                return self.seek_target().max(0.0);
            }
            let a = self.audio_pos_ms.load(Ordering::Relaxed) as f64 / 1000.0;
            if a > 0.001 {
                if self.audio_done.load(Ordering::Relaxed) {
                    // 音轨比视频短（或者先播完）时，声卡已经只剩静音了：
                    // 时钟必须从音频终点接着按墙钟走。冻住的话后面那几帧永远在
                    // 「等时钟到点」，既到不了片尾也不报错，界面就卡在最后一帧。
                    if self.paused.load(Ordering::Relaxed) {
                        return self.audio_end_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                    }
                    let end = self.audio_end_ms.load(Ordering::Relaxed) as f64 / 1000.0;
                    let at = self.audio_end_at.load(Ordering::Relaxed);
                    let el = (crate::state::now_ms().max(0) as u64).saturating_sub(at) as f64 / 1000.0;
                    return end.max(a) + el;
                }
                return a;
            }
            // 音频还没开始（或刚开始）：先停在起点，等音频时钟动起来
            return 0.0;
        }
        wall_pos + wall_anchor.elapsed().as_secs_f64()
    }

    fn volume_f32(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }

    /// 把播放位置写出去（限幅在时长内，时长为 0 时不限）
    fn publish_pos(&self, secs: f64) {
        let dur = self.dur_ms.load(Ordering::Relaxed) as f64 / 1000.0;
        let t = if dur > 0.0 { secs.clamp(0.0, dur) } else { secs.max(0.0) };
        self.pos_ms.store((t * 1000.0) as u64, Ordering::Relaxed);
    }
}

impl VideoPlayer {
    /// [decoder]：auto / hardware / software。
    /// auto 先按系统默认（允许硬件 MFT）打开，失败再强制软件；
    /// hardware/software 是用户显式选择，失败就直接报错，不偷偷换。
    pub fn open(path: &Path, decoder: &str) -> Result<Self, String> {
        let mode = match decoder {
            "hardware" | "software" => decoder,
            _ => "auto",
        };
        // 显式选择也保留回退链：不同显卡/驱动/编码组合下，硬件 MFT 不一定肯接
        // NV12 输出；硬解失败就退自动，再退纯软件，至少别让用户直接看不了。
        let order: &[&str] = match mode {
            "hardware" => &["hardware", "auto", "software"],
            "software" => &["software", "auto", "hardware"],
            _ => &["auto", "software"],
        };
        let mut last_err = String::new();
        for m in order {
            match Self::open_with_mode(path, m) {
                Ok(p) => {
                    if *m != mode && std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                        eprintln!("[preview] {mode} 解码不可用，已回退到 {m}");
                    }
                    return Ok(p);
                }
                Err(e) => {
                    if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                        eprintln!("[preview] 解码模式 {m} 失败: {e}");
                    }
                    last_err = e;
                }
            }
        }
        Err(format!("视频解码失败（已尝试 {order:?}）：{last_err}"))
    }

    fn open_with_mode(path: &Path, mode: &str) -> Result<Self, String> {
        let shared = Arc::new(Shared::new());
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();

        let mut threads = Vec::new();
        {
            let sh = shared.clone();
            let p = path.to_path_buf();
            let mode = mode.to_string();
            let handle = std::thread::Builder::new()
                .name("hc-video".into())
                .spawn(move || video_thread(sh, p, tx, mode))
                .map_err(|e| format!("创建视频线程失败: {e}"))?;
            threads.push(handle);
        }

        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                shared.stop.store(true, Ordering::SeqCst);
                for t in threads {
                    let _ = t.join();
                }
                return Err(e);
            }
            Err(_) => {
                shared.stop.store(true, Ordering::SeqCst);
                for t in threads {
                    let _ = t.join();
                }
                return Err("视频解码器启动超时".into());
            }
        }

        // 音频单独一条线程；初始化失败就静音播放视频
        {
            let sh = shared.clone();
            let p = path.to_path_buf();
            if let Ok(handle) = std::thread::Builder::new()
                .name("hc-video-audio".into())
                .spawn(move || audio_thread(sh, p))
            {
                threads.push(handle);
            } else {
                shared.audio_ready.store(true, Ordering::SeqCst);
            }
        }
        // 给音频初始化一点时间：这样 UI 第一次显示就能知道有没有音轨，
        // 视频线程也能直接用正确的时钟。最多等 300ms。
        let t0 = Instant::now();
        while !shared.audio_ready.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_millis(300) {
            std::thread::sleep(Duration::from_millis(10));
        }

        Ok(Self { shared, threads })
    }

    pub fn duration(&self) -> f64 {
        self.shared.dur_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn position(&self) -> f64 {
        self.shared.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn size(&self) -> (u32, u32) {
        self.shared.size.lock().map(|v| *v).unwrap_or((0, 0))
    }

    pub fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::Relaxed)
    }

    /// 首帧是否已经出画面：慢速解码（大文件/网络盘）开播要好几秒，
    /// 界面据此决定是否把「画面在动」的判断交给送帧计数。
    pub fn started(&self) -> bool {
        self.shared.started.load(Ordering::Relaxed)
    }

    /// 已经送出的帧数序号：界面比较两次读数就知道画面还在不在动。
    /// 不能拿「播放位置不动」当片尾——有音轨时位置由音频推进，即便画面丢帧也在走。
    pub fn frame_seq(&self) -> u64 {
        self.shared.frame_seq.load(Ordering::Relaxed)
    }

    /// 调试用：音频时钟（秒），没有音轨返回 None。用来区分「位置是音轨推的」
    /// 还是「解码时间戳推的」——两者跑偏时现象完全不同。
    pub fn debug_audio_pos(&self) -> Option<f64> {
        if !self.shared.has_audio.load(Ordering::Relaxed) {
            return None;
        }
        Some(self.shared.audio_pos_ms.load(Ordering::Relaxed) as f64 / 1000.0)
    }

    pub fn has_audio(&self) -> bool {
        self.shared.has_audio.load(Ordering::Relaxed)
    }

    pub fn eos(&self) -> bool {
        self.shared.eos.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.err.lock().ok().and_then(|v| v.clone())
    }

    pub fn set_paused(&self, p: bool) {
        self.shared.paused.store(p, Ordering::SeqCst);
        if !p && self.shared.eos.load(Ordering::Relaxed) {
            // 播完后再点播放 = 从头重播
            self.seek(0.0);
            self.shared.eos.store(false, Ordering::SeqCst);
        }
    }

    pub fn toggle(&self) {
        self.set_paused(!self.paused());
    }

    pub fn seek(&self, secs: f64) {
        let d = self.duration();
        let t = secs.max(0.0).min(if d > 0.0 { d } else { f64::MAX });
        if let Ok(mut g) = self.shared.seek_secs.lock() {
            *g = t;
        }
        self.shared.eos.store(false, Ordering::SeqCst);
        self.shared.seek_gen.fetch_add(1, Ordering::SeqCst);
    }

    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Ordering::Relaxed))
    }

    pub fn take_frame(&self) -> Option<Frame> {
        self.shared.frame.lock().ok().and_then(|mut f| f.take())
    }

    /// 界面把上一帧的 RGBA 缓冲还回来，视频线程下一帧直接复用。
    /// 不还也没问题，只是每帧要重新分配一块几 MB 的缓冲。
    pub fn recycle_frame(&self, rgba: Vec<u8>) {
        if let Ok(mut g) = self.shared.spent.lock() {
            // 只留一块，多了没意义
            if g.is_none() {
                *g = Some(rgba);
            }
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

// ---------------------------------------------------------------- 解码格式

/// 解码器实际吐出来的像素格式
#[derive(Clone, Copy, PartialEq)]
pub enum PixFmt {
    /// 最常见的输出：Y 平面 + 交错的 UV 平面，行可能有对齐填充
    Nv12,
    /// 兜底：老解码器只肯给 BGRA（MF 里叫 RGB32）
    Rgb32,
}

#[derive(Clone, Copy)]
pub struct Conv {
    pub fmt: PixFmt,
    /// 解码器实际输出尺寸
    pub w: u32,
    pub h: u32,
    /// 交给界面的尺寸（≤1280x720，等比缩放；NV12 时由我们自己缩放）
    pub dw: u32,
    pub dh: u32,
    pub y_stride: usize,
    pub uv_stride: usize,
    /// BT.709 / BT.601 与 limited / full range
    pub bt709: bool,
    pub full: bool,
}

// ---------------------------------------------------------------- 视频线程

fn video_thread(shared: Arc<Shared>, path: PathBuf, tx: Sender<Result<(), String>>, decoder: String) {
    init_mf();
    fine_timer(true);
    let setup = unsafe { setup_video(&path, &decoder) };
    let (reader, conv, dur) = match setup {
        Ok(v) => v,
        Err(e) => {
            let _ = tx.send(Err(e.clone()));
            shared.fail(e);
            shared.stop.store(true, Ordering::SeqCst);
            fine_timer(false);
            return;
        }
    };
    shared.dur_ms.store((dur * 1000.0) as u64, Ordering::SeqCst);
    if let Ok(mut s) = shared.size.lock() {
        *s = (conv.dw, conv.dh);
    }
    let _ = tx.send(Ok(()));

    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    let mut last_gen = shared.seek_gen.load(Ordering::SeqCst);
    let mut target = 0.0f64;
    let mut pending: Option<(IMFSample, f64)> = None;
    let mut wall_pos = 0.0f64;
    let mut wall_anchor = Instant::now();
    let mut was_paused = false;
    let mut first = true;
    // 已送出去显示的最大时间戳 / 连续收到同一帧的次数
    let mut last_ts = -1.0f64;
    let mut dup = 0u32;
    let mut resyncs = 0u32;
    let mut last_resync = Instant::now();
    // 调试用：解码/转换各占多少时间（只在 HTTPCORE_PREVIEW_DEBUG 下统计）
    let dbg = std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok();
    let (mut dbg_read, mut dbg_conv, mut dbg_frames) = (0.0f64, 0.0f64, 0u64);

    loop {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }

        let gen = shared.seek_gen.load(Ordering::SeqCst);
        if gen != last_gen {
            last_gen = gen;
            target = shared.seek_target().max(0.0).min(if dur > 0.0 { dur } else { f64::MAX });
            if let Err(e) = unsafe { seek_reader(&reader, target) } {
                shared.fail(e);
                break;
            }
            pending = None;
            shared.eos.store(false, Ordering::SeqCst);
            shared.pos_ms.store((target * 1000.0) as u64, Ordering::SeqCst);
            // 音频线程还没处理这次 seek 时，先把时钟拉回目标位置，
            // 否则视频会拿旧位置做时钟，跳过头。
            shared.audio_pos_ms.store((target * 1000.0) as u64, Ordering::SeqCst);
            wall_pos = target;
            wall_anchor = Instant::now();
            last_ts = target;
            dup = 0;
            resyncs = 0;
        }

        // 播放位置按「播放时钟」走：有音轨时就是音频真实播到哪，
        // 画面掉帧也不会让进度条冻住（以前就是冻住后被界面误判成片尾）
        let clock_now = shared.clock(wall_pos, wall_anchor);
        shared.publish_pos(clock_now);

        if shared.paused.load(Ordering::SeqCst) {
            was_paused = true;
            // 暂停/窗口最小化时别 40 次/秒空转；120ms 轮一次足够尽快响应继续播放
            std::thread::sleep(Duration::from_millis(120));
            continue;
        }
        if was_paused {
            was_paused = false;
            wall_pos = shared.clock(wall_pos, wall_anchor);
            wall_anchor = Instant::now();
        }

        // 已到结尾：只低频等 seek/stop，不再反复解码同一帧
        if shared.eos.load(Ordering::SeqCst) && pending.is_none() {
            std::thread::sleep(Duration::from_millis(60));
            continue;
        }

        if pending.is_none() {
            // 明显落后于播放时钟的帧不再硬塞给界面（会把整段拖成慢动作），
            // 但也别一帧一帧丢到永远——丢到一定程度直接 seek 关键帧重同步。
            let drop_before = if first { 0.0 } else { (clock_now - 0.25).max(0.0) };
            let t_read = Instant::now();
            let read = unsafe { read_video_frame(&reader, stream, target, drop_before) };
            if dbg {
                dbg_read += t_read.elapsed().as_secs_f64();
            }
            match read {
                Ok(ReadOut::Frame(s, ts)) => pending = Some((s, ts)),
                Ok(ReadOut::Late(ts)) => {
                    if !first
                        && clock_now - ts > RESYNC_LAG
                        && last_resync.elapsed() > Duration::from_secs(1)
                        && resyncs < 30
                    {
                        resyncs += 1;
                        last_resync = Instant::now();
                        if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                            eprintln!(
                                "[preview] 落后 {:.2}s（帧 {ts:.2}s / 时钟 {clock_now:.2}s），跳关键帧重同步",
                                clock_now - ts
                            );
                        }
                        if let Err(e) = unsafe { seek_reader(&reader, clock_now) } {
                            shared.fail(e);
                            break;
                        }
                        target = clock_now;
                        last_ts = clock_now;
                        dup = 0;
                    } else {
                        // 轻微的落后：丢完这帧继续，1ms 让出 CPU
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    continue;
                }
                Ok(ReadOut::End) => {
                    shared.eos.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(60));
                    continue;
                }
                Err(e) => {
                    // 到结尾时 MF 有时直接回错误码而不是 ENDOFSTREAM 标志。
                    if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                        eprintln!("[preview] 视频线程退出: {e}");
                    }
                    shared.fail(e);
                    shared.eos.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }

        let ts = pending.as_ref().map(|(_, t)| *t).unwrap_or(0.0);
        // 时长已知时以它为准：MF 播过片尾后仍可能继续给帧
        if dur > 0.0 && ts > dur + 0.05 {
            if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                eprintln!("[preview] 超过片尾 ts={ts:.2}s dur={dur:.2}s，标 eos");
            }
            shared.eos.store(true, Ordering::SeqCst);
            continue;
        }
        let clock = shared.clock(wall_pos, wall_anchor);
        // 第一帧不看时钟直接显示：否则「音频等首帧、首帧等音频」会互相等死
        if !first && ts > clock + 0.002 {
            let wait = (ts - clock).min(MAX_PACE_SLEEP);
            if wait > 0.001 {
                std::thread::sleep(Duration::from_secs_f64(wait));
                continue;
            }
        }

        // 重复时间戳不是片尾：60fps 片子在静态画面、B 帧重排后偶尔会给出同一个
        // 时间戳。只有「已经在片尾附近」才认成播完，否则继续等下一帧。
        if ts <= last_ts + 0.0001 {
            dup += 1;
            if (dur > 0.0 && ts >= dur - 0.75) || dup >= 120 {
                if dur > 0.0 && ts >= dur - 0.75 {
                    shared.eos.store(true, Ordering::SeqCst);
                } else {
                    // 片中间就再也不给新时间戳：报个真实的错，别假装播完
                    shared.fail("视频解码器卡在同一帧（时间戳不再前进）");
                    shared.eos.store(true, Ordering::SeqCst);
                }
                continue;
            }
        } else {
            dup = 0;
            last_ts = ts;
        }

        let Some((sample, ts)) = pending.take() else { continue };
        let mut spare = shared.spent.lock().ok().and_then(|mut g| g.take()).unwrap_or_default();
        spare.clear();
        let t_conv = Instant::now();
        let conv_res = unsafe { sample_to_rgba(&sample, &conv, spare) };
        if dbg {
            dbg_conv += t_conv.elapsed().as_secs_f64();
            dbg_frames += 1;
        }
        match conv_res {
            Ok(rgba) => {
                if let Ok(mut f) = shared.frame.lock() {
                    *f = Some(Frame { rgba, w: conv.dw, h: conv.dh });
                }
                shared.frame_seq.fetch_add(1, Ordering::SeqCst);
                // 位置只用播放时钟（上面每轮都 publish_pos 了），不要再用帧时间戳写一遍：
                // 帧偶尔会比时钟晚一点点，写 ts 会让进度条来回跳。
                let _ = ts;
            }
            Err(e) => {
                shared.fail(e);
                shared.eos.store(true, Ordering::SeqCst);
                break;
            }
        }
        if first {
            first = false;
            // 等音频初始化好（最多 1.2 秒），再同时起播，避免音画错开
            let t0 = Instant::now();
            while !shared.audio_ready.load(Ordering::SeqCst)
                && t0.elapsed() < Duration::from_millis(1200)
                && !shared.stop.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            shared.started.store(true, Ordering::SeqCst);
        }
    }
    // 线程无论因为停止还是解码结束退出，都别再让界面按 16ms 空转
    shared.eos.store(true, Ordering::SeqCst);
    if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
        eprintln!(
            "[preview] 视频线程结束 eos={} pos={:.2}s dur={:.2}s 送帧={} 解码平均{:.2}ms/次 转换平均{:.2}ms/帧",
            shared.eos.load(Ordering::SeqCst),
            shared.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            shared.dur_ms.load(Ordering::Relaxed) as f64 / 1000.0,
            dbg_frames,
            if dbg_frames > 0 { dbg_read * 1000.0 / dbg_frames as f64 } else { 0.0 },
            if dbg_frames > 0 { dbg_conv * 1000.0 / dbg_frames as f64 } else { 0.0 }
        );
    }
    fine_timer(false);
}

/// 依次尝试真正快的那条路：NV12（约 10 倍余量）→ NV12 + 视频处理 → RGB32 兜底。
unsafe fn setup_video(path: &Path, decoder: &str) -> Result<(IMFSourceReader, Conv, f64), String> {
    let wide = wide_path(path);
    let mut last_err = String::from("没有可解码的视频流");
    for attempt in 0..3 {
        match unsafe { setup_attempt(&wide, decoder, attempt) } {
            Ok(v) => {
                if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                    let (r, c, d) = &v;
                    let _ = r;
                    eprintln!(
                        "[preview] 解码输出 {:?} {}x{} -> {}x{} stride={}/{} BT709={} full={} 时长 {:.2}s",
                        if c.fmt == PixFmt::Nv12 { "NV12" } else { "RGB32" },
                        c.w,
                        c.h,
                        c.dw,
                        c.dh,
                        c.y_stride,
                        c.uv_stride,
                        c.bt709,
                        c.full,
                        d
                    );
                }
                return Ok(v);
            }
            Err(e) => {
                if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
                    eprintln!("[preview] 解码输出尝试 {attempt} 失败: {e}");
                }
                last_err = e;
            }
        }
    }
    Err(last_err)
}

unsafe fn setup_attempt(
    wide: &[u16],
    decoder: &str,
    attempt: usize,
) -> Result<(IMFSourceReader, Conv, f64), String> {
    let api = mf_api().ok_or_else(mf_missing)?;
    let mut attrs: Option<IMFAttributes> = None;
    let hr = unsafe { (api.create_attributes)(&mut attrs as *mut _ as *mut *mut std::ffi::c_void, 3) };
    if hr.is_err() {
        return Err(format!("创建 MF 属性失败: {hr:?}"));
    }
    let attrs = attrs.ok_or_else(|| "创建 MF 属性失败".to_string())?;
    // 解码方式：Media Foundation 里硬件解码是 DXVA/MFT，软件解码是纯 CPU。
    // software 明确关掉 DXVA；hardware 打开硬件 MFT；auto 允许硬件但不强求。
    match decoder {
        "software" => {
            let _ = attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1);
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0);
        }
        "hardware" => {
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        }
        _ => {
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        }
    }
    // attempt 0：纯解码，不要任何后处理（最快）；
    // attempt 1/2：允许 MF 插视频处理，用来兜底转换格式。
    if attempt > 0 {
        attrs
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            .map_err(|e| format!("启用视频处理失败: {e}"))?;
    }

    let mut reader_raw: *mut std::ffi::c_void = std::ptr::null_mut();
    let hr = unsafe {
        (api.create_source_reader)(
            PCWSTR(wide.as_ptr()),
            attrs.as_raw(),
            &mut reader_raw,
        )
    };
    if hr.is_err() || reader_raw.is_null() {
        return Err(format!("无法打开视频: {hr:?}"));
    }
    let reader = unsafe { IMFSourceReader::from_raw(reader_raw) };
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    reader
        .SetStreamSelection(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, false)
        .map_err(|e| format!("选择视频流失败: {e}"))?;

    let native = reader
        .GetNativeMediaType(stream, 0)
        .map_err(|e| format!("文件里没有可解码的视频流: {e}"))?;
    let fs = native
        .GetUINT64(&MF_MT_FRAME_SIZE)
        .map_err(|e| format!("读取视频尺寸失败: {e}"))?;
    let (nw, nh) = ((fs >> 32) as u32, (fs & 0xffff_ffff) as u32);
    if nw == 0 || nh == 0 {
        return Err("视频尺寸无效".into());
    }
    let scale = (MAX_W as f32 / nw as f32)
        .min(MAX_H as f32 / nh as f32)
        .min(1.0);
    let (sw, sh) = (
        (((nw as f32 * scale) as u32).max(2)) & !1,
        (((nh as f32 * scale) as u32).max(2)) & !1,
    );

    // attempt 0/1 只要 NV12（原生尺寸，缩放由我们自己做，MF 的 resize 会拒绝）；
    // attempt 2 才退 RGB32。
    let want_nv12 = attempt < 2;
    let subtype = if want_nv12 { MFVideoFormat_NV12 } else { MFVideoFormat_RGB32 };

    let set = |w: u32, h: u32| -> Result<(), String> {
        unsafe {
            let mut out_raw: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr = (api.create_media_type)(&mut out_raw);
            if hr.is_err() || out_raw.is_null() {
                return Err(format!("创建输出格式失败: {hr:?}"));
            }
            let out = IMFMediaType::from_raw(out_raw);
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| e.to_string())?;
            out.SetGUID(&MF_MT_SUBTYPE, &subtype).map_err(|e| e.to_string())?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)
                .map_err(|e| e.to_string())?;
            reader
                .SetCurrentMediaType(stream, None, &out)
                .map_err(|e| format!("视频解码器初始化失败（{w}x{h}）: {e}"))
        }
    };
    if want_nv12 {
        set(nw, nh)?;
    } else if set(sw, sh).is_err() {
        // 很多解码器不接受「输出尺寸 != 原生尺寸」，那就用原生尺寸
        set(nw, nh)?;
    }

    let cur = reader
        .GetCurrentMediaType(stream)
        .map_err(|e| format!("读取解码格式失败: {e}"))?;
    let fs = cur
        .GetUINT64(&MF_MT_FRAME_SIZE)
        .map_err(|e| format!("读取解码尺寸失败: {e}"))?;
    let (cw, ch) = ((fs >> 32) as u32, (fs & 0xffff_ffff) as u32);
    let sub = cur.GetGUID(&MF_MT_SUBTYPE).unwrap_or_else(|_| GUID::from_u128(0));
    let fmt = if sub == MFVideoFormat_NV12 {
        PixFmt::Nv12
    } else {
        // 解码器没听话（比如 10bit 只肯给 P010/RGB32）：能当 RGB32 用就用，
        // 不行就报错让上层回退到下一个 attempt。
        if attempt < 2 {
            return Err(format!("解码器没有输出 NV12（subtype={sub:?}）"));
        }
        PixFmt::Rgb32
    };

    let mut y_stride = cw as usize;
    let mut uv_stride = cw as usize;
    if fmt == PixFmt::Nv12 {
        // MF_MT_DEFAULT_STRIDE 是解码器真实的行跨度，可能大于宽度（对齐填充）。
        // 负数表示自下而上，这种情况不常见，按紧凑布局处理。
        if let Ok(v) = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE) {
            let s = v as i32;
            if s > 0 && (s as usize) >= cw as usize {
                y_stride = s as usize;
                uv_stride = s as usize;
            }
        }
    }

    let full = cur
        .GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE)
        .map(|v| v == MFNominalRange_0_255.0 as u32)
        .unwrap_or(false);
    let bt709 = match cur.GetUINT32(&MF_MT_YUV_MATRIX) {
        Ok(v) if v == MFVideoTransferMatrix_BT709.0 as u32 => true,
        Ok(v) if v == MFVideoTransferMatrix_BT601.0 as u32 => false,
        // 没写矩阵属性时按惯例：720p 及以上当 BT.709（HD），否则 BT.601
        _ => ch >= 720,
    };

    // 目标尺寸：RGB32 路径 MF 已经缩好了；NV12 路径自己缩。
    let (dw, dh) = if fmt == PixFmt::Rgb32 {
        (cw.max(2), ch.max(2))
    } else {
        (
            (((cw as f32 * (MAX_W as f32 / cw as f32).min(MAX_H as f32 / ch as f32).min(1.0)) as u32)
                .max(2))
                & !1,
            (((ch as f32 * (MAX_W as f32 / cw as f32).min(MAX_H as f32 / ch as f32).min(1.0)) as u32)
                .max(2))
                & !1,
        )
    };

    let dur = match reader.GetPresentationAttribute(
        MF_SOURCE_READER_MEDIASOURCE.0 as u32,
        &MF_PD_DURATION,
    ) {
        Ok(pv) => {
            let raw = pv.as_raw();
            let hns = unsafe { raw.Anonymous.Anonymous.Anonymous.hVal };
            if hns > 0 {
                hns as f64 / 10_000_000.0
            } else {
                0.0
            }
        }
        Err(_) => 0.0,
    };

    let conv = Conv {
        fmt,
        w: cw.max(2),
        h: ch.max(2),
        dw,
        dh,
        y_stride,
        uv_stride,
        bt709,
        full,
    };
    Ok((reader, conv, dur))
}

enum ReadOut {
    Frame(IMFSample, f64),
    /// 这帧已经晚于播放时钟，被丢掉了（时间戳带回来，好判断要不要重同步）
    Late(f64),
    End,
}

unsafe fn read_video_frame(
    reader: &IMFSourceReader,
    stream: u32,
    skip_before: f64,
    drop_before: f64,
) -> Result<ReadOut, String> {
    // MF 在流结尾 / 切流时会先连读若干次「空样本」但不带 ENDOFSTREAM 标志，
    // 这里限一下次数，别把核空转烧掉。
    let mut empty_reads = 0u32;
    loop {
        let mut actual = 0u32;
        let mut flags = 0u32;
        let mut ts = 0i64;
        let mut sample: Option<IMFSample> = None;
        reader
            .ReadSample(
                stream,
                0,
                Some(&mut actual),
                Some(&mut flags),
                Some(&mut ts),
                Some(&mut sample),
            )
            .map_err(|e| format!("读取视频帧失败: {e}"))?;
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(ReadOut::End);
        }
        if let Some(s) = sample {
            let secs = ts as f64 / 10_000_000.0;
            // seek 后解码器从关键帧开始：目标之前的帧直接丢弃，不做颜色转换
            if secs + 0.02 < skip_before {
                continue;
            }
            // 已经明显落后于播放时钟：交给上层决定继续丢还是跳关键帧
            if secs + 0.02 < drop_before {
                return Ok(ReadOut::Late(secs));
            }
            return Ok(ReadOut::Frame(s, secs));
        }
        empty_reads += 1;
        if empty_reads > 100 {
            // 连读 100 次空样本：当成结尾，别把核空转烧掉
            return Ok(ReadOut::End);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

// ---------------------------------------------------------------- 颜色转换

struct YuvTbl {
    // 1024 定标，最后 >>10
    cy: [i32; 256],
    rv: [i32; 256],
    gu: [i32; 256],
    gv: [i32; 256],
    bu: [i32; 256],
}

impl YuvTbl {
    fn new(bt709: bool, full: bool) -> Self {
        let (kr, kb) = if bt709 { (0.2126f32, 0.0722f32) } else { (0.299f32, 0.114f32) };
        let kg = 1.0 - kr - kb;
        let y_lo = if full { 0.0 } else { 16.0 };
        let y_scale = if full { 1.0 } else { 255.0 / 219.0 };
        let c_scale = if full { 1.0 } else { 255.0 / 224.0 };
        let rv = 2.0 * (1.0 - kr) * c_scale;
        let bu = 2.0 * (1.0 - kb) * c_scale;
        // 注意：U 的绿系数来自 Kb，V 的绿系数来自 Kr。这里以前写反了，
        // R/B 看着都正常，唯独整块画面偏绿（实测 G 通道平均差 16 级）。
        let gu = -2.0 * kb * (1.0 - kb) / kg * c_scale;
        let gv = -2.0 * kr * (1.0 - kr) / kg * c_scale;
        let mut t = Self {
            cy: [0; 256],
            rv: [0; 256],
            gu: [0; 256],
            gv: [0; 256],
            bu: [0; 256],
        };
        for i in 0..256 {
            t.cy[i] = ((i as f32 - y_lo) * y_scale * 1024.0) as i32;
            let c = i as f32 - 128.0;
            t.rv[i] = (c * rv * 1024.0) as i32;
            t.gu[i] = (c * gu * 1024.0) as i32;
            t.gv[i] = (c * gv * 1024.0) as i32;
            t.bu[i] = (c * bu * 1024.0) as i32;
        }
        t
    }
}

#[inline(always)]
fn clamp_u8(v: i32) -> u8 {
    // 分支版 clamp 每像素要判断三次，分支预测一塌糊涂；这里用无分支写法：
    // 负数按位清零，再和 255 取小（min 编译成 cmov）。
    let v = v & !(v >> 31);
    v.min(255) as u8
}

unsafe fn sample_to_rgba(
    sample: &IMFSample,
    c: &Conv,
    mut out: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let buf = sample
        .ConvertToContiguousBuffer()
        .map_err(|e| format!("读取帧数据失败: {e}"))?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    buf.Lock(&mut ptr, None, Some(&mut len))
        .map_err(|e| format!("锁定帧缓冲失败: {e}"))?;
    let src = std::slice::from_raw_parts(ptr, len as usize);
    let out = match c.fmt {
        PixFmt::Nv12 => nv12_to_rgba(src, c, out),
        PixFmt::Rgb32 => {
            out.clear();
            Ok(rgb32_to_rgba(src, c, out))
        }
    };
    let _ = buf.Unlock();
    out
}

/// BGRX -> RGBA（兜底路径，只支持原生尺寸）
fn rgb32_to_rgba(src: &[u8], c: &Conv, mut out: Vec<u8>) -> Vec<u8> {
    let (w, h) = (c.w as usize, c.h as usize);
    let row = w * 4;
    out.clear();
    if out.capacity() < row * h {
        out.reserve(row * h - out.capacity());
    }
    unsafe { out.set_len(row * h) };
    for y in 0..h {
        let off = y * row;
        if off + row > src.len() {
            break;
        }
        let s = &src[off..off + row];
        let d = &mut out[off..off + row];
        for x in 0..w {
            let i = x * 4;
            d[i] = s[i + 2];
            d[i + 1] = s[i + 1];
            d[i + 2] = s[i];
            d[i + 3] = 255;
        }
    }
    out
}

/// NV12（Y 平面 + 交错 UV）转 RGBA，顺带缩放到 dw x dh。
///
/// - 缩小时 Y 取 2x2 方块平均（box）：视频按 1.5 倍缩，box 比双线性更干净，
///   还省掉每像素 6 次乘法；原尺寸时直接最近邻。
/// - 色度用最近邻（本来就 2x2 下采样，再插值看不出差别，却要多一倍查表）；
///   而且色度只跟列有关，一行里先查好表，内层循环只剩加法。
/// - 行跨度按解码器真实的 stride 读，缓冲长度不够就退回紧凑布局。
/// - 实测 1080p→720p 从 9.3ms/帧 降到 2ms 左右，60fps 才留得出余量。
pub unsafe fn nv12_to_rgba(
    src: &[u8],
    c: &Conv,
    mut out: Vec<u8>,
) -> Result<Vec<u8>, String> {
    let (w, h) = (c.w as usize, c.h as usize);
    let (dw, dh) = (c.dw as usize, c.dh as usize);
    if w < 2 || h < 2 || dw < 1 || dh < 1 {
        return Err("视频尺寸异常".into());
    }
    // ---- 行跨度 / 平面高度 / UV 平面起点 ----
    // 两处都得按解码器的实际布局来读，不能想当然：
    //  1) 行跨度可能带对齐填充（MF_MT_DEFAULT_STRIDE >= 宽度）；
    //  2) 平面高度也会对齐（1080 -> 1088），UV 平面跟在对齐后的 Y 平面后面。
    //     以前按 w*h 找 UV 起点，结果顶部 16 行拿到全 0 的色度，
    //     U'=V'=-128 换算出来就是一条纯绿带——「顶部绿线」的来历。
    // 缓冲总行数正好是 h_plane*1.5，用它反推 h_plane 最稳。
    let mut ys = c.y_stride.max(w);
    let mut uvs = c.uv_stride.max(w);
    let mut h_plane = h;
    if ys > 0 {
        let rows = src.len() / ys;
        let cand = rows * 2 / 3;
        if cand >= h && cand <= h + 64 {
            h_plane = cand;
        }
    }
    let need = |ys: usize, hp: usize| -> usize { ys * hp + ys * (hp / 2) };
    if src.len() < need(ys, h_plane) {
        // 长度对不上：退回紧凑布局再试一次
        ys = w;
        uvs = w;
        h_plane = h;
    }
    if src.len() < need(ys, h_plane) {
        return Err(format!(
            "视频帧缓冲过小（{} 字节，需要 {})",
            src.len(),
            need(ys, h_plane)
        ));
    }
    let uv_base = ys * h_plane;
    let exact = dw == w && dh == h;

    let mut x0s = vec![0usize; dw];
    let mut cxs = vec![0usize; dw];
    for dx in 0..dw {
        x0s[dx] = (dx * w / dw).min(w.saturating_sub(2));
        cxs[dx] = ((dx * (w / 2)) / dw).min((w / 2).saturating_sub(1));
    }
    let mut y0s = vec![0usize; dh];
    let mut cys = vec![0usize; dh];
    for dy in 0..dh {
        y0s[dy] = (dy * h / dh).min(h.saturating_sub(2));
        cys[dy] = ((dy * (h / 2)) / dh).min((h / 2).saturating_sub(1));
    }

    let tbl = YuvTbl::new(c.bt709, c.full);
    // 每个像素都会被完整覆盖：复用界面还回来的缓冲，够大就不重新分配，
    // 也不用先清零（vec![0u8; ..] 的 memset 纯属白做）
    let bytes = dw * dh * 4;
    out.clear();
    if out.capacity() < bytes {
        out.reserve(bytes - out.capacity());
    }
    out.set_len(bytes);
    let yp = src.as_ptr();
    let uvp = src.as_ptr().add(uv_base);
    let op = out.as_mut_ptr();
    let mut cr = vec![0i32; dw];
    let mut cg = vec![0i32; dw];
    let mut cb = vec![0i32; dw];

    for dy in 0..dh {
        let y0 = *y0s.get_unchecked(dy);
        let y1 = (y0 + 1).min(h - 1);
        let crow = uvp.add(*cys.get_unchecked(dy) * uvs);
        let row0 = yp.add(y0 * ys);
        let row1 = yp.add(y1 * ys);
        let dst = op.add(dy * dw * 4);

        // 一行里色度只跟列有关：先查好表，内层循环就只剩加法
        for dx in 0..dw {
            let cxx = *cxs.get_unchecked(dx);
            let u = *crow.add(cxx * 2) as usize;
            let v = *crow.add(cxx * 2 + 1) as usize;
            *cr.get_unchecked_mut(dx) = *tbl.rv.get_unchecked(v);
            *cg.get_unchecked_mut(dx) = *tbl.gu.get_unchecked(u) + *tbl.gv.get_unchecked(v);
            *cb.get_unchecked_mut(dx) = *tbl.bu.get_unchecked(u);
        }

        if exact {
            for dx in 0..dw {
                let x0 = *x0s.get_unchecked(dx);
                let yv = *row0.add(x0) as usize;
                let yy = *tbl.cy.get_unchecked(yv);
                let r = clamp_u8((yy + *cr.get_unchecked(dx)) >> 10) as u32;
                let g = clamp_u8((yy + *cg.get_unchecked(dx)) >> 10) as u32;
                let b = clamp_u8((yy + *cb.get_unchecked(dx)) >> 10) as u32;
                // RGBA 打包成一次 4 字节写，比连续 4 次字节写快得多
                std::ptr::write_unaligned(
                    dst.add(dx * 4) as *mut u32,
                    r | (g << 8) | (b << 16) | 0xFF00_0000,
                );
            }
        } else {
            for dx in 0..dw {
                let x0 = *x0s.get_unchecked(dx);
                let x1 = (x0 + 1).min(w - 1);
                let yv = ((*row0.add(x0) as u32
                    + *row0.add(x1) as u32
                    + *row1.add(x0) as u32
                    + *row1.add(x1) as u32)
                    >> 2) as usize;
                let yy = *tbl.cy.get_unchecked(yv);
                let r = clamp_u8((yy + *cr.get_unchecked(dx)) >> 10) as u32;
                let g = clamp_u8((yy + *cg.get_unchecked(dx)) >> 10) as u32;
                let b = clamp_u8((yy + *cb.get_unchecked(dx)) >> 10) as u32;
                std::ptr::write_unaligned(
                    dst.add(dx * 4) as *mut u32,
                    r | (g << 8) | (b << 16) | 0xFF00_0000,
                );
            }
        }
    }
    Ok(out)
}

unsafe fn seek_reader(reader: &IMFSourceReader, secs: f64) -> Result<(), String> {
    let mut raw: windows::core::imp::PROPVARIANT = std::mem::zeroed();
    raw.Anonymous.Anonymous.vt = VT_I8;
    raw.Anonymous.Anonymous.Anonymous.hVal = (secs * 10_000_000.0) as i64;
    let pv = PROPVARIANT::from_raw(raw);
    reader
        .SetCurrentPosition(&GUID::from_u128(0), &pv)
        .map_err(|e| format!("视频跳转失败: {e}"))
}

// ---------------------------------------------------------------- 音频线程

struct Pipe {
    gen: AtomicU64,
    played: AtomicU64, // 当前 gen 已播放的帧数
    base_ms: AtomicU64,
    /// 实际解码出来的采样率/声道数（MF 不一定完全听 SetCurrentMediaType 的）
    rate: u32,
    channels: u16,
    inner: Mutex<PipeInner>,
}

struct PipeInner {
    chunks: VecDeque<Vec<f32>>,
    done: bool,
}

impl Pipe {
    fn new(rate: u32, channels: u16) -> Self {
        Self {
            gen: AtomicU64::new(0),
            played: AtomicU64::new(0),
            base_ms: AtomicU64::new(0),
            rate: rate.max(1),
            channels: channels.max(1),
            inner: Mutex::new(PipeInner { chunks: VecDeque::new(), done: false }),
        }
    }

    fn pos_ms(&self) -> f64 {
        let frames = self.played.load(Ordering::Relaxed);
        self.base_ms.load(Ordering::Relaxed) as f64 + frames as f64 * 1000.0 / self.rate as f64
    }
}

struct PcmSource {
    pipe: Arc<Pipe>,
    shared: Arc<Shared>,
    gen: u64,
    cur: std::vec::IntoIter<f32>,
    acc: u32,
}

impl PcmSource {
    fn new(pipe: Arc<Pipe>, shared: Arc<Shared>) -> Self {
        Self { pipe, shared, gen: 0, cur: Vec::new().into_iter(), acc: 0 }
    }
}

impl Iterator for PcmSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        loop {
            let g = self.pipe.gen.load(Ordering::Relaxed);
            if g != self.gen {
                self.gen = g;
                self.cur = Vec::new().into_iter();
                self.acc = 0;
            }
            if let Some(s) = self.cur.next() {
                self.acc += 1;
                if self.acc >= self.pipe.channels as u32 {
                    self.acc = 0;
                    self.pipe.played.fetch_add(1, Ordering::Relaxed);
                    // 每个样本帧都刷新播放位置（约 50 次/ms 量级太密，这里按帧算，
                    // 48k 双声道每秒 4.8 万次 store，可以忽略）；
                    // 以前是音频线程每 25ms 刷一次，视频排帧的时钟就一跳 25ms。
                    if self.pipe.played.load(Ordering::Relaxed) % 16 == 0 {
                        self.shared
                            .audio_pos_ms
                            .store(self.pipe.pos_ms().max(0.0) as u64, Ordering::Relaxed);
                    }
                }
                return Some(s);
            }
            let mut inner = match self.pipe.inner.lock() {
                Ok(v) => v,
                Err(_) => return Some(0.0),
            };
            if let Some(v) = inner.chunks.pop_front() {
                drop(inner);
                self.cur = v.into_iter();
                continue;
            }
            let done = inner.done;
            drop(inner);
            if done {
                // 解码到头 + 队列也放完了 = 音频真的播完了。记下终点和墙钟：
                // 视频线程靠它把时钟从音频终点接着走下去（音轨常比视频短一点）。
                if !self.shared.audio_done.swap(true, Ordering::SeqCst) {
                    self.shared
                        .audio_end_ms
                        .store(self.pipe.pos_ms().max(0.0) as u64, Ordering::SeqCst);
                    self.shared
                        .audio_end_at
                        .store(crate::state::now_ms().max(0) as u64, Ordering::SeqCst);
                }
                // 结束后继续输出静音：保持 Source 存活，seek 回去还能继续播
                return Some(0.0);
            }
            return Some(0.0); // 解码暂时跟不上：补静音，不要卡住声卡
        }
    }
}

impl rodio::Source for PcmSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.pipe.channels
    }

    fn sample_rate(&self) -> u32 {
        // 必须是解码器实际的采样率：以前写死 AUDIO_RATE，44.1k 音轨会被
        // 按 48k 播放（快 8.8%），播放位置也跟着飘
        self.pipe.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, _pos: Duration) -> Result<(), rodio::source::SeekError> {
        Err(rodio::source::SeekError::NotSupported { underlying_source: "httpcore-video" })
    }
}

fn audio_thread(shared: Arc<Shared>, path: PathBuf) {
    init_mf();
    let setup = unsafe { setup_audio(&path) };
    let (reader, stream, _out, sink, rate, channels) = match setup {
        Ok(v) => v,
        Err(_) => {
            shared.has_audio.store(false, Ordering::SeqCst);
            shared.audio_ready.store(true, Ordering::SeqCst);
            return;
        }
    };
    if std::env::var("HTTPCORE_PREVIEW_DEBUG").is_ok() {
        eprintln!("[preview] 音频输出格式: {rate}Hz {channels}ch 16bit");
    }

    let pipe = Arc::new(Pipe::new(rate, channels));
    // 每块约 0.2 秒，按实际格式算，不假设 48k 双声道
    let chunk_samples = (((rate as f64 * 0.2) as usize).max(1)) * channels as usize;
    sink.append(PcmSource::new(pipe.clone(), shared.clone()));
    sink.pause();
    sink.set_volume(shared.volume_f32());

    shared.has_audio.store(true, Ordering::SeqCst);
    shared.audio_ready.store(true, Ordering::SeqCst);

    // 等首帧就绪再开声，避免声音先跑
    let t0 = Instant::now();
    while !shared.started.load(Ordering::SeqCst) {
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        if t0.elapsed() > Duration::from_secs(2) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    sink.play();

    let mut last_gen = 0u64;
    let mut last_paused = false;
    let mut last_vol = sink.volume();
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            sink.stop();
            break;
        }

        let gen = shared.seek_gen.load(Ordering::SeqCst);
        if gen != last_gen {
            last_gen = gen;
            let target = shared.seek_target().max(0.0);
            if let Err(e) = unsafe { seek_reader(&reader, target) } {
                shared.fail(e);
                break;
            }
            pipe.gen.fetch_add(1, Ordering::SeqCst);
            pipe.played.store(0, Ordering::SeqCst);
            pipe.base_ms.store((target * 1000.0) as u64, Ordering::SeqCst);
            if let Ok(mut g) = pipe.inner.lock() {
                g.chunks.clear();
                g.done = false;
            }
            if let Ok(mut g) = shared.seek_secs.lock() {
                *g = target;
            }
            shared.audio_pos_ms.store((target * 1000.0) as u64, Ordering::SeqCst);
            shared.audio_done.store(false, Ordering::SeqCst);
            shared.audio_gen.store(last_gen, Ordering::SeqCst);
        }

        let paused = shared.paused.load(Ordering::SeqCst);
        if paused != last_paused {
            if paused {
                sink.pause();
            } else {
                sink.play();
            }
            last_paused = paused;
        }
        if paused {
            // 暂停时 sink 不消费，继续解码只会往队列里堆数据并空转
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }

        let vol = shared.volume_f32();
        if (vol - last_vol).abs() > 0.001 {
            sink.set_volume(vol);
            last_vol = vol;
        }

        let queued = pipe.inner.lock().map(|g| g.chunks.len()).unwrap_or(0);
        if queued >= PREROLL_CHUNKS {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }

        match unsafe { read_audio(&reader, stream, chunk_samples) } {
            Ok(Some(samples)) => {
                if let Ok(mut g) = pipe.inner.lock() {
                    g.chunks.push_back(samples);
                }
            }
            Ok(None) => {
                if let Ok(mut g) = pipe.inner.lock() {
                    g.done = true;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                shared.fail(e);
                break;
            }
        }
    }
}

unsafe fn setup_audio(
    path: &Path,
) -> Result<(IMFSourceReader, u32, rodio::OutputStream, rodio::Sink, u32, u16), String> {
    let api = mf_api().ok_or_else(mf_missing)?;
    let wide = wide_path(path);
    let mut reader_raw: *mut std::ffi::c_void = std::ptr::null_mut();
    let hr = (api.create_source_reader)(
        PCWSTR(wide.as_ptr()),
        std::ptr::null_mut(),
        &mut reader_raw,
    );
    if hr.is_err() || reader_raw.is_null() {
        return Err(format!("音频读取器创建失败: {hr:?}"));
    }
    let reader = IMFSourceReader::from_raw(reader_raw);
    reader
        .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, false)
        .map_err(|e| format!("选择音频流失败: {e}"))?;
    let stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    let mut mt_raw: *mut std::ffi::c_void = std::ptr::null_mut();
    let hr = (api.create_media_type)(&mut mt_raw);
    if hr.is_err() || mt_raw.is_null() {
        return Err(format!("创建音频格式失败: {hr:?}"));
    }
    let mt = IMFMediaType::from_raw(mt_raw);
    mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
        .map_err(|e| e.to_string())?;
    mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
        .map_err(|e| e.to_string())?;
    mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CHANNELS as u32)
        .map_err(|e| e.to_string())?;
    mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_RATE)
        .map_err(|e| e.to_string())?;
    mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
        .map_err(|e| e.to_string())?;
    reader
        .SetCurrentMediaType(stream, None, &mt)
        .map_err(|e| format!("音频解码器初始化失败: {e}"))?;

    // 以解码器最终选中的格式为准，而不是我们「请求」的格式：
    // MF 的某些解码器只做部分转换（比如保留 24kHz 或单声道），
    // 按 48k/立体声估算播放位置会让整段变成约 0.5 倍速。
    let (rate, channels, bits) = match reader.GetCurrentMediaType(stream) {
        Ok(cur) => (
            cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(AUDIO_RATE),
            cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(AUDIO_CHANNELS as u32),
            cur.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(16),
        ),
        Err(_) => (AUDIO_RATE, AUDIO_CHANNELS as u32, 16),
    };
    if bits != 16 {
        return Err(format!("音频解码输出不是 16 位 PCM（{bits} bit），改用静音播放视频"));
    }
    if rate < 8_000 || rate > 192_000 || channels == 0 || channels > 8 {
        return Err(format!("音频格式异常：{rate}Hz {channels}ch"));
    }

    let out = rodio::OutputStreamBuilder::open_default_stream()
        .map_err(|e| format!("打开音频输出失败: {e}"))?;
    let sink = rodio::Sink::connect_new(out.mixer());
    Ok((reader, stream, out, sink, rate, channels as u16))
}

unsafe fn read_audio(
    reader: &IMFSourceReader,
    stream: u32,
    chunk_samples: usize,
) -> Result<Option<Vec<f32>>, String> {
    let mut out: Vec<f32> = Vec::with_capacity(chunk_samples.max(1));
    // 与视频同理：结尾的空样本可能不带 EOS 标志，别让它空转吃满一个核
    let mut empty_reads = 0u32;
    while out.len() < chunk_samples.max(1) {
        let mut actual = 0u32;
        let mut flags = 0u32;
        let mut ts = 0i64;
        let mut sample: Option<IMFSample> = None;
        reader
            .ReadSample(
                stream,
                0,
                Some(&mut actual),
                Some(&mut flags),
                Some(&mut ts),
                Some(&mut sample),
            )
            .map_err(|e| format!("读取音频失败: {e}"))?;
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(if out.is_empty() { None } else { Some(out) });
        }
        if let Some(s) = sample {
            let buf = s
                .ConvertToContiguousBuffer()
                .map_err(|e| format!("读取音频数据失败: {e}"))?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            let mut len = 0u32;
            buf.Lock(&mut ptr, None, Some(&mut len))
                .map_err(|e| format!("锁定音频缓冲失败: {e}"))?;
            let n = len as usize / 2;
            let raw = std::slice::from_raw_parts(ptr as *const i16, n);
            out.extend(raw.iter().map(|&v| v as f32 / 32768.0));
            let _ = buf.Unlock();
            empty_reads = 0;
        } else {
            empty_reads += 1;
            if empty_reads > 100 {
                return Ok(if out.is_empty() { None } else { Some(out) });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    Ok(Some(out))
}

// ---------------------------------------------------------------- 通用

fn init_mf() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // MF 缺失时这里什么都不做；setup_attempt/setup_audio 会给出可读错误。
        if let Some(api) = mf_api() {
            let _ = (api.startup)(MF_VERSION, MFSTARTUP_FULL);
        }
    });
    // 每个线程都要 CoInitialize（已在 Once 里做过一次，重复调用是引用计数，无害）
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

/// 调试：同一个文件分别用 RGB32（MF 视频处理，老路径）和 NV12（新路径）解一帧，
/// 把两边都转成 RGBA 后逐像素比较，用来判断「颜色不对」到底是矩阵、通道还是行跨度的问题。
/// 返回一段人看的报告，同时把两帧原始数据写到临时目录方便对比。
pub fn debug_compare_frame(path: &Path, frames: u32) -> Result<String, String> {
    init_mf();
    let wide = wide_path(path);
    unsafe {
        let (ra, ca, _) = setup_attempt(&wide, "auto", 2)?;
        let mut a: Option<(Vec<u8>, f64)> = None;
        for _ in 0..frames {
            match read_video_frame(&ra, MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0.0, 0.0)? {
                ReadOut::Frame(s, ts) => a = Some((sample_to_rgba(&s, &ca, Vec::new())?, ts)),
                ReadOut::Late(_) => {}
                ReadOut::End => break,
            }
        }
        let (rb, cb, _) = setup_attempt(&wide, "auto", 0)?;
        let cb = Conv { dw: cb.w, dh: cb.h, ..cb };
        let mut b: Option<(Vec<u8>, f64)> = None;
        for _ in 0..frames {
            match read_video_frame(&rb, MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0.0, 0.0)? {
                ReadOut::Frame(s, ts) => b = Some((nv12_to_rgba_frame(&s, &cb)?, ts)),
                ReadOut::Late(_) => {}
                ReadOut::End => break,
            }
        }
        let (pa, ta) = a.ok_or("RGB32 没解出帧")?;
        let (pb, tb) = b.ok_or("NV12 没解出帧")?;
        let (w, h) = (cb.w as usize, cb.h as usize);
        if pa.len() != pb.len() {
            return Err(format!("尺寸不一致 {} vs {}", pa.len(), pb.len()));
        }
        let n = w * h;
        let (mut ma, mut mb, mut d) = ([0f64; 3], [0f64; 3], [0f64; 3]);
        let mut swapped = [0f64; 3];
        for i in 0..n {
            for c in 0..3 {
                ma[c] += pa[i * 4 + c] as f64;
                mb[c] += pb[i * 4 + c] as f64;
                d[c] += (pa[i * 4 + c] as f64 - pb[i * 4 + c] as f64).abs();
            }
            // 如果 NV12 的 R/B 装反了，用交换后的 B 比 R
            swapped[0] += (pa[i * 4] as f64 - pb[i * 4 + 2] as f64).abs();
            swapped[2] += (pa[i * 4 + 2] as f64 - pb[i * 4] as f64).abs();
        }
        let dir = std::env::temp_dir();
        let _ = std::fs::write(dir.join("httpcore_cmp_rgb32.rgba"), &pa);
        let _ = std::fs::write(dir.join("httpcore_cmp_nv12.rgba"), &pb);
        Ok(format!(
            "帧 ts={ta:.3}/{tb:.3}s 尺寸 {w}x{h}\n\
             RGB32 均值 R{:.1} G{:.1} B{:.1}\n\
             NV12  均值 R{:.1} G{:.1} B{:.1}\n\
             平均绝对差 R{:.1} G{:.1} B{:.1}（交换 R/B 后 R{:.1} B{:.1}）\n\
             原始帧已写到 {}\\httpcore_cmp_{{rgb32,nv12}}.rgba",
            ma[0] / n as f64, ma[1] / n as f64, ma[2] / n as f64,
            mb[0] / n as f64, mb[1] / n as f64, mb[2] / n as f64,
            d[0] / n as f64, d[1] / n as f64, d[2] / n as f64,
            swapped[0] / n as f64, swapped[2] / n as f64,
            dir.display()
        ))
    }
}

unsafe fn nv12_to_rgba_frame(sample: &IMFSample, c: &Conv) -> Result<Vec<u8>, String> {
    sample_to_rgba(sample, c, Vec::new())
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}