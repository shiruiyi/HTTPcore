// 应用图标：统一从 assets/icon.png 解码，供窗口、托盘、exe 资源使用。
pub fn rgba(size: u32) -> Option<(Vec<u8>, u32, u32)> {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let img = image::imageops::resize(&img, size, size, image::imageops::FilterType::Lanczos3);
    Some((img.into_raw(), size, size))
}
