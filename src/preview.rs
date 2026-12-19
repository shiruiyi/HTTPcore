// 内置预览：图片解码、音频播放（不调用系统播放器，避免弹"打开方式"）。
use std::path::Path;
use std::time::Duration;

use rodio::Source;

/// 读图片并缩放到不超过 max 边长，返回 RGBA + 尺寸。
pub fn load_image(path: &Path, max: u32) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::open(path).ok()?;
    let img = img.to_rgba8();
    let (w, h) = (img.width(), img.height());
    let scale = (max as f32 / w.max(h) as f32).min(1.0);
    let (nw, nh) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    let resized = if scale < 1.0 {
        image::imageops::resize(&img, nw.max(1), nh.max(1), image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Some((resized.as_raw().clone(), resized.width().max(1), resized.height().max(1)))
}

pub struct AudioHandle {
    // 字段顺序不能改：OutputStream 必须比 Sink 活得久
    _stream: rodio::OutputStream,
    sink: rodio::Sink,
    duration: Option<Duration>,
}

impl AudioHandle {
    pub fn play(path: &Path) -> Result<Self, String> {
        Self::play_at(path, None)
    }

    /// 从指定位置开始播放（用于"重播"或播放结束后的回退）。
    pub fn play_at(path: &Path, from: Option<Duration>) -> Result<Self, String> {
        let stream =
            rodio::OutputStreamBuilder::open_default_stream().map_err(|e| e.to_string())?;
        let sink = rodio::Sink::connect_new(stream.mixer());
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut source = rodio::Decoder::try_from(file).map_err(|e| e.to_string())?;
        let duration = source.total_duration();
        if let Some(pos) = from {
            let _ = source.try_seek(pos);
        }
        sink.append(source);
        sink.play();
        Ok(Self { _stream: stream, sink, duration })
    }

    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    pub fn pos(&self) -> Duration {
        self.sink.get_pos()
    }

    pub fn seek(&self, pos: Duration) -> Result<(), String> {
        self.sink.try_seek(pos).map_err(|e| e.to_string())
    }

    pub fn set_playing(&self, on: bool) {
        if on {
            self.sink.play();
        } else {
            self.sink.pause();
        }
    }

    pub fn is_playing(&self) -> bool {
        !self.sink.is_paused() && !self.sink.empty()
    }

    /// 播放队列空 = 已经播完（或还没开始）。
    pub fn finished(&self) -> bool {
        self.sink.empty()
    }

    pub fn volume(&self) -> f32 {
        self.sink.volume()
    }

    pub fn set_volume(&self, v: f32) {
        self.sink.set_volume(v.clamp(0.0, 2.0));
    }

    pub fn stop(&self) {
        self.sink.stop();
    }
}
