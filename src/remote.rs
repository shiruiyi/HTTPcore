//! 远程桌面（服务端）：GDI 抓屏 + SendInput 注入 + 会话登记。
//!
//! 设计要点：
//! - 传输走现有 HTTPS 端口上的 WSS（`/api/remote/ws`），所以局域网、DDNS、frp
//!   三种入口**不需要各写一套**：地址怎么来的就怎么连，TLS/令牌/签名校验完全复用。
//! - 抓屏只做「有变化才发」：每帧先对 BGRA 缓冲做一次 FNV 哈希，画面没变就只发
//!   一条很轻的光标位置事件；静止桌面几乎不占带宽。
//! - 权限是双层的：全局 `remote.enabled` + 每台已配对设备的 `remote_allowed`。
//!   连接期间每 10 秒回库复核，设备被删除/拉黑/取消授权会立即断开。
//! - 会话必须可见、可断开：服务端「服务 → 远程桌面」和首页状态条都会显示当前
//!   正在被哪台设备控制，可以一键踢掉。

use crate::db::Device;
use crate::state::AppState;
use axum::extract::ws::{Message as WsMsg, WebSocket};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};

/// 远程桌面协议版本（和文件协议独立演进）。
pub const PROTOCOL: u32 = 1;

/// 默认画质参数；客户端可以逐帧协商，但不会超过配置/显示器上限。
/// 宽度 0 表示「自适应」：按服务端最大宽度与当前显示器宽度取小。
pub const DEFAULT_FPS: u8 = 60;
/// 兼容旧协议保留的占位值；画质现在完全由码率控制。
pub const DEFAULT_QUALITY: u8 = 0;
/// 宽度 0 表示自适应：跟随当前显示器原始宽度。
pub const DEFAULT_WIDTH: u32 = 0;
pub const DEFAULT_BITRATE: u32 = 16000;
pub const MAX_FPS_LIMIT: u8 = 240;
pub const MAX_WIDTH_LIMIT: u32 = 3840;
pub const MAX_BITRATE_LIMIT: u32 = 40_000;

// ---------------------------------------------------------------- 会话

/// 一条正在进行的远程控制会话（UI 展示 + 审计）。
#[derive(Clone, Debug, Serialize)]
pub struct SessionInfo {
    pub id: u64,
    /// 设备令牌哈希（UI 精确踢掉某一台设备的会话，不误伤同名设备）
    pub token_hash: String,
    pub device: String,
    pub ip: String,
    pub started: i64,
    pub last_input: i64,
    /// 手机请求的帧率（view 里的 fps）
    pub fps: u8,
    /// 最近一秒真实发出去多少帧（实测；静止时会是 0）。界面用它看「到底卡在哪」。
    #[serde(default)]
    pub actual_fps: u8,
    pub bitrate: u32,
    pub width: u32,
    pub height: u32,
    pub screen_w: u32,
    pub screen_h: u32,
    pub frames: u64,
    pub bytes: u64,
}

/// 会话登记表：UI 读它，服务端用 `kick` 主动断开。
pub struct RemoteHub {
    next_id: AtomicU64,
    sessions: Mutex<Vec<SessionInfo>>,
    version: AtomicU64,
    kick_tx: broadcast::Sender<u64>,
}

impl RemoteHub {
    pub fn new() -> Self {
        let (kick_tx, _) = broadcast::channel(64);
        Self {
            next_id: AtomicU64::new(1),
            sessions: Mutex::new(Vec::new()),
            version: AtomicU64::new(1),
            kick_tx,
        }
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    fn bump(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        self.sessions.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn get(&self, id: u64) -> Option<SessionInfo> {
        self.sessions
            .lock()
            .ok()
            .and_then(|s| s.iter().find(|x| x.id == id).cloned())
    }

    /// 会话数（加锁后判定，避免两个连接同时抢最后一个名额）。
    pub fn try_add(&self, mut info: SessionInfo, limit: usize) -> Option<u64> {
        let mut g = self.sessions.lock().ok()?;
        if g.len() >= limit.max(1) {
            return None;
        }
        info.id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let id = info.id;
        g.push(info);
        drop(g);
        self.bump();
        Some(id)
    }

    pub fn remove(&self, id: u64) {
        if let Ok(mut g) = self.sessions.lock() {
            g.retain(|s| s.id != id);
        }
        self.bump();
    }

    pub fn update<F: FnOnce(&mut SessionInfo)>(&self, id: u64, f: F) {
        if let Ok(mut g) = self.sessions.lock() {
            if let Some(s) = g.iter_mut().find(|s| s.id == id) {
                f(s);
            }
        }
    }

    /// 每秒最多刷新一次 UI 版本号，避免每帧都让界面重绘。
    pub fn update_stats(
        &self,
        id: u64,
        bytes: u64,
        frames: u64,
        w: u32,
        h: u32,
        sw: u32,
        sh: u32,
        actual_fps: u8,
    ) {
        if let Ok(mut g) = self.sessions.lock() {
            if let Some(s) = g.iter_mut().find(|s| s.id == id) {
                s.bytes = bytes;
                s.frames = frames;
                s.width = w;
                s.height = h;
                s.screen_w = sw;
                s.screen_h = sh;
                s.actual_fps = actual_fps;
            }
        }
        self.bump();
    }

    pub fn touch_input(&self, id: u64) {
        if let Ok(mut g) = self.sessions.lock() {
            if let Some(s) = g.iter_mut().find(|s| s.id == id) {
                s.last_input = crate::state::now_ms();
            }
        }
    }

    pub fn kick(&self, id: u64) {
        let _ = self.kick_tx.send(id);
    }

    pub fn kick_all(&self) {
        let ids: Vec<u64> = self.list().into_iter().map(|s| s.id).collect();
        for id in ids {
            self.kick(id);
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<u64> {
        self.kick_tx.subscribe()
    }
}

// ---------------------------------------------------------------- 显示器

/// 一块被抓取的屏幕区域（物理像素，虚拟桌面坐标）。
/// 默认是主显示器；多显示器时手机可以切换。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, Serialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 当前显示器刷新率（Hz）；拿不到时按 60 算。
    pub refresh_hz: u32,
}

/// 枚举所有显示器。枚举失败/无桌面时回退成整块虚拟桌面，保证至少能连。
pub fn monitors() -> Vec<MonitorInfo> {
    let mut list = win::enum_monitors();
    if list.is_empty() {
        if let Some((x, y, w, h)) = win::virtual_screen() {
            list.push(MonitorInfo {
                index: 0,
                primary: true,
                x,
                y,
                w,
                h,
                refresh_hz: 60,
            });
        }
    }
    for (i, m) in list.iter_mut().enumerate() {
        m.index = i;
    }
    list
}

/// 主显示器区域；没有主屏标记时用第一块。
pub fn primary_region() -> Option<Region> {
    let list = monitors();
    list.iter()
        .find(|m| m.primary)
        .or_else(|| list.first())
        .map(|m| Region { x: m.x, y: m.y, w: m.w, h: m.h })
}

/// 当前主显示器刷新率（Hz）。会话帧率上限不能超过它；拿不到时按 60。
pub fn display_refresh_hz() -> u32 {
    let list = monitors();
    list.iter()
        .find(|m| m.primary)
        .or_else(|| list.first())
        .map(|m| m.refresh_hz)
        .unwrap_or(60)
        .clamp(30, 360)
}

// ---------------------------------------------------------------- 视图参数

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewCfg {
    /// 0 = 自适应（跟随手机画布 / 显示器宽度）；否则是目标宽度上限。
    pub max_width: u32,
    pub bitrate: u32,
    pub fps: u8,
    /// 手机端视频显示区域的物理像素宽高。0 = 老客户端没传，按 1920 兜底。
    /// 自适应模式据此选编码分辨率：手机画布 2400px 宽就别只编 1920 再放大成糊的。
    pub view_w: u32,
    pub view_h: u32,
}

impl Default for ViewCfg {
    fn default() -> Self {
        Self {
            max_width: DEFAULT_WIDTH,
            bitrate: DEFAULT_BITRATE,
            fps: DEFAULT_FPS,
            view_w: 0,
            view_h: 0,
        }
    }
}

/// 服务端硬上限：帧率最高与当前显示器刷新率一致，码率最高 40Mbps。
pub fn hard_limits(_cfg: &crate::config::RemoteCfg) -> (u8, u32, u32) {
    let refresh = display_refresh_hz().min(MAX_FPS_LIMIT as u32).max(1) as u8;
    (refresh, MAX_WIDTH_LIMIT, MAX_BITRATE_LIMIT)
}

/// 把客户端请求的参数夹到配置允许的范围；客户端不能超配（防止一台手机把
/// 服务端 CPU/带宽吃满）。默认值也在这里统一。
pub fn clamp_view(
    cfg: &crate::config::RemoteCfg,
    want_w: Option<u32>,
    _want_q: Option<u8>,
    want_bitrate: Option<u32>,
    want_fps: Option<u8>,
) -> ViewCfg {
    let (hard_fps, hard_w, hard_bps) = hard_limits(cfg);
    let width = match want_w {
        // None / 0 = 自适应：跟随当前显示器原始宽度。
        None | Some(0) => 0,
        Some(w) => w.clamp(320, hard_w),
    };
    ViewCfg {
        max_width: width,
        bitrate: want_bitrate.unwrap_or(DEFAULT_BITRATE).clamp(128, hard_bps),
        fps: want_fps.unwrap_or(DEFAULT_FPS).clamp(1, hard_fps),
        view_w: 0,
        view_h: 0,
    }
}

// ---------------------------------------------------------------- 抓屏/编码目标尺寸

/// 手机端想要的编码宽度：手动宽度 > 手机画布宽度 > 1920 兜底。
pub fn desired_width(v: &ViewCfg) -> u32 {
    if v.max_width > 0 {
        v.max_width
    } else if v.view_w > 0 {
        v.view_w.min(MAX_WIDTH_LIMIT)
    } else {
        1920
    }
    .max(320)
}

/// 抓取区域是否换了（换显示器/改分辨率）：这种变化必须立刻重建编码器。
fn region_changed_hint(prev: &Option<Region>, now: Region) -> bool {
    prev.map(|p| p != now).unwrap_or(true)
}

/// 实际编码宽度：再受当前自适应档位和显示器宽度限制，并做偶数对齐。
pub fn target_width(v: &ViewCfg, screen_w: u32, auto_cap: u32) -> u32 {
    let desired = desired_width(v);
    let cap = if v.max_width > 0 { desired } else { auto_cap.min(desired) };
    let mut tw = screen_w.min(cap);
    // 只是「稍微」缩一点（≥ 显示器的 90%）时不要交给 CPU：
    // 双线性下采样要按目标像素逐个读 4 个源点，2400px 宽就是一千多万次乘加，
    // 后面还有硬件编码，一帧顶不住 16ms 就掉到 20 多帧（实测 2400 固定宽 = 20fps，
    // 直接按原始宽度编 = 50fps）。这种小幅缩放交给手机的 GPU 做（线性过滤几乎免费），
    // 服务端按原始宽度编码还能走 1:1 的零插值快路径，字也不会被插值糊一遍。
    if tw < screen_w && tw * 10 >= screen_w * 9 {
        tw = screen_w;
    }
    (tw.max(2)) & !1
}

// ---------------------------------------------------------------- 抓屏/注入（Windows）

#[cfg(windows)]
mod win {
    use std::sync::Once;
    use windows::core::Interface;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::*;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;

    type Hdc = isize;
    type Hbitmap = isize;
    type Hgdiobj = isize;
    type Hcursor = isize;

    const SM_XVIRTUALSCREEN: i32 = 76;
    const SM_YVIRTUALSCREEN: i32 = 77;
    const SM_CXVIRTUALSCREEN: i32 = 78;
    const SM_CYVIRTUALSCREEN: i32 = 79;

    const SRCCOPY: u32 = 0x00CC_0020;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;

    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;

    const MOUSEEVENTF_MOVE: u32 = 0x0001;
    const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    const MOUSEEVENTF_MIDDLEDOWN: u32 = 0x0020;
    const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
    const MOUSEEVENTF_WHEEL: u32 = 0x0800;
    const MOUSEEVENTF_HWHEEL: u32 = 0x1000;
    const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
    const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;

    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const KEYEVENTF_UNICODE: u32 = 0x0004;

    const CURSOR_SHOWING: u32 = 0x0001;
    const MONITORINFOF_PRIMARY: u32 = 0x0001;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels: i32,
        y_pels: i32,
        clr_used: u32,
        clr_important: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RgbQuad {
        blue: u8,
        green: u8,
        red: u8,
        reserved: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [RgbQuad; 1],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CursorInfo {
        cb_size: u32,
        flags: u32,
        cursor: Hcursor,
        pt: Point,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MonitorInfoW {
        cb_size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
        // MONITORINFOEXW::szDevice，用来查询每块显示器自己的刷新率。
        sz_device: [u16; 32],
    }
    impl Default for MonitorInfoW {
        fn default() -> Self {
            Self {
                cb_size: 0,
                monitor: Rect::default(),
                work: Rect::default(),
                flags: 0,
                sz_device: [0; 32],
            }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        mouse_data: u32,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct KeyInput {
        vk: u16,
        scan: u16,
        flags: u32,
        time: u32,
        extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct HardwareInput {
        msg: u32,
        param_l: u16,
        param_h: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    union InputUnion {
        mouse: MouseInput,
        key: KeyInput,
        hardware: HardwareInput,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Input {
        kind: u32,
        union: InputUnion,
    }

    extern "system" {
        fn GetDC(hwnd: isize) -> Hdc;
        fn ReleaseDC(hwnd: isize, hdc: Hdc) -> i32;
        fn CreateDCW(driver: *const u16, device: *const u16, port: *const u16, dm: *const std::ffi::c_void) -> Hdc;
        fn GetDeviceCaps(hdc: Hdc, index: i32) -> i32;
        fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
        fn CreateCompatibleBitmap(hdc: Hdc, w: i32, h: i32) -> Hbitmap;
        fn CreateDIBSection(
            hdc: Hdc,
            pbmi: *const BitmapInfo,
            usage: u32,
            ppvbits: *mut *mut std::ffi::c_void,
            hsection: isize,
            offset: u32,
        ) -> Hbitmap;
        fn SelectObject(hdc: Hdc, obj: Hgdiobj) -> Hgdiobj;
        fn BitBlt(dst: Hdc, x: i32, y: i32, w: i32, h: i32, src: Hdc, sx: i32, sy: i32, rop: u32) -> i32;
        fn GetDIBits(
            hdc: Hdc,
            bmp: Hbitmap,
            start: u32,
            lines: u32,
            bits: *mut std::ffi::c_void,
            info: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
        fn DeleteObject(obj: Hgdiobj) -> i32;
        fn DeleteDC(hdc: Hdc) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
        fn GetCursorInfo(info: *mut CursorInfo) -> i32;
        fn EnumDisplayMonitors(
            hdc: Hdc,
            clip: *mut Rect,
            cb: extern "system" fn(isize, Hdc, *mut Rect, isize) -> i32,
            data: isize,
        ) -> i32;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfoW) -> i32;
        fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetProcAddress(lib: *mut std::ffi::c_void, name: *const u8) -> *const std::ffi::c_void;
    }

    static DPI: Once = Once::new();

    /// 尽量让抓屏拿到物理像素。窗口进程通常已经被 winit 设成 Per-Monitor V2；
    /// 这里主要是给无界面/远程首次抓屏兜底，失败（已经设过）不影响。
    pub fn ensure_dpi_aware() {
        DPI.call_once(|| unsafe {
            let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
            let lib = LoadLibraryW(user32.as_ptr());
            if !lib.is_null() {
                let set = GetProcAddress(lib, b"SetProcessDpiAwarenessContext\0".as_ptr());
                if !set.is_null() {
                    let f: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(set);
                    // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
                    if f(-4) != 0 {
                        return;
                    }
                }
                let old = GetProcAddress(lib, b"SetProcessDPIAware\0".as_ptr());
                if !old.is_null() {
                    let f: unsafe extern "system" fn() -> i32 = std::mem::transmute(old);
                    let _ = f();
                }
            }
        });
    }

    /// 虚拟桌面（所有显示器）的左上角与尺寸，物理像素。
    pub fn virtual_screen() -> Option<(i32, i32, i32, i32)> {
        ensure_dpi_aware();
        let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let w = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let h = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        if w <= 0 || h <= 0 {
            None
        } else {
            Some((x, y, w, h))
        }
    }

    /// 查某块显示器当前刷新率；CreateDCW 失败/返回 0 时回退 60Hz。
    fn refresh_of_device(sz_device: &[u16; 32]) -> u32 {
        if sz_device[0] == 0 {
            return 60;
        }
        unsafe {
            let hdc = CreateDCW(std::ptr::null(), sz_device.as_ptr(), std::ptr::null(), std::ptr::null());
            if hdc == 0 {
                return 60;
            }
            // VREFRESH = 116
            let hz = GetDeviceCaps(hdc, 116);
            DeleteDC(hdc);
            if hz >= 24 {
                hz as u32
            } else {
                60
            }
        }
    }

    /// 枚举所有显示器（物理像素，虚拟桌面坐标）。
    pub fn enum_monitors() -> Vec<super::MonitorInfo> {
        extern "system" fn collect(hmon: isize, _hdc: Hdc, _rect: *mut Rect, data: isize) -> i32 {
            let out = unsafe { &mut *(data as *mut Vec<super::MonitorInfo>) };
            let mut mi = MonitorInfoW {
                cb_size: std::mem::size_of::<MonitorInfoW>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi) } != 0 {
                let refresh = refresh_of_device(&mi.sz_device);
                out.push(super::MonitorInfo {
                    index: out.len(),
                    primary: mi.flags & MONITORINFOF_PRIMARY != 0,
                    x: mi.monitor.left,
                    y: mi.monitor.top,
                    w: (mi.monitor.right - mi.monitor.left).max(1),
                    h: (mi.monitor.bottom - mi.monitor.top).max(1),
                    refresh_hz: refresh,
                });
            }
            1
        }
        ensure_dpi_aware();
        let mut out: Vec<super::MonitorInfo> = Vec::new();
        unsafe {
            EnumDisplayMonitors(0, std::ptr::null_mut(), collect, &mut out as *mut _ as isize);
        }
        // 主屏排第一，手机默认看到的就是它。
        out.sort_by_key(|m| !m.primary);
        out
    }

    pub fn cursor_pos() -> Option<(i32, i32)> {
        let mut ci = CursorInfo {
            cb_size: std::mem::size_of::<CursorInfo>() as u32,
            ..Default::default()
        };
        let ok = unsafe { GetCursorInfo(&mut ci) };
        if ok != 0 && ci.flags & CURSOR_SHOWING != 0 {
            Some((ci.pt.x, ci.pt.y))
        } else if ok != 0 {
            Some((ci.pt.x, ci.pt.y))
        } else {
            None
        }
    }

    /// GDI 抓屏兜底：CreateDIBSection 直接把 BitBlt 结果写进内存。
    struct GdiCapturer {
        region: super::Region,
        screen: Hdc,
        mem: Hdc,
        bmp: Hbitmap,
        old: Hgdiobj,
        bits: *mut u8,
        len: usize,
    }

    unsafe impl Send for GdiCapturer {}

    impl GdiCapturer {
        fn new(region: super::Region) -> Result<Self, String> {
            let (w, h) = (region.w.max(1), region.h.max(1));
            unsafe {
                let screen = GetDC(0);
                if screen == 0 {
                    return Err("GetDC 失败：当前进程拿不到桌面".into());
                }
                let mem = CreateCompatibleDC(screen);
                if mem == 0 {
                    ReleaseDC(0, screen);
                    return Err("CreateCompatibleDC 失败".into());
                }
                let mut info = BitmapInfo::default();
                info.header.size = std::mem::size_of::<BitmapInfoHeader>() as u32;
                info.header.width = w;
                info.header.height = -h;
                info.header.planes = 1;
                info.header.bit_count = 32;
                info.header.compression = BI_RGB;
                let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, 0, 0);
                if bmp == 0 || bits.is_null() {
                    DeleteDC(mem);
                    ReleaseDC(0, screen);
                    return Err("CreateDIBSection 失败（显存/句柄不足）".into());
                }
                let old = SelectObject(mem, bmp);
                Ok(Self {
                    region,
                    screen,
                    mem,
                    bmp,
                    old,
                    bits: bits as *mut u8,
                    len: w as usize * h as usize * 4,
                })
            }
        }

        fn grab(&mut self) -> Result<(), String> {
            unsafe {
                let ok = BitBlt(
                    self.mem,
                    0,
                    0,
                    self.region.w,
                    self.region.h,
                    self.screen,
                    self.region.x,
                    self.region.y,
                    SRCCOPY,
                );
                if ok == 0 {
                    return Err("BitBlt 失败（可能被安全桌面/UAC 挡住）".into());
                }
            }
            Ok(())
        }

        fn buffer(&self) -> &[u8] {
            unsafe { std::slice::from_raw_parts(self.bits, self.len) }
        }
    }

    impl Drop for GdiCapturer {
        fn drop(&mut self) {
            unsafe {
                if self.old != 0 {
                    SelectObject(self.mem, self.old);
                }
                if self.bmp != 0 {
                    DeleteObject(self.bmp);
                }
                if self.mem != 0 {
                    DeleteDC(self.mem);
                }
                if self.screen != 0 {
                    ReleaseDC(0, self.screen);
                }
            }
        }
    }

    /// DXGI Desktop Duplication 抓屏：显卡直接把桌面纹理拷到 staging texture，
    /// 2560x1440 约 2~5ms（GDI BitBlt 在部分机器上要 25~30ms，60fps 根本追不上）。
    struct DxgiCapturer {
        region: super::Region,
        context: ID3D11DeviceContext,
        duplication: IDXGIOutputDuplication,
        staging: ID3D11Texture2D,
        buf: Vec<u8>,
        have_frame: bool,
    }

    unsafe impl Send for DxgiCapturer {}

    impl DxgiCapturer {
        fn new(region: super::Region) -> Result<Self, String> {
            ensure_dpi_aware();
            unsafe {
                // 逐块显卡枚举输出：双显卡笔记本的显示器可能挂在非默认适配器上。
                let factory: IDXGIFactory1 = CreateDXGIFactory1()
                    .map_err(|e| format!("CreateDXGIFactory1 失败: {e}"))?;
                let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
                let mut chosen: Option<(ID3D11Device, ID3D11DeviceContext, IDXGIOutput1)> = None;
                for ai in 0..8u32 {
                    let Ok(adapter) = factory.EnumAdapters(ai) else { break };
                    let mut device: Option<ID3D11Device> = None;
                    let mut context: Option<ID3D11DeviceContext> = None;
                    let mut level = D3D_FEATURE_LEVEL::default();
                    if D3D11CreateDevice(
                        Some(&adapter),
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE(0),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        Some(&mut level),
                        Some(&mut context),
                    )
                    .is_err()
                    {
                        continue;
                    }
                    let (Some(device), Some(context)) = (device, context) else { continue };
                    for oi in 0..8u32 {
                        let Ok(output) = adapter.EnumOutputs(oi) else { break };
                        let mut desc = DXGI_OUTPUT_DESC::default();
                        if output.GetDesc(&mut desc).is_err() { continue; }
                        let rc = desc.DesktopCoordinates;
                        let rw = rc.right - rc.left;
                        let rh = rc.bottom - rc.top;
                        if rc.left == region.x
                            && rc.top == region.y
                            && rw == region.w
                            && rh == region.h
                        {
                            if let Ok(o1) = output.cast::<IDXGIOutput1>() {
                                chosen = Some((device, context, o1));
                                break;
                            }
                        }
                    }
                    if chosen.is_some() { break; }
                }
                let (device, context, output1) =
                    chosen.ok_or_else(|| "没找到匹配显示器的 DXGI Output".to_string())?;
                let duplication = output1
                    .DuplicateOutput(&device)
                    .map_err(|e| format!("DuplicateOutput 失败: {e}"))?;
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: region.w.max(1) as u32,
                    Height: region.h.max(1) as u32,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging: Option<ID3D11Texture2D> = None;
                device
                    .CreateTexture2D(&desc, None, Some(&mut staging))
                    .map_err(|e| format!("CreateTexture2D(staging) 失败: {e}"))?;
                let staging = staging.ok_or("staging 纹理为空")?;
                Ok(Self {
                    region,
                    context,
                    duplication,
                    staging,
                    buf: vec![0u8; region.w.max(1) as usize * region.h.max(1) as usize * 4],
                    have_frame: false,
                })
            }
        }

        /// 抓一帧；第二个返回值表示桌面内容是否真的变了。
        /// `AccumulatedFrames == 0` 表示自上次抓取以来桌面没更新：不复制、不算哈希，
        /// 直接复用上一次的缓冲，静止桌面/只看不动时省掉每帧十几 MB 的拷贝。
        fn grab(&mut self) -> Result<bool, String> {
            unsafe {
                let timeout = if self.have_frame { 0 } else { 500 };
                let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                let mut resource: Option<IDXGIResource> = None;
                match self.duplication.AcquireNextFrame(timeout, &mut info, &mut resource) {
                    Ok(()) => {
                        // 已经有一帧底图、且桌面这次没有新变化：不需要再拷贝一次。
                        if self.have_frame && info.AccumulatedFrames == 0 {
                            let _ = self.duplication.ReleaseFrame();
                            return Ok(false);
                        }
                        let copy_res = (|| -> Result<(), String> {
                            let res = resource.ok_or("桌面资源为空")?;
                            let tex: ID3D11Texture2D =
                                res.cast().map_err(|e| format!("IDXGIResource->Texture2D: {e}"))?;
                            self.context.CopyResource(&self.staging, &tex);
                            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                            self.context
                                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                .map_err(|e| format!("Map staging 失败: {e}"))?;
                            let w = self.region.w.max(1) as usize;
                            let h = self.region.h.max(1) as usize;
                            let pitch = mapped.RowPitch as usize;
                            let src = mapped.pData as *const u8;
                            if !src.is_null() {
                                for y in 0..h {
                                    std::ptr::copy_nonoverlapping(
                                        src.add(y * pitch),
                                        self.buf.as_mut_ptr().add(y * w * 4),
                                        w * 4,
                                    );
                                }
                            }
                            self.context.Unmap(&self.staging, 0);
                            Ok(())
                        })();
                        let _ = self.duplication.ReleaseFrame();
                        copy_res?;
                        self.have_frame = true;
                        Ok(true)
                    }
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        if self.have_frame {
                            Ok(false)
                        } else {
                            Err("DXGI 首帧超时".into())
                        }
                    }
                    Err(e) => Err(format!("AcquireNextFrame 失败: {e}")),
                }
            }
        }

        fn buffer(&self) -> &[u8] {
            &self.buf
        }

        fn has_frame(&self) -> bool {
            self.have_frame
        }
    }

    enum CaptureBackend {
        Dxgi(DxgiCapturer),
        Gdi(GdiCapturer),
    }

    /// 抓屏会话：优先 DXGI Desktop Duplication，初始化失败自动退回 GDI。
    pub struct Capturer {
        region: super::Region,
        backend: CaptureBackend,
        /// 首帧 DXGI 超时的重试次数：首次连接偶尔会先超时一次，别立刻退到慢的 GDI。
        dxgi_first_retry: u32,
    }

    impl Capturer {
        pub fn new(region: super::Region) -> Result<Self, String> {
            let backend = match DxgiCapturer::new(region) {
                Ok(d) => CaptureBackend::Dxgi(d),
                Err(_) => CaptureBackend::Gdi(GdiCapturer::new(region)?),
            };
            Ok(Self { region, backend, dxgi_first_retry: 0 })
        }

        pub fn origin(&self) -> (i32, i32) {
            (self.region.x, self.region.y)
        }

        /// 当前是不是 DXGI 抓屏：它报告的「有没有变化」可信，不用再哈希整屏去判断。
        pub fn is_dxgi(&self) -> bool {
            matches!(self.backend, CaptureBackend::Dxgi(_))
        }

        pub fn refresh(&mut self, region: super::Region) -> Result<(), String> {
            if region != self.region {
                let new = Capturer::new(region)?;
                *self = new;
            }
            Ok(())
        }

        /// 抓屏失败后重建抓屏器（同一块显示器），用于锁屏/驱动重置/切分辨率后恢复。
        pub fn recover(&mut self) -> Result<(), String> {
            let new = Capturer::new(self.region)?;
            *self = new;
            Ok(())
        }

        /// 抓一帧。返回 (宽, 高, 桌面内容是否变化)；宽高是当前显示器物理尺寸。
        pub fn grab(&mut self) -> Result<(i32, i32, bool), String> {
            let (w, h) = (self.region.w, self.region.h);
            let (res, first_frame_missing) = match &mut self.backend {
                CaptureBackend::Dxgi(d) => {
                    let missing = !d.has_frame();
                    (d.grab(), missing)
                }
                CaptureBackend::Gdi(g) => (g.grab().map(|_| true), false),
            };
            match res {
                Ok(changed) => {
                    if changed {
                        self.dxgi_first_retry = 0;
                    }
                    Ok((w, h, changed))
                }
                Err(e) => {
                    // 首帧 DXGI 超时先再试两轮：刚接上时桌面可能还没来得及 present 一帧，
                    // 一次超时就永久换到 GDI 会让 60fps 掉到 40 多（BitBlt 每帧都要拷全屏）。
                    if first_frame_missing && self.dxgi_first_retry < 2 {
                        self.dxgi_first_retry += 1;
                        return Ok((w, h, false));
                    }
                    // 真的抓不到了（锁屏/UAC/驱动重置/切分辨率）：退回 GDI 继续出画面。
                    match GdiCapturer::new(self.region) {
                        Ok(g) => self.backend = CaptureBackend::Gdi(g),
                        Err(ge) => return Err(format!("{e}；GDI 抓屏也失败：{ge}")),
                    }
                    if let CaptureBackend::Gdi(g) = &mut self.backend {
                        g.grab()?;
                    }
                    Ok((w, h, true))
                }
            }
        }

        pub fn buffer(&self) -> &[u8] {
            match &self.backend {
                CaptureBackend::Dxgi(d) => d.buffer(),
                CaptureBackend::Gdi(g) => g.buffer(),
            }
        }

        /// 抓屏器里是否已经有一张真实桌面（首帧 DXGI 超时时缓冲还是空的）。
        pub fn has_image(&self) -> bool {
            match &self.backend {
                CaptureBackend::Dxgi(d) => d.has_frame(),
                CaptureBackend::Gdi(_) => true,
            }
        }
    }

    /// 屏幕内容指纹：只用来判断「这帧要不要发」，不做安全用途。
    pub fn signature(buf: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut chunks = buf.chunks_exact(8);
        for c in &mut chunks {
            let v = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        for b in chunks.remainder() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fn send(inputs: &[Input]) -> bool {
        if inputs.is_empty() {
            return true;
        }
        let n = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<Input>() as i32,
            )
        };
        n as usize == inputs.len()
    }

    fn mouse_input(dx: i32, dy: i32, data: u32, flags: u32) -> Input {
        Input {
            kind: INPUT_MOUSE,
            union: InputUnion {
                mouse: MouseInput { dx, dy, mouse_data: data, flags, time: 0, extra_info: 0 },
            },
        }
    }

    fn key_input(vk: u16, scan: u16, flags: u32) -> Input {
        Input {
            kind: INPUT_KEYBOARD,
            union: InputUnion {
                key: KeyInput { vk, scan, flags, time: 0, extra_info: 0 },
            },
        }
    }

    /// 归一化坐标（0..1，相对当前抓取的显示器）→ 虚拟桌面绝对坐标。
    fn abs_point(x: f64, y: f64, region: super::Region) -> Option<(i32, i32)> {
        let (vx, vy, vw, vh) = virtual_screen()?;
        if vw <= 1 || vh <= 1 {
            return None;
        }
        let x = x.clamp(0.0, 1.0);
        let y = y.clamp(0.0, 1.0);
        let px = region.x as f64 + x * (region.w.max(1) - 1) as f64;
        let py = region.y as f64 + y * (region.h.max(1) - 1) as f64;
        let ax = ((px - vx as f64) / (vw - 1) as f64 * 65535.0).round().clamp(0.0, 65535.0) as i32;
        let ay = ((py - vy as f64) / (vh - 1) as f64 * 65535.0).round().clamp(0.0, 65535.0) as i32;
        Some((ax, ay))
    }

    pub fn mouse_move(x: f64, y: f64, region: super::Region) -> bool {
        let Some((ax, ay)) = abs_point(x, y, region) else { return false };
        send(&[mouse_input(
            ax,
            ay,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )])
    }

    pub fn mouse_button(x: f64, y: f64, button: &str, down: bool, region: super::Region) -> bool {
        let Some((ax, ay)) = abs_point(x, y, region) else { return false };
        // 先移动再按键：手机点哪里就按哪里，不依赖上一次移动事件是否到达。
        if !send(&[mouse_input(
            ax,
            ay,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )]) {
            return false;
        }
        let flag = match (button, down) {
            ("right", true) => MOUSEEVENTF_RIGHTDOWN,
            ("right", false) => MOUSEEVENTF_RIGHTUP,
            ("middle", true) => MOUSEEVENTF_MIDDLEDOWN,
            ("middle", false) => MOUSEEVENTF_MIDDLEUP,
            (_, true) => MOUSEEVENTF_LEFTDOWN,
            (_, false) => MOUSEEVENTF_LEFTUP,
        };
        send(&[mouse_input(0, 0, 0, flag)])
    }

    pub fn mouse_wheel(x: f64, y: f64, delta: i32, horizontal: bool, region: super::Region) -> bool {
        let Some((ax, ay)) = abs_point(x, y, region) else { return false };
        let _ = send(&[mouse_input(
            ax,
            ay,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )]);
        let flag = if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL };
        // mouseData 是 u32，负数要按位转换。
        send(&[mouse_input(0, 0, delta as u32, flag)])
    }

    pub fn key_down(vk: u16) -> bool {
        send(&[key_input(vk, 0, 0)])
    }

    pub fn key_up(vk: u16) -> bool {
        send(&[key_input(vk, 0, KEYEVENTF_KEYUP)])
    }

    pub fn key_tap(vk: u16, mods: &[&str]) -> bool {
        let mut down: Vec<Input> = Vec::new();
        for m in mods {
            if let Some(mv) = vk_of(m) {
                down.push(key_input(mv, 0, 0));
            }
        }
        let mut all = down.clone();
        all.push(key_input(vk, 0, 0));
        all.push(key_input(vk, 0, KEYEVENTF_KEYUP));
        for m in mods.iter().rev() {
            if let Some(mv) = vk_of(m) {
                all.push(key_input(mv, 0, KEYEVENTF_KEYUP));
            }
        }
        send(&all)
    }

    /// 用 KEYEVENTF_UNICODE 直接输入字符：中文、emoji、全角符号都能到目标窗口，
    /// 不需要维护一张巨大的键盘布局表。
    pub fn type_text(text: &str) -> bool {
        let mut inputs = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            inputs.push(key_input(0, unit, KEYEVENTF_UNICODE));
            inputs.push(key_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        send(&inputs)
    }

    /// 会话结束时把所有可能卡住的修饰键与鼠标按钮抬起，避免电脑端出现「粘键」。
    pub fn release_all() {
        let mut inputs = Vec::new();
        for vk in [0x10u16, 0x11, 0x12, 0x5B] {
            inputs.push(key_input(vk, 0, KEYEVENTF_KEYUP));
        }
        for flag in [MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_MIDDLEUP] {
            inputs.push(mouse_input(0, 0, 0, flag));
        }
        let _ = send(&inputs);
    }

    /// 键名 → 虚拟键码。客户端只发名字，服务端白名单映射；
    /// 单个字母/数字也支持（Ctrl+C 这类组合键用）。
    pub fn vk_of(name: &str) -> Option<u16> {
        let n = name.trim().to_ascii_lowercase();
        let vk = match n.as_str() {
            "enter" | "return" => 0x0D,
            "esc" | "escape" => 0x1B,
            "tab" => 0x09,
            "space" => 0x20,
            "backspace" | "back" => 0x08,
            "delete" | "del" => 0x2E,
            "insert" | "ins" => 0x2D,
            "home" => 0x24,
            "end" => 0x23,
            "pageup" | "pgup" => 0x21,
            "pagedown" | "pgdn" => 0x22,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "ctrl" | "control" => 0x11,
            "shift" => 0x10,
            "alt" | "menu" => 0x12,
            "win" | "meta" | "lwin" => 0x5B,
            "capslock" => 0x14,
            "numlock" => 0x90,
            "scrolllock" => 0x91,
            "printscreen" | "prtsc" => 0x2C,
            "pause" => 0x13,
            "apps" | "contextmenu" => 0x5D,
            "volumeup" => 0xAF,
            "volumedown" => 0xAE,
            "volumemute" => 0xAD,
            "mediaplay" => 0xB3,
            "medianext" => 0xB0,
            "mediaprev" => 0xB1,
            "browserback" => 0xA6,
            "browserforward" => 0xA7,
            "semicolon" => 0xBA,
            "equals" => 0xBB,
            "comma" => 0xBC,
            "minus" => 0xBD,
            "period" => 0xBE,
            "slash" => 0xBF,
            "backtick" | "grave" => 0xC0,
            "leftbracket" => 0xDB,
            "backslash" => 0xDC,
            "rightbracket" => 0xDD,
            "quote" => 0xDE,
            _ => {
                if let Some(rest) = n.strip_prefix('f') {
                    if let Ok(k) = rest.parse::<u16>() {
                        if (1..=24).contains(&k) {
                            return Some(0x70 + k - 1);
                        }
                    }
                }
                let mut chars = n.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if c.is_ascii_lowercase() => {
                        return Some(0x41 + (c as u16 - b'a' as u16));
                    }
                    (Some(c), None) if c.is_ascii_digit() => {
                        return Some(0x30 + (c as u16 - b'0' as u16));
                    }
                    _ => return None,
                }
            }
        };
        Some(vk)
    }
}

#[cfg(not(windows))]
mod win {
    pub struct Capturer;
    impl Capturer {
        pub fn new(_region: super::Region) -> Result<Self, String> {
            Err("远程桌面仅支持 Windows 服务端".into())
        }
        pub fn origin(&self) -> (i32, i32) {
            (0, 0)
        }
        pub fn refresh(&mut self, _region: super::Region) -> Result<(), String> {
            Ok(())
        }
        pub fn grab(&mut self) -> Result<(i32, i32, bool), String> {
            Err("远程桌面仅支持 Windows 服务端".into())
        }
        pub fn buffer(&self) -> &[u8] {
            &[]
        }
        pub fn has_image(&self) -> bool {
            false
        }
    }
    pub fn signature(_buf: &[u8]) -> u64 {
        0
    }
    pub fn virtual_screen() -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn cursor_pos() -> Option<(i32, i32)> {
        None
    }
    pub fn mouse_move(_x: f64, _y: f64, _region: super::Region) -> bool {
        false
    }
    pub fn mouse_button(_x: f64, _y: f64, _b: &str, _d: bool, _region: super::Region) -> bool {
        false
    }
    pub fn mouse_wheel(_x: f64, _y: f64, _d: i32, _h: bool, _region: super::Region) -> bool {
        false
    }
    pub fn enum_monitors() -> Vec<super::MonitorInfo> {
        Vec::new()
    }
    pub fn key_down(_vk: u16) -> bool {
        false
    }
    pub fn key_up(_vk: u16) -> bool {
        false
    }
    pub fn key_tap(_vk: u16, _mods: &[&str]) -> bool {
        false
    }
    pub fn type_text(_t: &str) -> bool {
        false
    }
    pub fn vk_of(_name: &str) -> Option<u16> {
        None
    }
    pub fn release_all() {}
}

/// 屏幕尺寸（供内部诊断使用）。
pub(crate) fn screen_size() -> Result<(u32, u32), String> {
    let r = primary_region().ok_or_else(|| {
        "当前会话没有可捕获的交互式桌面（服务端可能运行在无桌面的会话里）".to_string()
    })?;
    Ok((r.w as u32, r.h as u32))
}

// ---------------------------------------------------------------- 帧编码

pub struct Frame {
    pub data: Vec<u8>,
    pub codec: &'static str,
    pub keyframe: bool,
    pub width: u32,
    pub height: u32,
    pub screen_w: u32,
    pub screen_h: u32,
    pub cursor_x: i32,
    pub cursor_y: i32,
}

/// 目标尺寸 ↔ 源尺寸的双线性权重表：(源下标 0, 源下标 1, 第二个点的权重/256)。
///
/// 最近邻缩放在文字上会「整根竖笔画被抽掉、字形粘连」，远程桌面上就是一片糊；
/// 双线性按像素中心对齐取 2×2 加权平均，1.5 倍以内的缩放基本等同于高质量重采样。
/// 目标比源还大时（dw > sw）退化成复制最近的源像素，放大交给手机的 GPU 做平滑插值。

/// 兼容模式（MJPEG）的 BGRA → 缩放 → JPEG；H.264 不可用时兜底。
/// 直接按目标尺寸做双线性取样并同时做 BGR→RGB，避免先转整张原尺寸 RGB 再 resize 的多余内存与拷贝。
fn encode_jpeg(bgra: &[u8], w: u32, h: u32, target_w: u32, quality: u8) -> Result<(Vec<u8>, u32, u32), String> {
    if w == 0 || h == 0 {
        return Err("屏幕尺寸为 0".into());
    }
    let px_count = w as usize * h as usize;
    if bgra.len() < px_count * 4 {
        return Err("帧缓冲大小不一致".into());
    }
    let tw = if target_w == 0 || target_w >= w {
        w
    } else {
        target_w.max(320).min(w)
    };
    let (tw, th) = if tw < w {
        let th = ((h as u64 * tw as u64) / w as u64).max(1) as u32;
        (tw, th)
    } else {
        (w, h)
    };
    let mut rgb = vec![0u8; tw as usize * th as usize * 3];
    if (tw, th) == (w, h) {
        for (src, dst) in bgra.chunks_exact(4).take(px_count).zip(rgb.chunks_exact_mut(3)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
        }
    } else {
        let swu = w as usize;
        let shu = h as usize;
        let dwu = tw as usize;
        let dhu = th as usize;
        let (x0, x1, xw) = crate::venc::bilinear_taps(dwu, swu);
        let (y0, y1, yw) = crate::venc::bilinear_taps(dhu, shu);
        for dy in 0..dhu {
            let sy0 = y0[dy] as usize;
            let sy1 = y1[dy] as usize;
            let wy = yw[dy];
            let wy0 = 256 - wy;
            let r0 = &bgra[sy0 * swu * 4..];
            let r1 = &bgra[sy1 * swu * 4..];
            let drow = &mut rgb[dy * dwu * 3..(dy + 1) * dwu * 3];
            for dx in 0..dwu {
                let c0 = (x0[dx] as usize) * 4;
                let c1 = (x1[dx] as usize) * 4;
                let wx = xw[dx];
                let wx0 = 256 - wx;
                // 4 点加权：先横向（权重 256 归一），再纵向，最后右移 16 位回到 0..255。
                let mut px = [0u8; 3];
                for (c, slot) in px.iter_mut().enumerate() {
                    let top = r0[c0 + c] as u32 * wx0 + r0[c1 + c] as u32 * wx;
                    let bot = r1[c0 + c] as u32 * wx0 + r1[c1 + c] as u32 * wx;
                    *slot = ((top * wy0 + bot * wy) >> 16).min(255) as u8;
                }
                drow[dx * 3] = px[2];
                drow[dx * 3 + 1] = px[1];
                drow[dx * 3 + 2] = px[0];
            }
        }
    }
    let img = image::RgbImage::from_raw(tw, th, rgb).ok_or_else(|| "帧缓冲大小不一致".to_string())?;
    let mut out = Vec::with_capacity((tw * th / 6) as usize + 1024);
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(45, 92));
    enc.encode_image(&img).map_err(|e| format!("JPEG 编码失败: {e}"))?;
    Ok((out, tw, th))
}

// ---------------------------------------------------------------- 抓屏线程

pub enum CaptureEvent {
    /// 告诉客户端服务端最终选用的编码方式（h264 / jpeg）。
    VideoConfig { codec: &'static str },
    /// 记录到电脑运行日志（不进协议）：分辨率/帧率/码率变化时写一次，方便排“糊/帧率低”。
    Notice(String),
    Frame(Frame),
    Cursor { x: i32, y: i32, sw: u32, sh: u32 },
    Fatal(String),
}

/// NV12 帧缓冲大小：Y 平面 w*h + UV 平面 w*h/2（宽高都按偶数算）。
fn nv12_len(w: u32, h: u32) -> usize {
    let (w, h) = (w as usize & !1, h as usize & !1);
    w * h + w * (h / 2)
}

/// 抓屏 + 编码线程。画面没变就只发光标事件；网络慢时 `blocking_send` 形成
/// 背压（最多积两帧），不会让内存无限涨。
///
/// `view_ready`：手机端 WSS 建立后会立刻发第一条 `view`。抓屏线程先等它一下再
/// 初始化编码器，避免「先用默认 1920 初始化一次、收到 view 又重建一次」——
/// 那一次重建就是连接后卡几秒的主要来源。
pub fn spawn_capture(
    region: Arc<Mutex<Region>>,
    view: Arc<Mutex<ViewCfg>>,
    view_ready: Arc<AtomicBool>,
    tx: mpsc::Sender<CaptureEvent>,
    stop: Arc<AtomicBool>,
    codec_mode: String,
    force_key: Arc<AtomicBool>,
    force_jpeg: Arc<AtomicBool>,
    ack: Arc<AckGate>,
    // 统计「因为发送端拥堵/手机回执跟不上而主动跳过的帧数」，由 WS 线程每秒下发给手机。
    // 手机端只有看到它 > 0（或服务端确实在按目标帧率出帧但手机收不到）时，才会把
    // 低渲染帧率判定成网络带宽不足；静止桌面只发几帧不再误报。
    net_skipped: Arc<AtomicU64>,
) {
    std::thread::Builder::new()
        .name("httpcore-remote-capture".into())
        .spawn(move || {
            // 最多等 600ms：老客户端可能根本不发 view，不能让画面一直不开始。
            let wait_until = Instant::now() + Duration::from_millis(600);
            while !view_ready.load(Ordering::SeqCst)
                && Instant::now() < wait_until
                && !stop.load(Ordering::SeqCst)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            let first_region = region.lock().map(|r| *r).unwrap_or(Region { x: 0, y: 0, w: 1, h: 1 });
            let mut cap = match win::Capturer::new(first_region) {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.blocking_send(CaptureEvent::Fatal(e));
                    return;
                }
            };
            let mut last_sig = 0u64;
            let mut last_cursor: Option<(i32, i32)> = None;
            let mut last_cursor_sent = Instant::now() - Duration::from_secs(1);
            let mut first = true;
            let mut want_key = true;
            // 只比较「真正影响画面」的配置：手机画布尺寸抖动、只改 fps 之类不必重建编码器。
            let mut last_eff: Option<(u32, u32, u8, u32)> = None;
            let mut last_region: Option<Region> = None;
            let mut enc: Option<crate::venc::VideoEncoder> = None;
            // NV12 中间缓冲（编码后端统一吃 NV12）：尺寸变化时按需扩容，避免每帧分配。
            let mut nv12: Vec<u8> = Vec::new();
            let mut active_codec: &'static str = "jpeg";
            let mut sent_codec: &'static str = "";
            // 编码过程中出错的累计次数：偶发错误先重建编码器，连续 3 次才降级到 MJPEG。
            let mut enc_failures: u32 = 0;
            let mut frame_w = 0u32;
            let mut frame_h = 0u32;
            // 兼容模式 MJPEG 的码率自适应（H.264 由编码器 CBR 控制）。
            let mut eff_quality = 82u8;
            let mut rate_bytes: u64 = 0;
            let mut rate_start = Instant::now();
            // 自适应分辨率的目标宽度：默认跟随手机画布（手机 2400px 宽就编 2400），
            // 编码确实跟不上帧预算时才逐级降；网络慢（发送阻塞）不算编码慢，不会误降。
            let mut auto_cap: u32 = 0;
            let mut last_desired: u32 = 0;
            let mut setup_dirty = false;
            let mut perf_ema: f32 = 0.0;
            let mut perf_count: u32 = 0;
            // 分辨率自适应冷却帧数：降/升档后至少稳定一段时间，避免每秒重建编码器。
            let mut cap_cooldown: u32 = 0;
            let mut grab_failures: u32 = 0;
            // 最后一次真正发出画面的时间：静止一段时间后把抓屏轮询降到 20fps，
            // 画面一变立刻回到用户请求的帧率（很多云桌面都是这个策略）。
            let mut last_frame_at = Instant::now();
            // 绝对节拍状态（见循环末尾）：next_tick 是下一帧的「计划发送时刻」。
            let mut next_tick = Instant::now();
            let mut last_interval = Duration::ZERO;
            // 网络背压跳帧的统计（2 秒汇总一次写进日志，不刷屏）。
            let mut net_skips: u32 = 0;
            let mut last_skip_log = Instant::now();
            // 已经交给 WS 线程的帧数：和手机回执的帧号相减就是在途帧数。
            let mut sent_frames: u64 = 0;
            loop {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let started = Instant::now();
                let v = view.lock().map(|g| *g).unwrap_or_default();
                let r = region.lock().map(|g| *g).unwrap_or(first_region);
                let force = force_key.swap(false, Ordering::SeqCst);
                let jpeg_forced = force_jpeg.load(Ordering::SeqCst);
                // 目标宽度：手动指定优先；否则跟随手机画布；老客户端按 1920 兜底。
                let desired = desired_width(&v);
                if v.max_width > 0 {
                    auto_cap = desired;
                } else if auto_cap == 0 || desired != last_desired {
                    // 画布尺寸/手动宽度变了才重置自适应档位；会话中途的降档不要被每帧重置。
                    auto_cap = desired;
                }
                last_desired = desired;
                let mut tw = target_width(&v, r.w as u32, auto_cap);
                let mut th = ((r.h as u64 * tw as u64 / (r.w.max(1) as u64)).max(2) as u32) & !1;
                // 画布宽度的小抖动（状态栏/手势条出现、布局像素取整）不值得重建编码器：
                // 重建一次要几十毫秒 + 一个 IDR，手机端就是一次黑屏/卡顿。
                // 只有帧率/码率/显示器真的变了，或者尺寸差异超过 32px（≈2%）才重建；
                // 小差值继续用原分辨率编，缩放交给手机 GPU（线性过滤几乎免费）。
                if let Some((lw, lh, lfps, lbps)) = last_eff {
                    if lfps == v.fps
                        && lbps == v.bitrate
                        && lw.abs_diff(tw) <= 32
                        && lh.abs_diff(th) <= 32
                        && !region_changed_hint(&last_region, r)
                    {
                        tw = lw;
                        th = lh;
                    }
                }
                let eff = (tw, th, v.fps, v.bitrate);
                let view_changed = last_eff != Some(eff);
                let region_changed = last_region != Some(r);
                let need_setup = view_changed
                    || region_changed
                    || setup_dirty
                    || (jpeg_forced && active_codec != "jpeg");
                let mut setup_first = false;
                if need_setup {
                    setup_dirty = false;
                    let cap_ok = if region_changed {
                        match cap.refresh(r) {
                            Ok(()) => true,
                            Err(_) => {
                                // 切屏失败：退回原显示器继续，别把整个会话断掉。
                                let old = last_region.unwrap_or(first_region);
                                if let Ok(mut g) = region.lock() {
                                    *g = old;
                                }
                                false
                            }
                        }
                    } else {
                        true
                    };
                    if !cap_ok {
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                    last_eff = Some(eff);
                    last_region = Some(r);
                    frame_w = tw;
                    frame_h = th;
                    let mode = if jpeg_forced { "jpeg" } else { codec_mode.as_str() };
                    if mode != "jpeg" {
                        // 编码后端：NVENC 直调 → Intel/AMD 的 MF 硬编 MFT → 多线程 CPU 软编。
                        // 任何硬编初始化/自检失败都会在 venc 内部自动往下退，不会直接掉到 MJPEG。
                        match crate::venc::VideoEncoder::new(
                            mode,
                            crate::venc::EncoderConfig::new(
                                tw,
                                th,
                                v.fps.max(1) as u32,
                                v.bitrate.saturating_mul(1000),
                            ),
                        ) {
                            Ok(e) => {
                                active_codec = "h264";
                                enc_failures = 0;
                                if nv12.len() != nv12_len(tw, th) {
                                    nv12 = vec![0u8; nv12_len(tw, th)];
                                }
                                enc = Some(e);
                            }
                            Err(e) => {
                                // 为什么没用 H.264：把原因写进日志（硬编不可用 / 自检不产出）。
                                let _ = tx.try_send(CaptureEvent::Notice(format!(
                                    "H.264 编码器不可用，改用兼容模式：{e}"
                                )));
                                active_codec = "jpeg";
                                enc = None;
                            }
                        }
                    } else {
                        active_codec = "jpeg";
                        enc = None;
                    }
                    if active_codec != sent_codec {
                        sent_codec = active_codec;
                        if tx.blocking_send(CaptureEvent::VideoConfig { codec: active_codec }).is_err() {
                            break;
                        }
                    }
                    // 日志里把编码器名字和「硬编/软编」写出来：排障时第一眼就能看出到底在用谁的编码器
                    // （软件编码的典型症状就是 CPU 打满、显卡不动）。
                    let enc_label = match &enc {
                        Some(e) => {
                            let tag = if e.hardware() { "硬编" } else { "CPU 软编" };
                            let name = e.label();
                            // 后端名字里已经写了「CPU 软编 / 硬编」的就不再重复标一遍。
                            if name.contains(tag) {
                                name.to_string()
                            } else {
                                format!("{name}（{tag}）")
                            }
                        }
                        None => format!("{active_codec}（兼容模式）"),
                    };
                    let _ = tx.try_send(CaptureEvent::Notice(format!(
                        "远程画面编码：{tw}x{th} @ {}fps / {}kbps · {enc_label}",
                        v.fps.max(1),
                        v.bitrate
                    )));
                    // 兼容模式重启时别把质量打回低档：低质量 JPEG 在文字周围就是一圈光晕。
                    eff_quality = 82;
                    rate_bytes = 0;
                    rate_start = Instant::now();
                    // 编码器初始化耗时不计入帧处理耗时统计，避免误触发降分辨率。
                    perf_ema = 0.0;
                    perf_count = 0;
                    // 尺寸/帧率/码率/显示器/关键帧请求变化：下一帧必须重发（H.264 新编码器首帧即 IDR）。
                    last_sig = 0;
                    first = true;
                    want_key = true;
                    setup_first = true;
                }
                // 强制关键帧：优先让现有编码器直接吐 IDR，不再重建 MFT（重建一次几十毫秒，
                // 还会丢失参考帧）；只有不支持 ICodecAPI 的编码器才退回重建。
                if force && !setup_first {
                    match enc.as_mut() {
                        Some(e) => {
                            if e.force_keyframe() {
                                want_key = true;
                            } else {
                                setup_dirty = true;
                            }
                        }
                        None => want_key = true,
                    }
                }
                let (w, h, changed) = match cap.grab() {
                    Ok(v) => {
                        grab_failures = 0;
                        v
                    }
                    Err(e) => {
                        grab_failures = grab_failures.saturating_add(1);
                        // 锁屏/UAC/驱动重置/切分辨率时抓屏可能连续失败：重建抓屏器并继续重试，
                        // 不要一次失败就断开会话；只有长时间完全恢复不了才报 Fatal。
                        if grab_failures == 1 || grab_failures % 10 == 0 {
                            let _ = cap.recover();
                        }
                        if grab_failures >= 100 {
                            let _ = tx.blocking_send(CaptureEvent::Fatal(e));
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                };
                // 首帧 DXGI 还在等桌面 present：缓冲还是空的，别把黑屏当第一帧发出去。
                if !cap.has_image() {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
                // 桌面没变化就不用再哈希 15MB 缓冲；沿用上一帧的指纹只发光标。
                // 桌面没变化就不用再哈希：沿用上一帧的指纹只发光标（DXGI 会告诉我们变没变）。
                // 有变化时：DXGI 的「变了」可信，不必再对 14MB 缓冲做一次哈希；
                // 用递增序号保证这一帧一定会被编码。GDI 没有「变化」信息，只能老老实实哈希。
                let sig = if first {
                    win::signature(cap.buffer())
                } else if changed {
                    if cap.is_dxgi() {
                        last_sig.wrapping_add(1)
                    } else {
                        win::signature(cap.buffer())
                    }
                } else {
                    last_sig
                };
                let cursor = win::cursor_pos();
                let (ox, oy) = cap.origin();
                let (mut cx, mut cy) = cursor
                    .map(|(x, y)| (x - ox, y - oy))
                    .unwrap_or((-1, -1));
                // 光标在别的显示器上时不要硬画到当前画面边缘：-1 表示「不在本屏」。
                if cx < 0 || cy < 0 || cx >= w || cy >= h {
                    cx = -1;
                    cy = -1;
                }
                let encode_needed = first || want_key || sig != last_sig;
                // 发送端（WS 写线程）还没把上一帧取走：这一帧先不编码。
                // 关键：跳过的是「还没编码的抓屏帧」，H.264 参考链不受影响（编码器只是
                // 少喂一帧、帧率低一点），绝不像「编码完再丢掉」那样把解码器打花。
                // 效果：网络慢的代价是少几帧，而不是积半秒旧帧再一次性爆发。
                let send_room = tx.capacity() > 0 && !ack.congested(sent_frames);
                let mut net_skip = false;
                let mut frames: Vec<Frame> = Vec::new();
                let mut perf_ms: Option<f32> = None;
                if encode_needed && !send_room {
                    net_skip = true;
                }
                if encode_needed && send_room {
                    if let Some(encoder) = enc.as_mut() {
                        // 先做一次 BGRA→NV12 转换（内部按行分带多线程），再交给编码后端：
                        // NVENC / MF 硬编 / CPU 软编都吃同一份 NV12，转换只做一遍。
                        if nv12.len() < nv12_len(frame_w, frame_h) {
                            nv12 = vec![0u8; nv12_len(frame_w, frame_h)];
                        }
                        crate::venc::bgra_to_nv12(
                            cap.buffer(),
                            w as u32,
                            h as u32,
                            &mut nv12,
                            frame_w,
                            frame_h,
                            frame_w,
                        );
                        match encoder.encode_nv12(&nv12, frame_w) {
                            Ok(chunks) if !chunks.is_empty() => {
                                for ch in chunks {
                                    frames.push(Frame {
                                        data: ch.data,
                                        codec: "h264",
                                        keyframe: ch.key,
                                        width: frame_w,
                                        height: frame_h,
                                        screen_w: w as u32,
                                        screen_h: h as u32,
                                        cursor_x: cx,
                                        cursor_y: cy,
                                    });
                                }
                                // 只统计抓屏 + 转换 + 编码；下面的 blocking_send 属于网络，
                                // 网络慢时不该把分辨率降成马赛克。
                                perf_ms = Some(started.elapsed().as_secs_f32() * 1000.0);
                            }
                            Ok(_) => {
                                // 编码器暂时没吐包：保持 first/last_sig，下一轮继续推当前画面。
                            }
                            Err(e) => {
                                // 编码过程中出错（驱动重置 / 硬件会话被别的程序抢走 / 显存不足）：
                                // 先重建编码器（重建会自动重走「硬编 → CPU 软编」的链路），
                                // 连续失败 3 次才真正降级到 MJPEG，避免一次偶发出错就把整个会话钉死在兼容模式。
                                enc_failures = enc_failures.saturating_add(1);
                                let _ = tx.try_send(CaptureEvent::Notice(if enc_failures >= 3 {
                                    format!("H.264 编码连续失败 {enc_failures} 次，本次会话改用兼容模式：{e}")
                                } else {
                                    format!("H.264 编码出错，正在重建编码器：{e}")
                                }));
                                if enc_failures >= 3 {
                                    let _ = force_jpeg.store(true, Ordering::SeqCst);
                                    active_codec = "jpeg";
                                }
                                enc = None;
                                setup_dirty = true;
                                last_sig = 0;
                                want_key = true;
                            }
                        }
                    } else {
                        // 兼容模式也按手机画布的真实像素编码：原来硬编码 1280 会让 2400px 的
                        // 屏幕把 1280 的画面放大 1.9 倍，文字糊成一团并带 JPEG 光晕。
                        // 这里只受「显示器原始宽度」限制，绝不放大；CPU 跟不上由码率/质量自适应兜底。
                        let jpeg_target_w = if v.max_width == 0 {
                            (w as u32).min(auto_cap.max(320))
                        } else {
                            v.max_width
                        };
                        match encode_jpeg(cap.buffer(), w as u32, h as u32, jpeg_target_w, eff_quality) {
                            Ok((jpeg, tw2, th2)) => {
                                // 兼容模式按码率自适应 JPEG 质量。
                                rate_bytes += jpeg.len() as u64;
                                let elapsed_ms = rate_start.elapsed().as_millis() as u64;
                                let target_bps = (v.bitrate as u64).saturating_mul(1000) / 8;
                                let per_frame = if v.fps > 0 {
                                    target_bps / v.fps.max(1) as u64
                                } else {
                                    target_bps
                                };
                                if jpeg.len() as u64 > per_frame.saturating_mul(2) && eff_quality > 45 {
                                    eff_quality = eff_quality.saturating_sub(5).max(45);
                                } else if elapsed_ms >= 400 {
                                    let actual_bps = rate_bytes.saturating_mul(1000) / elapsed_ms.max(1);
                                    if target_bps > 0 {
                                        if actual_bps > target_bps.saturating_mul(115) / 100 {
                                            eff_quality = eff_quality.saturating_sub(4).max(45);
                                        } else if actual_bps < target_bps.saturating_mul(70) / 100
                                            && eff_quality < 88
                                        {
                                            eff_quality = (eff_quality + 2).min(88);
                                        }
                                    }
                                    rate_bytes = 0;
                                    rate_start = Instant::now();
                                }
                                frame_w = tw2;
                                frame_h = th2;
                                frames.push(Frame {
                                    data: jpeg,
                                    codec: "jpeg",
                                    keyframe: true,
                                    width: tw2,
                                    height: th2,
                                    screen_w: w as u32,
                                    screen_h: h as u32,
                                    cursor_x: cx,
                                    cursor_y: cy,
                                });
                                perf_ms = Some(started.elapsed().as_secs_f32() * 1000.0);
                            }
                            Err(e) => {
                                let _ = tx.blocking_send(CaptureEvent::Fatal(e));
                                break;
                            }
                        }
                    }
                }
                if !frames.is_empty() {
                    let mut sent_ok = true;
                    for frame in frames {
                        if tx.blocking_send(CaptureEvent::Frame(frame)).is_err() {
                            sent_ok = false;
                            break;
                        }
                    }
                    if !sent_ok {
                        break;
                    }
                    sent_frames = sent_frames.saturating_add(1);
                    let was_first = first;
                    last_sig = sig;
                    last_cursor = cursor;
                    last_cursor_sent = Instant::now();
                    last_frame_at = Instant::now();
                    first = false;
                    want_key = false;
                    // 自适应分辨率：连续多帧的「抓屏+转换+编码」超过帧预算就降一档；
                    // 持续有余量再升回去（网络曾拖慢过也不会永久停在 960）。
                    if !was_first {
                        if let Some(proc_ms) = perf_ms {
                            perf_ema = if perf_count == 0 {
                                proc_ms
                            } else {
                                perf_ema * 0.85 + proc_ms * 0.15
                            };
                            perf_count += 1;
                        }
                    }
                    let budget = 1000.0 / v.fps.max(1) as f32;
                    // 清晰度优先：H.264 会话默认完全不降分辨率。以前这里「编码慢就降一档、
                    // 有余量再升回去」，实测每秒在 2172x1220 ↔ 1738x976 ↔ 1280x720 之间来回跳，
                    // 手机每跳一次都要重建解码器、再把变小的帧放大铺满屏幕，
                    // 文字就一直在「糊 / 不糊」之间闪（用户看到的就是扭曲 + 光晕）。
                    // 编码跟不上就少几帧：宁可 30fps 清楚，也不要 60fps 糊。
                    // 只留一个保底阀：连续 3 秒平均耗时超过 2.5 倍帧预算（≈低于 24fps）
                    // 才降一档、且不再升回去，弱机器上不会卡成幻灯片，正常机器永远不触发。
                    if v.max_width == 0 {
                        if cap_cooldown > 0 {
                            cap_cooldown -= 1;
                        } else if active_codec == "h264" {
                            if perf_count >= 180 && perf_ema > budget * 2.5 && auto_cap > 1280 {
                                auto_cap = (((auto_cap as f32) * 0.85) as u32).max(1280) & !1;
                                setup_dirty = true;
                                perf_count = 0;
                                perf_ema = 0.0;
                                cap_cooldown = 600;
                            }
                        } else if perf_count >= 45 && perf_ema > budget * 1.35 && auto_cap > 960 {
                            // 兼容模式（MJPEG）是真慢：允许降分辨率，但要有滞回 + 冷却，
                            // 降档后至少稳定 5 秒（300 帧）才允许再动，升档要连续 4 秒余量充足。
                            auto_cap = (((auto_cap as f32) * 0.85) as u32).max(960) & !1;
                            setup_dirty = true;
                            perf_count = 0;
                            perf_ema = 0.0;
                            cap_cooldown = 300;
                        } else if perf_count >= 240
                            && perf_ema < budget * 0.45
                            && auto_cap < desired
                        {
                            auto_cap = (((auto_cap as f32) * 1.10) as u32).min(desired) & !1;
                            setup_dirty = true;
                            perf_count = 0;
                            perf_ema = 0.0;
                            cap_cooldown = 300;
                        }
                    }
                } else if cursor != last_cursor && last_cursor_sent.elapsed() >= Duration::from_millis(16) {
                    // 静止画面只发光标：移动鼠标不再反复压整张画面。通道满时丢弃本次光标事件，
                    // 不阻塞抓屏线程（下一轮会带最新位置再发）。
                    if tx
                        .try_send(CaptureEvent::Cursor {
                            x: cx,
                            y: cy,
                            sw: w as u32,
                            sh: h as u32,
                        })
                        .is_ok()
                    {
                        last_cursor = cursor;
                        last_cursor_sent = Instant::now();
                    }
                }
                if net_skip {
                    net_skips += 1;
                    net_skipped.fetch_add(1, Ordering::Relaxed);
                    if last_skip_log.elapsed() >= Duration::from_secs(2) {
                        let _ = tx.try_send(CaptureEvent::Notice(format!(
                            "远端发送跟不上：最近 2 秒跳过 {net_skips} 帧（不排队，优先保延迟）"
                        )));
                        net_skips = 0;
                        last_skip_log = Instant::now();
                    }
                }
                let active_interval = Duration::from_micros(1_000_000 / v.fps.max(1) as u64);
                // 静止 500ms 以上、且鼠标也不动：轮询降到 ~30fps；
                // 窗口一改或鼠标一动，立刻回到用户请求的帧率（鼠标事件很轻，不必降到 5fps）。
                let idle = last_frame_at.elapsed() > Duration::from_millis(500)
                    && last_cursor_sent.elapsed() > Duration::from_millis(300);
                let interval = if idle {
                    Duration::from_millis(33)
                } else {
                    active_interval
                };
                // 绝对节拍对齐：每帧对齐到「上一拍 + 间隔」，而不是「这一帧处理完再睡
                // interval - 已用时间」。后者在编码/抓屏耗时抖动时会被压成一阵快一阵慢
                // （60fps 请求下变成 45/75 来回跳），手机端看到的就是帧率忽高忽低。
                if interval != last_interval {
                    last_interval = interval;
                    next_tick = Instant::now();
                }
                next_tick += interval;
                let now = Instant::now();
                if next_tick > now {
                    std::thread::sleep(next_tick - now);
                } else if now.duration_since(next_tick) > interval {
                    // 落后超过一整拍（编码器重建 / 抓屏超时）：从现在重新对齐，
                    // 绝不「补帧」把攒下的画面一次性发出去。
                    next_tick = now;
                }
            }
            // 线程结束（会话关闭）后 tx 自动 drop，WS 侧据此收尾。
        })
        .ok();
}

// ---------------------------------------------------------------- 输入协议

#[derive(Debug, Deserialize)]
struct MouseMsg {
    // 抬起事件可以不带坐标（手机端只发 button up 更省流量）；默认落在屏幕中心。
    #[serde(default = "half")]
    x: f64,
    #[serde(default = "half")]
    y: f64,
    #[serde(default)]
    b: String,
    #[serde(default)]
    d: i32,
    #[serde(default)]
    h: bool,
}

fn half() -> f64 {
    0.5
}

#[derive(Debug, Deserialize)]
struct KeyMsg {
    vk: u16,
    #[serde(default)]
    action: String,
    #[serde(default)]
    mods: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct TextMsg {
    s: String,
}

/// 手机端开关远程声音：`{"t":"audio","on":true,"quality":"native"|"smooth"}`。
#[derive(Debug, Deserialize, Default)]
struct AudioMsg {
    #[serde(default)]
    on: bool,
    #[serde(default)]
    quality: String,
}

#[derive(Debug, Deserialize)]
struct ViewMsg {
    #[serde(default)]
    w: Option<u32>,
    #[serde(default)]
    q: Option<u8>,
    #[serde(default)]
    bitrate: Option<u32>,
    #[serde(default)]
    fps: Option<u8>,
    /// 手机画布（视频显示区域）的物理像素尺寸；用来决定自适应编码分辨率。
    #[serde(default)]
    vw: Option<u32>,
    #[serde(default)]
    vh: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct MonitorMsg {
    #[serde(default)]
    i: usize,
}

fn clamp01(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// 远程画面可能只抓其中一台显示器；鼠标坐标按当前抓取区域换算。
fn current_region(region: &Arc<Mutex<Region>>) -> Region {
    region
        .lock()
        .map(|g| *g)
        .unwrap_or(Region { x: 0, y: 0, w: 1, h: 1 })
}

/// 处理一条客户端输入；返回 `Some(错误码)` 表示输入被拒绝（不影响画面）。
/// `input_enabled=false` 时只允许 view/ping/显示器切换，鼠标键盘一律丢弃。
pub fn apply_input(
    text: &str,
    view: &Arc<Mutex<ViewCfg>>,
    region: &Arc<Mutex<Region>>,
    cfg: &crate::config::RemoteCfg,
) -> Option<&'static str> {
    let v: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Some("bad_json"),
    };
    let t = v
        .get("t")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    match t.as_str() {
        "view" => {
            let m: ViewMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_view"),
            };
            let mut g = match view.lock() {
                Ok(g) => g,
                Err(_) => return Some("view_lock"),
            };
            let mut next = clamp_view(cfg, m.w, m.q, m.bitrate, m.fps);
            // 画布尺寸只用来挑编码分辨率：夹到和画面宽度同一上限，防止旧客户端乱传。
            next.view_w = m.vw.unwrap_or(0).min(MAX_WIDTH_LIMIT);
            next.view_h = m.vh.unwrap_or(0).min(MAX_WIDTH_LIMIT);
            // view 只允许调整画面质量/FPS，不改权限；非法值会被 clamp 吃掉。
            *g = next;
            None
        }
        "monitor" => {
            let m: MonitorMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_monitor"),
            };
            let list = monitors();
            let Some(mon) = list.get(m.i) else {
                return Some("bad_monitor");
            };
            if let Ok(mut g) = region.lock() {
                *g = Region { x: mon.x, y: mon.y, w: mon.w, h: mon.h };
            }
            None
        }
        "ping" => None,
        _ if !cfg.input_enabled => Some("input_disabled"),
        "move" => {
            let m: MouseMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_mouse"),
            };
            if !win::mouse_move(clamp01(m.x), clamp01(m.y), current_region(region)) {
                return Some("inject_failed");
            }
            None
        }
        "down" | "up" | "click" => {
            let m: MouseMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_mouse"),
            };
            let b = match m.b.as_str() {
                "right" | "middle" => m.b.as_str(),
                _ => "left",
            };
            let reg = current_region(region);
            let ok = match t.as_str() {
                "click" => {
                    win::mouse_button(clamp01(m.x), clamp01(m.y), b, true, reg)
                        && win::mouse_button(clamp01(m.x), clamp01(m.y), b, false, reg)
                }
                "down" => win::mouse_button(clamp01(m.x), clamp01(m.y), b, true, reg),
                _ => win::mouse_button(clamp01(m.x), clamp01(m.y), b, false, reg),
            };
            if !ok {
                return Some("inject_failed");
            }
            None
        }
        "wheel" => {
            let m: MouseMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_wheel"),
            };
            let d = m.d.clamp(-1200, 1200);
            if d == 0 {
                return None;
            }
            if !win::mouse_wheel(clamp01(m.x), clamp01(m.y), d, m.h, current_region(region)) {
                return Some("inject_failed");
            }
            None
        }
        "key" => {
            let m: KeyMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_key"),
            };
            let mods: Vec<&str> = m
                .mods
                .iter()
                .map(|s| s.as_str())
                .filter(|s| matches!(*s, "ctrl" | "alt" | "shift" | "win"))
                .collect();
            let ok = match m.action.as_str() {
                "down" => win::key_down(m.vk),
                "up" => win::key_up(m.vk),
                _ => win::key_tap(m.vk, &mods),
            };
            if !ok {
                return Some("inject_failed");
            }
            None
        }
        "text" => {
            let m: TextMsg = match serde_json::from_value(v) {
                Ok(m) => m,
                Err(_) => return Some("bad_text"),
            };
            // 单条上限 4 KiB：一次粘贴超长文本分多条发，避免 WSS 帧过大。
            let s: String = m.s.chars().take(2048).collect();
            if s.is_empty() {
                return None;
            }
            if !win::type_text(&s) {
                return Some("inject_failed");
            }
            None
        }
        _ => Some("unknown_type"),
    }
}

// ---------------------------------------------------------------- WS 会话

fn now_ms() -> i64 {
    crate::state::now_ms()
}

/// 远程准入判定（全局开关 + 单设备勾选）。HTTP 和 WS 共用同一条规则，
/// 避免「info 说可以、真正连接却被拒」这种前后不一致。
pub fn access_denial(cfg: &crate::config::RemoteCfg, dev: &Device) -> Option<(&'static str, String)> {
    if !cfg.enabled {
        return Some((
            "remote_disabled",
            "电脑端已关闭远程桌面（服务 → 远程桌面）".into(),
        ));
    }
    if !dev.remote_allowed {
        return Some((
            "remote_not_allowed",
            format!(
                "这台设备（{}）没有被允许远程控制；请在电脑「设备 → 已配对」里勾选「允许远程控制」",
                dev.display_name()
            ),
        ));
    }
    None
}

/// 一条远程控制会话。返回即代表连接结束、会话已从登记表移除。
pub async fn serve(mut socket: WebSocket, st: Arc<AppState>, dev: Device, peer_ip: String) {
    let cfg0 = st.cfg();
    let initial_region = match primary_region() {
        Some(r) => r,
        None => {
            let _ = send_text(
                &mut socket,
                json!({
                    "type":"remote_error",
                    "code":"remote_unavailable",
                    "message":"当前会话没有可捕获的交互式桌面（服务端可能运行在无桌面的会话里）"
                }),
            )
            .await;
            let _ = send_ws(&mut socket, WsMsg::Close(None)).await;
            return;
        }
    };
    let (sw, sh) = (initial_region.w as u32, initial_region.h as u32);
    let monitor_list = monitors();
    let view_cfg = clamp_view(&cfg0.remote, None, None, None, None);
    let max_sessions = cfg0.remote.max_sessions.max(1) as usize;
    let info = SessionInfo {
        id: 0,
        token_hash: dev.token_hash.clone(),
        device: dev.display_name(),
        ip: peer_ip.clone(),
        started: now_ms(),
        last_input: now_ms(),
        fps: view_cfg.fps,
        actual_fps: 0,
        bitrate: view_cfg.bitrate,
        width: 0,
        height: 0,
        screen_w: sw,
        screen_h: sh,
        frames: 0,
        bytes: 0,
    };
    let Some(session_id) = st.remote.try_add(info, max_sessions) else {
        let _ = send_text(
            &mut socket,
            json!({
                "type":"remote_error",
                "code":"remote_busy",
                "message": format!("同时远程会话数已达上限（{}），请先在电脑上断开其他会话", max_sessions)
            }),
        )
        .await;
        let _ = send_ws(&mut socket, WsMsg::Close(None)).await;
        return;
    };
    st.log(format!(
        "远程控制已连接：{}（{peer_ip}，会话 {session_id}，{}x{}）",
        dev.display_name(),
        sw,
        sh
    ));
    st.add_notice(
        "远程控制已连接",
        &format!(
            "{} 正在控制这台电脑；可在「服务 → 远程桌面」立即断开",
            dev.display_name()
        ),
        None,
    );
    // 系统通知：窗口收进托盘时也要让用户知道有人连上了。
    crate::win::notify(
        "HTTPcore · 远程控制",
        &format!("{} 正在控制这台电脑（{}）", dev.display_name(), peer_ip),
        None,
    );

    let hello = json!({
        "type": "remote_hello",
        "protocol": PROTOCOL,
        "session": session_id,
        "device": dev.display_name(),
        "server_name": cfg0.server_name,
        "screen": {"w": sw, "h": sh},
        // 多显示器：手机默认看主屏，可以发 {"t":"monitor","i":N} 切换。
        "monitors": monitor_list,
        "monitor": 0,
        "fps": view_cfg.fps,
        "max_width": view_cfg.max_width,
        "bitrate": view_cfg.bitrate,
        "refresh_hz": display_refresh_hz(),
        "codec": cfg0.remote.codec,
        "input_enabled": cfg0.remote.input_enabled,
        // 这台设备能不能收电脑的声音（「设备 → 已配对」第二个勾选框）。
        "audio_allowed": dev.audio_allowed,
    });
    if send_text(&mut socket, hello).await.is_err() {
        finish(&st, session_id, &dev.display_name(), &peer_ip, "握手失败");
        return;
    }

    let view = Arc::new(Mutex::new(view_cfg));
    let region = Arc::new(Mutex::new(initial_region));
    let stop = Arc::new(AtomicBool::new(false));
    let force_key = Arc::new(AtomicBool::new(false));
    let force_jpeg = Arc::new(AtomicBool::new(false));
    // 手机端 WSS 建好后会立刻发第一条 view；抓屏线程等它一下再初始化编码器，
    // 避免先用默认参数编码一次、收到 view 又重建一次（连接后卡几秒的主要原因）。
    let view_ready = Arc::new(AtomicBool::new(false));
    // 手机端「收到第几帧」的回执闸门：限制在途帧数，避免内核缓冲攒一堆再爆发。
    let ack = Arc::new(AckGate::default());
    // 因发送端拥堵被跳过的帧数（抓屏线程累加，WS 线程每秒下发给手机做自适应判断）。
    let net_skipped = Arc::new(AtomicU64::new(0));
    // 发送队列只留 1 帧：网络慢时抓屏线程直接跳过这一帧（见 spawn_capture），
    // 而不是把编码结果排进队列 —— 队列积压才是「卡一下然后猛地一冲」的根源；
    // 更远端的在途帧由 AckGate 用 12 帧窗口限制（覆盖真实网络的 RTT）。
    let (tx, mut rx) = mpsc::channel::<CaptureEvent>(1);
    // 音频单独走一条通道：20ms 一包，混在视频通道里会跟画面抢队列。
    // 容量 8 ≈ 160ms：再积压就该丢旧包了，声音宁可断一下也不能拖慢画面。
    let (atx, mut arx) = mpsc::channel::<crate::audio::AudioEvent>(8);
    let mut audio: Option<crate::audio::AudioHandle> = None;
    let mut audio_quality = String::from("native");
    spawn_capture(
        region.clone(),
        view.clone(),
        view_ready.clone(),
        tx,
        stop.clone(),
        cfg0.remote.codec.clone(),
        force_key.clone(),
        force_jpeg.clone(),
        ack.clone(),
        net_skipped.clone(),
    );

    let mut kicks = st.remote.subscribe();
    let mut revoked = st.revoked.subscribe();
    let mut recheck = tokio::time::interval(Duration::from_secs(10));
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    // 每秒给手机发一次「服务端真实发出多少帧 / 因拥堵跳过多少帧」：
    // 手机端自适应码率据此判断低帧率到底是网络问题，还是桌面本来就没什么变化。
    let mut net_stat = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(1),
        Duration::from_secs(1),
    );
    let mut net_stat_at = Instant::now();
    let mut net_stat_frames: u64 = 0;
    let mut net_stat_skips_seen: u64 = 0;
    let mut last_alive = Instant::now();
    let mut frames: u64 = 0;
    let mut bytes: u64 = 0;
    let mut last_stats = Instant::now();
    // 上次统计点已发出的帧数：两次读数之差 ÷ 实际经过时间 = 真实下发帧率。
    let mut frames_mark: u64 = 0;
    let (mut last_w, mut last_h, mut last_sw, mut last_sh) = (0u32, 0u32, sw, sh);
    let mut input_count = 0u32;
    let mut input_window = Instant::now();
    // 客户端发 view 时带 "pack": true 后，帧头 + 画面数据合并成一条二进制消息发送
    // （HCF1 + 4 字节头长 + JSON 头 + 负载），每帧少一次 WS 帧/TLS 记录开销。
    let mut packed = false;
    let mut close_reason = "连接关闭".to_string();
    // 会话期间允许客户端调参数，但夹在配置上限内。配置每 10 秒随权限复核刷新一次：
    // 电脑端改「允许输入/画质上限」后，进行中的会话也会跟着变。
    let mut live_cfg = cfg0.remote.clone();

    loop {
        tokio::select! {
            ev = rx.recv() => {
                match ev {
                    Some(CaptureEvent::VideoConfig { codec }) => {
                        let msg = json!({"type":"video_config","codec": codec});
                        if send_text(&mut socket, msg).await.is_err() { close_reason = "发送编码配置失败".into(); break; }
                    }
                    Some(CaptureEvent::Notice(text)) => st.log(text),
                    Some(CaptureEvent::Frame(f)) => {
                        let header = json!({
                            "type":"frame",
                            "codec": f.codec,
                            "key": f.keyframe,
                            "w": f.width,
                            "h": f.height,
                            "screen_w": f.screen_w,
                            "screen_h": f.screen_h,
                            "cursor": {"x": f.cursor_x, "y": f.cursor_y},
                            "ts": now_ms(),
                        });
                        let n = f.data.len();
                        if packed {
                            let hb = header.to_string().into_bytes();
                            let mut buf = Vec::with_capacity(8 + hb.len() + n);
                            buf.extend_from_slice(b"HCF1");
                            buf.extend_from_slice(&(hb.len() as u32).to_be_bytes());
                            buf.extend_from_slice(&hb);
                            buf.extend_from_slice(&f.data);
                            if let Err(e) = send_ws(&mut socket, WsMsg::Binary(buf.into())).await {
                                close_reason = format!("发送画面失败（{e}）");
                                break;
                            }
                        } else {
                            if send_text(&mut socket, header).await.is_err() { close_reason = "发送画面头失败".into(); break; }
                            if let Err(e) = send_ws(&mut socket, WsMsg::Binary(f.data.into())).await {
                                close_reason = format!("发送画面失败（{e}）");
                                break;
                            }
                        }
                        frames += 1;
                        bytes += n as u64;
                        last_w = f.width;
                        last_h = f.height;
                        last_sw = f.screen_w;
                        last_sh = f.screen_h;
                        if last_stats.elapsed() >= Duration::from_millis(900) {
                            let dt = last_stats.elapsed().as_millis().max(1) as u64;
                            let actual = ((frames - frames_mark) * 1000 + dt / 2) / dt;
                            st.remote.update_stats(
                                session_id,
                                bytes,
                                frames,
                                f.width,
                                f.height,
                                f.screen_w,
                                f.screen_h,
                                actual.min(255) as u8,
                            );
                            last_stats = Instant::now();
                            frames_mark = frames;
                        }
                    }
                    Some(CaptureEvent::Cursor { x, y, sw, sh }) => {
                        let msg = json!({
                            "type":"cursor",
                            "x": x, "y": y,
                            "screen_w": sw, "screen_h": sh,
                            "ts": now_ms(),
                        });
                        if send_text(&mut socket, msg).await.is_err() { close_reason = "发送光标失败".into(); break; }
                    }
                    Some(CaptureEvent::Fatal(e)) => {
                        st.log(format!("远程控制抓屏失败（{}）：{e}", dev.display_name()));
                        let _ = send_text(&mut socket, json!({
                            "type":"remote_error","code":"remote_capture_failed","message":e
                        })).await;
                        close_reason = "抓屏失败".into();
                        break;
                    }
                    None => { close_reason = "抓屏线程退出".into(); break; }
                }
            }
            a = arx.recv() => {
                match a {
                    Some(crate::audio::AudioEvent::Chunk(c)) => {
                        // HCA1 + 包序号 + 采样率 + 声道 + 位深 + 保留 + PCM(i16 LE)
                        let mut buf = Vec::with_capacity(16 + c.data.len());
                        buf.extend_from_slice(b"HCA1");
                        buf.extend_from_slice(&c.seq.to_be_bytes());
                        buf.extend_from_slice(&c.rate.to_be_bytes());
                        buf.push(c.channels);
                        buf.push(16);
                        buf.extend_from_slice(&0u16.to_be_bytes());
                        buf.extend_from_slice(&c.data);
                        bytes += c.data.len() as u64;
                        if let Err(e) = send_ws(&mut socket, WsMsg::Binary(buf.into())).await {
                            close_reason = format!("发送声音失败（{e}）");
                            break;
                        }
                    }
                    Some(crate::audio::AudioEvent::Error(e)) => {
                        // 只提示、不断会话：声音失败不该把画面一起踢掉。
                        st.log(format!("远程音频不可用（{}）：{e}", dev.display_name()));
                        let _ = send_text(&mut socket, json!({
                            "type":"remote_error","code":"audio_failed","input":true,
                            "message": format!("电脑端声音共享失败：{e}")
                        })).await;
                        audio = None;
                    }
                    None => {}
                }
            }
            m = socket.recv() => {
                last_alive = Instant::now();
                match m {
                    Some(Ok(WsMsg::Text(t))) => {
                        // 输入限流：正常操作 60~120 事件/秒足够；异常客户端狂刷事件时
                        // 直接丢弃超出的部分，避免 SendInput 把桌面卡死。
                        if input_window.elapsed() >= Duration::from_secs(1) {
                            input_window = Instant::now();
                            input_count = 0;
                        }
                        input_count += 1;
                        if input_count > 400 {
                            continue;
                        }
                        let t = t.as_str();
                        let parsed = serde_json::from_str::<serde_json::Value>(t).ok();
                        let msg_type = parsed
                            .as_ref()
                            .and_then(|v| v.get("t"))
                            .and_then(|v| v.as_str());
                        if msg_type == Some("keyframe") {
                            force_key.store(true, Ordering::SeqCst);
                            continue;
                        }
                        // 手机每 20ms 报一次「已收到第几帧」：用来限制在途帧数（见 AckGate）。
                        if msg_type == Some("ack") {
                            if let Some(n) = parsed
                                .as_ref()
                                .and_then(|v| v.get("n"))
                                .and_then(|x| x.as_u64())
                            {
                                ack.update(n);
                            }
                            continue;
                        }
                        if msg_type == Some("fallback") {
                            force_jpeg.store(true, Ordering::SeqCst);
                            force_key.store(true, Ordering::SeqCst);
                            continue;
                        }
                        // 声音开关：手机端菜单里的「声音」按钮发这一条。
                        if msg_type == Some("audio") {
                            if let Some(v) = parsed.as_ref() {
                                let req: AudioMsg = serde_json::from_value(v.clone()).unwrap_or_default();
                                let quality = if req.quality == "smooth" { "smooth" } else { "native" };
                                if !req.on {
                                    if audio.is_some() {
                                        audio = None;
                                        st.log(format!("远程音频已关闭（{}）", dev.display_name()));
                                    }
                                } else if !dev.audio_allowed {
                                    let _ = send_text(&mut socket, json!({
                                        "type":"remote_error","code":"audio_not_allowed","input":true,
                                        "message":"电脑端没有允许这台设备共享声音：请在「设备 → 已配对」里勾选「允许共享远程声音」"
                                    })).await;
                                    audio = None;
                                } else if audio.is_none() || audio_quality != quality {
                                    // 换音质要重开采集（采样率/声道变了，手机端也会重建 AudioTrack）
                                    audio = None;
                                    match crate::audio::spawn(atx.clone(), quality.to_string()) {
                                        Ok(h) => {
                                            audio_quality = quality.to_string();
                                            audio = Some(h);
                                            st.log(format!(
                                                "远程音频已开启（{}，{}）",
                                                dev.display_name(),
                                                if quality == "smooth" { "流畅 24kHz 单声道" } else { "原生" }
                                            ));
                                        }
                                        Err(e) => {
                                            let _ = send_text(&mut socket, json!({
                                                "type":"remote_error","code":"audio_failed","input":true,
                                                "message": format!("电脑端声音共享失败：{e}")
                                            })).await;
                                        }
                                    }
                                }
                            }
                            continue;
                        }
                        if msg_type == Some("view") {
                            if let Some(p) = parsed
                                .as_ref()
                                .and_then(|v| v.get("pack"))
                                .and_then(|v| v.as_bool())
                            {
                                packed = p;
                            }
                        }
                        if msg_type == Some("ping") {
                            let ts = parsed
                                .as_ref()
                                .and_then(|v| v.get("ts"))
                                .and_then(|x| x.as_i64())
                                .unwrap_or(0);
                            let _ = send_text(&mut socket, json!({"type":"pong","ts": ts})).await;
                            continue;
                        }
                        if let Some(code) = apply_input(t, &view, &region, &live_cfg) {
                            // 输入被拒绝只在日志里记一次，不往手机刷错误（会形成风暴）。
                            if code != "unknown_type" {
                                let _ = send_text(&mut socket, json!({
                                    "type":"remote_error","code": code, "input": true
                                })).await;
                            }
                            continue;
                        }
                        st.remote.touch_input(session_id);
                        // 这时 view 已经写进共享配置，抓屏线程醒来读到的就是手机最终参数，
                        // 不会先用 1920 初始化、再按画布重建一次。
                        if msg_type == Some("view") {
                            view_ready.store(true, Ordering::SeqCst);
                        }
                        let v = view.lock().map(|g| *g).unwrap_or_default();
                        st.remote.update(session_id, |s| {
                            s.fps = v.fps;
                            s.bitrate = v.bitrate;
                        });
                    }
                    Some(Ok(WsMsg::Ping(p))) => { let _ = send_ws(&mut socket, WsMsg::Pong(p)).await; }
                    Some(Ok(WsMsg::Close(_))) | None => { close_reason = "手机主动断开".into(); break; }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => { close_reason = "连接异常".into(); break; }
                }
            }
            _ = net_stat.tick() => {
                let dt = net_stat_at.elapsed().as_millis().max(1) as u64;
                let d = frames.saturating_sub(net_stat_frames);
                let sent_fps = ((d * 1000 + dt / 2) / dt).min(u32::MAX as u64) as u32;
                let seen = net_skipped.load(Ordering::Relaxed);
                let skipped = seen.saturating_sub(net_stat_skips_seen).min(u32::MAX as u64) as u32;
                net_stat_at = Instant::now();
                net_stat_frames = frames;
                net_stat_skips_seen = seen;
                // 只是诊断/自适应提示用的轻量文本消息，旧客户端会忽略未知 type。
                let _ = send_text(&mut socket, json!({
                    "type":"netstat",
                    "sent_fps": sent_fps,
                    "skipped": skipped,
                })).await;
            }
            _ = recheck.tick() => {
                let c = st.cfg();
                live_cfg = c.remote.clone();
                // 音频权限被单独取消：正在采集的立刻停掉，不用等手机再点一次。
                if audio.is_some()
                    && !st
                        .db
                        .get_device(&dev.token_hash)
                        .ok()
                        .flatten()
                        .map(|d| d.audio_allowed)
                        .unwrap_or(false)
                {
                    audio = None;
                    let _ = send_text(&mut socket, json!({
                        "type":"remote_error","code":"audio_not_allowed","input":true,
                        "message":"电脑端已取消这台设备的声音共享"
                    })).await;
                }
                let still = c.remote.enabled
                    && st.db.get_device(&dev.token_hash).ok().flatten()
                        .map(|d| !d.blocked && d.remote_allowed)
                        .unwrap_or(false);
                if !still {
                    let _ = send_text(&mut socket, json!({
                        "type":"remote_error",
                        "code":"remote_revoked",
                        "message":"电脑端已关闭这台设备的远程控制（或设备被删除/拉黑）"
                    })).await;
                    close_reason = "授权已撤销".into();
                    break;
                }
            }
            _ = ping.tick() => {
                if last_alive.elapsed() > Duration::from_secs(75) {
                    close_reason = "心跳超时".into();
                    break;
                }
                if send_ws(&mut socket, WsMsg::Ping(Vec::new().into())).await.is_err() {
                    close_reason = "心跳发送失败".into();
                    break;
                }
            }
            k = kicks.recv() => {
                match k {
                    Ok(id) if id == session_id => {
                        // 明确告诉手机「是电脑端手动断开的」：否则手机端会把它当成线路闪断，
                        // 自动重连又把会话接回来，电脑上点「断开远程」就成了摆设。
                        let _ = send_text(&mut socket, json!({
                            "type":"remote_error",
                            "code":"remote_kicked",
                            "message":"电脑端已手动断开这台设备的远程会话"
                        })).await;
                        close_reason = "电脑端主动断开".into();
                        break;
                    }
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            r = revoked.recv() => {
                match r {
                    Ok(key) if key == dev.token_hash || key == peer_ip => {
                        close_reason = "设备已被撤销".into();
                        break;
                    }
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        }
    }

    stop.store(true, Ordering::SeqCst);
    drop(rx);
    win::release_all();
    st.remote.update_stats(
        session_id,
        bytes,
        frames,
        last_w,
        last_h,
        last_sw,
        last_sh,
        0,
    );
    finish(&st, session_id, &dev.display_name(), &peer_ip, &close_reason);
    let _ = send_ws(&mut socket, WsMsg::Close(None)).await;
}

/// 手机端「已经收到第几帧」的回执闸门（v1.35，v1.44 放宽窗口）。
///
/// 为什么需要应用层回执：`socket.send` 只代表「写进了内核发送缓冲」——手机那边网络一顿，
/// 服务端照样能把几十帧塞进内核缓冲，等链路通了再一次性冲过去。手机看到的就是
/// 「卡住两秒 → 突然放快进 → 又卡住」。WS 队列只看得到「写线程取走没有」，看不到这段。
///
/// v1.44：回执间隔 40ms → 20ms，在途窗口 4 → 12 帧。旧值在手机 RTT 偏高时
/// （WiFi 抖动/缓冲膨胀，局域网也可能到 80~120ms）会把吞吐压到 4 / (40ms + RTT)
/// ≈ 30fps，这就是「设 60 实际只有 30」的来源之一。12 帧窗口在 60fps 下
/// 可容忍约 180ms 的单程等待，仍然把最长积压限制在约 200ms，不会无限排队。
/// 每帧回执只统计「已收到的视频消息」，与音频/输入共用链路但不混算。
///
/// 老客户端不发回执：超过 1 秒没回执就自动放行（退回 v1.34 的行为），绝不把画面冻死。
#[derive(Default)]
pub struct AckGate {
    acked: AtomicU64,
    at_ms: AtomicU64,
}

/// 允许同时在途（已发出、手机还没确认收到）的帧数。
const ACK_IN_FLIGHT_FRAMES: u64 = 12;

impl AckGate {
    pub fn update(&self, n: u64) {
        self.acked.store(n, Ordering::Relaxed);
        self.at_ms.store(crate::state::now_ms().max(0) as u64, Ordering::Relaxed);
    }

    /// 在途（已发出 - 已收到）达到 12 帧、且手机最近 1 秒还在回执 → 这一帧先别发。
    fn congested(&self, sent: u64) -> bool {
        let at = self.at_ms.load(Ordering::Relaxed);
        if at == 0 {
            return false;
        }
        let now = crate::state::now_ms().max(0) as u64;
        if now.saturating_sub(at) > 1000 {
            // 手机端不再回执（旧版本 / 刚退后台）：不要用它限制发帧。
            return false;
        }
        sent.saturating_sub(self.acked.load(Ordering::Relaxed)) >= ACK_IN_FLIGHT_FRAMES
    }
}

/// 单条 WSS 消息的发送上限。网络断了或对端不读时，`socket.send` 在 TCP 重传阶段
/// 能挂十几秒；这段时间抓屏线程会被背压卡住，电脑端日志里只留下「发送画面失败」。
/// 给每次发送一个超时，尽快结束会话，手机端也能走自动重连。
///
/// v1.35 起从 6 秒收到 3 秒：远程桌面是交互式的，卡住 6 秒已经等于「没法用」，
/// 不如早点断开重连（手机端自动重连最长 3 秒后回来）。抓屏线程还会在发送端
/// 跟不上时直接跳帧，正常情况下根本走不到这个超时。
const WS_SEND_TIMEOUT: Duration = Duration::from_secs(3);

/// 带超时的 WS 发送；失败时返回可读原因，写进断开日志。
async fn send_ws(socket: &mut WebSocket, msg: WsMsg) -> Result<(), String> {
    match tokio::time::timeout(WS_SEND_TIMEOUT, socket.send(msg)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("发送超时（对端不读或网络已断）".into()),
    }
}

async fn send_text(socket: &mut WebSocket, v: serde_json::Value) -> Result<(), ()> {
    send_ws(socket, WsMsg::Text(v.to_string().into()))
        .await
        .map_err(|_| ())
}

fn finish(st: &Arc<AppState>, session_id: u64, device: &str, ip: &str, reason: &str) {
    let s = st.remote.get(session_id);
    st.remote.remove(session_id);
    let (frames, bytes) = s.map(|x| (x.frames, x.bytes)).unwrap_or((0, 0));
    st.log(format!(
        "远程控制已断开：{device}（{ip}，会话 {session_id}，{reason}；共 {} 帧 / {}）",
        frames,
        crate::state::fmt_bytes(bytes)
    ));
    st.add_notice(
        "远程控制已断开",
        &format!("{device} 的远程会话已结束（{reason}）"),
        None,
    );
    crate::win::notify(
        "HTTPcore · 远程控制",
        &format!("{device} 的远程会话已结束（{reason}）"),
        None,
    );
}

/// 给 `/api/remote/info` 用的完整状态。
pub fn status(st: &Arc<AppState>, dev: &Device) -> serde_json::Value {
    let cfg = st.cfg();
    let regions = monitors();
    let screen = screen_size().ok();
    let view = clamp_view(&cfg.remote, None, None, None, None);
    let (hard_fps, hard_w, hard_bps) = hard_limits(&cfg.remote);
    let error = if screen.is_none() {
        Some("当前会话没有可捕获的交互式桌面（服务端可能运行在无桌面的会话里）".to_string())
    } else {
        None
    };
    let sessions: Vec<serde_json::Value> = st
        .remote
        .list()
        .into_iter()
        .filter(|s| s.token_hash == dev.token_hash)
        .map(|s| json!({"id": s.id, "started": s.started, "last_input": s.last_input}))
        .collect();
    json!({
        "protocol": PROTOCOL,
        "enabled": cfg.remote.enabled,
        "allowed": dev.remote_allowed,
        "audio_allowed": dev.audio_allowed,
        "input_enabled": cfg.remote.input_enabled,
        "available": screen.is_some(),
        "screen": screen.as_ref().map(|(w, h)| json!({"w": w, "h": h})).unwrap_or(serde_json::Value::Null),
        "monitors": regions,
        "monitor": 0,
        "error": error,
        "refresh_hz": display_refresh_hz(),
        "codec": cfg.remote.codec,
        "defaults": {"fps": view.fps, "max_width": view.max_width, "width": 0, "bitrate": view.bitrate},
        "limits": {"max_fps": hard_fps, "max_width": hard_w, "max_bitrate": hard_bps, "refresh_hz": display_refresh_hz()},
        "sessions": sessions,
        "busy": st.remote.list().len() >= cfg.remote.max_sessions.max(1) as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> crate::config::RemoteCfg {
        crate::config::RemoteCfg::default()
    }

    #[test]
    fn clamps_client_view_to_server_limits() {
        let c = cfg();
        let (hard_fps, _, _) = hard_limits(&c);
        let v = clamp_view(&c, Some(9999), Some(99), Some(99999), Some(99));
        assert_eq!(v.max_width, MAX_WIDTH_LIMIT);
        assert_eq!(v.bitrate, MAX_BITRATE_LIMIT);
        assert_eq!(v.fps, 99u8.min(hard_fps));
        let v = clamp_view(&c, Some(1), Some(1), Some(1), Some(0));
        assert_eq!(v.max_width, 320, "太小会模糊到没法用，抬到 320");
        assert_eq!(v.bitrate, 128);
        assert_eq!(v.fps, 1);
    }

    #[test]
    fn maps_key_names_including_f_keys_and_letters() {
        assert_eq!(win::vk_of("Enter"), Some(0x0D));
        assert_eq!(win::vk_of("esc"), Some(0x1B));
        assert_eq!(win::vk_of("f12"), Some(0x7B));
        assert_eq!(win::vk_of("c"), Some(0x43));
        assert_eq!(win::vk_of("7"), Some(0x37));
        assert_eq!(win::vk_of("nope"), None);
        assert_eq!(win::vk_of("f25"), None);
    }

    fn test_region() -> Arc<Mutex<Region>> {
        Arc::new(Mutex::new(Region { x: 0, y: 0, w: 800, h: 600 }))
    }

    #[test]
    fn view_message_cannot_exceed_limits() {
        let c = cfg();
        let view = Arc::new(Mutex::new(ViewCfg::default()));
        let region = test_region();
        let err = apply_input(r#"{"t":"view","w":99999,"q":99,"fps":99}"#, &view, &region, &c);
        assert!(err.is_none());
        let v = *view.lock().unwrap();
        assert!(v.max_width <= MAX_WIDTH_LIMIT);
        assert!(v.fps <= MAX_FPS_LIMIT);
        assert!(v.bitrate <= MAX_BITRATE_LIMIT);
    }

    #[test]
    fn adaptive_width_follows_phone_canvas() {
        let mut v = ViewCfg::default();
        // 老客户端没画布：1920 兜底，且不超过显示器宽度。
        assert_eq!(target_width(&v, 2560, 1920), 1920);
        assert_eq!(target_width(&v, 1600, 1920), 1600);
        // 手机画布 2400：高清档不再只编 1920 再放大成糊的。
        v.view_w = 2400;
        assert_eq!(desired_width(&v), 2400);
        // 和显示器只差 6%：按原始宽度编（1:1 零插值最快），缩小的那点交给手机 GPU。
        assert_eq!(target_width(&v, 2560, 2400), 2560);
        // 差距超过 10% 才真的让服务端缩（这时目标像素少，CPU 双线性不贵）。
        v.view_w = 2000;
        assert_eq!(target_width(&v, 2560, 2000), 2000);
        // 刚好 90% 也算「微小缩放」。
        v.view_w = 2304;
        assert_eq!(target_width(&v, 2560, 2304), 2560);
        // 编码跟不上、自适应降档后按档位走。
        v.view_w = 2400;
        assert_eq!(target_width(&v, 2560, 1280), 1280);
        // 手动宽度优先，且仍不超显示器。
        v.max_width = 1600;
        assert_eq!(target_width(&v, 2560, 9999), 1600);
        assert_eq!(target_width(&v, 1000, 9999), 1000);
        // 偶数对齐：957 → 956（H.264 要求宽高偶数）。
        v.max_width = 957;
        assert_eq!(target_width(&v, 2560, 9999), 956);
    }

    #[test]
    fn view_message_clamps_viewport() {
        let c = cfg();
        let view = Arc::new(Mutex::new(ViewCfg::default()));
        let region = test_region();
        assert!(apply_input(r#"{"t":"view","w":0,"vw":99999,"vh":88888}"#, &view, &region, &c).is_none());
        let v = *view.lock().unwrap();
        assert_eq!(v.view_w, MAX_WIDTH_LIMIT);
        assert_eq!(v.view_h, MAX_WIDTH_LIMIT);
    }

    #[test]
    fn rejects_input_when_disabled() {
        let mut c = cfg();
        c.input_enabled = false;
        let view = Arc::new(Mutex::new(ViewCfg::default()));
        let region = test_region();
        assert_eq!(
            apply_input(r#"{"t":"move","x":0.5,"y":0.5}"#, &view, &region, &c),
            Some("input_disabled")
        );
        assert_eq!(
            apply_input(r#"{"t":"text","s":"hello"}"#, &view, &region, &c),
            Some("input_disabled")
        );
        assert!(apply_input(r#"{"t":"view","fps":8}"#, &view, &region, &c).is_none());
    }

    #[test]
    fn ack_gate_limits_frames_in_flight() {
        let g = AckGate::default();
        // 没有任何回执（旧版手机 / 刚进后台）：不能限制发帧，否则画面会冻住。
        assert!(!g.congested(2));
        assert!(!g.congested(9999));
        // 手机回执「收到 10」：在途 11 帧放行，12 帧就该等它确认（v1.44 放宽窗口）。
        g.update(10);
        assert!(!g.congested(21));
        assert!(g.congested(22));
        assert!(g.congested(40));
        // 确认到 20 之后又放开。
        g.update(20);
        assert!(!g.congested(31));
        assert!(g.congested(32));
        // 回执过期（超过 1 秒没更新）自动放行：绝不因为手机端卡住把画面永久冻死。
        g.at_ms.store(0, Ordering::Relaxed);
        assert!(!g.congested(9999));
    }

    /// 诊断：真实抓屏 + 编码的「出帧节奏」——这是远程桌面卡顿最常出问题的一环。
    ///
    /// 打印每秒发了多少帧、帧间隔的均值/最大间隔，以及因为「发送端还没取走上一帧」
    /// 跳过了多少帧。60fps 请求下若出现成片的 0 帧或 100+ 帧，说明还在排队/爆发。
    /// 运行：cargo test --release --bin httpcore remote_pacing_probe -- --ignored --nocapture
    #[test]
    #[ignore]
    fn remote_pacing_probe() {
        let want = std::env::var("FPS")
            .ok()
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(60);
        let Some(r) = primary_region() else {
            println!("没有可抓取的桌面（无交互式会话），跳过");
            return;
        };
        println!("抓取区域 {r:?}，请求 {want}fps，约 4 秒");
        let region = Arc::new(Mutex::new(r));
        let mut vc = ViewCfg::default();
        vc.fps = want;
        vc.max_width = 0;
        vc.view_w = 2400;
        vc.view_h = 1350;
        vc.bitrate = 20_000;
        let view = Arc::new(Mutex::new(vc));
        let ready = Arc::new(AtomicBool::new(true));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::channel::<CaptureEvent>(1);
        spawn_capture(
            region,
            view,
            ready,
            tx,
            stop.clone(),
            "auto".into(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AckGate::default()),
            Arc::new(AtomicU64::new(0)),
        );
        let t0 = Instant::now();
        let mut last: Option<Instant> = None;
        let mut gaps: Vec<u128> = Vec::new();
        let mut sec_counts = vec![0u32; 4];
        while t0.elapsed() < std::time::Duration::from_secs(4) {
            // 用「不阻塞的取法 + 1ms 让出」模拟真实的 WS 写线程：不停在 recv 上堵住发送端。
            match rx.try_recv() {
                Ok(CaptureEvent::Frame(_)) => {
                    let now = Instant::now();
                    if let Some(p) = last {
                        gaps.push(now.duration_since(p).as_millis());
                    }
                    last = Some(now);
                    let sec = t0.elapsed().as_secs() as usize;
                    if sec < sec_counts.len() {
                        sec_counts[sec] += 1;
                    }
                    continue;
                }
                Ok(CaptureEvent::Notice(t)) => {
                    println!("[{:.1}s] {t}", t0.elapsed().as_secs_f32());
                    continue;
                }
                Ok(_) => continue,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(1)),
            }
        }
        stop.store(true, Ordering::SeqCst);
        let total: u32 = sec_counts.iter().sum();
        gaps.sort_unstable();
        let p50 = gaps.get(gaps.len() / 2).copied().unwrap_or(0);
        let p95 = gaps.get(gaps.len() * 95 / 100).copied().unwrap_or(0);
        println!("逐秒帧数: {sec_counts:?}，共 {total} 帧");
        println!("帧间隔 ms: p50={p50} p95={p95} max={}", gaps.last().copied().unwrap_or(0));
    }

    /// 诊断：这台机器最终会用哪个编码器（硬编还是 CPU 软编），以及为什么。
    /// 运行：cargo test --release --bin httpcore enc_probe -- --ignored --nocapture
    #[test]
    #[ignore]
    fn enc_probe() {
        println!("{}", crate::venc::probe_report(2560, 1440, 60, 20_000));
    }

    /// 诊断：按真实分辨率跑一段编码，打印每帧耗时（判断硬编/软编到底够不够 60fps）。
    /// MODE=auto/hardware/software 可切换编码方式。
    #[test]
    #[ignore]
    fn bench_encoder() {
        let mode = std::env::var("MODE").unwrap_or_else(|_| "auto".into());
        let (w, h) = (2560u32, 1440u32);
        let cfg = crate::venc::EncoderConfig::new(w, h, 60, 20_000_000);
        match crate::venc::VideoEncoder::new(&mode, cfg) {
            Ok(mut enc) => {
                println!(
                    "编码器 = {}（{}）",
                    enc.label(),
                    if enc.hardware() { "硬编" } else { "CPU 软编" }
                );
                let mut nv12 = vec![0u8; nv12_len(w, h)];
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        nv12[y * w as usize + x] =
                            (((x * 191) / w as usize + (y * 127) / h as usize) % 200 + 20) as u8;
                    }
                }
                nv12[w as usize * h as usize..].fill(128);
                let mut total = 0usize;
                for i in 0..30 {
                    let t = std::time::Instant::now();
                    match enc.encode_nv12(&nv12, w) {
                        Ok(c) => {
                            let n: usize = c.iter().map(|x| x.data.len()).sum();
                            total += n;
                            println!("帧 {i}: {:?} -> {} 片 {} 字节", t.elapsed(), c.len(), n);
                        }
                        Err(e) => {
                            println!("帧 {i} ERR {e}");
                            break;
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                println!("累计 {total} 字节");
            }
            Err(e) => println!("编码器初始化失败：{e}"),
        }
    }

    #[test]
    fn access_denial_covers_global_and_per_device() {
        let mut c = cfg();
        let dev = Device {
            name: "Pixel 7".into(),
            custom_name: String::new(),
            remark: String::new(),
            token_hash: "hash".into(),
            mac_hash: None,
            created: 0,
            last_seen: 0,
            last_ip: "192.168.1.2".into(),
            blocked: false,
            client_key: String::new(),
            remote_allowed: true,
            audio_allowed: true,
            push_auto: true,
            announce: false,
            accept_files: false,
            manual_disconnect: false,
        };
        assert!(access_denial(&c, &dev).is_none());
        // 默认还是允许的；取消勾选后必须拒绝，并且带稳定错误码。
        let mut denied = dev.clone();
        denied.remote_allowed = false;
        let (code, msg) = access_denial(&c, &denied).unwrap();
        assert_eq!(code, "remote_not_allowed");
        assert!(msg.contains("允许远程控制"));
        c.enabled = false;
        assert_eq!(access_denial(&c, &dev).unwrap().0, "remote_disabled");
    }

    #[test]
    fn jpeg_fallback_scales_to_nearest_even_size() {
        let (w, h) = (400u32, 202u32);
        let img = vec![128u8; (w * h * 4) as usize];
        let (jpeg, tw, th) = encode_jpeg(&img, w, h, 320, 75).unwrap();
        assert_eq!(tw, 320);
        assert_eq!(th, 161);
        assert_eq!(&jpeg[..2], &[0xff, 0xd8]);
        // 原尺寸不缩放
        let (_, tw, th) = encode_jpeg(&img, w, h, 0, 60).unwrap();
        assert_eq!((tw, th), (w, h));
    }

    #[test]
    fn json_shape_errors_are_reported_not_panicking() {
        let c = cfg();
        let view = Arc::new(Mutex::new(ViewCfg::default()));
        let region = test_region();
        assert_eq!(apply_input("not json", &view, &region, &c), Some("bad_json"));
        assert_eq!(
            apply_input(r#"{"t":"wheel","x":"bad"}"#, &view, &region, &c),
            Some("bad_wheel")
        );
        assert_eq!(apply_input(r#"{"t":"nope"}"#, &view, &region, &c), Some("unknown_type"));
        assert_eq!(
            apply_input(r#"{"t":"monitor","i":99}"#, &view, &region, &c),
            Some("bad_monitor")
        );
    }
}
