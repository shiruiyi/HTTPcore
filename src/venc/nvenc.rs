//! NVIDIA NVENC 硬编后端：绕过 Media Foundation，直接调 `nvEncodeAPI64.dll`。
//!
//! 为什么不用 MF：这台机器上「NVIDIA H.264 Encoder MFT」激活成功、ProcessInput 也成功，
//! 就是不吐码流（或者吐 1 字节垃圾），于是整个远程桌面掉到微软软件编码器上，CPU 狂飙、
//! 显卡闲着。OBS 早就不走 MF 了 —— 它直接拿 NVENC SDK，我们照抄这条最小路径：
//!
//! ```text
//! cuInit/cuCtxCreate（CUDA 上下文）
//!   → NvEncodeAPICreateInstance（函数表）
//!   → NvEncOpenEncodeSessionEx(deviceType = CUDA)
//!   → NvEncInitializeEncoder(H.264 CBR / 无 B 帧 / 超低延迟)
//!   → nvEncCreateInputBuffer(NV12) + nvEncCreateBitstreamBuffer
//!   → 每帧: LockInputBuffer → 逐行 memcpy → UnlockInputBuffer
//!           → EncodePicture → LockBitstream（同步模式阻塞到出码流）→ memcpy → Unlock
//! ```
//!
//! 几个**必须**踩准的点（踩错就是崩或者初始化失败，实测过）：
//!
//! 1. `NV_ENCODE_API_FUNCTION_LIST` 的函数指针**顺序**必须和头文件逐字节一致 ——
//!    顺序错一位，`nvEncEncodePicture` 会跳到别的函数上，直接访问违例。这里按
//!    vEncodeAPI.h(API 13.1) 原样抄写，并用 `ffi_layout_matches_header` 测试把
//!    每个字段的 offset 和 C 编译器算出来的值逐个对齐。
//! 2. 每个结构体的 `version` 不能写死：`NvEncodeAPIGetMaxSupportedVersion` 报的是
//!    驱动支持的版本，取 `min(头文件版本, 驱动版本)` 再按 `NVENCAPI_STRUCT_VERSION`
//!    的语义拼（`api | ver<<16 | 0x7<<28`）。版本号不对，驱动直接
//!    `NV_ENC_ERR_INVALID_VERSION`。
//! 3. API 13 把 `NV_ENC_BIT_DEPTH` 改成了显式枚举（`NV_ENC_BIT_DEPTH_8 = 8`，
//!    0 是 INVALID），`chromaFormatIDC` 也必须显式写 1（4:2:0）。这两项留 0，
//!    `NvEncInitializeEncoder` 会拒绝并报 "Unsupported color format." —— 这是个
//!    完全看不出原因的坑，实测只有 driver 的 last-error 字符串会提示。
//! 4. NVENC 的所有调用都要求「当前线程上有一个 current 的 CUDA 上下文」。
//!    会话只在抓屏线程里用，但创建/使用可能不在同一个线程，所以每次进 NVENC 前
//!    push、出来后 pop（`CtxGuard`），而不是假设创建线程一直持有。
//! 5. 同步模式（`enableEncodeAsync = 0`）下 `nvEncLockBitstream` 会阻塞到码流就绪，
//!    这是低延迟直播最省事的路：不用事件、不用轮询、不会积压帧。
//!
//! 输入是系统内存里的 NV12（上层已经用多线程把 BGRA 转好了，三套后端共用一份），
//! 输出是 Annex B 分片；`Chunk.key` 按 `NV_ENC_LOCK_BITSTREAM.pictureType` 判定 IDR，
//! 并额外扫一遍 SPS(0x67) 兜底（`repeatSPSPPS = 1`，每个 IDR 前都会重发 SPS/PPS，
//! 客户端中途接入也能立刻解码）。

use super::{Chunk, EncoderConfig};
use std::ffi::c_void;

// ---------------------------------------------------------------- 版本与常量

/// 本实现照抄的头文件版本（`_probe/nvenc/nvEncodeAPI.h`，API 13.1）。
const NVENCAPI_MAJOR_VERSION: u32 = 13;
const NVENCAPI_MINOR_VERSION: u32 = 1;
/// 头文件里 `NVENCAPI_VERSION` 的打包形式：低字节是主版本，高字节是次版本。
#[allow(dead_code)] // 留作版本对照，运行期用驱动上报的版本协商
const NVENCAPI_VERSION: u32 = NVENCAPI_MAJOR_VERSION | (NVENCAPI_MINOR_VERSION << 24);

/// `NVENCAPI_STRUCT_VERSION(ver)`：api 版本 + 结构体版本号 + 0x7<<28 的魔数。
#[inline]
fn struct_ver(api: u32, ver: u32) -> u32 {
    api | (ver << 16) | (0x7 << 28)
}

/// 少数结构体的版本号额外带 `1<<31`（头文件里 `NV_ENC_CONFIG_VER` /
/// `NV_ENC_INITIALIZE_PARAMS_VER` / `NV_ENC_PIC_PARAMS_VER` / `NV_ENC_LOCK_BITSTREAM_VER`
/// 都是这个写法）。
#[inline]
fn struct_ver_big(api: u32, ver: u32) -> u32 {
    struct_ver(api, ver) | (1 << 31)
}

// 设备类型 / 缓冲格式 / 码控模式……只用到的这些，值照抄头文件。
const NV_ENC_DEVICE_TYPE_CUDA: u32 = 1;
const NV_ENC_BUFFER_FORMAT_NV12: u32 = 0x1;
const NV_ENC_MEMORY_HEAP_AUTOSELECT: u32 = 0;
const NV_ENC_PARAMS_RC_VBR: u32 = 0x1;
const NV_ENC_PARAMS_RC_CBR: u32 = 0x2;
const NV_ENC_MULTI_PASS_DISABLED: u32 = 0;
const NV_ENC_PIC_FLAG_FORCEIDR: u32 = 0x2;
const NV_ENC_PIC_TYPE_IDR: u32 = 0x3;
const NV_ENC_PIC_TYPE_UNKNOWN: u32 = 0xFF;
const NV_ENC_PIC_STRUCT_FRAME: u32 = 0x1;
const NV_ENC_H264_ENTROPY_CODING_MODE_CABAC: u32 = 0x1;
const NV_ENC_BIT_DEPTH_8: u32 = 8;
const NV_ENC_MV_PRECISION_DEFAULT: u32 = 0x0;
const NV_ENC_PARAMS_FRAME_FIELD_MODE_FRAME: u32 = 0x1;
/// 超低延迟调优档位；API 10 之前没有这个字段（结构体里是保留位）。
const NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY: u32 = 3;
const NV_ENC_CAPS_SUPPORTED_RATECONTROL_MODES: u32 = 1;

// NVENCSTATUS：顺序照抄 `_NVENCSTATUS` 枚举（0..=26）。
const NV_ENC_SUCCESS: i32 = 0;
const NV_ENC_ERR_LOCK_BUSY: i32 = 13;
const NV_ENC_ERR_NEED_MORE_INPUT: i32 = 17;
const NV_ENC_ERR_ENCODER_BUSY: i32 = 18;

fn status_name(st: i32) -> &'static str {
    match st {
        0 => "NV_ENC_SUCCESS",
        1 => "NV_ENC_ERR_NO_ENCODE_DEVICE",
        2 => "NV_ENC_ERR_UNSUPPORTED_DEVICE",
        3 => "NV_ENC_ERR_INVALID_ENCODERDEVICE",
        4 => "NV_ENC_ERR_INVALID_DEVICE",
        5 => "NV_ENC_ERR_DEVICE_NOT_EXIST",
        6 => "NV_ENC_ERR_INVALID_PTR",
        7 => "NV_ENC_ERR_INVALID_EVENT",
        8 => "NV_ENC_ERR_INVALID_PARAM",
        9 => "NV_ENC_ERR_INVALID_CALL",
        10 => "NV_ENC_ERR_OUT_OF_MEMORY",
        11 => "NV_ENC_ERR_ENCODER_NOT_INITIALIZED",
        12 => "NV_ENC_ERR_UNSUPPORTED_PARAM",
        13 => "NV_ENC_ERR_LOCK_BUSY",
        14 => "NV_ENC_ERR_NOT_ENOUGH_BUFFER",
        15 => "NV_ENC_ERR_INVALID_VERSION",
        16 => "NV_ENC_ERR_MAP_FAILED",
        17 => "NV_ENC_ERR_NEED_MORE_INPUT",
        18 => "NV_ENC_ERR_ENCODER_BUSY",
        19 => "NV_ENC_ERR_EVENT_NOT_REGISTERD",
        20 => "NV_ENC_ERR_GENERIC",
        21 => "NV_ENC_ERR_INCOMPATIBLE_CLIENT_KEY",
        22 => "NV_ENC_ERR_UNIMPLEMENTED",
        23 => "NV_ENC_ERR_RESOURCE_REGISTER_FAILED",
        24 => "NV_ENC_ERR_RESOURCE_NOT_REGISTERED",
        25 => "NV_ENC_ERR_RESOURCE_NOT_MAPPED",
        26 => "NV_ENC_ERR_NEED_MORE_OUTPUT",
        _ => "未知 NVENCSTATUS",
    }
}

/// CUDA driver API 的错误码：只列常见的，其余按数字报出去（排障够用）。
fn cu_status_name(cu: i32) -> &'static str {
    match cu {
        0 => "CUDA_SUCCESS",
        1 => "CUDA_ERROR_INVALID_VALUE",
        2 => "CUDA_ERROR_OUT_OF_MEMORY",
        3 => "CUDA_ERROR_NOT_INITIALIZED",
        4 => "CUDA_ERROR_DEINITIALIZED",
        100 => "CUDA_ERROR_NO_DEVICE（没有可见的 NVIDIA GPU）",
        101 => "CUDA_ERROR_INVALID_DEVICE",
        201 => "CUDA_ERROR_INVALID_CONTEXT",
        400 => "CUDA_ERROR_INVALID_HANDLE",
        500 => "CUDA_ERROR_NOT_FOUND",
        801 => "CUDA_ERROR_NOT_SUPPORTED",
        999 => "CUDA_ERROR_UNKNOWN",
        _ => "未知 CUresult",
    }
}

// ---------------------------------------------------------------- GUID

/// 和头文件里的 `_GUID` 逐字段对应（16 字节，按值传给 NVENC）。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const NV_ENC_CODEC_H264_GUID: Guid = Guid {
    data1: 0x6bc82762,
    data2: 0x4e63,
    data3: 0x4ca4,
    data4: [0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf],
};

// 只用来把「这张卡报了什么」打印成人话，不参与编码。
const NV_ENC_CODEC_HEVC_GUID: Guid = Guid {
    data1: 0x790cdc88,
    data2: 0x4522,
    data3: 0x4d7b,
    data4: [0x94, 0x25, 0xbd, 0xa9, 0x97, 0x5f, 0x76, 0x03],
};

const NV_ENC_CODEC_AV1_GUID: Guid = Guid {
    data1: 0x0a352289,
    data2: 0x0aa7,
    data3: 0x4759,
    data4: [0x86, 0x2d, 0x5d, 0x15, 0xcd, 0x16, 0xd2, 0x54],
};

const NV_ENC_H264_PROFILE_MAIN_GUID: Guid = Guid {
    data1: 0x60b5c1d4,
    data2: 0x67fe,
    data3: 0x4790,
    data4: [0x94, 0xd5, 0xc4, 0x72, 0x6d, 0x7b, 0x6e, 0x6d],
};

/// P1 = 最快/最低延迟的预设。质量档位靠 tuningInfo 和码率定，直播场景不需要 P7。
const NV_ENC_PRESET_P1_GUID: Guid = Guid {
    data1: 0xfc0a8d3e,
    data2: 0x45f8,
    data3: 0x4cf8,
    data4: [0x80, 0xc7, 0x29, 0x88, 0x71, 0x59, 0x0e, 0xbf],
};

// ---------------------------------------------------------------- NVENC 结构体
//
// 下面每个 `#[repr(C)]` 结构体都是 `_probe/nvenc/nvEncodeAPI.h` 的逐字段翻译。
// 只保留真正要读写的字段，尾部一律用「保留区 + 指针数组」把**总大小**补齐到和
// C 的 sizeof 一致 —— 驱动会按 version 读写整块内存，大小对不上就有越界风险。
// `ffi_layout_matches_header` 测试会把这些数字全部钉死。

/// `NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS`（1552 字节，版本 1）。
#[repr(C)]
struct NvEncOpenEncodeSessionExParams {
    version: u32,
    device_type: u32,
    device: *mut c_void,
    reserved: *mut c_void,
    api_version: u32,
    reserved1: [u32; 253],
    reserved2: [*mut c_void; 64],
}

/// `NV_ENC_QP`（12 字节）。
#[repr(C)]
#[derive(Clone, Copy)]
struct NvEncQp {
    qp_inter_p: u32,
    qp_inter_b: u32,
    qp_intra: u32,
}

/// `NV_ENC_RC_PARAMS`（128 字节，版本 1）。
#[repr(C)]
struct NvEncRcParams {
    version: u32,
    rate_control_mode: u32,
    const_qp: NvEncQp,
    average_bit_rate: u32,
    max_bit_rate: u32,
    vbv_buffer_size: u32,
    vbv_initial_delay: u32,
    /// 一堆 :1 开关压在一个 u32 里（顺序见头文件 1579~1596 行）。
    bits: u32,
    min_qp: NvEncQp,
    max_qp: NvEncQp,
    initial_rc_qp: NvEncQp,
    temporal_layer_idx_mask: u32,
    temporal_layer_qp: [u8; 8],
    target_quality: u8,
    target_quality_lsb: u8,
    lookahead_depth: u16,
    low_delay_key_frame_scale: u8,
    y_dc_qp_index_offset: i8,
    u_dc_qp_index_offset: i8,
    v_dc_qp_index_offset: i8,
    qp_map_mode: u32,
    multi_pass: u32,
    alpha_layer_bitrate_ratio: u32,
    cb_qp_index_offset: i8,
    cr_qp_index_offset: i8,
    reserved2: u16,
    lookahead_level: u32,
    view_bitrate_ratios: [u8; 7],
    reserved3: u8,
    reserved1: u32,
}

impl NvEncRcParams {
    /// `zeroReorderDelay`（bit 9）：不重排，B 帧相关的延迟直接归零。
    fn set_zero_reorder_delay(&mut self) {
        self.bits |= 1 << 9;
    }
}

/// `NV_ENC_CONFIG_H264_VUI_PARAMETERS`（112 字节）。
#[repr(C)]
#[derive(Clone, Copy)]
struct NvEncConfigH264Vui {
    overscan_info_present_flag: u32,
    overscan_info: u32,
    video_signal_type_present_flag: u32,
    video_format: u32,
    video_full_range_flag: u32,
    colour_description_present_flag: u32,
    colour_primaries: u32,
    transfer_characteristics: u32,
    colour_matrix: u32,
    chroma_sample_location_flag: u32,
    chroma_sample_location_top: u32,
    chroma_sample_location_bot: u32,
    bitstream_restriction_flag: u32,
    timing_info_present_flag: u32,
    num_unit_in_ticks: u32,
    time_scale: u32,
    reserved: [u32; 12],
}

/// `NV_ENC_CONFIG_H264`（1792 字节）。
///
/// 注意第一个字段是一整块 32 位的位域，后面才是普通字段；位序严格按照头文件
/// 1822~1865 行的声明顺序，错一位就会打开一个完全不相干的开关。
#[repr(C)]
struct NvEncConfigH264 {
    bits: u32,
    level: u32,
    idr_period: u32,
    separate_colour_plane_flag: u32,
    disable_deblocking_filter_idc: u32,
    num_temporal_layers: u32,
    sps_id: u32,
    pps_id: u32,
    adaptive_transform_mode: u32,
    fmo_mode: u32,
    bdirect_mode: u32,
    entropy_coding_mode: u32,
    stereo_mode: u32,
    intra_refresh_period: u32,
    intra_refresh_cnt: u32,
    max_num_ref_frames: u32,
    slice_mode: u32,
    slice_mode_data: u32,
    h264_vui_parameters: NvEncConfigH264Vui,
    ltr_num_frames: u32,
    ltr_trust_mode: u32,
    chroma_format_idc: u32,
    max_temporal_layers: u32,
    use_b_frames_as_ref: u32,
    num_ref_l0: u32,
    num_ref_l1: u32,
    output_bit_depth: u32,
    input_bit_depth: u32,
    tf_level: u32,
    reserved1: [u32; 264],
    reserved2: [*mut c_void; 64],
}

impl NvEncConfigH264 {
    /// 位域位序（头文件 1822~1865）：
    /// 0 enableTemporalSVC / 1 enableStereoMVC / 2 hierarchicalPFrames /
    /// 3 hierarchicalBFrames / 4 outputBufferingPeriodSEI / 5 outputPictureTimingSEI /
    /// 6 outputAUD / 7 disableSPSPPS / 8 outputFramePackingSEI /
    /// 9 outputRecoveryPointSEI / 10 enableIntraRefresh / 11 enableConstrainedEncoding /
    /// 12 repeatSPSPPS / 13 enableVFR / 14 enableLTR / 15 qpPrimeYZeroTransformBypassFlag /
    /// 16 useConstrainedIntraPred / 17 enableFillerDataInsertion / 18 disableSVCPrefixNalu /
    /// 19 enableScalabilityInfoSEI / 20 singleSliceIntraRefresh / 21 enableTimeCode /
    /// 22..31 保留。
    fn set_repeat_spspps(&mut self) {
        self.bits |= 1 << 12;
    }
}

/// `NV_ENC_CODEC_CONFIG` 联合体（1792 字节）。我们只用 H.264 分支，
/// 而 H.264 分支恰好是联合体里最大的成员，所以直接内嵌它就等于联合体本身。
#[repr(C)]
struct NvEncCodecConfig {
    h264: NvEncConfigH264,
}

/// `NV_ENC_CONFIG`（3584 字节，版本 9 | 1<<31）。
#[repr(C)]
struct NvEncConfig {
    version: u32,
    profile_guid: Guid,
    gop_length: u32,
    frame_interval_p: i32,
    mono_chrome_encoding: u32,
    frame_field_mode: u32,
    mv_precision: u32,
    rc_params: NvEncRcParams,
    encode_codec_config: NvEncCodecConfig,
    reserved: [u32; 278],
    reserved2: [*mut c_void; 64],
}

/// `NV_ENC_INITIALIZE_PARAMS`（1800 字节，版本 7 | 1<<31）。
#[repr(C)]
struct NvEncInitializeParams {
    version: u32,
    encode_guid: Guid,
    preset_guid: Guid,
    encode_width: u32,
    encode_height: u32,
    dar_width: u32,
    dar_height: u32,
    frame_rate_num: u32,
    frame_rate_den: u32,
    enable_encode_async: u32,
    enable_ptd: u32,
    /// reportSliceOffsets / enableSubFrameWrite / enableExternalMEHints / … 的位域，
    /// 这里全部保持 0（同步模式 + 不需要 ME hint）。
    bits: u32,
    priv_data_size: u32,
    reserved: u32,
    priv_data: *mut c_void,
    encode_config: *mut NvEncConfig,
    max_encode_width: u32,
    max_encode_height: u32,
    /// `NVENC_EXTERNAL_ME_HINT_COUNTS_PER_BLOCKTYPE[2]` = 2 × 16 字节。
    max_me_hint_counts_per_block: [u32; 8],
    tuning_info: u32,
    buffer_format: u32,
    num_state_buffers: u32,
    output_stats_level: u32,
    reserved1: [u32; 284],
    reserved2: [*mut c_void; 64],
}

/// `NV_ENC_CREATE_INPUT_BUFFER`（776 字节，版本 2）。
#[repr(C)]
struct NvEncCreateInputBuffer {
    version: u32,
    width: u32,
    height: u32,
    memory_heap: u32,
    buffer_fmt: u32,
    reserved: u32,
    input_buffer: *mut c_void,
    p_sys_mem_buffer: *mut c_void,
    rest: [u8; 776 - 40],
}

/// `NV_ENC_CREATE_BITSTREAM_BUFFER`（776 字节，版本 1）。
#[repr(C)]
struct NvEncCreateBitstreamBuffer {
    version: u32,
    size: u32,
    memory_heap: u32,
    reserved: u32,
    bitstream_buffer: *mut c_void,
    bitstream_buffer_ptr: *mut c_void,
    rest: [u8; 776 - 32],
}

/// `NV_ENC_LOCK_INPUT_BUFFER`（1544 字节，版本 1）。
#[repr(C)]
struct NvEncLockInputBuffer {
    version: u32,
    bits: u32,
    input_buffer: *mut c_void,
    buffer_data_ptr: *mut c_void,
    pitch: u32,
    rest: [u8; 1544 - 28],
}

/// `NV_ENC_LOCK_BITSTREAM`（1544 字节，版本 2 | 1<<31）。
#[repr(C)]
struct NvEncLockBitstream {
    version: u32,
    bits: u32,
    output_bitstream: *mut c_void,
    slice_offsets: *mut u32,
    frame_idx: u32,
    hw_encode_status: u32,
    num_slices: u32,
    bitstream_size_in_bytes: u32,
    output_time_stamp: u64,
    output_duration: u64,
    bitstream_buffer_ptr: *mut u8,
    picture_type: u32,
    picture_struct: u32,
    /// frameAvgQP / frameSatd / … + reserved1[219] + reserved2[63] + reservedInternal[8]，
    /// 本实现不读，只保证总大小对得上。
    rest: [u8; 1544 - 72],
}

/// `NV_ENC_PIC_PARAMS`（3360 字节，版本 7 | 1<<31）。
#[repr(C)]
struct NvEncPicParams {
    version: u32,
    input_width: u32,
    input_height: u32,
    input_pitch: u32,
    encode_pic_flags: u32,
    frame_idx: u32,
    input_time_stamp: u64,
    input_duration: u64,
    input_buffer: *mut c_void,
    output_bitstream: *mut c_void,
    completion_event: *mut c_void,
    buffer_fmt: u32,
    picture_struct: u32,
    picture_type: u32,
    /// `NV_ENC_CODEC_PIC_PARAMS` 联合体（1544 字节）：本路径不用任何编码器专属
    /// 的逐帧参数，整块留 0。用 `[u64; 193]` 而不是 `[u8; 1544]` 是**必须的** ——
    /// C 里这个联合体含指针、对齐 8，用 u8 数组会把偏移从 80 挪到 76（实测被
    /// `ffi_layout_matches_header` 抓了个正着），后面所有字段全错位。
    codec_pic_params: [u64; 193],
    max_me_hint_counts_per_block: [u32; 8],
    me_external_hints: *mut c_void,
    reserved2: [u32; 7],
    reserved5: [*mut c_void; 2],
    qp_delta_map: *mut i8,
    qp_delta_map_size: u32,
    reserved_bit_fields: u32,
    me_hint_ref_pic_dist: [u16; 2],
    diff_pic_num_hint: i32,
    alpha_buffer: *mut c_void,
    me_external_sb_hints: *mut c_void,
    me_sb_hints_count: u32,
    state_buffer_idx: u32,
    output_recon_buffer: *mut c_void,
    reserved3: [u32; 284],
    reserved6: [*mut c_void; 57],
}

/// `NV_ENC_CAPS_PARAM`（256 字节，版本 1）。
#[repr(C)]
struct NvEncCapsParam {
    version: u32,
    caps_to_query: u32,
    reserved: [u32; 62],
}

// ---------------------------------------------------------------- 函数表

type FnOpenEncodeSessionEx =
    unsafe extern "system" fn(*mut NvEncOpenEncodeSessionExParams, *mut *mut c_void) -> i32;
type FnGetEncodeGuidCount = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type FnGetEncodeGuids = unsafe extern "system" fn(*mut c_void, *mut Guid, u32, *mut u32) -> i32;
type FnGetEncodeCaps =
    unsafe extern "system" fn(*mut c_void, Guid, *mut NvEncCapsParam, *mut i32) -> i32;
type FnInitializeEncoder = unsafe extern "system" fn(*mut c_void, *mut NvEncInitializeParams) -> i32;
type FnCreateInputBuffer = unsafe extern "system" fn(*mut c_void, *mut NvEncCreateInputBuffer) -> i32;
type FnDestroyInputBuffer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type FnCreateBitstreamBuffer =
    unsafe extern "system" fn(*mut c_void, *mut NvEncCreateBitstreamBuffer) -> i32;
type FnDestroyBitstreamBuffer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type FnEncodePicture = unsafe extern "system" fn(*mut c_void, *mut NvEncPicParams) -> i32;
type FnLockBitstream = unsafe extern "system" fn(*mut c_void, *mut NvEncLockBitstream) -> i32;
type FnUnlockBitstream = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type FnLockInputBuffer = unsafe extern "system" fn(*mut c_void, *mut NvEncLockInputBuffer) -> i32;
type FnUnlockInputBuffer = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type FnDestroyEncoder = unsafe extern "system" fn(*mut c_void) -> i32;
type FnGetLastErrorString = unsafe extern "system" fn(*mut c_void) -> *const i8;
type FnGetMaxSupportedVersion = unsafe extern "system" fn(*mut u32) -> i32;
type FnCreateInstance = unsafe extern "system" fn(*mut NvEncodeApiFunctionList) -> i32;

/// `NV_ENCODE_API_FUNCTION_LIST`（2552 字节，版本 2）。
///
/// **字段顺序就是 ABI**。除了下面标了 `unused` 的槽位（同样必须占位），
/// 顺序与 vEncodeAPI.h 4607~4655 行完全一致。
#[repr(C)]
struct NvEncodeApiFunctionList {
    version: u32,
    reserved: u32,
    nv_enc_open_encode_session: *mut c_void, // 8
    nv_enc_get_encode_guid_count: Option<FnGetEncodeGuidCount>, // 16
    nv_enc_get_encode_profile_guid_count: *mut c_void, // 24
    nv_enc_get_encode_profile_guids: *mut c_void, // 32
    nv_enc_get_encode_guids: Option<FnGetEncodeGuids>, // 40
    nv_enc_get_input_format_count: *mut c_void, // 48
    nv_enc_get_input_formats: *mut c_void, // 56
    nv_enc_get_encode_caps: Option<FnGetEncodeCaps>, // 64
    nv_enc_get_encode_preset_count: *mut c_void, // 72
    nv_enc_get_encode_preset_guids: *mut c_void, // 80
    nv_enc_get_encode_preset_config: *mut c_void, // 88
    nv_enc_initialize_encoder: Option<FnInitializeEncoder>, // 96
    nv_enc_create_input_buffer: Option<FnCreateInputBuffer>, // 104
    nv_enc_destroy_input_buffer: Option<FnDestroyInputBuffer>, // 112
    nv_enc_create_bitstream_buffer: Option<FnCreateBitstreamBuffer>, // 120
    nv_enc_destroy_bitstream_buffer: Option<FnDestroyBitstreamBuffer>, // 128
    nv_enc_encode_picture: Option<FnEncodePicture>, // 136
    nv_enc_lock_bitstream: Option<FnLockBitstream>, // 144
    nv_enc_unlock_bitstream: Option<FnUnlockBitstream>, // 152
    nv_enc_lock_input_buffer: Option<FnLockInputBuffer>, // 160
    nv_enc_unlock_input_buffer: Option<FnUnlockInputBuffer>, // 168
    nv_enc_get_encode_stats: *mut c_void, // 176
    nv_enc_get_sequence_params: *mut c_void, // 184
    nv_enc_register_async_event: *mut c_void, // 192
    nv_enc_unregister_async_event: *mut c_void, // 200
    nv_enc_map_input_resource: *mut c_void, // 208
    nv_enc_unmap_input_resource: *mut c_void, // 216
    nv_enc_destroy_encoder: Option<FnDestroyEncoder>, // 224
    nv_enc_invalidate_ref_frames: *mut c_void, // 232
    nv_enc_open_encode_session_ex: Option<FnOpenEncodeSessionEx>, // 240
    nv_enc_register_resource: *mut c_void, // 248
    nv_enc_unregister_resource: *mut c_void, // 256
    nv_enc_reconfigure_encoder: *mut c_void, // 264
    reserved1: *mut c_void, // 272
    nv_enc_create_mv_buffer: *mut c_void, // 280
    nv_enc_destroy_mv_buffer: *mut c_void, // 288
    nv_enc_run_motion_estimation_only: *mut c_void, // 296
    nv_enc_get_last_error_string: Option<FnGetLastErrorString>, // 304
    nv_enc_set_io_cuda_streams: *mut c_void, // 312
    nv_enc_get_encode_preset_config_ex: *mut c_void, // 320
    nv_enc_get_sequence_param_ex: *mut c_void, // 328
    nv_enc_restore_encoder_state: *mut c_void, // 336
    nv_enc_lookahead_picture: *mut c_void, // 344
    reserved2: [*mut c_void; 275], // 352 … 2552
}

// ---------------------------------------------------------------- 动态加载

extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(lib: *mut c_void, name: *const u8) -> *const c_void;
}

/// `LoadLibraryW` 要 UTF-16；顺手补 0 结尾。
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 加载动态库。失败时把 Win32 错误码带上（126 = 找不到模块，最常见）。
fn load_dll(name: &str) -> Result<*mut c_void, String> {
    let w = wide(name);
    let h = unsafe { LoadLibraryW(w.as_ptr()) };
    if h.is_null() {
        let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        return Err(format!(
            "加载 {name} 失败（Win32 错误 {err}{}）",
            if err == 126 {
                "：系统里没有这个 DLL，装 NVIDIA 官方驱动即可"
            } else {
                ""
            }
        ));
    }
    Ok(h)
}

/// 取导出函数地址。`T` 必须是指针宽度的函数指针类型。
unsafe fn sym<T: Copy>(lib: *mut c_void, name: &[u8]) -> Option<T> {
    let p = GetProcAddress(lib, name.as_ptr());
    if p.is_null() {
        return None;
    }
    debug_assert_eq!(
        std::mem::size_of::<T>(),
        std::mem::size_of::<*const c_void>()
    );
    Some(std::mem::transmute_copy::<*const c_void, T>(&p))
}

// ---------------------------------------------------------------- CUDA

type FnCuInit = unsafe extern "system" fn(u32) -> i32;
type FnCuDeviceGet = unsafe extern "system" fn(*mut i32, i32) -> i32;
type FnCuDeviceGetName = unsafe extern "system" fn(*mut u8, i32, i32) -> i32;
type FnCuCtxCreate = unsafe extern "system" fn(*mut *mut c_void, u32, i32) -> i32;
type FnCuCtxPushCurrent = unsafe extern "system" fn(*mut c_void) -> i32;
type FnCuCtxPopCurrent = unsafe extern "system" fn(*mut *mut c_void) -> i32;
type FnCuCtxDestroy = unsafe extern "system" fn(*mut c_void) -> i32;

/// 一个 CUDA 上下文 + 我们用到的那几个 driver API 入口。
///
/// 为什么用 CUDA 而不是 D3D11：项目里没有现成的 ID3D11Device 可以直接借，
/// 而 CUDA driver API 只需要 LoadLibrary + 5 个函数，不碰 COM、不挑适配器，
/// 也是 FFmpeg/OBS 在 Windows 上的默认做法。
#[derive(Clone, Copy)]
struct CudaCtx {
    ctx: *mut c_void,
    push: FnCuCtxPushCurrent,
    pop: FnCuCtxPopCurrent,
    destroy: FnCuCtxDestroy,
}

/// 进 NVENC 之前把上下文设成 current，离开时恢复。
///
/// NVENC 的每个调用都依赖「当前线程有 current 的 CUDA 上下文」；编码器可能在
/// A 线程创建、B 线程使用，所以不能靠 cuCtxCreate 的副作用，必须逐次 push/pop。
struct CtxGuard {
    pop: FnCuCtxPopCurrent,
    pushed: bool,
}

impl CtxGuard {
    fn new(cuda: CudaCtx) -> Self {
        let rc = unsafe { (cuda.push)(cuda.ctx) };
        Self {
            pop: cuda.pop,
            pushed: rc == 0,
        }
    }
}

impl Drop for CtxGuard {
    fn drop(&mut self) {
        if self.pushed {
            let mut prev: *mut c_void = std::ptr::null_mut();
            unsafe {
                (self.pop)(&mut prev);
            }
        }
    }
}

/// 只做「cuInit + 取 0 号卡名字」的轻量探测，不创建上下文（probe 用）。
fn query_gpu_name() -> Result<String, String> {
    let lib = load_dll("nvcuda.dll")?;
    unsafe {
        let init: FnCuInit = sym(lib, b"cuInit\0").ok_or("nvcuda.dll 里没有 cuInit")?;
        let dev_get: FnCuDeviceGet =
            sym(lib, b"cuDeviceGet\0").ok_or("nvcuda.dll 里没有 cuDeviceGet")?;
        let name_get: FnCuDeviceGetName =
            sym(lib, b"cuDeviceGetName\0").ok_or("nvcuda.dll 里没有 cuDeviceGetName")?;
        let rc = init(0);
        if rc != 0 {
            return Err(format!("cuInit 返回 {rc}（{}）", cu_status_name(rc)));
        }
        let mut dev: i32 = 0;
        let rc = dev_get(&mut dev, 0);
        if rc != 0 {
            return Err(format!("cuDeviceGet 返回 {rc}（{}）", cu_status_name(rc)));
        }
        let mut buf = [0u8; 128];
        let rc = name_get(buf.as_mut_ptr(), buf.len() as i32, dev);
        if rc != 0 {
            return Err(format!("cuDeviceGetName 返回 {rc}（{}）", cu_status_name(rc)));
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Ok(String::from_utf8_lossy(&buf[..end]).trim().to_string())
    }
}

/// 驱动报的版本有两种写法，都要认：
/// 主流驱动（含这台的 621.40）返回 `(major<<4)|minor`，例如 13.1 → 209；
/// 也有实现直接返回 `NVENCAPI_VERSION` 的打包形式（低字节主版本）。按数值区间区分。
fn decode_driver_version(raw: u32) -> (u32, u32) {
    if raw > 0xFFFF {
        (raw & 0xFF, (raw >> 24) & 0xFF)
    } else {
        (raw >> 4, raw & 0xF)
    }
}

/// 取 min(头文件版本, 驱动版本)，并按 `NVENCAPI_VERSION` 的打包形式返回。
fn negotiate_api(driver_major: u32, driver_minor: u32) -> u32 {
    let (major, minor) = if (driver_major, driver_minor)
        < (NVENCAPI_MAJOR_VERSION, NVENCAPI_MINOR_VERSION)
    {
        (driver_major, driver_minor)
    } else {
        (NVENCAPI_MAJOR_VERSION, NVENCAPI_MINOR_VERSION)
    };
    major | (minor << 24)
}

// ---------------------------------------------------------------- 编码器

/// NVENC H.264 编码器。
///
/// 只应该在抓屏线程里用；`Send` 是因为编码器会被放进 `Vec`/线程闭包里搬来搬去，
/// 但同一时刻只会有一个线程调它（上层是单线程的抓屏循环）。
pub struct NvencEncoder {
    api: NvEncodeApiFunctionList,
    /// 协商后的 api 版本（`major | minor<<24`），所有结构体版本号都由它拼出来。
    api_ver: u32,
    cuda: CudaCtx,
    session: *mut c_void,
    input: *mut c_void,
    bitstream: *mut c_void,
    cfg: EncoderConfig,
    width: u32,
    height: u32,
    frame_idx: u64,
    pending_idr: bool,
    label: String,
    /// DLL 句柄：故意**不** FreeLibrary。驱动会在 DLL 里起自己的线程，
    /// 卸载时机不对就是进程退出时的访问违例；进程活多久它活多久。
    #[allow(dead_code)]
    libs: [*mut c_void; 2],
}

// NVENC 会话只在一个线程里用；裸指针本身不 Send，这里手动承诺（见上面的说明）。
unsafe impl Send for NvencEncoder {}

impl NvencEncoder {
    /// 建编码器：加载 DLL → CUDA 上下文 → NVENC 会话 → H.264 校验 → 配置 → 输入/输出缓冲。
    pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
        let lib_nvenc = load_dll("nvEncodeAPI64.dll").map_err(|e| format!("NVENC 初始化失败: {e}"))?;
        let lib_cuda = load_dll("nvcuda.dll").map_err(|e| format!("NVENC 初始化失败: {e}"))?;

        // ---- 1. 驱动 API 版本
        let get_max: FnGetMaxSupportedVersion = unsafe {
            sym(lib_nvenc, b"NvEncodeAPIGetMaxSupportedVersion\0")
        }
        .ok_or_else(|| {
            "NVENC 初始化失败: nvEncodeAPI64.dll 里没有 NvEncodeAPIGetMaxSupportedVersion，\
             DLL 版本太旧（需要 NVIDIA 驱动 ≥ 440）"
                .to_string()
        })?;
        let mut raw_ver = 0u32;
        let st = unsafe { get_max(&mut raw_ver) };
        if st != NV_ENC_SUCCESS {
            return Err(format!(
                "NVENC 初始化失败: NvEncodeAPIGetMaxSupportedVersion 返回 {}（{st}）",
                status_name(st)
            ));
        }
        let (drv_major, drv_minor) = decode_driver_version(raw_ver);
        if drv_major < 9 {
            return Err(format!(
                "NVENC 初始化失败: 驱动只支持 NVENC API {drv_major}.{drv_minor}（原始值 {raw_ver}），\
                 本实现需要 ≥ 9.0；请升级 NVIDIA 驱动"
            ));
        }
        let api = negotiate_api(drv_major, drv_minor);

        // ---- 2. 函数表
        let create: FnCreateInstance =
            unsafe { sym(lib_nvenc, b"NvEncodeAPICreateInstance\0") }
                .ok_or("NVENC 初始化失败: nvEncodeAPI64.dll 里没有 NvEncodeAPICreateInstance")?;
        let mut api_list: NvEncodeApiFunctionList = unsafe { std::mem::zeroed() };
        api_list.version = struct_ver(api, 2);
        let st = unsafe { create(&mut api_list) };
        if st != NV_ENC_SUCCESS {
            return Err(format!(
                "NVENC 初始化失败: NvEncodeAPICreateInstance 返回 {}（{st}），\
                 函数表版本 {:#x}",
                status_name(st),
                api_list.version
            ));
        }

        // ---- 3. CUDA 上下文（必须在同一线程 push 后再用 NVENC）
        let cuda = unsafe { open_cuda_ctx(lib_cuda)? };

        // 后面任何一步失败都要把已经拿到的资源还回去，用一个闭包收尾最省事。
        let mut enc = Self {
            api: api_list,
            api_ver: api,
            cuda,
            session: std::ptr::null_mut(),
            input: std::ptr::null_mut(),
            bitstream: std::ptr::null_mut(),
            cfg: *cfg,
            width: cfg.width,
            height: cfg.height,
            frame_idx: 0,
            pending_idr: false,
            label: String::new(),
            libs: [lib_nvenc, lib_cuda],
        };

        match enc.setup(api, drv_major, drv_minor) {
            Ok(()) => Ok(enc),
            Err(e) => Err(e), // enc 在这里 drop，已申请的资源由 Drop 收拾
        }
    }

    /// 建会话 + 校验 H.264 + 初始化 + 建缓冲。失败时由调用方的 Drop 清理。
    fn setup(&mut self, api: u32, drv_major: u32, drv_minor: u32) -> Result<(), String> {
        // 先把函数指针复制成本地变量：后面要写 self.session / self.input（可变借用），
        // 一直攥着 &self.api 会借不过去；函数指针本身是 Copy，复制零成本。
        let f_open_ex = self.api.nv_enc_open_encode_session_ex;
        let f_guid_count = self.api.nv_enc_get_encode_guid_count;
        let f_guid_list = self.api.nv_enc_get_encode_guids;
        let f_get_caps = self.api.nv_enc_get_encode_caps;
        let f_init = self.api.nv_enc_initialize_encoder;
        let f_create_in = self.api.nv_enc_create_input_buffer;
        let f_create_bs = self.api.nv_enc_create_bitstream_buffer;

        // NVENC 的每个调用都要求当前线程有 current 的 CUDA 上下文。
        let _guard = CtxGuard::new(self.cuda);

        // ---- 打开会话（deviceType = CUDA，device = CUcontext）
        let open_ex = f_open_ex.ok_or_else(|| {
            format!(
                "NVENC 初始化失败: 驱动 API {drv_major}.{drv_minor} 没有 nvEncOpenEncodeSessionEx\
                 （函数表版本 {:#x}），驱动太旧",
                struct_ver(api, 2)
            )
        })?;
        let mut sp: NvEncOpenEncodeSessionExParams = unsafe { std::mem::zeroed() };
        sp.version = struct_ver(api, 1);
        sp.device_type = NV_ENC_DEVICE_TYPE_CUDA;
        sp.device = self.cuda.ctx;
        sp.api_version = api;
        let mut session: *mut c_void = std::ptr::null_mut();
        let st = unsafe { open_ex(&mut sp, &mut session) };
        if st != NV_ENC_SUCCESS || session.is_null() {
            return Err(format!(
                "NVENC 初始化失败: NvEncOpenEncodeSessionEx 返回 {}（{st}）{}",
                status_name(st),
                self.last_error_of(session)
            ));
        }
        self.session = session;

        // ---- 校验这张卡真的支持 H.264（有的卡只给 HEVC）
        let guid_count =
            f_guid_count.ok_or("NVENC 初始化失败: 函数表里缺 nvEncGetEncodeGUIDCount")?;
        let guid_list = f_guid_list.ok_or("NVENC 初始化失败: 函数表里缺 nvEncGetEncodeGUIDs")?;
        let mut count = 0u32;
        let st = unsafe { guid_count(session, &mut count) };
        if st != NV_ENC_SUCCESS {
            return Err(format!(
                "NVENC 初始化失败: NvEncGetEncodeGUIDCount 返回 {}（{st}）",
                status_name(st)
            ));
        }
        let mut guids = [NV_ENC_CODEC_H264_GUID; 16];
        let mut got = 0u32;
        let cap = count.clamp(1, 16);
        let st = unsafe { guid_list(session, guids.as_mut_ptr(), cap, &mut got) };
        if st != NV_ENC_SUCCESS {
            return Err(format!(
                "NVENC 初始化失败: NvEncGetEncodeGUIDs 返回 {}（{st}）",
                status_name(st)
            ));
        }
        let mut names: Vec<String> = Vec::new();
        let mut has_h264 = false;
        for g in guids.iter().take(got.min(16) as usize) {
            if *g == NV_ENC_CODEC_H264_GUID {
                has_h264 = true;
                names.push("H.264".to_string());
            } else if *g == NV_ENC_CODEC_HEVC_GUID {
                names.push("HEVC".to_string());
            } else if *g == NV_ENC_CODEC_AV1_GUID {
                names.push("AV1".to_string());
            } else {
                names.push(format!("{:08x}", g.data1));
            }
        }
        if !has_h264 {
            return Err(format!(
                "NVENC 初始化失败: 驱动不支持 H.264 编码（NV_ENC_ERR_UNSUPPORTED_DEVICE / \
                 这张卡只报了 [{}]）",
                names.join("、")
            ));
        }

        // ---- 码控能力：CBR 不被支持就退 VBR（远程桌面只要求「码率别炸」）
        let mut rc_mode = NV_ENC_PARAMS_RC_CBR;
        if let Some(caps_fn) = f_get_caps {
            let mut caps: NvEncCapsParam = unsafe { std::mem::zeroed() };
            caps.version = struct_ver(api, 1);
            caps.caps_to_query = NV_ENC_CAPS_SUPPORTED_RATECONTROL_MODES;
            let mut val: i32 = 0;
            let st = unsafe { caps_fn(session, NV_ENC_CODEC_H264_GUID, &mut caps, &mut val) };
            if st == NV_ENC_SUCCESS && (val & NV_ENC_PARAMS_RC_CBR as i32) == 0 {
                rc_mode = NV_ENC_PARAMS_RC_VBR;
            }
        }

        // ---- 初始化参数
        let fps = self.cfg.fps.max(1);
        let bitrate = self.cfg.bitrate_bps.max(100_000);
        let gop = fps.saturating_mul(2).max(1);

        let mut h264: NvEncConfigH264 = unsafe { std::mem::zeroed() };
        h264.idr_period = gop;
        h264.set_repeat_spspps();
        // API 13 的坑：chromaFormatIDC / inputBitDepth / outputBitDepth 都必须显式给，
        // 留 0（= INVALID）会被驱动以 "Unsupported color format." 拒绝初始化。
        h264.chroma_format_idc = 1; // 4:2:0
        h264.input_bit_depth = NV_ENC_BIT_DEPTH_8;
        h264.output_bit_depth = NV_ENC_BIT_DEPTH_8;
        h264.entropy_coding_mode = NV_ENC_H264_ENTROPY_CODING_MODE_CABAC;
        // 直播只要 1 个参考帧：参考帧越多，丢包后画面烂得越久，重建也越慢。
        h264.max_num_ref_frames = 1;
        // 其余开关（intra refresh / 交织 / 分层 P/B / temporal SVC / VFR）全部保持 0：
        // 远程桌面要的是「一帧进一帧出」，任何分层或重排都只是在加延迟。

        let mut config: NvEncConfig = unsafe { std::mem::zeroed() };
        config.version = struct_ver_big(api, 9);
        config.profile_guid = NV_ENC_H264_PROFILE_MAIN_GUID;
        config.gop_length = gop;
        // frameIntervalP = 1：不要 B 帧。有 B 帧就有重排延迟，远程桌面会明显「跟手差」。
        config.frame_interval_p = 1;
        config.frame_field_mode = NV_ENC_PARAMS_FRAME_FIELD_MODE_FRAME;
        config.mv_precision = NV_ENC_MV_PRECISION_DEFAULT;

        config.rc_params.version = struct_ver(api, 1);
        config.rc_params.rate_control_mode = rc_mode;
        config.rc_params.average_bit_rate = bitrate;
        config.rc_params.max_bit_rate = bitrate;
        // VBV 给半秒：太小会让静态画面后的突变帧糊成一片，太大又失去 CBR 的意义。
        config.rc_params.vbv_buffer_size = bitrate / 2;
        config.rc_params.vbv_initial_delay = bitrate / 2;
        config.rc_params.multi_pass = NV_ENC_MULTI_PASS_DISABLED;
        config.rc_params.set_zero_reorder_delay();
        config.encode_codec_config.h264 = h264;

        let mut init: NvEncInitializeParams = unsafe { std::mem::zeroed() };
        init.version = struct_ver_big(api, 7);
        init.encode_guid = NV_ENC_CODEC_H264_GUID;
        init.preset_guid = NV_ENC_PRESET_P1_GUID;
        init.encode_width = self.width;
        init.encode_height = self.height;
        init.dar_width = self.width;
        init.dar_height = self.height;
        init.frame_rate_num = fps;
        init.frame_rate_den = 1;
        init.enable_encode_async = 0; // 同步模式：LockBitstream 直接阻塞到出码流
        init.enable_ptd = 1; // 让编码器自己决定帧类型（FORCEIDR 也依赖它）
        init.encode_config = &mut config;
        init.buffer_format = NV_ENC_BUFFER_FORMAT_NV12;
        // 超低延迟档位是 API 10 才有的；老驱动就别写，免得被判成非法参数。
        if (drv_major, drv_minor) >= (10, 0) {
            init.tuning_info = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
        }

        let init_fn =
            f_init.ok_or("NVENC 初始化失败: 函数表里缺 nvEncInitializeEncoder")?;
        let st = unsafe { init_fn(session, &mut init) };
        if st != NV_ENC_SUCCESS {
            return Err(format!(
                "NVENC 初始化失败: NvEncInitializeEncoder 返回 {}（{st}）{}；\
                 参数 {}x{}@{}fps {}bps",
                status_name(st),
                self.last_error(),
                self.width,
                self.height,
                fps,
                bitrate
            ));
        }

        // ---- 输入 / 输出缓冲
        let create_in =
            f_create_in.ok_or("NVENC 初始化失败: 函数表里缺 nvEncCreateInputBuffer")?;
        let mut ib: NvEncCreateInputBuffer = unsafe { std::mem::zeroed() };
        ib.version = struct_ver(api, 2);
        ib.width = self.width;
        ib.height = self.height;
        ib.memory_heap = NV_ENC_MEMORY_HEAP_AUTOSELECT;
        ib.buffer_fmt = NV_ENC_BUFFER_FORMAT_NV12;
        let st = unsafe { create_in(session, &mut ib) };
        if st != NV_ENC_SUCCESS || ib.input_buffer.is_null() {
            return Err(format!(
                "NVENC 初始化失败: NvEncCreateInputBuffer 返回 {}（{st}）{}",
                status_name(st),
                self.last_error()
            ));
        }
        self.input = ib.input_buffer;

        let create_bs =
            f_create_bs.ok_or("NVENC 初始化失败: 函数表里缺 nvEncCreateBitstreamBuffer")?;
        let mut bb: NvEncCreateBitstreamBuffer = unsafe { std::mem::zeroed() };
        bb.version = struct_ver(api, 1);
        bb.memory_heap = NV_ENC_MEMORY_HEAP_AUTOSELECT;
        let st = unsafe { create_bs(session, &mut bb) };
        if st != NV_ENC_SUCCESS || bb.bitstream_buffer.is_null() {
            return Err(format!(
                "NVENC 初始化失败: NvEncCreateBitstreamBuffer 返回 {}（{st}）{}",
                status_name(st),
                self.last_error()
            ));
        }
        self.bitstream = bb.bitstream_buffer;

        // ---- label：日志里一眼看出「用的是哪张卡的硬编、驱动给到哪个 API」
        let gpu = query_gpu_name().unwrap_or_else(|_| "未知 GPU".to_string());
        let short = gpu
            .trim_start_matches("NVIDIA GeForce ")
            .trim_start_matches("NVIDIA ")
            .trim();
        self.label = format!("NVIDIA NVENC · {short} · API {drv_major}.{drv_minor}");
        Ok(())
    }

    /// 日志/界面展示用。
    pub fn label(&self) -> String {
        self.label.clone()
    }

    /// 编码一帧 NV12（系统内存）。返回 Annex B 原样字节流。
    pub fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        let w = self.width as usize;
        let h = self.height as usize;
        let stride = stride as usize;
        if stride < w {
            return Err(format!("NVENC 编码失败: 行跨度 {stride} 小于宽度 {w}"));
        }
        // 调用方给的行跨度可能大于宽（对齐用），UV 平面行数与 Y 相同跨度。
        let need = (h + h / 2) * stride;
        if nv12.len() < need {
            return Err(format!(
                "NVENC 编码失败: NV12 缓冲 {} 字节，至少需要 {need} 字节（{}x{}，跨度 {stride}）",
                nv12.len(),
                self.width,
                self.height
            ));
        }
        if self.session.is_null() || self.input.is_null() || self.bitstream.is_null() {
            return Err("NVENC 编码失败: 编码会话已关闭".to_string());
        }
        // 函数指针复制成本地变量（Copy），这样后面改 self.frame_idx / 读 self.api 都不打架。
        let lock_in = self
            .api
            .nv_enc_lock_input_buffer
            .ok_or("NVENC 编码失败: 函数表里缺 nvEncLockInputBuffer")?;
        let unlock_in = self
            .api
            .nv_enc_unlock_input_buffer
            .ok_or("NVENC 编码失败: 函数表里缺 nvEncUnlockInputBuffer")?;
        let encode = self
            .api
            .nv_enc_encode_picture
            .ok_or("NVENC 编码失败: 函数表里缺 nvEncEncodePicture")?;
        let lock_bs = self
            .api
            .nv_enc_lock_bitstream
            .ok_or("NVENC 编码失败: 函数表里缺 nvEncLockBitstream")?;
        let unlock_bs = self
            .api
            .nv_enc_unlock_bitstream
            .ok_or("NVENC 编码失败: 函数表里缺 nvEncUnlockBitstream")?;

        let ver1 = self.struct_version(1);
        let session = self.session;
        let input = self.input;
        let bitstream = self.bitstream;

        let _guard = CtxGuard::new(self.cuda);

        // ---- 1. 上传：锁住输入缓冲拿驱动分配的内存 + 实际 pitch，逐行拷贝
        // 为什么逐行：调用方的 stride 和驱动的 pitch 不一定相等（驱动通常按 16/32
        // 对齐），整块 memcpy 会把画面拧成斜的。1440p 一帧也就 5.5MB，行拷贝 0.3ms 左右。
        let mut li: NvEncLockInputBuffer = unsafe { std::mem::zeroed() };
        li.version = ver1;
        li.input_buffer = input;
        let mut st = unsafe { lock_in(session, &mut li) };
        if st != NV_ENC_SUCCESS {
            return Err(self.err("NvEncLockInputBuffer", st));
        }
        let pitch = li.pitch as usize;
        if pitch < w || li.buffer_data_ptr.is_null() {
            unsafe {
                unlock_in(session, input);
            }
            return Err(format!(
                "NVENC 编码失败: 驱动给的输入缓冲不可用（pitch {pitch}，空指针）"
            ));
        }
        unsafe {
            let dst = li.buffer_data_ptr as *mut u8;
            let src = nv12.as_ptr();
            for y in 0..h {
                std::ptr::copy_nonoverlapping(src.add(y * stride), dst.add(y * pitch), w);
            }
            for y in 0..h / 2 {
                std::ptr::copy_nonoverlapping(
                    src.add((h + y) * stride),
                    dst.add((h + y) * pitch),
                    w,
                );
            }
        }
        st = unsafe { unlock_in(session, input) };
        if st != NV_ENC_SUCCESS {
            return Err(self.err("NvEncUnlockInputBuffer", st));
        }

        // ---- 2. 编码
        let mut pp: NvEncPicParams = unsafe { std::mem::zeroed() };
        pp.version = self.struct_version_big(7);
        pp.input_width = self.width;
        pp.input_height = self.height;
        pp.input_pitch = li.pitch;
        pp.input_buffer = input;
        pp.output_bitstream = bitstream;
        pp.buffer_fmt = NV_ENC_BUFFER_FORMAT_NV12;
        pp.picture_struct = NV_ENC_PIC_STRUCT_FRAME;
        pp.picture_type = NV_ENC_PIC_TYPE_UNKNOWN;
        pp.frame_idx = (self.frame_idx & 0xFFFF_FFFF) as u32;
        let ns = 1_000_000_000u64 / self.cfg.fps.max(1) as u64;
        pp.input_time_stamp = self.frame_idx.wrapping_mul(ns);
        pp.input_duration = ns;
        if self.pending_idr {
            pp.encode_pic_flags |= NV_ENC_PIC_FLAG_FORCEIDR;
        }

        // ENCODER_BUSY 是「现在忙，几毫秒后再来」，不是错误；重试几次比把整个会话
        // 降级到 MJPEG 划算得多。
        let mut attempts = 0;
        loop {
            st = unsafe { encode(session, &mut pp) };
            if st == NV_ENC_ERR_ENCODER_BUSY && attempts < 8 {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            break;
        }
        if st == NV_ENC_ERR_NEED_MORE_INPUT {
            // 编码器在攒帧（正常不会发生：frameIntervalP = 1 没有重排）。
            // 输入缓冲已经解锁，下一帧接着喂即可。
            self.frame_idx += 1;
            return Ok(Vec::new());
        }
        if st != NV_ENC_SUCCESS {
            return Err(self.err("NvEncEncodePicture", st));
        }
        self.pending_idr = false;
        self.frame_idx += 1;

        // ---- 3. 取码流（同步模式下这里会阻塞到编码完成）
        let mut lb: NvEncLockBitstream = unsafe { std::mem::zeroed() };
        lb.version = self.struct_version_big(2);
        lb.output_bitstream = bitstream;
        let mut attempts = 0;
        loop {
            st = unsafe { lock_bs(session, &mut lb) };
            if st == NV_ENC_ERR_LOCK_BUSY && attempts < 40 {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            break;
        }
        if st != NV_ENC_SUCCESS {
            return Err(self.err("NvEncLockBitstream", st));
        }

        let size = lb.bitstream_size_in_bytes as usize;
        let mut data = Vec::new();
        if size > 0 && !lb.bitstream_buffer_ptr.is_null() {
            data.resize(size, 0u8);
            unsafe {
                std::ptr::copy_nonoverlapping(lb.bitstream_buffer_ptr, data.as_mut_ptr(), size);
            }
        }
        let is_idr = lb.picture_type == NV_ENC_PIC_TYPE_IDR;
        st = unsafe { unlock_bs(session, bitstream) };
        if st != NV_ENC_SUCCESS {
            return Err(self.err("NvEncUnlockBitstream", st));
        }
        if data.is_empty() {
            // 空包不往上报：上层会把空 Chunk 当「没数据」，但更干净的是直接丢。
            return Ok(Vec::new());
        }
        // repeatSPSPPS = 1 时每个 IDR 前都会带 SPS/PPS，再扫一眼做兜底：
        // key 标错的话客户端不会重建解码器，画面会一直花。
        let key = is_idr || has_sps(&data);
        Ok(vec![Chunk { data, key }])
    }

    /// 请求下一帧强制 IDR。返回 false 只可能是会话已经没了。
    pub fn force_keyframe(&mut self) -> bool {
        if self.session.is_null() {
            return false;
        }
        self.pending_idr = true;
        true
    }

    /// `NVENCAPI_STRUCT_VERSION(ver)`，但 api 版本用**协商后的**（不是编译期常量）。
    fn struct_version(&self, ver: u32) -> u32 {
        struct_ver(self.api_ver, ver)
    }

    fn struct_version_big(&self, ver: u32) -> u32 {
        struct_ver_big(self.api_ver, ver)
    }

    /// 驱动自己给的 last-error 文本（比错误码有用得多）。
    fn last_error(&self) -> String {
        self.last_error_of(self.session)
    }

    fn last_error_of(&self, session: *mut c_void) -> String {
        let Some(get) = self.api.nv_enc_get_last_error_string else {
            return String::new();
        };
        if session.is_null() {
            return String::new();
        }
        let p = unsafe { get(session) };
        if p.is_null() {
            return String::new();
        }
        let s = unsafe { std::ffi::CStr::from_ptr(p) }
            .to_string_lossy()
            .trim()
            .to_string();
        if s.is_empty() {
            String::new()
        } else {
            format!("，驱动说明: {s}")
        }
    }

    fn err(&self, what: &str, st: i32) -> String {
        format!(
            "NVENC 编码失败: {what} 返回 {}（{st}）{}",
            status_name(st),
            self.last_error()
        )
    }
}

impl Drop for NvencEncoder {
    fn drop(&mut self) {
        // 顺序有讲究：先还缓冲，再关会话（NvEncDestroyEncoder 就是「关闭会话」，
        // 头文件里没有单独的 CloseEncodeSession），最后销毁 CUDA 上下文。
        unsafe {
            let _guard = CtxGuard::new(self.cuda);
            if !self.bitstream.is_null() {
                if let Some(f) = self.api.nv_enc_destroy_bitstream_buffer {
                    f(self.session, self.bitstream);
                }
                self.bitstream = std::ptr::null_mut();
            }
            if !self.input.is_null() {
                if let Some(f) = self.api.nv_enc_destroy_input_buffer {
                    f(self.session, self.input);
                }
                self.input = std::ptr::null_mut();
            }
            if !self.session.is_null() {
                if let Some(f) = self.api.nv_enc_destroy_encoder {
                    f(self.session);
                }
                self.session = std::ptr::null_mut();
            }
        }
        // guard 在这里 drop，把上下文从当前线程摘掉，然后才能真正销毁它。
        unsafe {
            (self.cuda.destroy)(self.cuda.ctx);
        }
    }
}

/// Annex B 里找 SPS：`00 00 00 01 67`（4 字节起始码；也接受 3 字节起始码）。
fn has_sps(data: &[u8]) -> bool {
    if data.len() < 5 {
        return false;
    }
    let mut i = 0;
    while i + 4 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1 {
            if data[i + 4] == 0x67 {
                return true;
            }
            i += 4;
            continue;
        }
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 && data[i + 3] == 0x67 {
            return true;
        }
        i += 1;
    }
    false
}

/// 建 CUDA 上下文（cuInit → cuDeviceGet(0) → cuCtxCreate_v2），随后立刻 pop：
/// 保持「函数返回后当前线程没有 current 上下文」的不变式，全部由 CtxGuard 负责。
unsafe fn open_cuda_ctx(lib: *mut c_void) -> Result<CudaCtx, String> {
    let init: FnCuInit = sym(lib, b"cuInit\0")
        .ok_or("NVENC 初始化失败: nvcuda.dll 里没有 cuInit（驱动太旧）")?;
    let dev_get: FnCuDeviceGet =
        sym(lib, b"cuDeviceGet\0").ok_or("NVENC 初始化失败: nvcuda.dll 里没有 cuDeviceGet")?;
    let ctx_create: FnCuCtxCreate =
        sym(lib, b"cuCtxCreate_v2\0").ok_or("NVENC 初始化失败: nvcuda.dll 里没有 cuCtxCreate_v2")?;
    let push: FnCuCtxPushCurrent = sym(lib, b"cuCtxPushCurrent_v2\0")
        .ok_or("NVENC 初始化失败: nvcuda.dll 里没有 cuCtxPushCurrent_v2")?;
    let pop: FnCuCtxPopCurrent = sym(lib, b"cuCtxPopCurrent_v2\0")
        .ok_or("NVENC 初始化失败: nvcuda.dll 里没有 cuCtxPopCurrent_v2")?;
    let destroy: FnCuCtxDestroy = sym(lib, b"cuCtxDestroy_v2\0")
        .ok_or("NVENC 初始化失败: nvcuda.dll 里没有 cuCtxDestroy_v2")?;

    let rc = init(0);
    if rc != 0 {
        return Err(format!(
            "NVENC 初始化失败: cuInit 返回 {rc}（{}）；没有可用 NVIDIA GPU 或驱动没装好",
            cu_status_name(rc)
        ));
    }
    let mut dev: i32 = 0;
    let rc = dev_get(&mut dev, 0);
    if rc != 0 {
        return Err(format!(
            "NVENC 初始化失败: cuDeviceGet 返回 {rc}（{}）",
            cu_status_name(rc)
        ));
    }
    let mut ctx: *mut c_void = std::ptr::null_mut();
    let rc = ctx_create(&mut ctx, 0, dev);
    if rc != 0 || ctx.is_null() {
        return Err(format!(
            "NVENC 初始化失败: cuCtxCreate_v2 返回 {rc}（{}）",
            cu_status_name(rc)
        ));
    }
    // cuCtxCreate 会把新上下文设成当前线程的 current，这里立刻摘掉，交给 CtxGuard。
    let mut prev: *mut c_void = std::ptr::null_mut();
    pop(&mut prev);
    Ok(CudaCtx {
        ctx,
        push,
        pop,
        destroy,
    })
}

/// 排障用：打印 NVENC SDK/驱动的版本、GPU 名称、H.264 是否支持、能不能真的建会话。
#[allow(dead_code)] // 排障入口：由 venc::probe_report（enc_probe 测试）调用
pub fn probe() -> String {
    let mut out = String::new();
    let lib = match load_dll("nvEncodeAPI64.dll") {
        Ok(l) => l,
        Err(e) => return format!("NVENC 不可用: {e}"),
    };
    let Some(get_max) = (unsafe {
        sym::<FnGetMaxSupportedVersion>(lib, b"NvEncodeAPIGetMaxSupportedVersion\0")
    }) else {
        return "NVENC 不可用: nvEncodeAPI64.dll 里没有 NvEncodeAPIGetMaxSupportedVersion".to_string();
    };
    let mut raw = 0u32;
    let st = unsafe { get_max(&mut raw) };
    if st != NV_ENC_SUCCESS {
        return format!(
            "NVENC 不可用: NvEncodeAPIGetMaxSupportedVersion 返回 {}（{st}）",
            status_name(st)
        );
    }
    let (dmaj, dmin) = decode_driver_version(raw);
    let api = negotiate_api(dmaj, dmin);
    out.push_str(&format!(
        "驱动支持 NVENC API {dmaj}.{dmin}（原始值 {raw}），头文件 {}.{}（打包 {:#x}），\
         按 {api:#x} 构造结构体版本\n",
        NVENCAPI_MAJOR_VERSION, NVENCAPI_MINOR_VERSION, NVENCAPI_VERSION
    ));

    match query_gpu_name() {
        Ok(name) => out.push_str(&format!("GPU: {name}\n")),
        Err(e) => out.push_str(&format!("GPU: 查询失败（{e}）\n")),
    }

    // 真建一次会话（1280x720 最省事）：这才是「H.264 到底能不能用」的答案。
    let cfg = EncoderConfig::new(1280, 720, 30, 2_000_000);
    match NvencEncoder::new(&cfg) {
        Ok(enc) => {
            out.push_str(&format!("H.264 硬编可用：{}\n", enc.label()));
            drop(enc);
        }
        Err(e) => out.push_str(&format!("H.264 硬编不可用：{e}\n")),
    }
    out
}

// ---------------------------------------------------------------- 自检

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// 合成一帧 NV12：对角渐变 + 棋盘噪声 + 一个移动方块。
    ///
    /// 为什么不用全黑：全黑帧 H.264 只编出几十字节，哪怕编码器完全没工作也「有输出」，
    /// 测不出真假。带运动纹理的画面必须编出几十 KB 才算真在编码。
    fn make_frame(w: u32, h: u32, t: usize) -> Vec<u8> {
        let (w, h) = (w as usize, h as usize);
        let mut buf = vec![0u8; w * h + w * (h / 2)];
        let phase = (t * 7) % 200;
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let checker = (((x >> 3) ^ (y >> 3) ^ t) & 1) * 50;
                let moving = if (x + t * 11) % w < w / 8 && (y + t * 5) % h < h / 8 {
                    60
                } else {
                    0
                };
                buf[row + x] =
                    (((x * 191) / w + (y * 127) / h + checker + moving + phase) % 220 + 20) as u8;
            }
        }
        // UV：慢慢变色 + 棋盘，保证色度平面也不是一张白纸。
        let uv = &mut buf[w * h..];
        for y in 0..h / 2 {
            for x in 0..w {
                let v = if ((x >> 4) ^ (y >> 4)) & 1 == 0 {
                    112 + (t % 16) as u8
                } else {
                    144 + (t % 16) as u8
                };
                uv[y * w + x] = v;
            }
        }
        buf
    }

    /// 结构体布局自检：把 Rust 的 sizeof/offset 和 C 编译器算出来的逐个比对。
    ///
    /// 这份数字是 `gcc -I. layout.c` 在 mingw64 上跑出来的（x86_64，指针 8 字节）。
    /// 函数表顺序错一位、位域少一个 bit，这里都会立刻炸 —— 比在运行期访问违例强一万倍。
    #[test]
    fn ffi_layout_matches_header() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(size_of::<NvEncodeApiFunctionList>(), 2552);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_open_encode_session), 8);
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_get_encode_guid_count),
            16
        );
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_get_encode_guids), 40);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_get_encode_caps), 64);
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_initialize_encoder),
            96
        );
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_create_input_buffer),
            104
        );
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_encode_picture),
            136
        );
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_lock_bitstream), 144);
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_destroy_encoder),
            224
        );
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_open_encode_session_ex),
            240
        );
        assert_eq!(
            offset_of!(NvEncodeApiFunctionList, nv_enc_get_last_error_string),
            304
        );
        assert_eq!(offset_of!(NvEncodeApiFunctionList, reserved2), 352);

        assert_eq!(size_of::<NvEncOpenEncodeSessionExParams>(), 1552);
        assert_eq!(offset_of!(NvEncOpenEncodeSessionExParams, device_type), 4);
        assert_eq!(offset_of!(NvEncOpenEncodeSessionExParams, device), 8);
        assert_eq!(offset_of!(NvEncOpenEncodeSessionExParams, api_version), 24);

        assert_eq!(size_of::<NvEncQp>(), 12);
        assert_eq!(size_of::<NvEncRcParams>(), 128);
        assert_eq!(offset_of!(NvEncRcParams, average_bit_rate), 20);
        assert_eq!(offset_of!(NvEncRcParams, multi_pass), 100);
        assert_eq!(offset_of!(NvEncRcParams, reserved1), 124);

        assert_eq!(size_of::<NvEncConfigH264Vui>(), 112);
        assert_eq!(size_of::<NvEncConfigH264>(), 1792);
        assert_eq!(offset_of!(NvEncConfigH264, level), 4);
        assert_eq!(offset_of!(NvEncConfigH264, idr_period), 8);
        assert_eq!(offset_of!(NvEncConfigH264, h264_vui_parameters), 72);
        assert_eq!(offset_of!(NvEncConfigH264, chroma_format_idc), 192);
        assert_eq!(offset_of!(NvEncConfigH264, output_bit_depth), 212);
        assert_eq!(offset_of!(NvEncConfigH264, input_bit_depth), 216);
        assert_eq!(offset_of!(NvEncConfigH264, reserved1), 224);
        assert_eq!(offset_of!(NvEncConfigH264, reserved2), 1280);

        assert_eq!(size_of::<NvEncCodecConfig>(), 1792);
        assert_eq!(size_of::<NvEncConfig>(), 3584);
        assert_eq!(offset_of!(NvEncConfig, profile_guid), 4);
        assert_eq!(offset_of!(NvEncConfig, gop_length), 20);
        assert_eq!(offset_of!(NvEncConfig, frame_interval_p), 24);
        assert_eq!(offset_of!(NvEncConfig, rc_params), 40);
        assert_eq!(offset_of!(NvEncConfig, encode_codec_config), 168);
        assert_eq!(offset_of!(NvEncConfig, reserved), 1960);
        assert_eq!(offset_of!(NvEncConfig, reserved2), 3072);

        assert_eq!(size_of::<NvEncInitializeParams>(), 1800);
        assert_eq!(offset_of!(NvEncInitializeParams, preset_guid), 20);
        assert_eq!(offset_of!(NvEncInitializeParams, encode_width), 36);
        assert_eq!(offset_of!(NvEncInitializeParams, frame_rate_num), 52);
        assert_eq!(offset_of!(NvEncInitializeParams, enable_ptd), 64);
        assert_eq!(offset_of!(NvEncInitializeParams, priv_data_size), 72);
        assert_eq!(offset_of!(NvEncInitializeParams, encode_config), 88);
        assert_eq!(offset_of!(NvEncInitializeParams, tuning_info), 136);
        assert_eq!(offset_of!(NvEncInitializeParams, buffer_format), 140);
        assert_eq!(offset_of!(NvEncInitializeParams, reserved1), 152);
        assert_eq!(offset_of!(NvEncInitializeParams, reserved2), 1288);

        assert_eq!(size_of::<NvEncCreateInputBuffer>(), 776);
        assert_eq!(offset_of!(NvEncCreateInputBuffer, input_buffer), 24);
        assert_eq!(size_of::<NvEncCreateBitstreamBuffer>(), 776);
        assert_eq!(offset_of!(NvEncCreateBitstreamBuffer, bitstream_buffer), 16);

        assert_eq!(size_of::<NvEncLockInputBuffer>(), 1544);
        assert_eq!(offset_of!(NvEncLockInputBuffer, buffer_data_ptr), 16);
        assert_eq!(offset_of!(NvEncLockInputBuffer, pitch), 24);

        assert_eq!(size_of::<NvEncLockBitstream>(), 1544);
        assert_eq!(offset_of!(NvEncLockBitstream, output_bitstream), 8);
        assert_eq!(offset_of!(NvEncLockBitstream, bitstream_size_in_bytes), 36);
        assert_eq!(offset_of!(NvEncLockBitstream, bitstream_buffer_ptr), 56);
        assert_eq!(offset_of!(NvEncLockBitstream, picture_type), 64);

        assert_eq!(size_of::<NvEncPicParams>(), 3360);
        assert_eq!(offset_of!(NvEncPicParams, encode_pic_flags), 16);
        assert_eq!(offset_of!(NvEncPicParams, input_time_stamp), 24);
        assert_eq!(offset_of!(NvEncPicParams, input_buffer), 40);
        assert_eq!(offset_of!(NvEncPicParams, buffer_fmt), 64);
        assert_eq!(offset_of!(NvEncPicParams, picture_type), 72);
        assert_eq!(offset_of!(NvEncPicParams, codec_pic_params), 80);
        assert_eq!(offset_of!(NvEncPicParams, reserved3), 1768);
        assert_eq!(offset_of!(NvEncPicParams, reserved6), 2904);

        assert_eq!(size_of::<NvEncCapsParam>(), 256);
    }

    /// `probe_nvenc`：打印驱动版本 / GPU / H.264 支持 / `probe()` 输出。
    /// `cargo test --release --bin httpcore probe_nvenc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_nvenc() {
        println!("=== NVENC 探测 ===");
        print!("{}", probe());

        // 再确认一次「真的能出码流」：一帧就够，看有没有 SPS/IDR。
        let cfg = EncoderConfig::new(1280, 720, 30, 4_000_000);
        match NvencEncoder::new(&cfg) {
            Ok(mut enc) => {
                println!("label = {}", enc.label());
                let f = make_frame(1280, 720, 0);
                let t0 = Instant::now();
                match enc.encode_nv12(&f, 1280) {
                    Ok(chunks) => {
                        let n: usize = chunks.iter().map(|c| c.data.len()).sum();
                        println!(
                            "首帧: {:?}，{} 片 / {} 字节，key={:?}，含 SPS={}",
                            t0.elapsed(),
                            chunks.len(),
                            n,
                            chunks.iter().map(|c| c.key).collect::<Vec<_>>(),
                            chunks.iter().any(|c| has_sps(&c.data))
                        );
                        let head: Vec<String> = chunks[0]
                            .data
                            .iter()
                            .take(40)
                            .map(|b| format!("{b:02x}"))
                            .collect();
                        println!("码流前 40 字节: {}", head.join(" "));
                        assert!(n > 1000, "首帧码流只有 {n} 字节，编码器没有真的工作");
                        assert!(chunks.iter().any(|c| c.key), "首帧不是关键帧");
                        assert!(chunks.iter().any(|c| has_sps(&c.data)), "码流里没有 SPS");
                    }
                    Err(e) => panic!("首帧编码失败: {e}"),
                }
            }
            Err(e) => panic!("NVENC 不可用: {e}"),
        }
    }

    /// 一次 nvidia-smi 采样：编码器利用率 + 编码器会话数 + 平均 FPS。
    ///
    /// 为什么不只看 `utilization.encoder`：这个百分比由 NVML 按约 1 秒的窗口统计，
    /// 编码器刚起来的头一两秒一律报 0（实测），单看它容易得出「GPU 没动」的错误结论。
    /// `encoder.stats.sessionCount`（有个会话在跑）和 `averageFps`（真的在出帧）
    /// 才是「这张卡的 NVENC 正在被本进程使用」的硬证据。
    #[derive(Clone, Copy, Default)]
    struct EncStats {
        util: u32,
        sessions: u32,
        fps: u32,
    }

    fn read_encoder_stats() -> Option<EncStats> {
        let out = std::process::Command::new("nvidia-smi")
            .args([
                "--query-gpu=utilization.encoder,encoder.stats.sessionCount,encoder.stats.averageFps",
                "--format=csv,noheader,nounits",
            ])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        let line = s.trim().lines().next()?;
        let mut it = line.split(',').map(|p| p.trim().parse::<u32>().unwrap_or(0));
        Some(EncStats {
            util: it.next().unwrap_or(0),
            sessions: it.next().unwrap_or(0),
            fps: it.next().unwrap_or(0),
        })
    }

    /// `bench_nvenc`：1440p@60/20Mbps 跑 30 帧，打印每帧耗时/字节/关键帧，
    /// 期间用 nvidia-smi 采样编码器利用率，最后验 1080p / 1440p 的强关键帧。
    /// `cargo test --release --bin httpcore bench_nvenc -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_nvenc() {
        let (w, h, fps, bits) = (2560u32, 1440u32, 60u32, 20_000_000u32);
        let cfg = EncoderConfig::new(w, h, fps, bits);
        let mut enc = NvencEncoder::new(&cfg).expect("NVENC 初始化失败");
        println!("=== NVENC 1440p 基准 ===");
        println!("编码器: {}", enc.label());

        // 采样线程：编码期间一直问 nvidia-smi，避免「采样恰好落在两帧之间」误判成 0%。
        let samples: Arc<Mutex<Vec<EncStats>>> = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let sampler = {
            let samples = samples.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match read_encoder_stats() {
                        Some(v) => {
                            if let Ok(mut g) = samples.lock() {
                                g.push(v);
                            }
                        }
                        None => break,
                    }
                }
            })
        };

        let frames: Vec<Vec<u8>> = (0..30).map(|i| make_frame(w, h, i)).collect();
        let mut times = Vec::with_capacity(30);
        let mut sizes = Vec::with_capacity(30);
        let mut keys = Vec::with_capacity(30);
        let mut total = 0usize;
        let mut sps_seen = false;
        for (i, f) in frames.iter().enumerate() {
            let t0 = Instant::now();
            let chunks = enc.encode_nv12(f, w).expect("编码失败");
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            let n: usize = chunks.iter().map(|c| c.data.len()).sum();
            let key = chunks.iter().any(|c| c.key);
            total += n;
            if chunks.iter().any(|c| has_sps(&c.data)) {
                sps_seen = true;
            }
            times.push(ms);
            sizes.push(n);
            keys.push(key);
            println!(
                "帧 {i:2}: {ms:6.2} ms  {n:7} 字节  key={}  片={}",
                key,
                chunks.len()
            );
        }

        // 30 帧只有 ~140ms，而 nvidia-smi 单次调用就要 100ms 上下；更要紧的是
        // NVML 的 utilization.encoder 有 1~2 秒的爬升（实测刚开始全是 0，连续编码
        // 一秒多才爬到几十个百分点）。所以这里持续喂 4~6 秒，直到采到真正非零的样本。
        let soak_start = Instant::now();
        let mut j = 0usize;
        loop {
            let (n, hi, sess) = samples
                .lock()
                .map(|g| {
                    (
                        g.len(),
                        g.iter().map(|s| s.util).max().unwrap_or(0),
                        g.iter().map(|s| s.sessions).max().unwrap_or(0),
                    )
                })
                .unwrap_or((0, 0, 0));
            // NVML 的 utilization.encoder 按约 1 秒的窗口统计，编码器刚起来的头
            // 1~2 秒它一律报 0（实测），30 帧那 130ms 根本反映不出来。这里强制持续
            // 编码至少 4 秒、采够 16 个样本，让窗口完整翻过几页，再看稳态利用率。
            let _ = (hi, sess);
            if (n >= 16 && soak_start.elapsed() >= Duration::from_secs(4))
                || soak_start.elapsed() > Duration::from_secs(6)
            {
                break;
            }
            let f = &frames[j % frames.len()];
            enc.encode_nv12(f, w).expect("浸泡编码失败");
            j += 1;
        }
        stop.store(true, Ordering::Relaxed);
        let _ = sampler.join();

        let avg = times.iter().sum::<f64>() / times.len() as f64;
        let max = times.iter().cloned().fold(0.0f64, f64::max);
        let min = times.iter().cloned().fold(f64::MAX, f64::min);
        println!(
            "--- {}x{}@{}fps {}Mbps：平均 {:.2} ms/帧（最快 {:.2}，最慢 {:.2}），共 {} 字节",
            w, h, fps, bits / 1_000_000, avg, min, max, total
        );
        println!(
            "关键帧: {:?}",
            keys.iter().enumerate().filter(|(_, k)| **k).map(|(i, _)| i).collect::<Vec<_>>()
        );
        println!("码流含 SPS(00 00 00 01 67): {sps_seen}");

        let util = samples.lock().map(|g| g.clone()).unwrap_or_default();
        println!(
            "nvidia-smi utilization.encoder 采样 {} 个: {:?}（最大 {}%）",
            util.len(),
            util.iter().map(|s| s.util).collect::<Vec<_>>(),
            util.iter().map(|s| s.util).max().unwrap_or(0)
        );
        println!(
            "encoder.stats.sessionCount 采样: {:?}；averageFps: {:?}",
            util.iter().map(|s| s.sessions).collect::<Vec<_>>(),
            util.iter().map(|s| s.fps).collect::<Vec<_>>()
        );

        // 首帧必须是 IDR 且带 SPS，否则客户端连第一帧都解不了。
        assert!(keys[0], "首帧不是关键帧");
        assert!(sps_seen, "码流里没有 SPS");
        assert!(sizes.iter().all(|&n| n > 500), "出现了小得离谱的帧: {sizes:?}");
        assert!(avg < 15.0, "1440p 平均 {avg:.2} ms/帧，超过 15ms 判据");
        assert!(
            util.iter().any(|s| s.util > 0),
            "nvidia-smi 没采到编码器利用率 > 0%（样本 {:?}），无法证明真的在用 GPU",
            util.iter().map(|s| s.util).collect::<Vec<_>>()
        );
        assert!(
            util.iter().any(|s| s.sessions > 0),
            "nvidia-smi 没看到任何 NVENC 会话，编码可能落在了别的东西上"
        );

        // ---- 强关键帧：1080p 和 1440p 各验一次「key=true 的分片真的出来了」
        for (cw, ch) in [(1920u32, 1080u32), (2560u32, 1440u32)] {
            let c = EncoderConfig::new(cw, ch, 30, 8_000_000);
            let mut e = NvencEncoder::new(&c).expect("强关键帧测试初始化失败");
            let frame = make_frame(cw, ch, 3);
            for _ in 0..3 {
                e.encode_nv12(&frame, cw).expect("预热编码失败");
            }
            assert!(e.force_keyframe());
            let chunks = e.encode_nv12(&frame, cw).expect("强关键帧编码失败");
            let key = chunks.iter().find(|c| c.key);
            let has = key.is_some();
            let sps = key.map(|c| has_sps(&c.data)).unwrap_or(false);
            println!(
                "force_keyframe {cw}x{ch}: key={has}，SPS={sps}，字节 {}",
                key.map(|c| c.data.len()).unwrap_or(0)
            );
            assert!(has, "{cw}x{ch} 强制关键帧之后没有 key=true 的分片");
            assert!(sps, "{cw}x{ch} 关键帧里没有 SPS");
        }

        // ---- 任意偶数分辨率：抓屏宽高是跟着窗口/手机画布走的，经常出现 1366x768
        // 这种不是 16 倍数的数。NVENC 内部会补到宏块边界，不需要上层去凑尺寸，
        // 但这条很容易在换驱动/换卡时回归，所以留个最小回归检查。
        for (cw, ch) in [(1366u32, 768u32), (1000u32, 600u32), (3840u32, 2160u32)] {
            let c = EncoderConfig::new(cw, ch, 30, 8_000_000);
            let mut e = NvencEncoder::new(&c).expect("非对齐分辨率初始化失败");
            let frame = make_frame(c.width, c.height, 1);
            let chunks = e.encode_nv12(&frame, c.width).expect("非对齐分辨率编码失败");
            let n: usize = chunks.iter().map(|x| x.data.len()).sum();
            println!(
                "非 16 对齐分辨率 {cw}x{ch}: {} 片 / {n} 字节，key={}",
                chunks.len(),
                chunks.iter().any(|c| c.key)
            );
            assert!(n > 1000, "{cw}x{ch} 只编出 {n} 字节");
        }
    }
}