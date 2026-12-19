//! Media Foundation 硬件编码 MFT 后端。
//!
//! 用途：NVIDIA 走 NVENC 直调（见 `nvenc.rs`），Intel Quick Sync / AMD 的驱动会注册
//! 硬件 H.264 编码 MFT，这里用 `MFTEnumEx(MFT_ENUM_FLAG_HARDWARE)` 找出来、喂 NV12 系统内存。
//!
//! 教训（都写在代码里了，别再踩）：
//! - 异步 MFT 必须先把 `MF_TRANSFORM_ASYNC_UNLOCK` 写进 **MFT 自己的属性仓库**
//!   （`IMFTransform::GetAttributes()`），否则 `SetInputType` 直接返回
//!   `MF_E_TRANSFORM_ASYNC_LOCKED`，硬编会被误判成不可用；
//! - 有的驱动 MFT「能激活、能 ProcessInput、每帧只吐 1 字节」，所以上层 `venc::self_test`
//!   必须要求产出足够多的字节，光看「有没有输出」会被骗；
//! - 硬编失败不能把同一进程后面的编码器拖死：候选失败就 `ShutdownObject` 掉再换下一个。

use std::ffi::c_void;

use windows::core::{Interface, GUID, VARIANT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

use super::{Chunk, EncoderConfig};

type Hr = windows::core::HRESULT;

// 项目没开 Win32_System_LibraryLoader feature，直接用 extern 声明两个函数
// （remote.rs 里也是这么干的，同样的写法保持一致的加载方式）。
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(lib: *mut c_void, name: *const u8) -> *const c_void;
}

struct MfEncApi {
    _lib: usize,
    startup: unsafe extern "system" fn(u32, u32) -> Hr,
    mft_enum_ex: unsafe extern "system" fn(
        GUID,
        u32,
        *const MFT_REGISTER_TYPE_INFO,
        *const MFT_REGISTER_TYPE_INFO,
        *mut *mut Option<IMFActivate>,
        *mut u32,
    ) -> Hr,
    create_media_type: unsafe extern "system" fn(*mut *mut c_void) -> Hr,
    create_sample: unsafe extern "system" fn(*mut *mut c_void) -> Hr,
    create_memory_buffer: unsafe extern "system" fn(u32, *mut *mut c_void) -> Hr,
}

unsafe fn enc_sym<T: Copy>(lib: *mut c_void, name: &[u8]) -> Option<T> {
    let p = GetProcAddress(lib, name.as_ptr());
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&p))
    }
}

fn mf_enc_api() -> Option<&'static MfEncApi> {
    static API: std::sync::OnceLock<Option<MfEncApi>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let name: Vec<u16> = "mfplat.dll\0".encode_utf16().collect();
        let lib = LoadLibraryW(name.as_ptr());
        if lib.is_null() {
            return None;
        }
        Some(MfEncApi {
            _lib: lib as usize,
            startup: enc_sym(lib, b"MFStartup\0")?,
            mft_enum_ex: enc_sym(lib, b"MFTEnumEx\0")?,
            create_media_type: enc_sym(lib, b"MFCreateMediaType\0")?,
            create_sample: enc_sym(lib, b"MFCreateSample\0")?,
            create_memory_buffer: enc_sym(lib, b"MFCreateMemoryBuffer\0")?,
        })
    })
    .as_ref()
}

unsafe fn mf_media_type(api: &MfEncApi) -> Result<IMFMediaType, String> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    let hr = (api.create_media_type)(&mut raw);
    hr.ok().map_err(|e| format!("MFCreateMediaType 失败: {e}"))?;
    Ok(IMFMediaType::from_raw(raw))
}

unsafe fn mf_sample(api: &MfEncApi) -> Result<IMFSample, String> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    let hr = (api.create_sample)(&mut raw);
    hr.ok().map_err(|e| format!("MFCreateSample 失败: {e}"))?;
    Ok(IMFSample::from_raw(raw))
}

unsafe fn mf_buffer(api: &MfEncApi, len: u32) -> Result<IMFMediaBuffer, String> {
    let mut raw: *mut c_void = std::ptr::null_mut();
    let hr = (api.create_memory_buffer)(len, &mut raw);
    hr.ok().map_err(|e| format!("MFCreateMemoryBuffer 失败: {e}"))?;
    Ok(IMFMediaBuffer::from_raw(raw))
}

unsafe fn enum_h264_encoders(
    api: &MfEncApi,
    flags: u32,
    out_info: &MFT_REGISTER_TYPE_INFO,
) -> Vec<IMFActivate> {
    let mut acts: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    let hr = (api.mft_enum_ex)(
        MFT_CATEGORY_VIDEO_ENCODER,
        flags | MFT_ENUM_FLAG_SORTANDFILTER.0 as u32,
        std::ptr::null(),
        out_info as *const _,
        &mut acts,
        &mut count,
    );
    let mut out = Vec::new();
    if hr.is_ok() && !acts.is_null() && count > 0 {
        let slice = std::slice::from_raw_parts(acts, count as usize);
        for a in slice {
            if let Some(act) = a {
                out.push(act.clone());
            }
        }
    }
    if !acts.is_null() {
        CoTaskMemFree(Some(acts as *const c_void));
    }
    out
}

fn pack_u64(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

/// 给硬件编码器挂上 DXGI 设备管理器（默认不挂，只有排障开关才挂）。
///
/// NVIDIA/Intel 的硬编 MFT 有时必须挂：不挂的话 ProcessOutput 会返回 0x8000FFFF
/// （灾难性故障）或者一直不出帧。但挂上以后输入就要求 D3D11 纹理，系统内存喂进去
/// 反而失败，所以默认走「系统内存 NV12」这条更通用的路；真遇到只认纹理的机器，
/// 用 HTTPCORE_MF_D3D=1 打开。
unsafe fn attach_d3d_manager(mft: &IMFTransform) -> Result<(), String> {
    let mut device: Option<ID3D11Device> = None;
    let mut ctx: Option<ID3D11DeviceContext> = None;
    let mut level = D3D_FEATURE_LEVEL_11_0;
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        None,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&[
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ]),
        D3D11_SDK_VERSION,
        Some(&mut device),
        Some(&mut level),
        Some(&mut ctx),
    )
    .map_err(|e| format!("创建 D3D11 设备失败: {e}"))?;
    let device = device.ok_or_else(|| "D3D11 设备为空".to_string())?;
    let dxgi: IDXGIDevice = device.cast().map_err(|e| format!("D3D11 转 IDXGIDevice 失败: {e}"))?;
    let mut token = 0u32;
    let mut mgr: Option<IMFDXGIDeviceManager> = None;
    MFCreateDXGIDeviceManager(&mut token, &mut mgr)
        .map_err(|e| format!("创建 DXGI 设备管理器失败: {e}"))?;
    let mgr = mgr.ok_or_else(|| "DXGI 设备管理器为空".to_string())?;
    mgr.ResetDevice(&dxgi, token)
        .map_err(|e| format!("绑定 D3D11 设备失败: {e}"))?;
    mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr.as_raw() as usize)
        .map_err(|e| format!("设置 D3D 设备管理器失败: {e}"))?;
    Ok(())
}

/// MFT 的友好名（例如「Intel® Quick Sync Video H.264 Encoder MFT」）。
unsafe fn act_name(act: &IMFActivate) -> String {
    let mut buf = [0u16; 256];
    let mut len = 0u32;
    if act
        .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, Some(&mut len))
        .is_ok()
    {
        let n = (len as usize).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string();
        if !s.is_empty() {
            return s;
        }
    }
    "未知编码器".to_string()
}

/// 硬件编码 MFT 后端。只接受 `MFT_ENUM_FLAG_HARDWARE` 枚举出来的厂商编码器。
pub struct MfEncoder {
    activate: Option<IMFActivate>,
    mft: IMFTransform,
    api: &'static MfEncApi,
    /// ICodecAPI（动态请求关键帧 / 运行时调码率用；个别 MFT 不支持则为 None）
    codec_api: Option<ICodecAPI>,
    w: u32,
    h: u32,
    /// MFT 想要的行跨度（通常等于宽度，个别驱动会按 16/128 对齐）
    stride: u32,
    in_size: usize,
    ts: i64,
    frame_dur: i64,
    output_samples: bool,
    out_info: MFT_OUTPUT_STREAM_INFO,
    pub name: String,
}

unsafe impl Send for MfEncoder {}

impl MfEncoder {
    pub fn new(cfg: &EncoderConfig) -> Result<Self, String> {
        let api = mf_enc_api().ok_or_else(|| "系统缺少 Media Foundation（Windows N 版？）".to_string())?;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = (api.startup)(MF_VERSION, MFSTARTUP_LITE);
            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_H264,
            };
            let all: Vec<IMFActivate> =
                enum_h264_encoders(api, MFT_ENUM_FLAG_HARDWARE.0 as u32, &out_info);
            // NVIDIA 的 MFT 直接跳过：实测它「能激活、能 ProcessInput，但每帧只吐 1 字节」，
            // 而且拆对象时会偶发访问违例（0xC0000005，整个服务端进程跟着崩）。NVIDIA 走
            // NVENC 直调（nvenc.rs），这条 MF 路径只负责 Intel Quick Sync / AMD。
            let mut skipped_nvidia = false;
            let mut candidates: Vec<IMFActivate> = Vec::new();
            for a in all {
                let n = act_name(&a).to_ascii_lowercase();
                if n.contains("nvidia") || n.starts_with("nv ") {
                    skipped_nvidia = true;
                } else {
                    candidates.push(a);
                }
            }
            if candidates.is_empty() {
                return Err(if skipped_nvidia {
                    "只有 NVIDIA 的硬件 MFT（已跳过：NVIDIA 走 NVENC 直调）".to_string()
                } else {
                    "系统没有注册任何硬件 H.264 编码 MFT".to_string()
                });
            }
            let mut why: Vec<String> = Vec::new();
            for act in candidates {
                let name = act_name(&act);
                match Self::activate(api, act.clone(), cfg) {
                    Ok(mut enc) => {
                        enc.activate = Some(act.clone());
                        if enc.quick_check() {
                            return Ok(enc);
                        }
                        why.push(format!("{name}: 试编码没有产出"));
                        // 先释放 MFT 再关 activate 对象：Drop 里还要给 MFT 发 END_OF_STREAM/FLUSH，
                        // 反过来先 ShutdownObject 再对已销毁的 MFT 发消息会访问违例
                        // （实测每 3 次建/拆就崩一次 0xC0000005）。
                        drop(enc);
                    }
                    Err(e) => why.push(format!("{name}: {e}")),
                }
            }
            Err(format!("硬件编码 MFT 都不可用（{}）", why.join("；")))
        }
    }

    pub fn label(&self) -> String {
        format!("{}（MF 硬编）", self.name)
    }

    unsafe fn activate(api: &'static MfEncApi, act: IMFActivate, cfg: &EncoderConfig) -> Result<Self, String> {
        let name = act_name(&act);
        let (w, h, fps, bitrate_bps) = (cfg.width, cfg.height, cfg.fps, cfg.bitrate_bps);
        // 硬件/异步 MFT 必须先解锁，否则 SetInputType 返回 MF_E_TRANSFORM_ASYNC_LOCKED。
        let _ = act.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
        let mft: IMFTransform = act.ActivateObject().map_err(|e| format!("激活编码器失败: {e}"))?;
        // 解锁要写进 MFT 自己的属性仓库：QI 出来的 IMFAttributes 在多数 MFT 上不是同一个，
        // 之前用 cast 写的等于没做（硬编就此静默失败）。
        if let Ok(attrs) = mft.GetAttributes() {
            let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
        }
        if let Ok(attrs) = mft.cast::<IMFAttributes>() {
            let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
        }
        if std::env::var("HTTPCORE_MF_D3D").is_ok() {
            attach_d3d_manager(&mft).map_err(|e| format!("硬编绑定 D3D11 失败: {e}"))?;
        }

        let out_type = mf_media_type(api)?;
        out_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| format!("SetGUID major: {e}"))?;
        out_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)
            .map_err(|e| format!("SetGUID subtype: {e}"))?;
        out_type
            .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_bps)
            .map_err(|e| format!("SetUINT32 bitrate: {e}"))?;
        out_type
            .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(w, h))
            .map_err(|e| format!("SetUINT64 frame size: {e}"))?;
        out_type
            .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
            .map_err(|e| format!("SetUINT64 frame rate: {e}"))?;
        out_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|e| format!("SetUINT32 interlace: {e}"))?;
        out_type
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
            .map_err(|e| format!("SetUINT64 aspect: {e}"))?;
        let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32);
        mft.SetOutputType(0, &out_type, 0)
            .map_err(|e| format!("SetOutputType 失败: {e}"))?;

        let in_type = mf_media_type(api)?;
        in_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| format!("in major: {e}"))?;
        in_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
            .map_err(|e| format!("in subtype: {e}"))?;
        in_type
            .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(w, h))
            .map_err(|e| format!("in size: {e}"))?;
        in_type
            .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(fps, 1))
            .map_err(|e| format!("in fps: {e}"))?;
        in_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|e| format!("in interlace: {e}"))?;
        in_type
            .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
            .map_err(|e| format!("in aspect: {e}"))?;
        mft.SetInputType(0, &in_type, 0)
            .map_err(|e| format!("SetInputType 失败: {e}"))?;

        // 码率控制：CBR + 低延迟；不同 MFT 支持程度不同，失败忽略继续用默认。
        let codec_api = mft.cast::<ICodecAPI>().ok();
        if let Some(codec) = &codec_api {
            let cbr: VARIANT = (eAVEncCommonRateControlMode_CBR.0 as u32).into();
            let mean: VARIANT = bitrate_bps.into();
            let max_b: VARIANT = bitrate_bps.into();
            let buf: VARIANT = (bitrate_bps / 2).max(200_000).into();
            let low_lat: VARIANT = true.into();
            let gop: VARIANT = (fps.saturating_mul(2)).max(30).into();
            let _ = codec.SetValue(&CODECAPI_AVEncCommonRateControlMode, &cbr);
            let _ = codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &mean);
            let _ = codec.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &max_b);
            let _ = codec.SetValue(&CODECAPI_AVEncCommonBufferSize, &buf);
            let _ = codec.SetValue(&CODECAPI_AVLowLatencyMode, &low_lat);
            let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &gop);
        }

        let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
        let _ = mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);

        let mft_stride = mft
            .GetInputCurrentType(0)
            .ok()
            .and_then(|t| t.GetUINT32(&MF_MT_DEFAULT_STRIDE).ok())
            .map(|v| (v as i32).unsigned_abs())
            .filter(|v| *v >= w)
            .unwrap_or(w);
        let out_info = mft.GetOutputStreamInfo(0).unwrap_or_default();
        let output_samples = (out_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
        let in_size = mft_stride as usize * h as usize * 3 / 2;
        Ok(Self {
            activate: None,
            mft,
            api,
            codec_api,
            w,
            h,
            stride: mft_stride,
            in_size,
            ts: 0,
            frame_dur: 10_000_000 / fps.max(1) as i64,
            output_samples,
            out_info,
            name,
        })
    }

    /// 激活后先偷偷编一帧确认「真的干活」：有的驱动 MFT 每帧只吐 1 字节。
    fn quick_check(&mut self) -> bool {
        let mut nv12 = vec![0u8; self.w as usize * self.h as usize * 3 / 2];
        for (i, v) in nv12[..self.w as usize * self.h as usize].iter_mut().enumerate() {
            *v = ((i * 7 + i / 64) % 220 + 16) as u8;
        }
        nv12[self.w as usize * self.h as usize..].fill(100);
        match self.encode_nv12(&nv12, self.w) {
            Ok(chunks) => {
                let total: usize = chunks.iter().map(|c| c.data.len()).sum();
                total > 500
            }
            Err(_) => false,
        }
    }

    pub fn encode_nv12(&mut self, nv12: &[u8], stride: u32) -> Result<Vec<Chunk>, String> {
        let (w, h, st) = (self.w as usize, self.h as usize, self.stride as usize);
        let need = self.in_size;
        if nv12.len() < stride as usize * h * 3 / 2 || need < st * h + st * (h / 2) {
            return Err(format!("NV12 缓冲太小（{stride}x{h}）"));
        }
        unsafe {
            let buf = mf_buffer(self.api, need as u32)?;
            {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut max = 0u32;
                buf.Lock(&mut ptr, Some(&mut max), None)
                    .map_err(|e| format!("输入缓冲 Lock 失败: {e}"))?;
                // 调用方行跨度可能 != MFT 想要的跨度：逐行拷贝（Y 和 UV 各自按行）。
                let src = nv12.as_ptr();
                for y in 0..h {
                    std::ptr::copy_nonoverlapping(
                        src.add(y * stride as usize),
                        ptr.add(y * st),
                        w,
                    );
                }
                let uv_src = src.add(stride as usize * h);
                let uv_dst = ptr.add(st * h);
                for y in 0..h / 2 {
                    std::ptr::copy_nonoverlapping(
                        uv_src.add(y * stride as usize),
                        uv_dst.add(y * st),
                        w,
                    );
                }
                let _ = buf.Unlock();
            }
            let _ = buf.SetCurrentLength(need as u32);
            let sample = mf_sample(self.api)?;
            sample.AddBuffer(&buf).map_err(|e| format!("AddBuffer 失败: {e}"))?;
            sample.SetSampleTime(self.ts).map_err(|e| format!("SetSampleTime: {e}"))?;
            sample
                .SetSampleDuration(self.frame_dur)
                .map_err(|e| format!("SetSampleDuration: {e}"))?;
            self.ts += self.frame_dur;

            // 先不 drain：有的异步硬编在还没收到任何输入时调 ProcessOutput 会直接返回
            // 0x8000FFFF（灾难性故障），把整个编码器判死。等这一帧送进去再说。
            let mut chunks: Vec<Chunk> = Vec::new();
            // 异步 MFT 会把输入先排队：ProcessInput 常先返回 MF_E_NOTACCEPTING，
            // 输出也要等十几毫秒。这里做有上限的轮询，一边抽码流一边等它收下这帧。
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(120);
            loop {
                match self.mft.ProcessInput(0, &sample, 0) {
                    Ok(()) => break,
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        chunks.extend(self.drain()?);
                        if std::time::Instant::now() >= deadline {
                            return Err("编码器持续不接受输入（异步 MFT 卡住）".into());
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    Err(e) => return Err(format!("ProcessInput 失败: {e}")),
                }
            }
            chunks.extend(self.drain()?);
            Ok(chunks)
        }
    }

    pub fn force_keyframe(&mut self) -> bool {
        let Some(codec) = &self.codec_api else { return false };
        let one: VARIANT = 1u32.into();
        unsafe { codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &one).is_ok() }
    }

    unsafe fn drain(&mut self) -> Result<Vec<Chunk>, String> {
        let mut chunks = Vec::new();
        loop {
            let mut out = MFT_OUTPUT_DATA_BUFFER::default();
            out.dwStreamID = 0;
            if !self.output_samples {
                let s = mf_sample(self.api)?;
                let b = mf_buffer(self.api, self.out_info.cbSize.max(2 * 1024 * 1024))?;
                s.AddBuffer(&b).map_err(|e| format!("输出 AddBuffer: {e}"))?;
                out.pSample = std::mem::ManuallyDrop::new(Some(s));
            }
            let mut status = 0u32;
            let res = self.mft.ProcessOutput(0, std::slice::from_mut(&mut out), &mut status);
            let got = std::mem::ManuallyDrop::take(&mut out.pSample);
            let _events = std::mem::ManuallyDrop::take(&mut out.pEvents);
            match res {
                Ok(()) => {
                    if let Some(sample) = got {
                        let buf = sample
                            .ConvertToContiguousBuffer()
                            .map_err(|e| format!("ConvertToContiguousBuffer: {e}"))?;
                        let mut ptr: *mut u8 = std::ptr::null_mut();
                        let mut max = 0u32;
                        let mut len = 0u32;
                        buf.Lock(&mut ptr, Some(&mut max), Some(&mut len))
                            .map_err(|e| format!("输出 Lock 失败: {e}"))?;
                        let raw = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                        let _ = buf.Unlock();
                        if !raw.is_empty() {
                            chunks.push(Chunk { data: raw, key: false });
                        }
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                Err(e) => return Err(format!("ProcessOutput 失败: {e}")),
            }
        }
        Ok(chunks)
    }
}

impl Drop for MfEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Some(act) = self.activate.take() {
                let _ = act.ShutdownObject();
            }
        }
    }
}

/// 排障用：列出这台机器上注册的硬件 H.264 编码 MFT 名字。
#[allow(dead_code)] // 排障入口：由 venc::probe_report（enc_probe 测试）调用
pub fn probe() -> String {
    let Some(api) = mf_enc_api() else {
        return "Media Foundation 不可用".to_string();
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = (api.startup)(MF_VERSION, MFSTARTUP_LITE);
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let list = enum_h264_encoders(api, MFT_ENUM_FLAG_HARDWARE.0 as u32, &out_info);
        if list.is_empty() {
            return "没有硬件 H.264 编码 MFT（Intel/AMD 驱动没装或系统被精简）".to_string();
        }
        let mut out: Vec<String> = Vec::new();
        for a in list.iter() {
            let n = act_name(a);
            if n.to_ascii_lowercase().contains("nvidia") {
                out.push(format!("{n}（不用：NVIDIA 走 NVENC 直调）"));
            } else {
                out.push(n);
            }
        }
        out.dedup();
        format!("硬件 MFT: {}", out.join(" / "))
    }
}