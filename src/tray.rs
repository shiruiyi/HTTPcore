use anyhow::Result;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

pub struct TrayState {
    tray: TrayIcon,
}

pub fn build(name: &str) -> Result<TrayState> {
    let tray = TrayIconBuilder::new()
        .with_tooltip(format!("{name} · HTTPcore（右键菜单）"))
        .with_icon(make_icon())
        .build()?;
    install_handler();
    Ok(TrayState { tray })
}

/// 退出前把托盘图标摘掉，避免任务栏留下"幽灵图标"。
pub fn hide(state: &TrayState) {
    let _ = state.tray.set_visible(false);
}

/// 托盘点击回调跑在 winit 的消息线程上（拥有前台权限），
/// 这样 TrackPopupMenu 才能正常显示、并在菜单外点击时正确关闭。
fn install_handler() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        TrayIconEvent::set_event_handler(Some(|ev: TrayIconEvent| match ev {
            TrayIconEvent::Click {
                button: MouseButton::Right,
                button_state: MouseButtonState::Up,
                ..
            } => match crate::win::tray_menu() {
                1 => crate::win::show_main_window(),
                2 => {
                    // frpc 是独立子进程，父进程被 TerminateProcess 不会带走它。
                    crate::tunnel::kill_global_frp();
                    crate::win::exit_app()
                }
                _ => {}
            },
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => crate::win::show_main_window(),
            _ => {}
        }));
    });
}

fn make_icon() -> Icon {
    if let Some((rgba, w, h)) = crate::icon::rgba(32) {
        if let Ok(i) = Icon::from_rgba(rgba, w, h) {
            return i;
        }
    }
    fallback_icon()
}

fn fallback_icon() -> Icon {
    let (w, h) = (32u32, 32u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let edge = x < 2 || y < 2 || x > w - 3 || y > h - 3;
            let cx = w as i32 / 2;
            let cy = h as i32 / 2;
            let dx = x as i32 - cx;
            let dy = y as i32 - cy;
            let inside = dx.abs() + dy.abs() < 13;
            let line = (10..22).contains(&x)
                && (10..22).contains(&y)
                && ((12..=14).contains(&y) || (17..=19).contains(&y));
            let (r, g, b, a) = if edge {
                (18, 20, 24, 255)
            } else if line {
                (255, 255, 255, 255)
            } else if inside {
                (79, 138, 91, 255)
            } else {
                (27, 30, 36, 255)
            };
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = a;
        }
    }
    Icon::from_rgba(rgba, w, h).expect("tray icon")
}
