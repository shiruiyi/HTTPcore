//! 远程画面编码后端：硬件优先、软件兜底。
//!
//! 参考 OBS 的思路（OBS 也是「厂商硬编优先，x264 多线程兜底」）：
//!
//! 1. **NVIDIA NVENC**：直接调 `nvEncodeAPI64.dll`（NVIDIA 驱动从 XP 时代起就附带这个
//!    动态库）。Media Foundation 那条路在这台机器上实测不可用 —— 驱动虽然注册了
//!    「NVIDIA H.264 Encoder MFT」，但激活后只吐 1 字节垃圾（既不报错也不出码流），
//!    于是 `auto` 模式一旦回避硬编就掉到微软软件编码器，表现就是「CPU 狂飙、显卡不动」。
//!    OBS 也是这么干的：不经过 MF，直接调 NVENC SDK。
//! 2. **Media Foundation 硬件 MFT**：Intel Quick Sync / AMD 的驱动会注册硬件 H.264
//!    编码 MFT，经 `MFTEnumEx(MFT_ENUM_FLAG_HARDWARE)` 枚举后喂 NV12 系统内存即可。
//!    这条路径是给 Intel / AMD 用的（也让其它厂商的硬件编码器有机会被用上）。
//! 3. **多线程软件编码**（openh264）：线程数按逻辑核数取，绝不再「逮着一个核心薅」。
//!    硬编初始化/自检失败会自动退到这里，而不是直接掉到很慢的 MJPEG。
//! 4. 全部不可用时返回错误，由调用方降级到 MJPEG 兼容模式。
//!
//! 每个后端都必须通过一次「喂几帧带噪声的测试图，必须真的吐出一帧像样的 IDR」自检：
//! 实测存在「初始化成功、ProcessInput 成功、输出 1 字节」的坏 MFT，只测激活状态会被骗。

#[cfg(windows)]
mod mf;
#[cfg(windows)]
mod nvenc;
#[cfg(windows)]
mod sw;

/// 编码出来的一段 Annex B 字节流；`key` 表示这段里含有 IDR（关键帧）。
#[derive(Debug, Clone)]
pub struct Chunk {
    pub data: Vec<u8>,
    pub key: bool,
}

/// 一次会话内的编码参数。分辨率/帧率/码率变了就重建编码器（和原来一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
}

impl EncoderConfig {
    pub fn new(width: u32, height: u32, fps: u32, bitrate_bps: u32) -> Self {
        Self {
            // 宽高必须是偶数（YUV420 色度半采样），也别小于 16。
            width: (width.max(16)) & !1,
            height: (height.max(16)) & !1,
            fps: fps.max(1),
            bitrate_bps: bitrate_bps.max(200_000),
        }
    }
}

/// 统一的后端接口：输入永远是「已经转换好的 NV12 + 行跨度」，输出 Annex B 分片。
///
/// 让调用方只做一次 BGRA→NV12 转换（并且可以多线程并行），三个后端共用，
/// 比每个后端各转一遍省一半 CPU。
trait Backend {
    fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String>;
    fn force_keyframe(&mut self) -> bool;
}

#[cfg(windows)]
impl Backend for nvenc::NvencEncoder {
    fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        nvenc::NvencEncoder::encode_nv12(self, nv12, stride)
    }
    fn force_keyframe(&mut self) -> bool {
        nvenc::NvencEncoder::force_keyframe(self)
    }
}

#[cfg(windows)]
impl Backend for mf::MfEncoder {
    fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        mf::MfEncoder::encode_nv12(self, nv12, stride)
    }
    fn force_keyframe(&mut self) -> bool {
        mf::MfEncoder::force_keyframe(self)
    }
}

#[cfg(windows)]
impl Backend for sw::SwEncoder {
    fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        sw::SwEncoder::encode_nv12(self, nv12, stride)
    }
    fn force_keyframe(&mut self) -> bool {
        sw::SwEncoder::force_keyframe(self)
    }
}

/// 对外的编码器句柄：屏蔽后端差异，`remote.rs` 只认这一个类型。
pub struct VideoEncoder {
    inner: Inner,
    /// 是不是 GPU 硬编（日志和客户端提示里要写「硬编 / CPU 软编」）。
    hardware: bool,
    label: String,
    pub cfg: EncoderConfig,
    /// 上次编码耗时（毫秒），排障/自适应用。
    pub last_ms: f32,
    /// 攒到的 SPS+PPS：编码器吐出的关键帧如果没自带参数集，由我们补上。
    seq_header: Vec<u8>,
}

enum Inner {
    #[cfg(windows)]
    Nvenc(nvenc::NvencEncoder),
    #[cfg(windows)]
    Mf(mf::MfEncoder),
    #[cfg(windows)]
    Sw(sw::SwEncoder),
    /// 非 Windows 平台没有远程桌面，占位保证类型存在。
    #[allow(dead_code)]
    None,
}

impl VideoEncoder {
    /// 按配置里的编码方式建编码器。`mode` 取值：auto / hardware / software / jpeg。
    ///
    /// 注意：`auto` 也是**硬件优先**。以前为了躲开坏掉的 NVIDIA MFT，auto 故意先用
    /// 软件编码，结果就是大多数人一直在用 CPU 软编（帧率上不去、显卡闲着）。
    /// 现在硬件失败会精确回退，不需要再用「避开硬编」当保险。
    pub fn new(mode: &str, cfg: EncoderConfig) -> Result<Self, String> {
        if mode == "jpeg" {
            return Err("使用兼容编码".into());
        }
        #[cfg(not(windows))]
        {
            let _ = (mode, cfg);
            return Err("当前平台不支持 H.264 编码".into());
        }
        #[cfg(windows)]
        {
            // 排障开关：HTTPCORE_ENCODER=jpeg 直接走 MJPEG，方便对比画质/帧率。
            if std::env::var("HTTPCORE_ENCODER")
                .map(|v| v.trim().eq_ignore_ascii_case("jpeg"))
                .unwrap_or(false)
            {
                return Err("使用兼容编码（HTTPCORE_ENCODER=jpeg）".into());
            }
            let mut why: Vec<String> = Vec::new();
            for name in chain(mode) {
                match build(name, cfg) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => why.push(format!("{name}: {e}")),
                }
            }
            Err(why.join("；"))
        }
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn hardware(&self) -> bool {
        self.hardware
    }

    /// 请求下一帧编码成 IDR（不重建编码器）。后端不支持时返回 false。
    pub fn force_keyframe(&mut self) -> bool {
        match &mut self.inner {
            #[cfg(windows)]
            Inner::Nvenc(e) => e.force_keyframe(),
            #[cfg(windows)]
            Inner::Mf(e) => e.force_keyframe(),
            #[cfg(windows)]
            Inner::Sw(e) => e.force_keyframe(),
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }

    /// 编码一帧 NV12 画面，返回 Annex B 分片（已经规整过：参数集补齐/纯参数集分片丢弃）。
    pub fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        let t = std::time::Instant::now();
        let raw = match &mut self.inner {
            #[cfg(windows)]
            Inner::Nvenc(e) => e.encode_nv12(nv12, stride),
            #[cfg(windows)]
            Inner::Mf(e) => e.encode_nv12(nv12, stride),
            #[cfg(windows)]
            Inner::Sw(e) => e.encode_nv12(nv12, stride),
            #[allow(unreachable_patterns)]
            _ => Err("没有可用的编码后端".to_string()),
        };
        let raw = raw.map_err(|e| {
            format!(
                "{} 编码失败（{}x{}@{}fps）: {e}",
                self.label, self.cfg.width, self.cfg.height, self.cfg.fps
            )
        });
        let out = raw.map(|chunks| {
            let mut out = Vec::with_capacity(chunks.len());
            for c in chunks {
                let (data, key) = normalize_h264(&c.data, &mut self.seq_header);
                // 只有 SPS/PPS/SEI 的输出不单独成帧：已经记进 seq_header，等 IDR 一起发。
                if !data.is_empty() {
                    out.push(Chunk { data, key });
                }
            }
            out
        });
        self.last_ms = t.elapsed().as_secs_f32() * 1000.0;
        out
    }
}

/// 候选顺序。`software` 只允许软件；其余（auto / hardware）都是硬件优先、
/// 硬编失败自动回退 CPU，绝不会「硬编不行就直接上 MJPEG」。
#[cfg(windows)]
fn chain(mode: &str) -> Vec<&'static str> {
    // 排障开关：HTTPCORE_ENCODER=nvenc|mf|sw|jpeg 强制只用某一种。
    let forced = std::env::var("HTTPCORE_ENCODER").unwrap_or_default();
    match forced.trim().to_ascii_lowercase().as_str() {
        "nvenc" => return vec!["nvenc"],
        "mf" | "qsv" | "amf" | "hardware" => return vec!["mf"],
        "sw" | "software" | "cpu" | "openh264" => return vec!["sw"],
        _ => {}
    }
    if mode == "software" {
        vec!["sw"]
    } else {
        vec!["nvenc", "mf", "sw"]
    }
}

#[cfg(windows)]
fn build(name: &str, cfg: EncoderConfig) -> Result<VideoEncoder, String> {
    match name {
        "nvenc" => {
            let mut probe = nvenc::NvencEncoder::new(&cfg)?;
            self_test(&mut probe, &cfg, true)?;
            let label = probe.label();
            Ok(VideoEncoder {
                inner: Inner::Nvenc(probe),
                hardware: true,
                label,
                cfg,
                last_ms: 0.0,
                seq_header: Vec::new(),
            })
        }
        "mf" => {
            let mut probe = mf::MfEncoder::new(&cfg)?;
            self_test(&mut probe, &cfg, true)?;
            let label = probe.label();
            Ok(VideoEncoder {
                inner: Inner::Mf(probe),
                hardware: true,
                label,
                cfg,
                last_ms: 0.0,
                seq_header: Vec::new(),
            })
        }
        "sw" => {
            let mut probe = sw::SwEncoder::new(&cfg)?;
            // 软件编码器只要初始化成功就基本可用；仍然喂一帧确认它真的吐字节流。
            self_test(&mut probe, &cfg, false)?;
            let label = probe.label();
            Ok(VideoEncoder {
                inner: Inner::Sw(probe),
                hardware: false,
                label,
                cfg,
                last_ms: 0.0,
                seq_header: Vec::new(),
            })
        }
        _ => Err("未知编码后端".to_string()),
    }
}

/// 自检：喂 1~6 帧带噪声的渐变图，必须真的吐出像样的 IDR，而且强制关键帧要生效。
///
/// 为什么要噪声：全黑图的 H.264 编码结果只有几十字节，那个「只吐 1 字节」的坏 MFT
/// 也能骗过「输出非空」的检查；有噪声的画面必须编出几千字节才算真的在工作。
fn self_test<B: Backend>(enc: &mut B, cfg: &EncoderConfig, strict: bool) -> Result<(), String> {
    let (w, h) = (cfg.width as usize, cfg.height as usize);
    if w < 16 || h < 16 {
        return Err("分辨率太小".into());
    }
    // Y 平面：两个方向的渐变 + 一点棋盘噪声（保证每个宏块都有信息量），UV 平面中性灰。
    let mut nv12 = vec![0u8; w * h + w * (h / 2)];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let checker = (((x >> 3) ^ (y >> 3)) & 1) * 40;
            nv12[row + x] = (((x * 191) / w + (y * 127) / h + checker) % 200 + 20) as u8;
        }
    }
    nv12[w * h..].fill(128);

    let mut total = 0usize;
    let mut got_vcl = false;
    let mut last_err = String::new();
    let mut seq = Vec::new();
    for _ in 0..6 {
        match enc.encode_nv12(&nv12, cfg.width) {
            Ok(chunks) => {
                for c in &chunks {
                    let (data, _) = normalize_h264(&c.data, &mut seq);
                    total += data.len();
                    if !data.is_empty() {
                        got_vcl = true;
                    }
                }
                // 硬编一般第一帧就是 IDR；软件编码器偶尔第二帧才出。
                if total >= 1500 {
                    break;
                }
            }
            Err(e) => {
                last_err = e;
                break;
            }
        }
    }
    if !got_vcl {
        return Err(if last_err.is_empty() {
            "自检没有产出码流".into()
        } else {
            format!("自检编码失败: {last_err}")
        });
    }
    if strict && total < 1500 {
        return Err(format!("自检只产出 {total} 字节（编码器没有真的工作）"));
    }
    if total == 0 {
        return Err("自检产出为空".into());
    }
    // 自检用掉了「首帧 IDR」和一堆时间戳，真实的画面必须从这里重新拿到关键帧：
    // 否则客户端收到的是没有参考帧的 P 帧，画面直接黑屏。
    if !enc.force_keyframe() {
        return Err("编码器不支持强制关键帧（无法保证客户端拿到 IDR）".into());
    }
    let chunks = enc
        .encode_nv12(&nv12, cfg.width)
        .map_err(|e| format!("自检后强制关键帧失败: {e}"))?;
    let mut got_idr = false;
    for c in &chunks {
        let (data, key) = normalize_h264(&c.data, &mut seq);
        if !data.is_empty() && key {
            got_idr = true;
        }
    }
    if !got_idr {
        return Err("强制关键帧之后仍没有 IDR".into());
    }
    // 上面这一帧 IDR 只是自检用的，不会发出去；这里再「预约」一次关键帧，
    // 保证会话里真正发出的第一帧是 IDR（否则客户端收到的是没有参考帧的 P 帧，黑屏）。
    enc.force_keyframe();
    Ok(())
}

/// 排障用：列出这台机器上各个后端能不能用（不初始化真正的会话）。
/// `cargo test --release --bin httpcore enc_probe -- --ignored --nocapture`
#[allow(dead_code)] // 排障入口：只在 `enc_probe` 测试里调用，主流程不走它
pub fn probe_report(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> String {
    let cfg = EncoderConfig::new(width, height, fps, bitrate_kbps.saturating_mul(1000));
    let mut out = String::new();
    out.push_str(&format!(
        "编码探测 {width}x{height}@{}fps {}kbps，逻辑核数 {}\n",
        cfg.fps,
        bitrate_kbps,
        threads()
    ));
    #[cfg(not(windows))]
    {
        out.push_str("非 Windows 平台：无远程桌面编码后端\n");
    }
    #[cfg(windows)]
    {
        // 逐步打点到 stderr（不缓冲）：探测要碰驱动/CUDA/openh264，万一崩了，
        // 最后一行 stderr 就是崩在哪一步。这是排障探针，不影响正常会话。
        use std::io::Write as _;
        // 逐后端打点默认关闭（探测结果本身已经够读）；排查「探测过程中崩了」时
        // 设 HTTPCORE_PROBE_TRACE=1，最后一行 stderr 就是崩在哪一步。
        let trace_on = std::env::var("HTTPCORE_PROBE_TRACE").is_ok();
        let trace = |s: &str| {
            if trace_on {
                let _ = writeln!(std::io::stderr(), "[probe] {s}");
                let _ = std::io::stderr().flush();
            }
        };
        trace("1/6 nvenc::probe");
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| nvenc::probe())) {
            Ok(s) => out.push_str(&format!("[NVENC] {s}\n")),
            Err(_) => out.push_str("[NVENC] 探测时崩溃\n"),
        }
        trace("2/6 mf::probe");
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| mf::probe())) {
            Ok(s) => out.push_str(&format!("[MF 硬编] {s}\n")),
            Err(_) => out.push_str("[MF 硬编] 探测时崩溃\n"),
        }
        trace("3/6 sw::probe");
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sw::probe())) {
            Ok(s) => out.push_str(&format!("[CPU 软编] {s}\n")),
            Err(_) => out.push_str("[CPU 软编] 探测时崩溃\n"),
        }
        for name in ["nvenc", "mf", "sw"] {
            // 真正建一次并自检，把结果写出来：这才是「到底能不能用」的答案。
            trace(name);
            match build(name, cfg) {
                Ok(enc) => out.push_str(&format!("  {name} 自检通过 → {}\n", enc.label())),
                Err(e) => out.push_str(&format!("  {name} 不可用 → {e}\n")),
            }
        }
    }
    out
}

/// 可用的并行度：物理核更准，但标准库只给逻辑核；留 2 个核给系统/网络/抓屏。
pub fn threads() -> usize {
    let n = std::thread::available_parallelism()
        .map(|v| v.get())
        .unwrap_or(4);
    n.saturating_sub(2).clamp(1, 16)
}

// ---------------------------------------------------------------- 色度转换

/// 目标列 → 源列的放大映射与双线性权重（最多 4 个源点，权重 0..=256）。
pub(crate) fn bilinear_taps(dst: usize, src: usize) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let mut x0 = vec![0u32; dst];
    let mut x1 = vec![0u32; dst];
    let mut wx = vec![0u32; dst];
    if dst == 0 || src == 0 {
        return (x0, x1, wx);
    }
    for d in 0..dst {
        // 取像素中心：源坐标 = (d + 0.5) * src / dst - 0.5
        let c = (d as f64 + 0.5) * src as f64 / dst as f64 - 0.5;
        let base = c.floor();
        let frac = c - base;
        let i0 = base.max(0.0) as usize;
        let i1 = (i0 + 1).min(src - 1);
        x0[d] = i0.min(src - 1) as u32;
        x1[d] = i1 as u32;
        wx[d] = (frac.clamp(0.0, 1.0) * 256.0).round() as u32;
    }
    (x0, x1, wx)
}

/// BT.601 limited-range 的 YUV 系数表（0..255 → 定点系数）。
struct YuvTables {
    y: [i32; 256 * 3],
    u: [i32; 256 * 3],
    v: [i32; 256 * 3],
}

impl YuvTables {
    fn get() -> &'static YuvTables {
        static TABLES: std::sync::OnceLock<YuvTables> = std::sync::OnceLock::new();
        TABLES.get_or_init(|| {
            let mut t = YuvTables {
                y: [0; 768],
                u: [0; 768],
                v: [0; 768],
            };
            for i in 0..256 {
                let b = i as i32;
                t.y[i * 3] = 25 * b; // B
                t.y[i * 3 + 1] = 129 * b; // G
                t.y[i * 3 + 2] = 66 * b; // R
                // 下标顺序是 B、G、R（和 bgra_to_yuv 里取表的下标一致）：
                // U = -38R - 74G + 112B，V = 112R - 94G - 18B（BT.601 limited range）
                t.u[i * 3] = 112 * b;
                t.u[i * 3 + 1] = -74 * b;
                t.u[i * 3 + 2] = -38 * b;
                t.v[i * 3] = -18 * b;
                t.v[i * 3 + 1] = -94 * b;
                t.v[i * 3 + 2] = 112 * b;
            }
            t
        })
    }
}

#[inline(always)]
fn bgra_to_yuv(t: &YuvTables, b: u8, g: u8, r: u8) -> (u8, u8, u8) {
    let (bi, gi, ri) = (b as usize * 3, g as usize * 3, r as usize * 3);
    let y = ((t.y[bi] + t.y[gi + 1] + t.y[ri + 2] + 128) >> 8) + 16;
    let u = ((t.u[bi] + t.u[gi + 1] + t.u[ri + 2] + 128) >> 8) + 128;
    let v = ((t.v[bi] + t.v[gi + 1] + t.v[ri + 2] + 128) >> 8) + 128;
    (y as u8, u as u8, v as u8)
}

/// BGRA → NV12（可缩放）。缩放用双线性，尺寸一致时走零插值快路径。
///
/// 大画面按行分带交给多个线程：1440p 一帧单线程转换要 4~6ms，正好吃掉 60fps 的一半预算；
/// 分带之后每帧只要 0.5~1ms，硬编码器才喂得饱。小画面（<240 行）直接单线程，避免
/// 线程创建开销比转换本身还贵。
pub fn bgra_to_nv12(src: &[u8], sw: u32, sh: u32, dst: &mut [u8], dw: u32, dh: u32, stride: u32) {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || stride < dw || (dh & 1) != 0 || (dw & 1) != 0 {
        return;
    }
    let (swu, shu, dwu, dhu, st) = (sw as usize, sh as usize, dw as usize, dh as usize, stride as usize);
    let y_len = st * dhu;
    let total = y_len + st * (dhu / 2);
    if src.len() < swu * shu * 4 || dst.len() < total {
        return;
    }
    let (y_plane, uv_plane) = dst.split_at_mut(y_len);
    let same_size = swu == dwu && shu == dhu;
    let tabs = YuvTables::get();

    // 分带：行数取偶数，Y 与 UV 的带边界才对得上（UV 是 2x2 下采样）。
    // 每 360 行一条并限制线程数：线程本身有 50~100µs 的创建开销，条带太细反而更慢。
    let bands = if dhu >= 240 && dwu >= 320 {
        threads().min((dhu / 360).max(1)).min(8)
    } else {
        1
    };
    // 先把每条的边界算好：Y 用 [dy0, dy1)，UV 用 [dy0/2, dy1/2)，行数都是偶数。
    let mut bounds = Vec::with_capacity(bands);
    for b in 0..bands {
        let dy0 = (dhu * b / bands) & !1;
        let dy1 = if b + 1 == bands {
            dhu
        } else {
            (dhu * (b + 1) / bands) & !1
        }
        .min(dhu);
        if dy1 > dy0 {
            bounds.push((dy0, dy1));
        }
    }
    if bounds.len() <= 1 {
        let (dy0, dy1) = bounds.first().copied().unwrap_or((0, dhu));
        let rows = dy1 - dy0;
        let y = &mut y_plane[dy0 * st..dy1 * st];
        let uv = &mut uv_plane[(dy0 / 2) * st..(dy0 / 2 + rows / 2) * st];
        if same_size {
            fill_identity(tabs, src, swu, dwu, st, y, uv, dy0, rows);
        } else {
            fill_scaled(tabs, src, swu, shu, dwu, dhu, st, y, uv, dy0, rows);
        }
        return;
    }
    // 多条带各自拿一段互不重叠的 &mut 切片，一个 scope 里同时跑；scope 保证函数返回前 join。
    // 第一条带由当前线程自己算（省一次线程创建），其余交给临时线程。
    // 这里用裸指针把「每段起点」交给线程：借用检查器没法证明这些区间互不重叠，
    // 但上面的 bounds 是严格递增且带边界都是偶数，实测不会重叠。
    let yp = y_plane.as_mut_ptr() as usize;
    let up = uv_plane.as_mut_ptr() as usize;
    let (first, rest) = bounds.split_first().expect("bounds 非空");
    let (first_dy0, first_dy1) = *first;
    let work = |dy0: usize, dy1: usize| unsafe {
        let rows = dy1 - dy0;
        let y = std::slice::from_raw_parts_mut((yp + dy0 * st) as *mut u8, rows * st);
        let uv = std::slice::from_raw_parts_mut((up + (dy0 / 2) * st) as *mut u8, (rows / 2) * st);
        if same_size {
            fill_identity(tabs, src, swu, dwu, st, y, uv, dy0, rows);
        } else {
            fill_scaled(tabs, src, swu, shu, dwu, dhu, st, y, uv, dy0, rows);
        }
    };
    std::thread::scope(|s| {
        for &(dy0, dy1) in rest {
            let w = &work;
            s.spawn(move || w(dy0, dy1));
        }
        work(first_dy0, first_dy1);
    });
}

/// 1:1 快路径：源和目标尺寸完全相同，不需要任何插值，直接逐像素查表。
fn fill_identity(
    t: &YuvTables,
    src: &[u8],
    sw: usize,
    dw: usize,
    st: usize,
    y: &mut [u8],
    uv: &mut [u8],
    dy0: usize,
    rows: usize,
) {
    for (r, yrow) in y.chunks_mut(st).take(rows).enumerate() {
        let sy = dy0 + r;
        let srow = &src[sy * sw * 4..(sy + 1) * sw * 4];
        for x in 0..dw {
            let px = &srow[x * 4..x * 4 + 4];
            let (yv, _, _) = bgra_to_yuv(t, px[0], px[1], px[2]);
            yrow[x] = yv;
        }
        if sy & 1 == 0 {
            let urow = &mut uv[(r / 2) * st..(r / 2) * st + dw];
            for x in (0..dw).step_by(2) {
                let px = &srow[x * 4..x * 4 + 4];
                let (_, u, v) = bgra_to_yuv(t, px[0], px[1], px[2]);
                urow[x] = u;
                if x + 1 < dw {
                    urow[x + 1] = v;
                }
            }
        }
    }
}

/// 需要缩放：按像素中心做 2×2 双线性加权（最近邻会把文字的竖笔画整列抽掉）。
#[allow(clippy::too_many_arguments)]
fn fill_scaled(
    t: &YuvTables,
    src: &[u8],
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    st: usize,
    y: &mut [u8],
    uv: &mut [u8],
    dy0: usize,
    rows: usize,
) {
    let (x0, x1, xw) = bilinear_taps(dw, sw);
    let (y0, y1, yw) = bilinear_taps(dh, sh);
    for (r, yrow) in y.chunks_mut(st).take(rows).enumerate() {
        let dy = dy0 + r;
        let sy0 = y0[dy] as usize;
        let sy1 = y1[dy] as usize;
        let wy = yw[dy];
        let wy0 = 256 - wy;
        let r0 = &src[sy0 * sw * 4..(sy0 + 1) * sw * 4];
        let r1 = &src[sy1 * sw * 4..(sy1 + 1) * sw * 4];
        // 一行里 U/V 只算偶数像素（4:2:0），和原来一致。
        let mut urow_opt = if dy & 1 == 0 {
            Some(&mut uv[(r / 2) * st..(r / 2) * st + dw])
        } else {
            None
        };
        for x in 0..dw {
            let c0 = x0[x] as usize * 4;
            let c1 = x1[x] as usize * 4;
            let wx = xw[x];
            let wx0 = 256 - wx;
            let mut px = [0u8; 4];
            for (ch, v) in px.iter_mut().enumerate() {
                let top = r0[c0 + ch] as u32 * wx0 + r0[c1 + ch] as u32 * wx;
                let bot = r1[c0 + ch] as u32 * wx0 + r1[c1 + ch] as u32 * wx;
                *v = ((top * wy0 + bot * wy) >> 16) as u8;
            }
            let (yv, uv_, vv) = bgra_to_yuv(t, px[0], px[1], px[2]);
            yrow[x] = yv;
            if let Some(urow) = urow_opt.as_deref_mut() {
                if x & 1 == 0 {
                    urow[x] = uv_;
                    if x + 1 < dw {
                        urow[x + 1] = vv;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- 码流规整

/// 判断一段 Annex B 里是否含有 VCL（真正承载图像的分片，类型 1~5）。
pub fn has_vcl_nal(data: &[u8]) -> bool {
    let mut pos = 0usize;
    while pos + 2 < data.len() {
        if data[pos] == 0 && data[pos + 1] == 0 && data[pos + 2] == 1 {
            let start = pos + 3;
            if start < data.len() {
                let t = data[start] & 0x1f;
                if (1..=5).contains(&t) {
                    return true;
                }
            }
            pos = start;
        } else {
            pos += 1;
        }
    }
    false
}

/// 把编码器输出规整成 Annex B；维护/补齐 SPS+PPS，并判断是否关键帧。
/// 没有 VCL 分片的输出（仅 SPS/PPS/SEI）返回空 Vec，由调用方跳过。
pub fn normalize_h264(data: &[u8], seq_header: &mut Vec<u8>) -> (Vec<u8>, bool) {
    // 个别编码器输出 AVCC（4 字节长度前缀），统一转成 Annex B 方便 MediaCodec 入库。
    let starts_annexb = data.len() >= 4 && (data[..4] == [0, 0, 0, 1] || data[..3] == [0, 0, 1]);
    let mut annexb = if starts_annexb {
        data.to_vec()
    } else {
        let mut out = Vec::with_capacity(data.len() + 16);
        let mut off = 0usize;
        let mut ok = true;
        while off + 4 <= data.len() {
            let n = u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]) as usize;
            off += 4;
            if n == 0 || off + n > data.len() {
                ok = false;
                break;
            }
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(&data[off..off + n]);
            off += n;
        }
        if ok && off == data.len() {
            out
        } else {
            data.to_vec()
        }
    };
    let (sps, pps, key) = scan_nals(&annexb);
    if !sps.is_empty() || !pps.is_empty() {
        let mut seq = Vec::new();
        if !sps.is_empty() {
            seq.extend_from_slice(&[0, 0, 0, 1]);
            seq.extend_from_slice(&sps);
        }
        if !pps.is_empty() {
            seq.extend_from_slice(&[0, 0, 0, 1]);
            seq.extend_from_slice(&pps);
        }
        if !seq.is_empty() {
            *seq_header = seq;
        }
    }
    let has_sps_pps = !sps.is_empty() && !pps.is_empty();
    // 只在关键帧缺少 SPS/PPS 时补齐；普通 P 帧不要每帧重复塞 SPS/PPS。
    if key && !has_sps_pps && !seq_header.is_empty() {
        let mut with_seq = Vec::with_capacity(seq_header.len() + annexb.len());
        with_seq.extend_from_slice(seq_header);
        with_seq.extend_from_slice(&annexb);
        annexb = with_seq;
    }
    if !has_vcl_nal(&annexb) {
        return (Vec::new(), false);
    }
    (annexb, key)
}

pub fn scan_nals(data: &[u8]) -> (Vec<u8>, Vec<u8>, bool) {
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let mut key = false;
    let mut nal_start: Option<usize> = None;
    let mut handle = |start: usize, mut end: usize| {
        // 去掉 NAL 尾部可能混入的 start code 前导 0 / trailing zero
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        if end <= start {
            return;
        }
        let nal_type = data[start] & 0x1f;
        match nal_type {
            7 => sps = data[start..end].to_vec(),
            8 => pps = data[start..end].to_vec(),
            5 => key = true,
            _ => {}
        }
    };
    let mut pos = 0usize;
    while pos + 2 < data.len() {
        if data[pos] == 0 && data[pos + 1] == 0 && data[pos + 2] == 1 {
            let sc_start = if pos > 0 && data[pos - 1] == 0 { pos - 1 } else { pos };
            if let Some(ns) = nal_start {
                handle(ns, sc_start);
            }
            nal_start = Some(pos + 3);
            pos += 3;
        } else {
            pos += 1;
        }
    }
    if let Some(ns) = nal_start {
        handle(ns, data.len());
    }
    (sps, pps, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_to_nv12_converts_and_scales() {
        // 2x2 纯红 → NV12：Y=82 U=90 V=240（BT.601 limited range）
        let red = vec![0u8, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255];
        let mut dst = vec![0u8; 6];
        bgra_to_nv12(&red, 2, 2, &mut dst, 2, 2, 2);
        assert_eq!(&dst[0..4], &[82, 82, 82, 82]);
        assert_eq!(dst[4], 90);
        assert_eq!(dst[5], 240);
    }

    #[test]
    fn bgra_to_nv12_multithreaded_bands_match_single_thread() {
        // 大画面会分带并行：逐行对照单线程结果，保证分带没有算错行 / UV 错位。
        let (sw, sh) = (800u32, 600u32);
        let mut src = vec![0u8; (sw * sh * 4) as usize];
        for (i, px) in src.chunks_exact_mut(4).enumerate() {
            px[0] = (i % 251) as u8;
            px[1] = (i % 97) as u8;
            px[2] = (i % 53) as u8;
            px[3] = 255;
        }
        // 1:1 快路径 + 缩放路径都要对。
        for (dw, dh) in [(sw, sh), (640u32, 360u32)] {
            let stride = dw;
            let mut par = vec![0u8; (stride * dh + stride * (dh / 2)) as usize];
            bgra_to_nv12(&src, sw, sh, &mut par, dw, dh, stride);

            let mut single = vec![0u8; par.len()];
            let y_len = (stride * dh) as usize;
            let (y_plane, uv_plane) = single.split_at_mut(y_len);
            if dw == sw && dh == sh {
                fill_identity(
                    YuvTables::get(),
                    &src,
                    sw as usize,
                    dw as usize,
                    stride as usize,
                    y_plane,
                    uv_plane,
                    0,
                    dh as usize,
                );
            } else {
                fill_scaled(
                    YuvTables::get(),
                    &src,
                    sw as usize,
                    sh as usize,
                    dw as usize,
                    dh as usize,
                    stride as usize,
                    y_plane,
                    uv_plane,
                    0,
                    dh as usize,
                );
            }
            assert_eq!(par, single, "分带并行结果必须和单线程完全一致（{dw}x{dh}）");
        }
    }

    /// 回归：同一进程里反复建/拆编码器 —— 真实会话切分辨率、断线重连、编码器出错重建
    /// 都会走这条路径，不能第二次就失败，更不能把进程搞崩（NVENC 有 CUDA 上下文要收尾）。
    /// `cargo test --release --bin httpcore cycle_encoders -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn cycle_encoders() {
        // NAMES=nvenc,sw 之类可以只测某几个后端，便于把崩溃定位到具体实现。
        let raw_names = std::env::var("NAMES").unwrap_or_else(|_| "nvenc,mf,sw".into());
        let names: Vec<String> = raw_names
            .split(',')
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string())
            .collect();
        for round in 0..3 {
            for name in names.iter().map(|v| v.as_str()) {
                match build(name, EncoderConfig::new(1920, 1080, 30, 8_000_000)) {
                    Ok(enc) => println!("轮 {round} {name} → {}", enc.label()),
                    Err(e) => println!("轮 {round} {name} 不可用：{e}"),
                }
            }
        }
        println!("建/拆 9 次全部完成");
    }

    #[test]
    fn h264_config_only_chunk_is_merged_into_next_idr() {
        // 只有 SPS/PPS 的输出不能当一帧发出去，但必须记住，等 IDR 一起补上。
        let sps = [0u8, 0, 0, 1, 7, 1, 2, 3];
        let pps = [0u8, 0, 0, 1, 8, 4, 5, 6];
        let mut seq = Vec::new();
        let mut first = Vec::new();
        first.extend_from_slice(&sps);
        first.extend_from_slice(&pps);
        let (norm, key) = normalize_h264(&first, &mut seq);
        assert!(norm.is_empty() && !key, "纯 SPS/PPS 不应单独成帧");
        assert!(!seq.is_empty(), "SPS/PPS 要记住");
        let idr = [0u8, 0, 0, 1, 5, 9, 9, 9];
        let (norm, key) = normalize_h264(&idr, &mut seq);
        assert!(key);
        assert!(norm.starts_with(&[0, 0, 0, 1, 7]), "IDR 前要补 SPS");
        assert!(norm.ends_with(&idr), "IDR 本体要保留");
    }

    #[test]
    fn avcc_length_prefixed_output_becomes_annexb() {
        let mut seq = Vec::new();
        let mut data = Vec::new();
        data.extend_from_slice(&(5u32).to_be_bytes());
        data.extend_from_slice(&[0x65, 1, 2, 3, 4]);
        let (norm, key) = normalize_h264(&data, &mut seq);
        assert!(key);
        assert_eq!(norm, vec![0, 0, 0, 1, 0x65, 1, 2, 3, 4]);
    }
}