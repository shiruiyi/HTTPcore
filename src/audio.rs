//! 远程桌面音频采集（把电脑正在播放的声音送给手机）。
//!
//! 只采「电脑正在放什么」——WASAPI 回环抓的是默认**播放**设备（扬声器/耳机）的混音，
//! 不是麦克风，所以不需要任何隐私授权，也不会把话筒里的声音传出去。
//!
//! 编码选 PCM 16-bit，两档质量：
//! - `native`：跟随设备混音格式（通常 48kHz / 立体声），≈1.5 Mbps，音质和本机一致；
//! - `smooth`：下混单声道 + 降到 24kHz，≈384 kbps，语音/视频解说完全够用。
//!
//! 不引第三方音频编解码库（离线构建）：PCM 没有解码器兼容性问题，手机端
//! `AudioTrack` 直接喂就行，延迟也比「编码→解码」低。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::Sender;

/// 一段可直接播放的 PCM（i16 小端交错）。
pub struct AudioChunk {
    pub seq: u32,
    pub rate: u32,
    pub channels: u8,
    pub data: Vec<u8>,
}

pub enum AudioEvent {
    Chunk(AudioChunk),
    /// 采集失败（没有播放设备 / WASAPI 打不开）：整条会话只报一次，客户端提示一下。
    Error(String),
}

/// 采集线程句柄：`stop()` 后线程最多 20ms 退出。
pub struct AudioHandle {
    stop: Arc<AtomicBool>,
}

impl AudioHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动采集。返回 Err 表示这台电脑上根本起不来（比如没有播放设备）。
pub fn spawn(tx: Sender<AudioEvent>, quality: String) -> Result<AudioHandle, String> {
    imp::spawn(tx, quality)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::time::Duration;
    use windows::core::GUID;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    const IEEE_FLOAT_TAG: u16 = 3;
    const EXTENSIBLE_TAG: u16 = 0xFFFE;
    const IEEE_FLOAT_GUID: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    pub fn spawn(tx: Sender<AudioEvent>, quality: String) -> Result<AudioHandle, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("httpcore-remote-audio".into())
            .spawn(move || {
                // run() 内部全是 WASAPI 的 COM 调用，整体包在 unsafe 里。
                if let Err(e) = unsafe { run(&tx, &stop2, &quality) } {
                    let _ = tx.try_send(AudioEvent::Error(e));
                }
            });
        match spawned {
            Ok(_) => Ok(AudioHandle { stop }),
            Err(e) => Err(format!("启动音频线程失败：{e}")),
        }
    }

    /// 混音格式的解析结果。
    struct Fmt {
        rate: u32,
        channels: usize,
        /// 每帧字节数
        block: usize,
        kind: SampleKind,
    }

    #[derive(Clone, Copy, PartialEq)]
    enum SampleKind {
        F32,
        I16,
        I24,
        I32,
    }

    unsafe fn run(tx: &Sender<AudioEvent>, stop: &AtomicBool, quality: &str) -> Result<(), String> {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumr: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("初始化音频设备失败：{e}"))?;
        let device = enumr
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| format!("找不到默认播放设备（电脑没插音箱/耳机？）：{e}"))?;
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("打开播放设备失败：{e}"))?;

        let pwfx = client
            .GetMixFormat()
            .map_err(|e| format!("读取混音格式失败：{e}"))?;
        if pwfx.is_null() {
            return Err("读取混音格式失败：返回空指针".into());
        }
        let fmt = read_fmt(&*pwfx);

        // 回环采集：抓默认播放设备的混音（电脑正在放什么，手机就听到什么）。
        // 有些设备的混音格式要求非零缓冲，先用 20ms，失败再退回 0（事件驱动默认）。
        let mut init = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            200_000,
            0,
            pwfx,
            None,
        );
        if init.is_err() {
            init = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                0,
                0,
                pwfx,
                None,
            );
        }
        // 格式结构体是 COM 分配的，Initialize 完再释放。
        CoTaskMemFree(Some(pwfx as *const core::ffi::c_void));
        init.map_err(|e| format!("初始化回环采集失败：{e}"))?;

        let cap: IAudioCaptureClient = client
            .GetService()
            .map_err(|e| format!("获取采集接口失败：{e}"))?;
        client.Start().map_err(|e| format!("启动音频采集失败：{e}"))?;

        let smooth = quality == "smooth";
        // 「原生」= 最多 48kHz / 立体声，不丢任何可听的细节。
        // 很多游戏声卡/HDMI 默认混音是 96kHz 8 声道（7.1）：原样发就是 12Mbps，
        // 纯浪费带宽；降到 48k 立体声听感一致，带宽只要 1.5Mbps。
        let native_rate = fmt.rate.min(48_000);
        let dst_rate = if smooth { 24_000u32 } else { native_rate };
        let dst_ch = if smooth { 1usize } else { fmt.channels.min(2) };
        let mut rs = Resampler::new(fmt.rate, dst_rate, fmt.channels, dst_ch);
        let mut acc: Vec<i16> = Vec::with_capacity(dst_rate as usize);
        let chunk_frames = (dst_rate / 50).max(1) as usize; // 20ms 一包
        let mut seq = 0u32;
        // 手机端一路静音时不必占用带宽：整包全 0 就不发（手机 AudioTrack 自然安静）。
        let mut silent_streak = 0u32;

        while !stop.load(Ordering::SeqCst) {
            let mut size = cap.GetNextPacketSize().unwrap_or(0);
            if size == 0 {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            let mut played_any = false;
            while size > 0 {
                let mut pdata: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if cap
                    .GetBuffer(&mut pdata, &mut frames, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                if !pdata.is_null() && frames > 0 {
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                    let n = frames as usize;
                    if silent {
                        rs.push_silence(n, &mut acc);
                    } else {
                        let bytes = std::slice::from_raw_parts(pdata, n * fmt.block);
                        rs.push(bytes, n, &fmt, &mut acc);
                    }
                    played_any = true;
                }
                let _ = cap.ReleaseBuffer(frames);
                size = cap.GetNextPacketSize().unwrap_or(0);
            }
            if !played_any {
                continue;
            }
            // 攒够 20ms 就发一包；多余的留到下一轮。
            while acc.len() >= chunk_frames * dst_ch {
                let take = chunk_frames * dst_ch;
                let chunk: Vec<i16> = acc.drain(..take).collect();
                if chunk.iter().all(|&s| s == 0) {
                    silent_streak = silent_streak.saturating_add(1);
                    // 前 2 包（约 40ms）还是发出去：避免手机端刚开声音时因为
                    // 「没有数据」误判成连不上；之后静音就真的不发了。
                    if silent_streak > 2 {
                        continue;
                    }
                } else {
                    silent_streak = 0;
                }
                let mut data = Vec::with_capacity(chunk.len() * 2);
                for s in &chunk {
                    data.extend_from_slice(&s.to_le_bytes());
                }
                seq = seq.wrapping_add(1);
                if tx
                    .try_send(AudioEvent::Chunk(AudioChunk {
                        seq,
                        rate: dst_rate,
                        channels: dst_ch as u8,
                        data,
                    }))
                    .is_err()
                {
                    // 通道满（网络慢/手机端没在收）：丢掉这一包，绝不阻塞视频。
                }
            }
        }
        let _ = client.Stop();
        Ok(())
    }

    unsafe fn read_fmt(f: &WAVEFORMATEX) -> Fmt {
        let mut kind = match f.wBitsPerSample {
            32 if f.wFormatTag == IEEE_FLOAT_TAG => SampleKind::F32,
            32 => SampleKind::I32,
            24 => SampleKind::I24,
            _ => SampleKind::I16,
        };
        if f.wFormatTag == EXTENSIBLE_TAG {
            let ext = &*(f as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE);
            // WAVEFORMATEXTENSIBLE 是 packed 结构，字段可能未对齐，必须按字节读。
            let sub: GUID = std::ptr::read_unaligned(std::ptr::addr_of!(ext.SubFormat));
            if sub == IEEE_FLOAT_GUID {
                kind = SampleKind::F32;
            }
        }
        Fmt {
            rate: f.nSamplesPerSec.max(8000),
            channels: (f.nChannels as usize).clamp(1, 8),
            block: (f.nBlockAlign as usize).max(2),
            kind,
        }
    }

    /// 线性重采样 + 下混。源格式按帧交错；输出 i16 交错（[self.out_ch] 声道）。
    struct Resampler {
        src_rate: u32,
        dst_rate: u32,
        /// 输出声道数（native = 源声道数，smooth = 1）
        out_ch: usize,
        /// 当前输入缓冲的声道数（下混后 = 1）
        in_ch: usize,
        /// 已消费到输入缓冲的帧位置（小数）
        pos: f64,
        /// 上一包最后一个源帧（in_ch 个采样），用于跨包插值
        carry: Vec<f32>,
    }

    impl Resampler {
        fn new(src_rate: u32, dst_rate: u32, src_ch: usize, dst_ch: usize) -> Self {
            Self {
                src_rate,
                dst_rate,
                out_ch: dst_ch,
                in_ch: src_ch,
                pos: 0.0,
                carry: Vec::new(),
            }
        }

        fn step(&self) -> f64 {
            self.src_rate as f64 / self.dst_rate.max(1) as f64
        }

        /// 把一包原始字节转成浮点（必要时下混），然后重采样进 acc。
        fn push(&mut self, bytes: &[u8], frames: usize, fmt: &Fmt, acc: &mut Vec<i16>) {
            let per = fmt.block / fmt.channels.max(1);
            let ch_in = fmt.channels;
            let out = self.out_ch;
            let ch = if out == 1 { 1 } else { 2.min(ch_in.max(1)) };
            self.in_ch = ch;
            let mut buf: Vec<f32> = Vec::with_capacity(frames * ch);
            for i in 0..frames {
                let base = i * fmt.block;
                if ch == 1 {
                    // 单声道：所有声道平均（流畅档，语音/解说够用）。
                    let mut sum = 0f32;
                    for c in 0..ch_in {
                        sum += sample_at(bytes, base + c * per, fmt.kind);
                    }
                    buf.push(sum / ch_in.max(1) as f32);
                } else {
                    // 立体声：按 WAVEFORMATEXTENSIBLE 的标准顺序下混
                    // FL FR FC LFE BL BR SL SR（LFE 丢掉，不做低音炮混入）。
                    let s = |c: usize| -> f32 {
                        if c < ch_in {
                            sample_at(bytes, base + c * per, fmt.kind)
                        } else {
                            0.0
                        }
                    };
                    let (fl, fr) = (s(0), s(1));
                    let (fc, bl, br, sl, sr) = if ch_in > 2 {
                        (s(2), s(4), s(5), s(6), s(7))
                    } else {
                        (0.0, 0.0, 0.0, 0.0, 0.0)
                    };
                    let l = fl + 0.7071 * fc + 0.7071 * bl + 0.7071 * sl;
                    let r = fr + 0.7071 * fc + 0.7071 * br + 0.7071 * sr;
                    buf.push(l.clamp(-1.0, 1.0));
                    buf.push(r.clamp(-1.0, 1.0));
                }
            }
            self.consume(&buf, acc);
        }

        fn push_silence(&mut self, frames: usize, acc: &mut Vec<i16>) {
            let ch = self.in_ch.max(1);
            let zeros = vec![0f32; frames * ch];
            self.consume(&zeros, acc);
        }

        fn consume(&mut self, input: &[f32], acc: &mut Vec<i16>) {
            let ch = self.in_ch.max(1);
            // 跨包拼接：上一次留下的尾帧 + 本包，保证插值连续。
            let mut src = std::mem::take(&mut self.carry);
            let carry_ok = src.len() == ch;
            if !carry_ok {
                src.clear();
            }
            src.extend_from_slice(input);
            let frames_in = src.len() / ch;
            if frames_in < 2 {
                self.carry = src;
                return;
            }
            let step = self.step();
            let last = (frames_in - 1) as f64;
            let mut pos = self.pos;
            while pos < last {
                let i0 = pos.floor() as usize;
                let frac = (pos - i0 as f64) as f32;
                for c in 0..ch {
                    let a = src[i0 * ch + c];
                    let b = src[(i0 + 1) * ch + c];
                    let v = a + (b - a) * frac;
                    acc.push((v.clamp(-1.0, 1.0) * 32767.0) as i16);
                }
                pos += step;
            }
            self.pos = (pos - last).max(0.0);
            self.carry = src[src.len() - ch..].to_vec();
        }
    }

    #[inline]
    fn sample_at(bytes: &[u8], o: usize, kind: SampleKind) -> f32 {
        match kind {
            SampleKind::F32 => {
                if o + 4 <= bytes.len() {
                    f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]])
                } else {
                    0.0
                }
            }
            SampleKind::I16 => {
                if o + 2 <= bytes.len() {
                    i16::from_le_bytes([bytes[o], bytes[o + 1]]) as f32 / 32768.0
                } else {
                    0.0
                }
            }
            SampleKind::I24 => {
                if o + 3 <= bytes.len() {
                    let v = (bytes[o] as i32) | ((bytes[o + 1] as i32) << 8) | ((bytes[o + 2] as i32) << 16);
                    // 24 位有符号 → 归一化
                    (v << 8) as f32 / 2147483648.0
                } else {
                    0.0
                }
            }
            SampleKind::I32 => {
                if o + 4 <= bytes.len() {
                    i32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]) as f32
                        / 2147483648.0
                } else {
                    0.0
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn spawn(_tx: Sender<AudioEvent>, _quality: String) -> Result<AudioHandle, String> {
        Err("当前平台不支持音频采集".into())
    }
}