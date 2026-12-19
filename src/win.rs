// Windows 集成：窗口显示/隐藏、托盘原生菜单、通知、开机自启、防火墙。
// 所有子进程都用 CREATE_NO_WINDOW，避免闪黑框。
use std::sync::OnceLock;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "HTTPcore";
const AUMID: &str = "HTTPcore";
const WINDOW_TITLE: &str = "HTTPcore";
/// 登录自启是否由计划任务接管（缓存，供 UI 每帧读取，绝不每帧起 PowerShell）。
static AUTOSTART_TASK_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
mod raw {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    pub type HWND = isize;

    #[link(name = "user32")]
    extern "system" {
        pub fn ShowWindow(hwnd: HWND, cmd: i32) -> i32;
        pub fn SetForegroundWindow(hwnd: HWND) -> i32;
        pub fn IsWindow(hwnd: HWND) -> i32;
        pub fn IsWindowVisible(hwnd: HWND) -> i32;
        pub fn IsIconic(hwnd: HWND) -> i32;
        pub fn EnumWindows(cb: extern "system" fn(HWND, isize) -> i32, lparam: isize) -> i32;
        pub fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
        pub fn GetWindowTextW(hwnd: HWND, buf: *mut u16, n: i32) -> i32;
        pub fn GetClassNameW(hwnd: HWND, buf: *mut u16, n: i32) -> i32;
        pub fn GetWindowRect(hwnd: HWND, r: *mut RECT) -> i32;
        pub fn SetWindowPos(
            hwnd: HWND,
            after: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        pub fn GetWindowLongW(hwnd: HWND, index: i32) -> i32;
        pub fn SetWindowLongW(hwnd: HWND, index: i32, val: i32) -> i32;
        pub fn SetPropW(hwnd: HWND, name: *const u16, data: isize) -> i32;
        pub fn GetPropW(hwnd: HWND, name: *const u16) -> isize;
        pub fn RemovePropW(hwnd: HWND, name: *const u16) -> isize;
        pub fn FlashWindowEx(info: *const FLASHWINFO) -> i32;
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct FLASHWINFO {
        pub cbSize: u32,
        pub hwnd: HWND,
        pub dwFlags: u32,
        pub uCount: u32,
        pub dwTimeout: u32,
    }

    pub const FLASHW_ALL: u32 = 0x0000_0003;
    pub const FLASHW_TIMERNOFG: u32 = 0x0000_000C;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcessId() -> u32;
    }

    pub const SW_HIDE: i32 = 0;
    pub const SW_SHOW: i32 = 5;
    pub const SW_RESTORE: i32 = 9;
    pub const SW_SHOWNOACTIVATE: i32 = 4;

    pub const GWL_EXSTYLE: i32 = -20;
    pub const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
    /// 带这个扩展风格的窗口一定会出现在任务栏/Alt-Tab。收进托盘时要一起摘掉，
    /// 只加 TOOLWINDOW 不够（两者同时存在时按 APPWINDOW 算）。
    pub const WS_EX_APPWINDOW: i32 = 0x0004_0000;

    pub const SWP_NOSIZE: u32 = 0x0001;
    pub const SWP_NOZORDER: u32 = 0x0004;
    pub const SWP_NOACTIVATE: u32 = 0x0010;
    pub const SWP_FRAMECHANGED: u32 = 0x0020;
    pub const SWP_SHOWWINDOW: u32 = 0x0040;

    /// 窗口被挪到屏幕外时用的坐标（Win32 惯例值）
    pub const OFFSCREEN: i32 = -32000;

    pub fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 统一的子进程入口：**一定**带 CREATE_NO_WINDOW。
///
/// 图形界面程序里直接 `Command::new("netstat")` 会为每个控制台程序新开一个
/// 控制台窗口——即使 stdout/stderr 被重定向也一样。v1.22 的暴露面体检每 15 秒
/// 起一次 netstat + tasklist、每 30 秒再起一次 PowerShell，用户看到的就是
/// 「隔一会闪一下黑框」。以后所有系统命令都从这里走，别再裸 `Command::new`。
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// 当前进程是否已经提权（管理员令牌）。只读查询，不弹 UAC。
#[cfg(windows)]
pub fn is_elevated() -> bool {
    unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    true
}

// ---------------------------------------------------------------- 主窗口定位

#[cfg(windows)]
fn find_window() -> Option<raw::HWND> {
    struct Ctx {
        pid: u32,
        want: String,
        out: raw::HWND,
    }
    extern "system" fn cb(h: raw::HWND, l: isize) -> i32 {
        let ctx = unsafe { &mut *(l as *mut Ctx) };
        let mut pid = 0u32;
        unsafe {
            raw::GetWindowThreadProcessId(h, &mut pid);
        }
        if pid != ctx.pid {
            return 1;
        }
        let mut buf = [0u16; 256];
        let n = unsafe { raw::GetWindowTextW(h, buf.as_mut_ptr(), 256) };
        if n <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        if title == ctx.want {
            ctx.out = h;
            return 0;
        }
        1
    }
    let mut ctx = Ctx {
        pid: unsafe { raw::GetCurrentProcessId() },
        want: WINDOW_TITLE.to_string(),
        out: 0,
    };
    unsafe {
        raw::EnumWindows(cb, &mut ctx as *mut Ctx as isize);
    }
    if ctx.out != 0 { Some(ctx.out) } else { None }
}

/// 我们的主窗口句柄。按 PID 枚举查找（FindWindowW 在 winit 的 "Window Class" 上会失败）。
pub fn main_window() -> Option<isize> {
    #[cfg(windows)]
    {
        static CACHE: OnceLock<isize> = OnceLock::new();
        let cached = *CACHE.get_or_init(|| find_window().unwrap_or(0));
        if cached != 0 && unsafe { raw::IsWindow(cached) } != 0 {
            return Some(cached);
        }
        find_window()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 「已经有一个实例」时给主窗口留的信号：第二个进程 set，运行中的界面 take 后弹提示。
fn activate_ping_prop_name() -> Vec<u16> {
    raw::wide("HTTPcoreActivatePing")
}

// ---------------------------------------------------------------- 拖拽文件到窗口（提权也生效）
//
// winit 0.30 在 Windows 上用的是 OLE RegisterDragDrop。发布版以管理员身份运行时，
// 从普通权限的资源管理器往提权窗口拖文件会被 UIPI 拦截，表现为鼠标显示「禁止」、
// 松手没反应。这里改用传统 WM_DROPFILES + DragAcceptFiles，并用
// ChangeWindowMessageFilterEx 放行 WM_DROPFILES / WM_COPYGLOBALDATA，
// 同时关闭 winit 的 OLE 拖放，避免普通权限下收到两份重复事件。
#[cfg(windows)]
mod drop_hook {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, ChangeWindowMessageFilterEx, GetWindowLongPtrW, PostMessageW,
        SetWindowLongPtrW, GWLP_WNDPROC, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES, WNDPROC,
    };

    static DROPPED: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    static ORIG: AtomicIsize = AtomicIsize::new(0);
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    pub fn set_wake(f: impl Fn() + Send + Sync + 'static) {
        let _ = WAKE.set(Box::new(f));
    }

    fn queue() -> &'static Mutex<Vec<PathBuf>> {
        DROPPED.get_or_init(|| Mutex::new(Vec::new()))
    }

    extern "system" fn hook(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_DROPFILES {
            unsafe {
                let hdrop = HDROP(wp.0 as isize);
                let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                let mut paths = Vec::new();
                for i in 0..count {
                    let n = DragQueryFileW(hdrop, i, None) as usize;
                    if n == 0 {
                        continue;
                    }
                    let mut buf = vec![0u16; n + 1];
                    let got = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                    if got > 0 {
                        buf.truncate(got);
                        paths.push(PathBuf::from(OsString::from_wide(&buf)));
                    }
                }
                DragFinish(hdrop);
                if !paths.is_empty() {
                    queue()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend(paths);
                    // 拖入结束不一定触发 egui 重绘，主动叫醒界面读取新路径。
                    if let Some(wake) = WAKE.get() {
                        wake();
                    }
                }
            }
            return LRESULT(0);
        }
        let orig = ORIG.load(Ordering::SeqCst);
        if orig != 0 {
            let proc: WNDPROC = unsafe { std::mem::transmute(orig) };
            unsafe { CallWindowProcW(proc, hwnd, msg, wp, lp) }
        } else {
            LRESULT(0)
        }
    }

    pub fn ensure() {
        if INSTALLED.load(Ordering::SeqCst) {
            return;
        }
        let Some(h) = super::main_window() else {
            return;
        };
        unsafe {
            let hwnd = HWND(h);
            DragAcceptFiles(hwnd, true);
            // 放行低权限进程（资源管理器）发来的拖放消息。
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, None);
            let _ = ChangeWindowMessageFilterEx(hwnd, 0x0049, MSGFLT_ALLOW, None); // WM_COPYGLOBALDATA
            let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
            let old = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
            if old == 0 {
                return;
            }
            ORIG.store(old, Ordering::SeqCst);
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, hook as *const () as isize);
            let _ = PostMessageW(hwnd, 0, WPARAM(0), LPARAM(0));
            INSTALLED.store(true, Ordering::SeqCst);
        }
    }

    pub fn drain() -> Vec<PathBuf> {
        let mut g = queue().lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *g)
    }
}

/// UI 注册一个「叫醒重绘」回调（egui 上下文），供拖放钩子使用。
pub fn set_drop_wake(f: impl Fn() + Send + Sync + 'static) {
    #[cfg(windows)]
    drop_hook::set_wake(f);
    #[cfg(not(windows))]
    let _ = f;
}

/// 每帧调用：主窗口出现后装上 WM_DROPFILES 钩子（只装一次）。
pub fn ensure_file_drop_hook() {
    #[cfg(windows)]
    drop_hook::ensure();
}

/// 取出通过原生 WM_DROPFILES 收到的路径。
pub fn take_dropped_paths() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    {
        drop_hook::drain()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// 供 UI 轮询：第二次双击 exe 时，让用户知道「程序已经在运行，窗口已叫到前台」。
pub fn take_activate_ping() -> bool {
    #[cfg(windows)]
    if let Some(h) = main_window() {
        let p = activate_ping_prop_name();
        let v = unsafe { raw::GetPropW(h, p.as_ptr()) };
        if v != 0 {
            unsafe {
                raw::RemovePropW(h, p.as_ptr());
            }
            return true;
        }
    }
    false
}

/// 「收进托盘」状态和窗口原位，用窗口属性存：属性值是跨进程可读的整数，
/// 打包 x/y/w/h（各 16 位），这样第二个进程也能把窗口放回原处。
fn tray_prop_name() -> Vec<u16> {
    raw::wide("HTTPcoreTrayHiddenRect")
}

fn pack_rect(l: i32, t: i32, w: i32, h: i32) -> isize {
    let clamp16 = |v: i32| (v.clamp(i16::MIN as i32, i16::MAX as i32) as i16) as u16 as isize;
    (clamp16(l) << 48) | (clamp16(t) << 32) | (clamp16(w.max(0)) << 16) | clamp16(h.max(0))
}

fn unpack_rect(v: isize) -> (i32, i32, i32, i32) {
    let get = |shift: u32| (((v >> shift) & 0xFFFF) as u16) as i16 as i32;
    (get(48), get(32), get(16), get(0))
}

fn tray_hidden_rect(h: isize) -> Option<(i32, i32, i32, i32)> {
    let v = unsafe { raw::GetPropW(h, tray_prop_name().as_ptr()) };
    if v == 0 { None } else { Some(unpack_rect(v)) }
}

/// 把主窗口收进托盘。
///
/// **不能用 SW_HIDE**：winit 给隐藏窗口发 `RedrawWindow(RDWD_INTERNALPAINT)` 后收不到
/// WM_PAINT，事件循环会被挂在 `ControlFlow::Poll` 上空转 —— 实测收进托盘后主线程
/// 直接吃满一个核（整机 4.17%，任务管理器约 7~8%），而窗口开着时只有 ~1%。
/// 做法：短暂藏一下让任务栏把按钮摘掉，然后设成工具窗口 + 挪到屏幕外再显示回来。
/// 这样窗口对 Win32 来说仍是"可见"的，重绘能正常完成；屏幕上看不到、任务栏也没有。
pub fn hide_main_window() {
    #[cfg(windows)]
    if let Some(h) = main_window() {
        unsafe {
            let mut r = raw::RECT::default();
            let packed = if raw::GetWindowRect(h, &mut r) != 0 && r.right > r.left && r.bottom > r.top {
                pack_rect(r.left, r.top, r.right - r.left, r.bottom - r.top)
            } else {
                0
            };
            raw::SetPropW(h, tray_prop_name().as_ptr(), packed);
            raw::ShowWindow(h, raw::SW_HIDE);
            let ex = raw::GetWindowLongW(h, raw::GWL_EXSTYLE);
            raw::SetWindowLongW(h, raw::GWL_EXSTYLE, (ex | raw::WS_EX_TOOLWINDOW) & !raw::WS_EX_APPWINDOW);
            raw::SetWindowPos(
                h,
                0,
                raw::OFFSCREEN,
                raw::OFFSCREEN,
                0,
                0,
                raw::SWP_NOSIZE | raw::SWP_NOZORDER | raw::SWP_NOACTIVATE | raw::SWP_FRAMECHANGED,
            );
            raw::ShowWindow(h, raw::SW_SHOWNOACTIVATE);
        }
    }
}

/// 单实例唤醒：第二个进程（用户双击 exe）把**另一个进程**的 HTTPcore 主窗口叫回来。
/// 旧实现用当前进程 PID 找窗口，第二个进程永远找不到自己，所以双击 exe 其实没反应。
pub fn show_other_instance_window() -> bool {
    #[cfg(windows)]
    {
        struct Ctx {
            me: u32,
            out: raw::HWND,
        }
        extern "system" fn cb(h: raw::HWND, l: isize) -> i32 {
            let ctx = unsafe { &mut *(l as *mut Ctx) };
            let mut pid = 0u32;
            unsafe { raw::GetWindowThreadProcessId(h, &mut pid) };
            if pid == 0 || pid == ctx.me {
                return 1;
            }
            let mut buf = [0u16; 256];
            let n = unsafe { raw::GetWindowTextW(h, buf.as_mut_ptr(), 256) };
            if n <= 0 {
                return 1;
            }
            if String::from_utf16_lossy(&buf[..n as usize]) == "HTTPcore" {
                ctx.out = h;
                return 0;
            }
            1
        }
        let mut ctx = Ctx {
            me: unsafe { raw::GetCurrentProcessId() },
            out: 0,
        };
        unsafe { raw::EnumWindows(cb, &mut ctx as *mut Ctx as isize) };
        if ctx.out == 0 {
            return false;
        }
        unsafe {
            let h = ctx.out;
            raw::ShowWindow(h, raw::SW_RESTORE);
            let ex = raw::GetWindowLongW(h, raw::GWL_EXSTYLE);
            raw::SetWindowLongW(
                h,
                raw::GWL_EXSTYLE,
                (ex & !raw::WS_EX_TOOLWINDOW) | raw::WS_EX_APPWINDOW,
            );
            let mut r = raw::RECT::default();
            let hidden_rect = tray_hidden_rect(h);
            let off_screen = raw::GetWindowRect(h, &mut r) != 0 && r.right <= 0;
            if let Some((x, y, w, hh)) = hidden_rect {
                if w > 0 && hh > 0 {
                    raw::SetWindowPos(
                        h,
                        0,
                        x,
                        y,
                        w,
                        hh,
                        raw::SWP_NOZORDER
                            | raw::SWP_NOACTIVATE
                            | raw::SWP_FRAMECHANGED
                            | raw::SWP_SHOWWINDOW,
                    );
                }
            } else if off_screen {
                // 收进托盘时窗口被挪到屏幕外：第二个进程不知道原位置，放回左上角附近
                raw::SetWindowPos(
                    h,
                    0,
                    120,
                    120,
                    0,
                    0,
                    raw::SWP_NOSIZE
                        | raw::SWP_NOZORDER
                        | raw::SWP_NOACTIVATE
                        | raw::SWP_FRAMECHANGED
                        | raw::SWP_SHOWWINDOW,
                );
            }
            raw::RemovePropW(h, tray_prop_name().as_ptr());
            raw::ShowWindow(h, raw::SW_SHOW);
            raw::SetForegroundWindow(h);
            // 给运行中的界面留个信号：用户双击第二次时弹「已经在运行」，而不是以为没打开。
            let ping = activate_ping_prop_name();
            raw::SetPropW(h, ping.as_ptr(), 1);
            // 已经开着（常见：开机自启收在托盘）时，双击 exe 只会走到这里。
            // 只 SetForegroundWindow 用户可能察觉不到，闪一下任务栏/标题栏更明确。
            let fwi = raw::FLASHWINFO {
                cbSize: std::mem::size_of::<raw::FLASHWINFO>() as u32,
                hwnd: h,
                dwFlags: raw::FLASHW_ALL | raw::FLASHW_TIMERNOFG,
                uCount: 3,
                dwTimeout: 0,
            };
            raw::FlashWindowEx(&fwi);
        }
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn show_main_window() {
    #[cfg(windows)]
    if let Some(h) = main_window() {
        unsafe {
            // SW_RESTORE 兼管「最小化」和「隐藏」两种情况；只 SW_SHOW 无法把最小化窗口拉回来
            raw::ShowWindow(h, raw::SW_RESTORE);
            let ex = raw::GetWindowLongW(h, raw::GWL_EXSTYLE);
            raw::SetWindowLongW(h, raw::GWL_EXSTYLE, (ex & !raw::WS_EX_TOOLWINDOW) | raw::WS_EX_APPWINDOW);
            if let Some((x, y, w, hh)) = tray_hidden_rect(h) {
                if w > 0 && hh > 0 {
                    raw::SetWindowPos(
                        h,
                        0,
                        x,
                        y,
                        w,
                        hh,
                        raw::SWP_NOZORDER
                            | raw::SWP_NOACTIVATE
                            | raw::SWP_FRAMECHANGED
                            | raw::SWP_SHOWWINDOW,
                    );
                }
            }
            raw::RemovePropW(h, tray_prop_name().as_ptr());
            raw::ShowWindow(h, raw::SW_SHOW);
            raw::SetForegroundWindow(h);
            // 已经开着（常见：开机自启收在托盘）时，双击 exe 只会走到这里。
            // 只 SetForegroundWindow 用户可能察觉不到，闪一下任务栏/标题栏更明确。
            let fwi = raw::FLASHWINFO {
                cbSize: std::mem::size_of::<raw::FLASHWINFO>() as u32,
                hwnd: h,
                dwFlags: raw::FLASHW_ALL | raw::FLASHW_TIMERNOFG,
                uCount: 3,
                dwTimeout: 0,
            };
            raw::FlashWindowEx(&fwi);
        }
    }
}

/// 闪一下任务栏/标题栏，提醒用户有需要确认的弹窗（不抢焦点）。
pub fn flash_taskbar() {
    #[cfg(windows)]
    if let Some(h) = main_window() {
        unsafe {
            let fwi = raw::FLASHWINFO {
                cbSize: std::mem::size_of::<raw::FLASHWINFO>() as u32,
                hwnd: h,
                dwFlags: raw::FLASHW_ALL | raw::FLASHW_TIMERNOFG,
                uCount: 4,
                dwTimeout: 0,
            };
            raw::FlashWindowEx(&fwi);
        }
    }
}

pub fn main_window_visible() -> bool {
    #[cfg(windows)]
    if let Some(h) = main_window() {
        // 被收进托盘时窗口挪到了屏幕外、但仍保持"可见"（这样重绘能正常完成）。
        // 用窗口属性判断真实状态：只认 IsWindowVisible 会把收托盘误判成前台。
        return tray_hidden_rect(h).is_none() && unsafe { raw::IsWindowVisible(h) != 0 };
    }
    true
}

/// 主窗口是否在后台（收进托盘 / 最小化）。
///
/// 桌面通知要不要弹，看它：窗口可见且没最小化时用户自己看得到，不必再弹 toast；
/// 没有窗口（无界面模式/单元测试）时返回 false，避免测试里拉起 PowerShell 通知。
pub fn window_background() -> bool {
    #[cfg(windows)]
    {
        if main_window().is_none() {
            return false;
        }
        !main_window_visible() || main_window_minimized()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 窗口被最小化（还在任务栏里，不是收进托盘）。
pub fn main_window_minimized() -> bool {
    #[cfg(windows)]
    if let Some(h) = main_window() {
        return unsafe { raw::IsIconic(h) != 0 };
    }
    false
}

/// 本次进程是否要求「后台启动」：自启注册表里带 --hidden 时成立。
pub fn start_hidden_requested() -> bool {
    std::env::args().any(|a| a == "--hidden" || a == "/hidden")
}

/// 任务栏图标用的是 ICON_BIG。winit 只给窗口设了小的那个，
/// Windows 就继续用 exe 的图标缓存（换图标后看起来没变）。
/// 这里直接从 exe 资源里取图标，显式设置大/小图标。
pub fn apply_window_icon() {
    #[cfg(windows)]
    unsafe {
        if let Some(hwnd) = main_window() {
            #[link(name = "user32")]
            extern "system" {
                fn LoadIconW(hinst: isize, name: *const u16) -> isize;
                fn SendMessageW(h: isize, msg: u32, wp: usize, lp: isize) -> isize;
            }
            #[link(name = "kernel32")]
            extern "system" {
                fn GetModuleHandleW(name: *const u16) -> isize;
            }
            const WM_SETICON: u32 = 0x0080;
            let hinst = GetModuleHandleW(std::ptr::null());
            let hicon = LoadIconW(hinst, 1 as *const u16);
            if hicon != 0 {
                SendMessageW(hwnd, WM_SETICON, 1, hicon); // ICON_BIG
                SendMessageW(hwnd, WM_SETICON, 0, hicon); // ICON_SMALL
            }
        }
    }
}

/// 退出清理钩子：`exit_app()` 用 TerminateProcess 结束进程，不会跑析构；
/// 托管子进程（Nginx/frpc）必须在这里主动停掉。
static EXIT_CLEANUPS: std::sync::OnceLock<std::sync::Mutex<Vec<Box<dyn Fn() + Send + Sync>>>> =
    std::sync::OnceLock::new();

pub fn register_exit_cleanup(f: impl Fn() + Send + Sync + 'static) {
    EXIT_CLEANUPS
        .get_or_init(|| std::sync::Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Box::new(f));
}

pub fn run_exit_cleanups() {
    if let Some(list) = EXIT_CLEANUPS.get() {
        for f in list.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            f();
        }
    }
}

/// 托盘「退出」：内核级结束进程。
/// 不用 std::process::exit —— 它会跑 atexit/清理，万一别的线程持有 stdout 锁就可能卡住。
pub fn exit_app() -> ! {
    run_exit_cleanups();
    hide_main_window();
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn TerminateProcess(h: isize, code: u32) -> i32;
        }
        unsafe {
            TerminateProcess(GetCurrentProcess(), 0);
        }
    }
    std::process::exit(0);
}

// ---------------------------------------------------------------- 托盘原生菜单

#[cfg(windows)]
mod menu_raw {
    #[repr(C)]
    pub struct POINT {
        pub x: i32,
        pub y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn CreatePopupMenu() -> isize;
        pub fn AppendMenuW(h: isize, flags: u32, id: usize, text: *const u16) -> i32;
        pub fn TrackPopupMenu(
            h: isize,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: isize,
            rect: *const core::ffi::c_void,
        ) -> u32;
        pub fn DestroyMenu(h: isize) -> i32;
        pub fn GetCursorPos(pt: *mut POINT) -> i32;
        pub fn PostMessageW(h: isize, msg: u32, w: usize, l: isize) -> i32;
    }
}

/// 弹原生 Win32 托盘菜单，返回：1=显示窗口，2=退出，0=取消。
pub fn tray_menu() -> u32 {
    #[cfg(windows)]
    {
        const MF_STRING: u32 = 0x0000;
        const TPM_RIGHTBUTTON: u32 = 0x0002;
        const TPM_RETURNCMD: u32 = 0x0100;

        let hwnd = main_window().unwrap_or(0);
        unsafe {
            if hwnd != 0 {
                raw::SetForegroundWindow(hwnd);
            }
            let m = menu_raw::CreatePopupMenu();
            if m == 0 {
                return 0;
            }
            let show_txt = raw::wide("显示窗口");
            let quit_txt = raw::wide("退出 HTTPcore");
            menu_raw::AppendMenuW(m, MF_STRING, 1, show_txt.as_ptr());
            menu_raw::AppendMenuW(m, MF_STRING, 2, quit_txt.as_ptr());
            let mut pt = menu_raw::POINT { x: 0, y: 0 };
            menu_raw::GetCursorPos(&mut pt);
            let cmd = menu_raw::TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            menu_raw::DestroyMenu(m);
            if hwnd != 0 {
                menu_raw::PostMessageW(hwnd, 0, 0, 0);
            }
            cmd
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

// ---------------------------------------------------------------- 单实例

pub fn acquire_single_instance() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateMutexW(attr: *const u16, initial: i32, name: *const u16) -> isize;
        }
        let name = raw::wide("HTTPcore_SingleInstance_Mutex_v1");
        let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if h != 0 && err == 183 {
            show_other_instance_window();
            return false;
        }
        true
    }
    #[cfg(not(windows))]
    {
        true
    }
}

// ---------------------------------------------------------------- 管理程序退出信号

/// 独立管理程序（httpcore-updater）用它请求正在运行的 HTTPcore 正常退出：
/// 主程序启动时创建同名自动复位事件，UI/headless 线程等到它被 Set 就按正常流程收尾退出，
/// 这样更新替换 exe 前不会留下 frpc/nginx 子进程或半写的配置。
const QUIT_EVENT_NAME: &str = "HTTPcore_Quit_Event_v1";
#[cfg(windows)]
static QUIT_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn init_quit_event() {
    #[cfg(windows)]
    {
        if QUIT_EVENT.load(Ordering::SeqCst) != 0 {
            return;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateEventW(
                attr: *const std::ffi::c_void,
                manual: i32,
                initial: i32,
                name: *const u16,
            ) -> isize;
        }
        let name = raw::wide(QUIT_EVENT_NAME);
        let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if h != 0 {
            QUIT_EVENT.store(h, Ordering::SeqCst);
        }
    }
}

/// 主程序侧：事件被管理程序触发过就消费掉（自动复位事件）。
pub fn take_external_quit() -> bool {
    #[cfg(windows)]
    {
        let h = QUIT_EVENT.load(Ordering::SeqCst);
        if h == 0 {
            return false;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        }
        unsafe { WaitForSingleObject(h, 0) == 0 }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 管理程序侧：请求正在运行的 HTTPcore 退出；没有找到事件（老版本/未运行）返回 false。
pub fn signal_quit_event() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> isize;
            fn SetEvent(h: isize) -> i32;
            fn CloseHandle(h: isize) -> i32;
        }
        const EVENT_MODIFY_STATE: u32 = 0x0002;
        let name = raw::wide(QUIT_EVENT_NAME);
        let h = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if h == 0 {
            return false;
        }
        let ok = unsafe { SetEvent(h) != 0 };
        unsafe {
            CloseHandle(h);
        }
        ok
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 阻塞等待管理程序的退出信号（自动复位事件）。被 Set 时返回 true。
pub fn wait_external_quit_blocking() -> bool {
    #[cfg(windows)]
    {
        init_quit_event();
        let h = QUIT_EVENT.load(Ordering::SeqCst);
        if h == 0 {
            return false;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        }
        unsafe {
            WaitForSingleObject(h, 0xFFFF_FFFF) == 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 无界面（headless）主程序：阻塞等管理程序的退出信号，然后走正常退出清理。
pub fn wait_external_quit_then_exit() -> ! {
    wait_external_quit_blocking();
    exit_app()
}

// ---------------------------------------------------------------- 提权 / 快捷方式

/// 用 ShellExecuteW("runas") 拉起自己的管理员副本。
///
/// 返回值只表示 UAC 是否成功启动：成功时当前进程应立刻退出；用户点了「否」
/// 会返回 `Err("已取消管理员授权")`，调用方继续以普通权限运行即可。
#[cfg(windows)]
pub fn relaunch_elevated() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("读取程序路径失败：{e}"))?;
    let dir = exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let mut params: Vec<String> = Vec::new();
    for a in std::env::args().skip(1) {
        if a == "--elevate"
            || a == "--elevate-tried"
            || a == "--no-elevate"
            || a.starts_with("--home=")
        {
            continue;
        }
        params.push(quote_arg(&a));
    }
    // ShellExecute 不继承工作目录/环境变量：便携目录必须用 --home 显式带过去。
    if let Ok(home) = std::env::var("HTTPCORE_HOME") {
        if !home.trim().is_empty() {
            params.push(quote_arg(&format!("--home={home}")));
        }
    }
    params.push("--elevate-tried".to_string());
    let params = params.join(" ");
    let op = raw::wide("runas");
    let file = raw::wide(&exe.to_string_lossy());
    let params_w = raw::wide(&params);
    let dir_w = raw::wide(&dir.to_string_lossy());
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            op: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    let r = unsafe {
        ShellExecuteW(
            0,
            op.as_ptr(),
            file.as_ptr(),
            params_w.as_ptr(),
            dir_w.as_ptr(),
            1, // SW_SHOWNORMAL
        )
    };
    if r > 32 {
        Ok(())
    } else if r == 5 {
        Err("已取消管理员授权".into())
    } else {
        Err(format!("ShellExecuteW 提权失败（code {r}）"))
    }
}

#[cfg(not(windows))]
pub fn relaunch_elevated() -> Result<(), String> {
    Err("仅 Windows 支持提权重启".into())
}

fn quote_arg(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".to_string();
    }
    if s.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
}

fn powershell(script: &str) -> Result<String, String> {
    let mut c = Command::new("powershell");
    let out = quiet(&mut c)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script,
        ])
        .output()
        .map_err(|e| format!("PowerShell 启动失败：{e}"))?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if msg.is_empty() {
            "PowerShell 执行失败".into()
        } else {
            msg
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// 在桌面创建「以管理员身份运行」快捷方式：
/// 快捷方式参数带 `--elevate`，同时写 HKCU 的 AppCompatFlags RUNASADMIN，
/// 右键属性里能看到「以管理员身份运行」勾选状态。
pub fn create_admin_shortcut() -> Result<String, String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| format!("读取程序路径失败：{e}"))?;
        let dir = exe
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let script = format!(
            "$ws = New-Object -ComObject WScript.Shell\n\
             $desktop = [Environment]::GetFolderPath('Desktop')\n\
             $lnkPath = Join-Path $desktop 'HTTPcore.lnk'\n\
             $lnk = $ws.CreateShortcut($lnkPath)\n\
             $lnk.TargetPath = '{exe}'\n\
             $lnk.WorkingDirectory = '{dir}'\n\
             $lnk.Arguments = '--elevate'\n\
             $lnk.IconLocation = '{exe},0'\n\
             $lnk.Description = 'HTTPcore（以管理员身份运行）'\n\
             $lnk.Save()\n\
             $key = 'HKCU:\\Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers'\n\
             New-Item -Path $key -Force | Out-Null\n\
             New-ItemProperty -Path $key -Name '{exe}' -Value '~ RUNASADMIN' -PropertyType String -Force | Out-Null\n\
             Write-Output ('OK|' + $lnkPath)",
            exe = ps_quote(&exe.to_string_lossy()),
            dir = ps_quote(&dir.to_string_lossy()),
        );
        let out = powershell(&script)?;
        for line in out.lines() {
            if let Some(p) = line.trim().strip_prefix("OK|") {
                return Ok(p.to_string());
            }
        }
        Err("快捷方式已创建，但没有拿到路径".into())
    }
    #[cfg(not(windows))]
    {
        Err("仅 Windows 支持创建快捷方式".into())
    }
}

/// 注册「登录时以最高权限运行」的计划任务。
///
/// 这是开机自启 + 管理员权限的正解：Run 注册表项在 UAC 下拉起管理员 exe 会弹窗
/// （或直接被拦），计划任务用 `RunLevel Highest` 在登录时静默以管理员运行。
pub fn register_autostart_task(hidden: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| format!("读取程序路径失败：{e}"))?;
        let dir = exe
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let arg = if hidden { "--hidden" } else { "" };
        let script = format!(
            "$user = \"$env:USERDOMAIN\\$env:USERNAME\"\n\
             $action = New-ScheduledTaskAction -Execute '{exe}' -Argument '{arg}' -WorkingDirectory '{dir}'\n\
             $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user\n\
             $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest\n\
             $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -StartWhenAvailable -ExecutionTimeLimit ([TimeSpan]::Zero)\n\
             Register-ScheduledTask -TaskName 'HTTPcore' -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null\n\
             Write-Output 'OK'",
            exe = ps_quote(&exe.to_string_lossy()),
            arg = arg,
            dir = ps_quote(&dir.to_string_lossy()),
        );
        let out = powershell(&script)?;
        if out.contains("OK") {
            AUTOSTART_TASK_ACTIVE.store(true, Ordering::SeqCst);
            Ok(())
        } else {
            Err("Register-ScheduledTask 未返回成功".into())
        }
    }
    #[cfg(not(windows))]
    {
        let _ = hidden;
        Err("仅 Windows 支持计划任务".into())
    }
}

pub fn unregister_autostart_task() {
    let script = "Unregister-ScheduledTask -TaskName 'HTTPcore' -Confirm:$false -ErrorAction SilentlyContinue; Write-Output 'OK'";
    let _ = powershell(script);
    AUTOSTART_TASK_ACTIVE.store(false, Ordering::SeqCst);
}

/// 缓存值：本进程最近一次注册/删除计划任务的结果，UI 可以每帧读。
pub fn autostart_task_cached() -> bool {
    AUTOSTART_TASK_ACTIVE.load(Ordering::SeqCst)
}

pub fn autostart_task_registered() -> bool {
    let script = "if (Get-ScheduledTask -TaskName 'HTTPcore' -ErrorAction SilentlyContinue) { 'YES' }";
    powershell(script).map(|s| s.contains("YES")).unwrap_or(false)
}

// ---------------------------------------------------------------- 开机自启

fn run_key_value() -> Option<String> {
    let mut c = Command::new("reg");
    c.args(["query", RUN_KEY, "/v", VALUE]);
    match quiet(&mut c).output() {
        Ok(o) if o.status.success() => Some(String::from_utf8_lossy(&o.stdout).to_string()),
        _ => None,
    }
}

fn run_key_set(enable: bool, hidden: bool) -> bool {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    // 后台启动：注册表命令行带 --hidden，登录后直接收进托盘，不闪窗口
    let quoted = if hidden {
        format!("\"{}\" --hidden", exe.display())
    } else {
        format!("\"{}\"", exe.display())
    };
    let mut c = Command::new("reg");
    if enable {
        c.args(["add", RUN_KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &quoted, "/f"]);
    } else {
        c.args(["delete", RUN_KEY, "/v", VALUE, "/f"]);
    }
    matches!(quiet(&mut c).output(), Ok(o) if o.status.success())
}

pub fn set_autostart(enable: bool, hidden: bool) -> bool {
    if enable {
        // 已提权：优先计划任务（登录即管理员，不弹 UAC），并清掉旧的 Run 项。
        if is_elevated() {
            if register_autostart_task(hidden).is_ok() {
                let _ = run_key_set(false, hidden);
                return true;
            }
            // 任务注册失败：清掉可能残留的旧任务，避免登录时旧路径还拉起一份。
            unregister_autostart_task();
        }
        // 未提权或任务注册失败：退回 Run 项。登录时会由程序自身尝试提权
        // （可能弹一次 UAC，界面里会说明）。
        run_key_set(true, hidden)
    } else {
        unregister_autostart_task();
        run_key_set(false, hidden)
    }
}

pub fn autostart_registered() -> bool {
    run_key_value().is_some() || autostart_task_registered()
}

// ---------------------------------------------------------------- 系统回收站

/// 磁盘根路径（`C:\dir\a.txt` -> `C:\`）；用于查询该卷的回收站状态。
#[cfg(windows)]
fn volume_root(p: &std::path::Path) -> Option<String> {
    use std::path::Component;
    let mut c = p.components();
    match c.next()? {
        Component::Prefix(pre) => {
            let mut s = pre.as_os_str().to_string_lossy().to_string();
            if !s.ends_with('\\') {
                s.push('\\');
            }
            Some(s)
        }
        _ => None,
    }
}

/// 该卷是否有可用的回收站。查询失败（网络盘、U 盘、回收站被策略关闭）就返回 false，
/// 调用方改用共享目录内的 `.httpcore-trash`，避免 SHFileOperation 直接永久删除。
#[cfg(windows)]
fn recycle_bin_ready(p: &std::path::Path) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

    let Some(root) = volume_root(p) else { return false };
    // GetDriveTypeW: 3 = DRIVE_FIXED。只有固定磁盘才有稳定的回收站。
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let w: Vec<u16> = OsStr::new(&root).encode_wide().chain(std::iter::once(0)).collect();
    let ty = unsafe { GetDriveTypeW(w.as_ptr()) };
    if ty != 3 {
        return false;
    }
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let hr = unsafe { SHQueryRecycleBinW(windows::core::PCWSTR(w.as_ptr()), &mut info) };
    hr.is_ok()
}

/// 把一组文件/文件夹移入 **Windows 系统回收站**（资源管理器里能「还原」）。
///
/// 返回 Err 表示系统回收站不可用（网络盘、U 盘、被占用、权限不足等），
/// 调用方应当回退到共享目录内的 `.httpcore-trash`，绝不能静默当成已删除。
#[cfg(windows)]
pub fn move_to_recycle_bin(paths: &[std::path::PathBuf]) -> std::io::Result<()> {
    use windows::Win32::Foundation::{BOOL, HWND};
    use windows::Win32::UI::Shell::{
        SHFileOperationW, SHFILEOPSTRUCTW, FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
        FOF_NOERRORUI, FOF_SILENT,
    };
    use windows::core::PCWSTR;

    if paths.is_empty() {
        return Ok(());
    }
    // Shell API：必须是绝对路径、不能带 \\?\ 前缀（会以 DE_INVALIDFILES 失败），
    // 且受 MAX_PATH 限制。任何一条不满足都直接走内部回收站，不冒险。
    let mut abs: Vec<std::path::PathBuf> = Vec::with_capacity(paths.len());
    for p in paths {
        if p.as_os_str().is_empty() {
            return Err(std::io::Error::other("空路径"));
        }
        let mut p = p.clone();
        if let Some(stripped) = p.to_string_lossy().strip_prefix(r"\\?\") {
            p = std::path::PathBuf::from(stripped);
        }
        let p = std::path::absolute(&p).unwrap_or(p);
        if p.as_os_str().len() > 259 {
            return Err(std::io::Error::other("路径超过 MAX_PATH（260），系统回收站不支持"));
        }
        if !recycle_bin_ready(&p) {
            return Err(std::io::Error::other("该磁盘没有可用的系统回收站"));
        }
        abs.push(p);
    }
    // SHFileOperation 要求双 NUL 结尾：每个路径一个 NUL，末尾再补一个。
    let mut wide: Vec<u16> = Vec::new();
    for p in &abs {
        use std::os::windows::ffi::OsStrExt;
        wide.extend(p.as_os_str().encode_wide());
        wide.push(0);
    }
    wide.push(0);

    let mut op = SHFILEOPSTRUCTW {
        // hwnd 传 0：不挂到 UI 消息循环，静默模式下不需要消息泵。
        hwnd: HWND(0),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        pTo: PCWSTR::null(), // FO_DELETE 必须为 NULL
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0) as u16,
        fAnyOperationsAborted: BOOL(0),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if op.fAnyOperationsAborted.as_bool() {
        return Err(std::io::Error::other("系统回收站操作被中止（文件被占用或权限不足）"));
    }
    if rc != 0 {
        return Err(std::io::Error::other(format!("系统回收站返回 {rc}")));
    }
    // 操作报告成功但文件还在（杀毒软件拦截/假成功），交给调用方回退内部回收站。
    if abs.iter().any(|p| p.exists()) {
        return Err(std::io::Error::other("文件仍在原位置，系统回收站未真正接收"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn move_to_recycle_bin(_paths: &[std::path::PathBuf]) -> std::io::Result<()> {
    Err(std::io::Error::other("当前系统没有 Windows 回收站"))
}

// ---------------------------------------------------------------- 系统通知

pub fn ensure_aumid() {
    // 进程 AUMID 必须和注册表里的键一致，任务栏分组 / 通知才会用我们的图标与名字。
    set_app_user_model_id(AUMID);
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let key = format!(r"HKCU\Software\Classes\AppUserModelId\{AUMID}");
    let mut c = Command::new("reg");
    c.args(["add", &key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "HTTPcore", "/f"]);
    let _ = quiet(&mut c).output();
    let mut c = Command::new("reg");
    c.args(["add", &key, "/v", "IconUri", "/t", "REG_SZ", "/d", &exe, "/f"]);
    let _ = quiet(&mut c).output();
}

#[cfg(windows)]
fn set_app_user_model_id(id: &str) {
    #[link(name = "shell32")]
    extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(appid: *const u16) -> i32;
    }
    let w = raw::wide(id);
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w.as_ptr());
    }
}

#[cfg(not(windows))]
fn set_app_user_model_id(_id: &str) {}

pub fn notify(title: &str, body: &str, open_path: Option<String>) {
    // 不再「一个通知一个线程一个 PowerShell 进程」：
    // 统一塞进单线程队列，队列里积压的多条只留最新一条（同 AUMID 的 Toast 本来也会互相覆盖），
    // 每次弹窗之间留 700ms。批量接收几百个文件时进程数从几百降到个位数。
    let item = Toast {
        title: title.to_string(),
        body: body.to_string(),
        path: open_path.unwrap_or_default(),
    };
    let _ = toast_queue().send(item);
}

struct Toast {
    title: String,
    body: String,
    path: String,
}

fn toast_queue() -> &'static std::sync::mpsc::Sender<Toast> {
    use std::sync::{mpsc, OnceLock};
    static TX: OnceLock<mpsc::Sender<Toast>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Toast>();
        std::thread::spawn(move || {
            while let Ok(mut t) = rx.recv() {
                while let Ok(next) = rx.try_recv() {
                    t = next;
                }
                show_toast(&t);
                std::thread::sleep(std::time::Duration::from_millis(700));
            }
        });
        tx
    })
}

fn show_toast(t: &Toast) {
    let file_uri = if t.path.is_empty() {
        String::new()
    } else {
        let p = t.path.replace('\\', "/");
        format!("file:///{}", p.trim_start_matches('/'))
    };
    let xml_title = xml_escape(&t.title);
    let xml_body = xml_escape(&t.body);
    let actions = if file_uri.is_empty() {
        String::new()
    } else {
        format!(
            "<actions><action content=\"打开文件\" activationType=\"protocol\" arguments=\"{}\"/></actions>",
            xml_escape(&file_uri)
        )
    };
    let xml = format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{xml_title}</text><text>{xml_body}</text></binding></visual>{actions}</toast>"
    );
    let script = format!(
        r#"
$ErrorActionPreference = 'Stop'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom, ContentType = WindowsRuntime] | Out-Null
$x = New-Object Windows.Data.Xml.Dom.XmlDocument
$x.LoadXml(@'
{xml}
'@)
$t = New-Object Windows.UI.Notifications.ToastNotification $x
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{AUMID}').Show($t)
"#
    );
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script]);
    let _ = quiet(&mut c).output();
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

// ---------------------------------------------------------------- 其他

/// 后台线程打开资源管理器；全局 2 秒限流，避免任何逻辑回路刷出一堆窗口。
pub fn open_path(p: impl Into<String>) {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    let lock = LAST.get_or_init(|| Mutex::new(None));
    {
        let mut g = lock.lock().unwrap();
        if let Some(t) = *g {
            if t.elapsed() < Duration::from_secs(2) {
                return;
            }
        }
        *g = Some(Instant::now());
    }
    let p = p.into();
    std::thread::spawn(move || {
        let _ = open::that(p);
    });
}

/// 打开资源管理器并选中该文件/文件夹（右键「打开文件所在位置」）。
pub fn reveal_in_explorer(p: &str) {
    let p = p.to_string();
    std::thread::spawn(move || {
        let mut c = Command::new("explorer.exe");
        // explorer 自己解析整条命令行，不按标准 argv 规则来：
        // 走 Command::arg 的话 Rust 会把内层引号转义成 \"，explorer 认不出来，
        // 于是退回打开「此电脑」/「文档」（用户实测的「跳不过去，只开了此电脑」）。
        // raw_arg 是按原样拼进命令行的，正好给 explorer 用它自己的 /select,"路径" 语法。
        c.raw_arg(format!("/select,\"{p}\""));
        let _ = quiet(&mut c).spawn();
    });
}

pub fn fix_console_encoding() {
    let mut c = Command::new("cmd");
    c.args(["/c", "chcp", "65001"]);
    let _ = quiet(&mut c).output();
}

#[cfg(test)]
mod quit_event_tests {
    #[test]
    fn external_quit_event_is_signaled_and_auto_resets() {
        super::init_quit_event();
        assert!(!super::take_external_quit());
        assert!(super::signal_quit_event());
        assert!(super::take_external_quit());
        // 自动复位事件：消费一次后恢复未触发状态
        assert!(!super::take_external_quit());
    }
}
