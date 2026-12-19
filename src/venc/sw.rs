//! 多线程 CPU 软编后端：openh264（Cisco，BSD-2-Clause，源码随 crate 编译）。
//!
//! 定位：NVENC / MF 硬编全部失败时的最后一道 H.264 兜底，**必须吃多个核**。
//! 以前 remote.rs 掉到 Media Foundation 的软件 MFT，那个 MFT 基本单线程，
//! 1440p 一帧几十毫秒，表现就是「CPU 一个核 100%、其它核围观」。这里换 openh264，
//! 线程按 `super::threads()`（逻辑核 - 2，夹在 1..=16）申请，CBR + 低延迟参数。
//!
//! 三条踩过的坑（fps 保住的代价，别再改回去）：
//!
//! 1. **openh264 的多线程是「按 slice 并行」的**：`iMultipleThreadIdc > 1` 只有在
//!    `uiSliceMode = SM_FIXEDSLCNUM_SLICE / SM_SIZELIMITED_SLICE` 时才真的起线程。
//!    默认的 `SM_SINGLE_SLICE`（高层 `openh264` crate 写死的就是它）会被
//!    `InitSliceSettings()` 把 `iMultipleThreadIdc` 压回 1 —— 也就是「参数填了 16 线程，
//!    实际单核干活」。所以这里用 sys 的 C API 自己填 slice 参数，见 `internal::open()`。
//! 2. **openh264 2.x 编译期把线程数上限写死成 `MAX_THREADS_NUM = 4`**
//!    （`codec/encoder/core/inc/wels_const.h`），高于 4 会在 `GetMultipleThreadIdc()`
//!    里被 `WELS_CLIP3` 夹掉。也就是说无论传多少，openh264 最多 4 个编码线程。
//!    初始化后用 `GetOption(ENCODER_OPTION_SVC_ENCODE_PARAM_EXT)` 把**真实**线程数读回来
//!    写进 label，别在日志里吹牛。
//! 3. openh264 编码器只吃 I420（`welsEncoderExt.cpp` 里 `iColorFormat != videoFormatI420`
//!    直接返回错误），NV12 的 UV 交织必须自己拆；拆的时候按行分带多线程，
//!    并且缓冲**复用**（1440p 一帧 I420 是 5.5MB，每帧 malloc 会在 allocator 上抖）。
//!
//! 参数取向（屏幕共享，不是电影）：`SCREEN_CONTENT_REAL_TIME` + `LOW_COMPLEXITY`、
//! CBR（`RC_BITRATE_MODE`）、`bEnableFrameSkip = false`（宁可掉帧率也不要客户端卡顿）、
//! `bEnableSceneChangeDetect = true`（切窗口秒出 IDR）、CAVLC、无 B 帧、2 秒一个 IDR。

use super::{Chunk, EncoderConfig};

use openh264_sys2::{
    cmInitExpected, cmInitParaError, cmMallocMemeError, cmUnknownReason, cmUnsupportedData,
    EVideoFrameType, ISVCEncoder, ISVCEncoderVtbl, SEncParamExt, SFrameBSInfo, SSourcePicture,
    videoFrameTypeIDR, videoFrameTypeSkip, videoFormatI420, LOW_COMPLEXITY, RC_BITRATE_MODE,
    SCREEN_CONTENT_REAL_TIME, SM_FIXEDSLCNUM_SLICE, WELS_LOG_QUIET,
    ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, ENCODER_OPTION_TRACE_LEVEL,
};

/// openh264 的 C API 入口。`openh264-sys2` 默认开 `source` feature（源码静态编译），
/// 这些符号就在 `source::APILoader` 上；没有运行时 DLL 依赖。
type Api = openh264_sys2::source::APILoader;

/// openh264 C API 的薄封装。只做三件事：建、编、拆；所有权交给外层 `SwEncoder`。
mod internal {
    use super::*;

    /// 初始化参数（除了线程数之外都是固定策略，单独拎出来方便测试里对比 CAVLC/CABAC）。
    pub struct Params {
        pub width: u32,
        pub height: u32,
        pub fps: u32,
        pub bitrate_bps: u32,
        /// 请求的编码线程数（会原样写进 iMultipleThreadIdc，再被 openh264 自己的上限夹）。
        pub threads: u16,
        /// 希望切成的 slice 数（默认 = threads；openh264 会按分辨率和 RC 约束下调）。
        pub slices: u32,
        /// 0 = CAVLC，1 = CABAC。低延迟屏幕共享一般 CAVLC。
        pub entropy_cabac: bool,
        /// 最大 QP；0 = 用 openh264 对屏幕内容的内置范围 [26, 35]。
        pub qp_max: i32,
    }

    /// 打开的编码器真实参数（初始化后从 C 侧读回来的，不是我们填进去的那份）。
    /// 字段全都读回来了，部分只用于排障/未来对照，先留着。
    #[allow(dead_code)]
    pub struct Actual {
        pub threads: u16,
        pub slices: u32,
        pub bitrate: i32,
        pub intra_period: u32,
        pub rc_mode: i32,
        pub usage: i32,
        pub entropy: i32,
        pub frame_skip: bool,
    }

    // openh264 的返回码常量名是 C 风格小写（cmInitParaError…），匹配时会被
    // non_upper_case_globals 念叨，这里按需闭麦。
    #[allow(non_snake_case, non_upper_case_globals)]
    fn code_text(code: i32) -> String {
        match code {
            cmInitParaError => "参数被拒绝（分辨率/码率/线程组合不合法）".to_string(),
            cmMallocMemeError => "内存分配失败".to_string(),
            cmUnsupportedData => "输入数据格式不支持".to_string(),
            cmInitExpected => "编码器尚未初始化".to_string(),
            cmUnknownReason => "未知原因".to_string(),
            other => format!("返回码 {other}"),
        }
    }

    /// 拿 vtable。C++ 对象的首字段就是 vtable 指针（COM 布局），openh264 的
    /// `ISVCEncoder` 在 Rust 侧就是 `*const ISVCEncoderVtbl`。
    unsafe fn vtbl(enc: *mut ISVCEncoder) -> Option<&'static ISVCEncoderVtbl> {
        if enc.is_null() {
            return None;
        }
        let table: *const ISVCEncoderVtbl = unsafe { *enc };
        if table.is_null() {
            None
        } else {
            unsafe { Some(&*table) }
        }
    }

    /// 打开编码器，返回 (句柄, 真实参数)。
    pub unsafe fn open(p: &Params) -> Result<(*mut ISVCEncoder, Actual), String> {
        let mut enc: *mut ISVCEncoder = std::ptr::null_mut();
        let ret = unsafe { Api::WelsCreateSVCEncoder(&mut enc) };
        if ret != 0 || enc.is_null() {
            return Err(format!("创建 openh264 编码器失败（{}）", code_text(ret)));
        }
        // 从这里开始无论成败都要能释放，失败时先 Destroy 再返回错误。
        match unsafe { configure(enc, p) } {
            Ok(actual) => Ok((enc, actual)),
            Err(e) => {
                unsafe { Api::WelsDestroySVCEncoder(enc) };
                Err(e)
            }
        }
    }

    unsafe fn configure(enc: *mut ISVCEncoder, p: &Params) -> Result<Actual, String> {
        let vt = unsafe { vtbl(enc) }.ok_or_else(|| "openh264 编码器 vtable 为空".to_string())?;
        let get_default = vt
            .GetDefaultParams
            .ok_or_else(|| "openh264 缺少 GetDefaultParams（版本不匹配）".to_string())?;
        let init = vt
            .InitializeExt
            .ok_or_else(|| "openh264 缺少 InitializeExt（版本不匹配）".to_string())?;

        // 先拿官方默认值再改：SEncParamExt 有 40 多个字段（slice 数组、QP 区间、
        // VUI…），零初始化再手填必然漏字段；GetDefaultParams 是 C 侧自己填的默认，
        // 改几个关键字段最稳。
        let mut param = SEncParamExt::default();
        let ret = unsafe { get_default(enc, &mut param) };
        if ret != 0 {
            return Err(format!("读取 openh264 默认参数失败（{}）", code_text(ret)));
        }

        // 低延迟屏幕共享：屏幕内容模型 + 最低复杂度，帧率优先。
        param.iUsageType = SCREEN_CONTENT_REAL_TIME;
        param.iComplexityMode = LOW_COMPLEXITY;
        param.iPicWidth = p.width as i32;
        param.iPicHeight = p.height as i32;

        // 帧率：openh264 的编译期上限是 MAX_FRAME_RATE = 60，超过会被夹，
        // 这里主动夹一次，保证 fMaxFrameRate 与 slice 层 fFrameRate 一致。
        let fps = p.fps.clamp(1, 60) as f32;
        param.fMaxFrameRate = fps;

        // CBR：总码率 / 层码率 / 最大码率都对齐，避免 RC 按层的上限乱飘。
        param.iRCMode = RC_BITRATE_MODE;
        param.iTargetBitrate = p.bitrate_bps as i32;
        param.iMaxBitrate = p.bitrate_bps as i32;

        // 单层、单 temporal（不做分层，手机端不需要；分层还要额外 drop 逻辑）。
        param.iSpatialLayerNum = 1;
        param.iTemporalLayerNum = 1;
        param.uiIntraPeriod = p.fps.saturating_mul(2).max(1); // 2 秒一个 IDR

        // 「多核并行」这两个字段是配套的，缺一个就退化成单线程（见模块注释坑 1）：
        // - iMultipleThreadIdc：线程数（会被 MAX_THREADS_NUM=4 夹）；
        // - sSliceArgument：切成固定条数的 slice，编码线程才有东西可分。
        param.iMultipleThreadIdc = p.threads;
        param.sSpatialLayers[0].iVideoWidth = p.width as i32;
        param.sSpatialLayers[0].iVideoHeight = p.height as i32;
        param.sSpatialLayers[0].fFrameRate = fps;
        param.sSpatialLayers[0].iSpatialBitrate = p.bitrate_bps as i32;
        param.sSpatialLayers[0].iMaxSpatialBitrate = p.bitrate_bps as i32;
        param.sSpatialLayers[0].sSliceArgument.uiSliceMode = SM_FIXEDSLCNUM_SLICE;
        // 0 会让 openh264 自己按 CPU 核数算；直接给请求值更可控。
        // 分辨率太小时 openh264 会自动下调（GomValidCheckSliceNum），不用我们管。
        param.sSpatialLayers[0].sSliceArgument.uiSliceNum = p.slices.max(1);
        // 各 slice 的宏块数量由 openh264 自己按 GOM 均分；负载均衡让多线程收尾更齐。
        param.bUseLoadBalancing = true;

        // 低延迟细节：不丢帧（丢帧会让手机端看起来一顿一顿）、开场景切换检测、
        // 不开 denoise（屏幕文字会被糊掉）、不开 LTR。
        param.bEnableFrameSkip = false;
        param.bEnableSceneChangeDetect = true;
        param.bEnableDenoise = false;
        param.bEnableLongTermReference = false;
        // 屏幕内容 + 自适应量化/背景检测在 openh264 里本来就不支持，这里显式关掉，
        // 免得 C 侧打警告说「帮你关了」。
        param.bEnableAdaptiveQuant = false;
        param.bEnableBackgroundDetection = false;
        param.iEntropyCodingModeFlag = if p.entropy_cabac { 1 } else { 0 };

        // QP 上限：openh264 对 SCREEN_CONTENT_REAL_TIME 的默认 QP 范围是 [26,35]
        // （rc.h 的 MIN/MAX_SCREEN_QP）。上限 35 在「画面每块都在变」的极端内容下
        // 压不住 CBR 目标码率，实测会冲到 2 倍（15Mbps 目标实际 ~32Mbps）。
        // 我们这边 bEnableFrameSkip=false（不允许偷偷丢帧），所以要给 RC 留 QP 余量，
        // 让它靠提高 QP 顶住码率，而不是靠丢帧。
        if p.qp_max > 0 {
            param.iMinQp = 26;
            param.iMaxQp = p.qp_max.clamp(26, 51);
        }

        let ret = unsafe { init(enc, &param) };
        if ret != 0 {
            return Err(format!(
                "初始化 openh264 失败（{}）：{}x{}@{}fps {}bps {} 线程",
                code_text(ret),
                p.width,
                p.height,
                p.fps,
                p.bitrate_bps,
                p.threads
            ));
        }

        // 日志静音：openh264 默认会把参数调整打到 stderr，服务端跑起来会刷屏。
        let quiet: i32 = WELS_LOG_QUIET as i32;
        if let Some(set_opt) = vt.SetOption {
            unsafe {
                set_opt(
                    enc,
                    ENCODER_OPTION_TRACE_LEVEL,
                    &quiet as *const i32 as *mut std::ffi::c_void,
                )
            };
        }

        // 关键一步：把 C 侧**真正生效**的参数读回来。openh264 会悄悄下调线程数/码率，
        // 只信我们自己填进去的那份就会在日志里吹牛（也骗过验收）。
        let mut actual = SEncParamExt::default();
        let mut got = false;
        if let Some(get_opt) = vt.GetOption {
            got = unsafe {
                get_opt(
                    enc,
                    ENCODER_OPTION_SVC_ENCODE_PARAM_EXT,
                    &mut actual as *mut SEncParamExt as *mut std::ffi::c_void,
                )
            } == 0;
        }
        let real = if got {
            Actual {
                threads: actual.iMultipleThreadIdc,
                slices: actual.sSpatialLayers[0].sSliceArgument.uiSliceNum,
                bitrate: actual.iTargetBitrate,
                intra_period: actual.uiIntraPeriod,
                rc_mode: actual.iRCMode,
                usage: actual.iUsageType,
                entropy: actual.iEntropyCodingModeFlag,
                frame_skip: actual.bEnableFrameSkip,
            }
        } else {
            Actual {
                threads: param.iMultipleThreadIdc,
                slices: param.sSpatialLayers[0].sSliceArgument.uiSliceNum,
                bitrate: param.iTargetBitrate,
                intra_period: param.uiIntraPeriod,
                rc_mode: param.iRCMode,
                usage: param.iUsageType,
                entropy: param.iEntropyCodingModeFlag,
                frame_skip: param.bEnableFrameSkip,
            }
        };
        Ok(real)
    }

    /// 编码一帧 I420，把 Annex B 拼成一整段写进 `out`。返回 (是否 IDR, 是否有输出)。
    pub unsafe fn encode(
        enc: *mut ISVCEncoder,
        pic: &SSourcePicture,
        bs: &mut SFrameBSInfo,
        out: &mut Vec<u8>,
    ) -> Result<(bool, bool), String> {
        let vt = unsafe { vtbl(enc) }.ok_or_else(|| "openh264 编码器 vtable 为空".to_string())?;
        let encode_frame = vt
            .EncodeFrame
            .ok_or_else(|| "openh264 缺少 EncodeFrame（版本不匹配）".to_string())?;

        // SFrameBSInfo 必须每帧清零：编码器只填它用到的元素，
        // 上一帧留下的 iLayerNum/pBsBuf 会让拼接读到野指针。
        *bs = SFrameBSInfo::default();

        let ret = unsafe { encode_frame(enc, pic, bs) };
        if ret != 0 {
            return Err(format!("openh264 编码失败（{}）", code_text(ret)));
        }

        out.clear();
        let frame_type: EVideoFrameType = bs.eFrameType;
        let layer_num = bs.iLayerNum.clamp(0, bs.sLayerInfo.len() as i32) as usize;
        for layer in &bs.sLayerInfo[..layer_num] {
            let nal_count = layer.iNalCount.max(0) as usize;
            if layer.pBsBuf.is_null() || layer.pNalLengthInByte.is_null() || nal_count == 0 {
                continue;
            }
            let lens = unsafe { std::slice::from_raw_parts(layer.pNalLengthInByte, nal_count) };
            // pBsBuf 指向编码器内部缓冲，下一次 EncodeFrame 就会被覆盖 —— 必须立刻拷走。
            let mut offset = 0usize;
            let total: usize = lens.iter().filter(|n| **n > 0).map(|n| *n as usize).sum();
            out.reserve(total);
            for &len in lens {
                if len <= 0 {
                    continue;
                }
                let start = unsafe { layer.pBsBuf.add(offset) };
                out.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(start, len as usize)
                });
                offset += len as usize;
            }
        }

        // 跳过/空帧：iLayerNum 为 0 或 eFrameType 是 skip。bEnableFrameSkip=false 时
        // 正常不会出现，但真出现了也不能报错（会让 remote.rs 把编码器重建）。
        let produced = !out.is_empty();
        let key = frame_type == videoFrameTypeIDR
            || (frame_type != videoFrameTypeSkip && out_contains_nal_type(out, 5));
        Ok((key && produced, produced))
    }

    /// 这段 Annex B 里有没有 IDR（NAL type 5）。有些版本 IDR 帧的 eFrameType 只报
    /// IPMixed，多一层判断不吃亏。
    fn out_contains_nal_type(data: &[u8], want: u8) -> bool {
        let mut pos = 0usize;
        while pos + 2 < data.len() {
            if data[pos] == 0 && data[pos + 1] == 0 && data[pos + 2] == 1 {
                if let Some(&h) = data.get(pos + 3) {
                    if h & 0x1f == want {
                        return true;
                    }
                }
                pos += 3;
            } else {
                pos += 1;
            }
        }
        false
    }

    pub unsafe fn force_idr(enc: *mut ISVCEncoder) -> bool {
        let Some(vt) = (unsafe { vtbl(enc) }) else {
            return false;
        };
        let Some(force) = vt.ForceIntraFrame else {
            return false;
        };
        // true = 要求真正的 IDR（false 只强制 I 帧，客户端拿不到可解码起点）。
        unsafe { force(enc, true) == 0 }
    }

    pub unsafe fn close(enc: *mut ISVCEncoder) {
        if enc.is_null() {
            return;
        }
        if let Some(vt) = unsafe { vtbl(enc) } {
            if let Some(uninit) = vt.Uninitialize {
                unsafe { uninit(enc) };
            }
        }
        unsafe { Api::WelsDestroySVCEncoder(enc) };
    }
}

/// NV12 → I420 的行分带转换（每段自己一块互不重叠的目标缓冲）。
///
/// NV12 的 UV 是交织的（U0 V0 U1 V1…），I420 是两张独立平面。屏幕共享 1440p 一帧
/// 要搬 5.5MB，单线程 ~2ms、正好吃掉 60fps 预算的 1/8，所以按行分带并行；
/// 目标缓冲是复用的成员（`SwEncoder::i420`），这里只拿到裸切片。
#[allow(clippy::too_many_arguments)]
fn convert_band(
    src: &[u8],
    stride: usize,
    w: usize,
    h: usize,
    y0: usize,
    rows: usize,
    y: &mut [u8],
    u: &mut [u8],
    v: &mut [u8],
) {
    let uv_base = h * stride;
    for r in 0..rows {
        let sy = y0 + r;
        // Y：同尺寸、同布局，整行 memcpy 就行（stride != width 时也只搬有效像素）。
        let s = &src[sy * stride..sy * stride + w];
        let d = &mut y[r * w..r * w + w];
        d.copy_from_slice(s);
        if sy & 1 == 0 {
            let urow = &src[uv_base + (sy / 2) * stride..uv_base + (sy / 2) * stride + w];
            let du = &mut u[(r / 2) * (w / 2)..(r / 2) * (w / 2) + w / 2];
            let dv = &mut v[(r / 2) * (w / 2)..(r / 2) * (w / 2) + w / 2];
            for (i, pair) in urow.chunks_exact(2).enumerate() {
                du[i] = pair[0];
                dv[i] = pair[1];
            }
        }
    }
}

/// 可调策略。线上只用 `default()`，其余取值只给 `#[cfg(test)]` 的 bench 用来做实验。
#[derive(Clone, Copy)]
struct Tuning {
    cabac: bool,
    slices: Option<u32>,
    qp_max: i32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            // 实测 CAVLC 比 CABAC 快约 3~5%，屏幕内容在 15Mbps 下不缺这点压缩率。
            cabac: false,
            // 默认 slice 数交给构造函数按「min(请求线程, 8)」算。
            slices: None,
            // 给 RC 留 QP 余量（见 configure 里的注释）。
            qp_max: 51,
        }
    }
}

/// CPU 软编后端（openh264）。
pub struct SwEncoder {
    enc: *mut ISVCEncoder,
    /// 复用的 I420 平面（Y + U + V 连续一块，永不 resize：地址会被 SSourcePicture 持有）。
    i420: Vec<u8>,
    y_len: usize,
    ch_len: usize,
    w: usize,
    h: usize,
    /// 与 openh264 侧一致的帧率（夹在 1..=60）和码率，算时间戳/预分配用。
    fps: u32,
    bitrate: u32,
    /// 复用的 SFrameBSInfo（8KB 左右，放栈上没必要，放成员避免每帧重新分布）。
    bs: Box<SFrameBSInfo>,
    pts_ms: i64,
    pending_idr: bool,
    /// 请求的线程数（super::threads()）
    threads_req: usize,
    /// 真实生效的线程数 / slice 数（初始化后从 C 侧读回来），label 与排障用
    #[allow(dead_code)]
    threads: u16,
    #[allow(dead_code)]
    slices: u32,
    #[allow(dead_code)]
    cabac: bool,
    label: String,
    frames: u64,
    /// 最近一次各阶段耗时（毫秒）：转化 / 编码，排障用。
    pub last_convert_ms: f32,
    pub last_encode_ms: f32,
}

// 编码器句柄是裸指针，但 openh264 的 encoder 本身不绑定调用线程，
// 我们的 API 只有 &mut self（同一时刻只有一个线程能用），所以是安全的。
unsafe impl Send for SwEncoder {}

impl SwEncoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
        Self::with_tuning(cfg, Tuning::default())
    }

    /// 只切熵编码（bench 对比 CAVLC / CABAC 用）。
    #[cfg(test)]
    fn with_entropy(cfg: &EncoderConfig, entropy_cabac: bool) -> Result<Self, String> {
        Self::with_tuning(
            cfg,
            Tuning {
                cabac: entropy_cabac,
                ..Tuning::default()
            },
        )
    }

    /// 真正的构造函数：策略可在测试里调（slice 数 / QP 上限），线上只走 `default()`。
    fn with_tuning(cfg: &EncoderConfig, tuning: Tuning) -> Result<Self, String> {
        if cfg.width < 16 || cfg.height < 16 {
            return Err(format!(
                "分辨率太小，无法 H.264 编码：{}x{}",
                cfg.width, cfg.height
            ));
        }
        let threads_req = super::threads();
        // 默认 slice 数 = min(请求线程, 8)：openh264 的编码线程上限是 4，
        // 每条编码线程分到 2 条 slice 时负载最匀（实测 1440p：8 slice 18.9ms /
        // 4 slice 20.0ms / 16 slice 28.4ms / 2 slice 29.8ms，见 bench_sw_slice_tuning）。
        let slices = tuning.slices.unwrap_or((threads_req as u32).min(8).max(1));
        let params = internal::Params {
            width: cfg.width,
            height: cfg.height,
            fps: cfg.fps,
            bitrate_bps: cfg.bitrate_bps,
            threads: threads_req as u16,
            slices,
            entropy_cabac: tuning.cabac,
            qp_max: tuning.qp_max,
        };
        let (enc, actual) = unsafe { internal::open(&params)? };

        let w = cfg.width as usize;
        let h = cfg.height as usize;
        let y_len = w * h;
        let ch_len = (w / 2) * (h / 2);
        // 一次性分配，之后每帧只往里写（见模块注释坑 3）。
        let mut i420 = Vec::new();
        i420
            .try_reserve_exact(y_len + ch_len * 2)
            .map_err(|_| format!("CPU 软编缓冲分配失败（需要 {} 字节）", y_len + ch_len * 2))?;
        i420.resize(y_len + ch_len * 2, 0);

        let label = format!(
            "CPU 软编 · openh264 {} · {} 线程（请求 {}，{} slice，{}）",
            version_short(),
            actual.threads,
            threads_req,
            actual.slices,
            if actual.entropy == 0 { "CAVLC" } else { "CABAC" }
        );

        Ok(Self {
            enc,
            i420,
            y_len,
            ch_len,
            w,
            h,
            fps: cfg.fps.clamp(1, 60),
            bitrate: cfg.bitrate_bps,
            bs: Box::new(SFrameBSInfo::default()),
            pts_ms: 0,
            pending_idr: false,
            threads_req,
            threads: actual.threads,
            slices: actual.slices,
            cabac: actual.entropy != 0 || tuning.cabac,
            label,
            frames: 0,
            last_convert_ms: 0.0,
            last_encode_ms: 0.0,
        })
    }

    pub fn label(&self) -> String {
        self.label.clone()
    }

    /// 真实生效的编码线程数（openh264 的 MAX_THREADS_NUM=4 会把请求夹小）。
    #[allow(dead_code)]
    pub fn threads(&self) -> u16 {
        self.threads
    }

    /// 请求的线程数（super::threads()）。
    #[allow(dead_code)]
    pub fn threads_requested(&self) -> usize {
        self.threads_req
    }

    #[allow(dead_code)]
    pub fn slices(&self) -> u32 {
        self.slices
    }

    pub fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        let st = stride as usize;
        if st < self.w {
            return Err(format!(
                "NV12 行跨度 {} 小于画面宽度 {}",
                stride, self.w
            ));
        }
        let need = st * self.h + st * (self.h / 2);
        if nv12.len() < need {
            return Err(format!(
                "NV12 数据长度不足：需要 {} 字节（{}x{}，跨度 {}），实际 {}",
                need,
                self.w,
                self.h,
                stride,
                nv12.len()
            ));
        }

        let t_conv = std::time::Instant::now();
        self.nv12_to_i420(nv12, st);
        self.last_convert_ms = t_conv.elapsed().as_secs_f32() * 1000.0;

        let mut pic = SSourcePicture::default();
        pic.iColorFormat = videoFormatI420;
        pic.iPicWidth = self.w as i32;
        pic.iPicHeight = self.h as i32;
        // I420 的色度平面每行只有 width/2 个样本（openh264 官方 sample 也是
        // iStride[1] = iStride[2] = iStride[0] >> 1）。这里要是写成 width，
        // openh264 会按 width 去读色度行 → 越界读直接 0xC0000005。
        pic.iStride = [
            self.w as i32,
            (self.w / 2) as i32,
            (self.w / 2) as i32,
            0,
        ];
        pic.uiTimeStamp = self.pts_ms;
        self.pts_ms += (1000.0 / self.cfg_fps() as f32) as i64;

        // I420 缓冲的地址在 new() 里定死（永不 resize），每帧重算一次指针够了。
        let base = self.i420.as_mut_ptr();
        pic.pData[0] = base;
        pic.pData[1] = unsafe { base.add(self.y_len) };
        pic.pData[2] = unsafe { base.add(self.y_len + self.ch_len) };
        pic.pData[3] = std::ptr::null_mut();

        let t_enc = std::time::Instant::now();
        let enc = self.enc;
        let mut out = Vec::with_capacity(self.out_hint());
        let (key, produced) = unsafe { internal::encode(enc, &pic, &mut self.bs, &mut out)? };
        self.last_encode_ms = t_enc.elapsed().as_secs_f32() * 1000.0;
        self.frames += 1;
        if !produced {
            // 编码器把这帧丢了（正常不会：bEnableFrameSkip=false）。
            // 强制关键帧的请求还挂着，下一帧继续兑现，别清标记。
            return Ok(Vec::new());
        }
        self.pending_idr = false;
        // 一帧一段 Annex B：openh264 每个 IDR 都会自己带 SPS/PPS（eSpsPpsIdStrategy
        // 默认 INCREASING_ID，WriteSsvcParaset 在每帧 IDR 前写），所以客户端任何
        // 时刻收到一个 IDR 都能直接入流，不需要我们额外补 SPS/PPS。
        Ok(vec![Chunk { data: out, key }])
    }

    pub fn force_keyframe(&mut self) -> bool {
        // ForceIntraFrame(true) 作用于**下一帧**：返回 true 表示请求已被接受，
        // 下一帧编码结果一定是 IDR（self_test 就是靠这个验证的）。
        let ok = unsafe { internal::force_idr(self.enc) };
        if ok {
            self.pending_idr = true;
        }
        ok
    }

    /// 是否还有未兑现的强制关键帧请求。
    #[allow(dead_code)]
    pub fn keyframe_pending(&self) -> bool {
        self.pending_idr
    }

    fn cfg_fps(&self) -> u32 {
        // 与 openh264 侧一致：fps 夹在 1..=60（MAX_FRAME_RATE）。
        self.fps
    }

    fn out_hint(&self) -> usize {
        // 一帧码流 ≈ 码率/fps；IDR 会是几倍，留 3 倍余量，只影响预分配大小。
        let per_frame = (self.bitrate / self.fps.max(1)) as usize;
        (per_frame.saturating_mul(3)).max(64 * 1024)
    }

    /// NV12 → I420，按行分带多线程；目标缓冲复用。
    fn nv12_to_i420(&mut self, nv12: &[u8], stride: usize) {
        let (w, h) = (self.w, self.h);
        let (y_plane, rest) = self.i420.split_at_mut(self.y_len);
        let (u_plane, v_plane) = rest.split_at_mut(self.ch_len);

        // 分带：1440p 走 12~16 带；小画面单线程（线程创建比转换还贵）。
        let bands = if h >= 240 && w >= 320 {
            self.threads_req.min((h / 32).max(1)).min(16)
        } else {
            1
        };
        let mut bounds: Vec<(usize, usize)> = Vec::with_capacity(bands);
        for b in 0..bands {
            // 带边界按偶数行切：UV 是 2x2 下采样，边界必须落在偶数行。
            let y0 = (h * b / bands) & !1;
            let y1 = if b + 1 == bands {
                h
            } else {
                (h * (b + 1) / bands) & !1
            }
            .min(h);
            if y1 > y0 {
                bounds.push((y0, y1));
            }
        }

        // 每带拿一段互不重叠的 &mut：用 split_at_mut 顺着切，不需要 unsafe。
        let mut y_rest = y_plane;
        let mut u_rest = u_plane;
        let mut v_rest = v_plane;
        let mut parts = Vec::with_capacity(bounds.len());
        for (y0, y1) in bounds {
            let rows = y1 - y0;
            let (ys, yt) = y_rest.split_at_mut(rows * w);
            y_rest = yt;
            let (us, ut) = u_rest.split_at_mut((rows / 2) * (w / 2));
            u_rest = ut;
            let (vs, vt) = v_rest.split_at_mut((rows / 2) * (w / 2));
            v_rest = vt;
            parts.push((y0, rows, ys, us, vs));
        }

        if parts.len() <= 1 {
            for (y0, rows, ys, us, vs) in parts {
                convert_band(nv12, stride, w, h, y0, rows, ys, us, vs);
            }
            return;
        }
        // scope 保证 join：返回时所有带都写完了。
        std::thread::scope(|s| {
            for (y0, rows, ys, us, vs) in parts {
                s.spawn(move || convert_band(nv12, stride, w, h, y0, rows, ys, us, vs));
            }
        });
    }
}

impl Drop for SwEncoder {
    fn drop(&mut self) {
        // Uninitialize 会停掉 openh264 内部的 slice 线程池；DestroyEncoder 释放对象。
        unsafe { internal::close(self.enc) };
        self.enc = std::ptr::null_mut();
    }
}

// 这几个只在内部用，但 label/probe 里要用到，做成小工具。
#[allow(dead_code)]
impl SwEncoder {
    fn entropy(&self) -> &'static str {
        if self.cabac {
            "CABAC"
        } else {
            "CAVLC"
        }
    }
    pub fn frames_encoded(&self) -> u64 {
        self.frames
    }
}

/// openh264 编译进来的版本号（例如 2.6.0）。
fn version() -> (u32, u32, u32) {
    let v = unsafe { Api::WelsGetCodecVersion() };
    (v.uMajor, v.uMinor, v.uRevision)
}

fn version_short() -> String {
    let (a, b, c) = version();
    format!("{a}.{b}.{c}")
}

/// 排障用：openh264 版本、请求线程数、以及编译期线程上限提示。
#[allow(dead_code)]
#[allow(dead_code)] // 排障入口：由 venc::probe_report（enc_probe 测试）调用
pub fn probe() -> String {
    let (a, b, c) = version();
    let req = super::threads();
    format!(
        "openh264 {a}.{b}.{c}（源码静态编译，无运行时 DLL）；请求 {req} 线程，\
         openh264 编译期 MAX_THREADS_NUM=4 会把编码线程夹到 ≤4；\
         可用 slice 并行 + NV12→I420 分带并行"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 合成画面：渐变 + 棋盘噪声（全黑/纯色图编出来只有几十字节，测不出真实速度）。
    fn synth_frame(w: usize, h: usize, stride: usize, tick: usize) -> Vec<u8> {
        let mut f = vec![0u8; stride * h + stride * (h / 2)];
        for y in 0..h {
            let row = y * stride;
            for x in 0..w {
                let checker = ((((x + tick) >> 3) ^ (y >> 3)) & 1) * 28;
                // 横向渐变 + 一条随时间移动的亮带：保证有运动，P 帧也编得出东西。
                let band = if (x + tick * 4) % 320 < 32 { 90 } else { 0 };
                f[row + x] = (((x * 191) / w + (y * 127) / h + checker + band) % 200 + 20) as u8;
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let i = stride * h + y * stride + x * 2;
                f[i] = (((x * 3 + tick) % 160) + 40) as u8;
                f[i + 1] = (((y * 5 + tick) % 160) + 40) as u8;
            }
        }
        f
    }

    /// 「像真实桌面」的画面：静态壁纸渐变 + 网格，右上角一块会动的窗口（滚动文字）。
    ///
    /// 为什么要它：`synth_frame` 是每像素每帧都变的对抗性内容，码率必然超 CBR 目标；
    /// 真实屏幕共享里绝大多数宏块是「没变的跳过块」，只有在动的窗口才吃肉。
    /// 用它才能看出 CBR 到底守不守得住。
    fn synth_desktop(w: usize, h: usize, stride: usize, tick: usize) -> Vec<u8> {
        let mut f = vec![0u8; stride * h + stride * (h / 2)];
        // 会动的窗口区域
        let (wx0, wy0) = (w / 3, h / 6);
        let (wx1, wy1) = (wx0 + w / 3, wy0 + h / 2);
        for y in 0..h {
            let row = y * stride;
            for x in 0..w {
                // 静态背景：斜渐变 + 每 80px 一条细网格线
                let mut v = ((x * 90) / w + (y * 60) / h) as i32 + 30;
                if x % 80 == 0 || y % 80 == 0 {
                    v += 40;
                }
                // 动窗口：滚动条纹（模拟滚动的文字行），每帧向左移动 6px
                if x >= wx0 && x < wx1 && y >= wy0 && y < wy1 {
                    let lx = (x - wx0 + tick * 6) % 64;
                    let ly = (y - wy0) % 22;
                    v = if ly < 14 && lx < 44 { 230 } else { 40 };
                }
                f[row + x] = v.clamp(16, 235) as u8;
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                f[stride * h + y * stride + x * 2] = 110;
                f[stride * h + y * stride + x * 2 + 1] = 140;
            }
        }
        f
    }

    /// 从 Annex B 里找 SPS，读出 (profile_idc, level_idc)：确认写出去的是
    /// Baseline(66) 还是 High(100)——这决定老手机能不能硬解。
    fn sps_profile(data: &[u8]) -> Option<(u8, u8)> {
        let mut pos = 0usize;
        while pos + 6 < data.len() {
            if data[pos] == 0
                && data[pos + 1] == 0
                && data[pos + 2] == 1
                && data[pos + 3] & 0x1f == 7
            {
                // NAL 头之后依次是 profile_idc、constraint flags、level_idc
                return Some((data[pos + 4], data[pos + 6]));
            }
            pos += 1;
        }
        None
    }

    #[test]
    fn version_and_threads_are_real() {
        // 不带 ignored：不初始化编码器，只验证版本接口和线程预算能跑。
        let s = probe();
        assert!(s.contains("openh264"), "probe 必须报 openh264 版本：{s}");
        let t = super::super::threads();
        assert!(t >= 1 && t <= 16, "线程预算越界：{t}");
    }

    #[test]
    #[ignore]
    fn probe_sw() {
        let (a, b, c) = version();
        println!("=== probe_sw ===");
        println!("openh264 版本：{a}.{b}.{c}");
        println!("逻辑核数：{}", std::thread::available_parallelism().map(|v| v.get()).unwrap_or(0));
        println!("super::threads()（请求线程）= {}", super::super::threads());
        println!("probe() = {}", probe());

        let cfg = EncoderConfig::new(1280, 720, 60, 8_000_000);
        match SwEncoder::new(&cfg) {
            Ok(enc) => {
                println!("label = {}", enc.label());
                println!(
                    "真实编码线程 = {}（请求 {}），slice = {}，熵编码 = {}",
                    enc.threads(),
                    enc.threads_requested(),
                    enc.slices(),
                    enc.entropy()
                );
                println!("实际编码器线程数 > 1：{}", enc.threads() > 1);
            }
            Err(e) => panic!("初始化失败：{e}"),
        }
    }

    /// CAVLC vs CABAC 实测对比（屏幕共享低延迟到底选哪个，用数据说话）。
    ///
    /// 结论见 `bench_sw_entropy_compare` 的输出；默认实现选 CAVLC 是因为
    /// 屏幕内容（大片平坦区域 + 细线条）在低复杂度模式下 CAVLC 更快，
    /// 而 CABAC 省的那点码率在 CBR 15Mbps 下没意义。
    #[test]
    #[ignore]
    fn bench_sw_entropy_compare() {
        println!("=== bench_sw_entropy_compare ===");
        for (w, h, fps, bps) in [
            (2560u32, 1440u32, 60u32, 15_000_000u32),
            (1920u32, 1080u32, 60u32, 10_000_000u32),
        ] {
            let cfg = EncoderConfig::new(w, h, fps, bps);
            let stride = (w as usize + 63) & !63;
            let target = (bps as f32 / 8.0) / fps as f32;
            println!("--- {w}x{h}@{fps} {}Mbps，CBR 目标 ≈ {target:.0} 字节/帧", bps / 1_000_000);
            for cabac in [false, true] {
                let mut enc = match SwEncoder::with_entropy(&cfg, cabac) {
                    Ok(e) => e,
                    Err(e) => {
                        println!("{} 初始化失败：{e}", if cabac { "CABAC" } else { "CAVLC" });
                        continue;
                    }
                };
                // 预热 2 帧，让 RC/线程池进入稳态
                for i in 0..2 {
                    let f = synth_frame(w as usize, h as usize, stride, i);
                    let _ = enc.encode_nv12(&f, stride as u32);
                }
                let n = 16usize;
                let mut sum = 0f32;
                let mut bytes = 0usize;
                let mut worst = 0f32;
                for i in 0..n {
                    let f = synth_frame(w as usize, h as usize, stride, i);
                    let t = std::time::Instant::now();
                    let chunks = enc.encode_nv12(&f, stride as u32).expect("编码失败");
                    let ms = t.elapsed().as_secs_f32() * 1000.0;
                    sum += ms;
                    worst = worst.max(ms);
                    bytes += chunks.iter().map(|c| c.data.len()).sum::<usize>();
                }
                let avg = sum / n as f32;
                println!(
                    "{:<5}: {:6.2} ms/帧（{:.1} fps），最慢 {:6.2} ms，平均 {:.0} 字节/帧（目标的 {:.2} 倍），线程 {}，slice {}",
                    enc.entropy(),
                    avg,
                    1000.0 / avg.max(0.001),
                    worst,
                    bytes as f32 / n as f32,
                    (bytes as f32 / n as f32) / target,
                    enc.threads(),
                    enc.slices()
                );
            }
        }
    }

    /// 走上层真实入口：`venc::build("sw")` → `venc::self_test()` → label。
    ///
    /// 这条测试把「交付契约」钉死：mode="software" 只会选 sw（`chain()` 返回 ["sw"]），
    /// self_test 会喂 1~6 帧噪声渐变图要求产出 >0、再 `force_keyframe()` 要求下一帧 key。
    /// 只要这条过了，remote.rs 里 `VideoEncoder::new("software", …)` 这条兜底路就是通的。
    #[test]
    #[ignore]
    fn integration_build_sw() {
        println!("=== integration_build_sw（venc::VideoEncoder::new(\"software\")）===");
        for (w, h, fps, bps) in [
            (2560u32, 1440u32, 60u32, 15_000_000u32),
            (1280u32, 720u32, 30u32, 4_000_000u32),
        ] {
            let cfg = EncoderConfig::new(w, h, fps, bps);
            match super::super::VideoEncoder::new("software", cfg) {
                Ok(enc) => {
                    println!(
                        "{w}x{h}@{fps}：自检通过 → hardware()={}，label=\"{}\"",
                        enc.hardware(),
                        enc.label()
                    );
                    assert!(!enc.hardware(), "sw 后端不能自称硬件");
                }
                Err(e) => panic!("{w}x{h} 软编自检失败：{e}"),
            }
        }
    }

    /// 真实桌面型内容下的码率/速度（对抗性 `synth_frame` 之外的对照）。
    ///
    /// 结果决定「CBR 在真实屏幕上守不守得住」：静态区域会被编成跳过块，码率应该
    /// 稳稳落在目标附近；如果这里都超 1.5 倍，才需要动 QP/码率策略。
    #[test]
    #[ignore]
    fn bench_sw_desktop_like() {
        println!("=== bench_sw_desktop_like（静态壁纸 + 一块滚动窗口）===");
        for (w, h, fps, bps) in [
            (2560u32, 1440u32, 60u32, 15_000_000u32),
            (1920u32, 1080u32, 30u32, 8_000_000u32),
        ] {
            let cfg = EncoderConfig::new(w, h, fps, bps);
            let stride = (w as usize + 63) & !63;
            let target = (bps as f32 / 8.0) / fps as f32;
            let mut enc = SwEncoder::new(&cfg).expect("初始化失败");
            for i in 0..2 {
                let f = synth_desktop(w as usize, h as usize, stride, i);
                let _ = enc.encode_nv12(&f, stride as u32);
            }
            let n = 30usize;
            let mut sum = 0f32;
            let mut bytes = 0usize;
            let mut worst = 0f32;
            for i in 0..n {
                let f = synth_desktop(w as usize, h as usize, stride, i);
                let t = std::time::Instant::now();
                let chunks = enc.encode_nv12(&f, stride as u32).expect("编码失败");
                let ms = t.elapsed().as_secs_f32() * 1000.0;
                sum += ms;
                worst = worst.max(ms);
                bytes += chunks.iter().map(|c| c.data.len()).sum::<usize>();
            }
            let avg = sum / n as f32;
            let per_frame = bytes as f32 / n as f32;
            println!(
                "{w}x{h}@{fps} {}Mbps：{:6.2} ms/帧（{:.1} fps），最慢 {:5.2} ms，平均 {:.0} 字节/帧 = {:.0}kbps（CBR 目标 {:.0}kbps，{:.2} 倍）",
                bps / 1_000_000,
                avg,
                1000.0 / avg.max(0.001),
                worst,
                per_frame,
                per_frame * 8.0 * fps as f32 / 1000.0,
                bps as f32 / 1000.0,
                per_frame / target
            );
        }
    }

    /// 2560x1440@60 15Mbps，30 帧：打印每帧 ms / 字节 / 是否 key / 并行度，
    /// 并验证 force_keyframe 之后一帧真的是 IDR。
    #[test]
    #[ignore]
    fn bench_sw() {
        let (w, h, fps, bps) = (2560u32, 1440u32, 60u32, 15_000_000u32);
        let cfg = EncoderConfig::new(w, h, fps, bps);
        let mut enc = SwEncoder::new(&cfg).expect("初始化 1440p openh264 失败");
        println!("=== bench_sw ===");
        println!("{}x{}@{}fps {}Mbps", w, h, fps, bps / 1_000_000);
        println!("label = {}", enc.label());
        println!(
            "编码线程（真实/请求）= {}/{}，slice = {}，熵编码 = {}",
            enc.threads(),
            enc.threads_requested(),
            enc.slices(),
            enc.entropy()
        );

        let stride = (w as usize + 63) & !63; // 故意给一个 != width 的跨度（64 对齐）
        // 预热：真编两帧（首帧是 IDR、RC 要进入状态、openh264 内部 slice 线程池要热起来）。
        for i in 0..2 {
            let f = synth_frame(w as usize, h as usize, stride, i);
            let chunks = enc.encode_nv12(&f, stride as u32).expect("预热编码失败");
            if i == 0 {
                // 首帧就是 IDR，SPS 一定在里面：顺便把 profile/level 打出来，
                // 这是「客户端到底能不能硬解」的关键信息（CAVLC → Baseline 66）。
                if let Some((profile, level)) = chunks.iter().find_map(|c| sps_profile(&c.data)) {
                    println!(
                        "首帧 SPS：profile_idc={profile}（{}），level_idc={level}",
                        match profile {
                            66 => "Baseline",
                            77 => "Main",
                            100 => "High",
                            _ => "其它",
                        }
                    );
                }
            }
        }

        let mut total_bytes = 0usize;
        let mut keys = 0usize;
        let mut worst = 0f32;
        let mut sum = 0f32;
        // 每帧单独量进程 CPU 时间：合成测试图本身是单线程 CPU 活，混进整体墙钟
        // 会把并行度算低（第一版就踩了这个坑，整体算出来只有 1.6 倍）。
        let mut cpu_frame_sum = 0f64;
        let n = 30usize;
        for i in 0..n {
            let f = synth_frame(w as usize, h as usize, stride, i);
            let cpu0 = process_cpu_ms();
            let t = std::time::Instant::now();
            let chunks = enc.encode_nv12(&f, stride as u32).expect("编码失败");
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            let cpu_delta = process_cpu_ms() - cpu0;
            cpu_frame_sum += cpu_delta;
            let bytes: usize = chunks.iter().map(|c| c.data.len()).sum();
            let key = chunks.iter().any(|c| c.key);
            total_bytes += bytes;
            keys += key as usize;
            sum += ms;
            worst = worst.max(ms);
            println!(
                "frame {:02}: {:6.2} ms（转化 {:4.2} + 编码 {:5.2}）{:6} 字节 key={} 并行 {:.2}x",
                i,
                ms,
                enc.last_convert_ms,
                enc.last_encode_ms,
                bytes,
                key,
                if ms > 0.01 { cpu_delta / ms as f64 } else { 0.0 }
            );
        }
        let avg = sum / n as f32;
        // 平均并行度 = 每帧进程 CPU 合计 / 每帧墙钟合计。1.0 = 纯单核。
        let parallel = if sum > 0.01 { cpu_frame_sum / sum as f64 } else { 0.0 };

        println!("--- 汇总 ---");
        println!(
            "平均 {avg:.2} ms/帧，最慢 {worst:.2} ms，等效 {:.1} fps",
            1000.0 / avg.max(0.001)
        );
        println!("是否达到 30fps（单帧 < 33ms）：{}", avg < 33.0);
        println!(
            "总输出 {} 字节 / {} 帧，平均 {:.0} 字节/帧（CBR 目标 ≈ {:.0} 字节/帧），IDR {} 个",
            total_bytes,
            n,
            total_bytes as f32 / n as f32,
            (bps as f32 / 8.0) / fps as f32,
            keys
        );
        println!(
            "实测并行度：每帧进程 CPU 合计 {:.0} ms / 编码墙钟合计 {:.0} ms = {:.2} 倍（编码线程 {}，转换分带 {}）",
            cpu_frame_sum,
            sum,
            parallel,
            enc.threads(),
            if h >= 240 {
                super::super::threads().min((h as usize / 32).max(1)).min(16)
            } else {
                1
            }
        );
        println!(
            "（注：Windows 进程 CPU 时间是 15.6ms 粒度，单帧那一列的并行度会抖 ±20%，以这里的累计值为准）"
        );

        // 强制关键帧必须真的生效（venc::self_test 依赖它）
        let before = enc.frames_encoded();
        let ok = enc.force_keyframe();
        let f = synth_frame(w as usize, h as usize, stride, 99);
        let chunks = enc.encode_nv12(&f, stride as u32).expect("强制关键帧后编码失败");
        let is_key = chunks.iter().any(|c| c.key);
        let has_sps = chunks.iter().any(|c| sps_profile(&c.data).is_some());
        println!(
            "force_keyframe() = {ok}，之后一帧 key = {is_key}，带 SPS/PPS = {has_sps}（帧数 {} -> {}，pending={}）",
            before,
            enc.frames_encoded(),
            enc.keyframe_pending()
        );
        assert!(ok, "force_keyframe 必须返回 true");
        assert!(is_key, "force_keyframe 之后的一帧必须是关键帧");
        assert!(has_sps, "强制出来的 IDR 必须自带 SPS（否则客户端中途入流会黑屏）");
        assert!(avg < 33.0, "1440p 平均单帧 {avg:.1} ms，没达到 30fps");
    }

    /// slice 数 / QP 上限对 1440p 吞吐与码率的影响（选出线上默认值的依据）。
    ///
    /// openh264 的多线程是 slice 级并行：slice 太少有的线程会闲，太多同步开销又上来；
    /// QP 上限决定 RC 能不能在不丢帧的前提下顶住 CBR 目标。
    #[test]
    #[ignore]
    fn bench_sw_slice_tuning() {
        let (w, h, fps, bps) = (2560u32, 1440u32, 60u32, 15_000_000u32);
        let cfg = EncoderConfig::new(w, h, fps, bps);
        let stride = (w as usize + 63) & !63;
        let frames: Vec<Vec<u8>> = (0..12)
            .map(|i| synth_frame(w as usize, h as usize, stride, i))
            .collect();
        println!("=== bench_sw_slice_tuning === {w}x{h}@{fps} {}Mbps", bps / 1_000_000);
        println!(
            "列含义：slice=切成几条 / qp_max=QP 上限（0=C 侧默认[26,35]） / ms / fps / 并行度 / 平均字节"
        );
        for qp_max in [0i32, 51] {
            for slices in [2u32, 4, 8, 16] {
                let tuning = Tuning {
                    cabac: false,
                    slices: Some(slices),
                    qp_max,
                };
                let mut enc = match SwEncoder::with_tuning(&cfg, tuning) {
                    Ok(e) => e,
                    Err(e) => {
                        println!("slice={slices:<2} qp_max={qp_max:<2} 初始化失败：{e}");
                        continue;
                    }
                };
                // 预热 2 帧（不计入统计）
                for f in frames.iter().take(2) {
                    let _ = enc.encode_nv12(f, stride as u32);
                }
                let mut sum = 0f32;
                let mut bytes = 0usize;
                let mut cpu = 0f64;
                let n = frames.len() - 2;
                for f in frames.iter().skip(2) {
                    let c0 = process_cpu_ms();
                    let t = std::time::Instant::now();
                    let chunks = enc.encode_nv12(f, stride as u32).expect("编码失败");
                    sum += t.elapsed().as_secs_f32() * 1000.0;
                    cpu += process_cpu_ms() - c0;
                    bytes += chunks.iter().map(|c| c.data.len()).sum::<usize>();
                }
                let avg = sum / n as f32;
                println!(
                    "slice={:<2} qp_max={:<2} {:6.2} ms/帧 {:5.1} fps 并行 {:4.2}x 平均 {:5} 字节（实际 {} slice / {} 线程）",
                    slices,
                    qp_max,
                    avg,
                    1000.0 / avg.max(0.001),
                    if sum > 0.01 { cpu / sum as f64 } else { 0.0 },
                    bytes / n,
                    enc.slices(),
                    enc.threads()
                );
            }
        }
    }

    /// 进程 CPU 时间（毫秒）：Windows 下读 GetProcessTimes，其它平台退回 0。
    #[cfg(windows)]
    fn process_cpu_ms() -> f64 {
        #[repr(C)]
        struct FileTime {
            low: u32,
            high: u32,
        }
        extern "system" {
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn GetProcessTimes(
                h: *mut std::ffi::c_void,
                creation: *mut FileTime,
                exit: *mut FileTime,
                kernel: *mut FileTime,
                user: *mut FileTime,
            ) -> i32;
        }
        unsafe {
            let mut c = FileTime { low: 0, high: 0 };
            let mut e = FileTime { low: 0, high: 0 };
            let mut k = FileTime { low: 0, high: 0 };
            let mut u = FileTime { low: 0, high: 0 };
            let ok = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
            if ok == 0 {
                return 0.0;
            }
            let to_ms = |f: &FileTime| -> f64 {
                let v = (((f.high as u64) << 32) | f.low as u64) as f64;
                v / 10_000.0 // 100ns → ms
            };
            to_ms(&k) + to_ms(&u)
        }
    }

    #[cfg(not(windows))]
    fn process_cpu_ms() -> f64 {
        0.0
    }
}