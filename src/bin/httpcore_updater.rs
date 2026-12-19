//! HTTPcore 更新子进程（无界面、无窗口）：由主程序按需拉起。
//!
//! 职责：
//! - `--check --mirror <镜像>`：向 GitHub Releases 检查新版本，stdout 输出一行 JSON（CheckReply）。
//! - `--install --url <地址> --digest <sha256> --target <主程序exe> --pid <主程序pid>
//!    [--home <运行目录>] [--hidden]`：
//!   1) 下载并校验更新包（失败直接退出，不打扰仍在运行的主程序）；
//!   2) 通知主程序退出并等它结束；
//!   3) 备份旧 exe（`.old`）→ 替换 → 按原运行目录/后台启动参数重新拉起；
//!   4) 失败时尽量恢复旧主程序并写 `data/update-error.txt`，下次启动由主程序提示。
//!
//! 更新配置（镜像、自动检查开关、上次检查时间等）完全由主程序管理并经参数传入；
//! 本程序不维护自己的配置，也没有任何界面。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../update.rs"]
mod update;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn emit<T: serde::Serialize>(v: &T) {
    let s = serde_json::to_string(v).unwrap_or_else(|_| "{\"ok\":false,\"error\":\"序列化失败\"}".into());
    let _ = writeln!(std::io::stdout(), "{s}");
    let _ = std::io::stdout().flush();
}

fn out_err(e: impl Into<String>) -> update::OpReply {
    update::OpReply { ok: false, message: String::new(), error: e.into() }
}

fn out_ok(m: impl Into<String>) -> update::OpReply {
    update::OpReply { ok: true, message: m.into(), error: String::new() }
}

// ---------------------------------------------------------------- Win32（退出事件 / 进程）

#[cfg(windows)]
mod raw {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    pub fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> isize;
        pub fn SetEvent(h: isize) -> i32;
        pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        pub fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        pub fn TerminateProcess(h: isize, code: u32) -> i32;
        pub fn CloseHandle(h: isize) -> i32;
    }
}

const QUIT_EVENT_NAME: &str = "HTTPcore_Quit_Event_v1";

fn signal_quit_event() -> bool {
    #[cfg(windows)]
    unsafe {
        let name = raw::wide(QUIT_EVENT_NAME);
        let h = raw::OpenEventW(0x0002 /* EVENT_MODIFY_STATE */, 0, name.as_ptr());
        if h == 0 {
            return false;
        }
        let ok = raw::SetEvent(h) != 0;
        raw::CloseHandle(h);
        ok
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn wait_pid(pid: u32, timeout_ms: u32) -> bool {
    #[cfg(windows)]
    unsafe {
        const SYNCHRONIZE: u32 = 0x0010_0000;
        const WAIT_OBJECT_0: u32 = 0;
        let h = raw::OpenProcess(SYNCHRONIZE, 0, pid);
        if h == 0 {
            // 打不开要么已经退出，要么权限不足；再看一眼能否结束（下面 Terminate 会报错）。
            return false;
        }
        let r = raw::WaitForSingleObject(h, timeout_ms);
        raw::CloseHandle(h);
        r == WAIT_OBJECT_0
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, timeout_ms);
        true
    }
}

fn terminate_pid(pid: u32) -> bool {
    #[cfg(windows)]
    unsafe {
        let h = raw::OpenProcess(0x0001 /* PROCESS_TERMINATE */, 0, pid);
        if h == 0 {
            return false;
        }
        let ok = raw::TerminateProcess(h, 1) != 0;
        raw::CloseHandle(h);
        ok
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        false
    }
}

fn stop_main(pid: u32, target: &Path) {
    if pid == 0 {
        return;
    }
    // 先发正常退出信号（主程序会停 frpc/nginx 再退出）。
    signal_quit_event();
    if wait_pid(pid, 8000) {
        return;
    }
    // 主程序可能被旧版本/卡住：再发一次，然后兜底结束它。
    signal_quit_event();
    if wait_pid(pid, 2000) {
        return;
    }
    let _ = terminate_pid(pid);
    let _ = wait_pid(pid, 2000);
    // 万一传进来的 pid 不是主程序（比如用户手动折腾）：再按 exe 路径等待文件锁释放。
    let mut waited = 0;
    while waited < 20 {
        if can_rename(target) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        waited += 1;
    }
}

fn can_rename(p: &Path) -> bool {
    if !p.exists() {
        return true;
    }
    let mut probe_os = p.as_os_str().to_os_string();
    probe_os.push(".locktest");
    let probe = PathBuf::from(probe_os);
    match std::fs::rename(p, &probe) {
        Ok(()) => {
            let _ = std::fs::rename(&probe, p);
            true
        }
        Err(_) => false,
    }
}

fn spawn_main(target: &Path, home: &str, hidden: bool) -> Result<(), String> {
    let mut cmd = Command::new(target);
    if let Some(dir) = target.parent() {
        cmd.current_dir(dir);
    }
    if !home.trim().is_empty() {
        cmd.arg(format!("--home={}", home.trim()));
    }
    if hidden {
        cmd.arg("--hidden");
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("启动主程序失败：{e}"))
}

fn write_error_file(target: &Path, msg: &str) {
    let data_dir = target
        .parent()
        .map(|p| p.join("data"))
        .unwrap_or_else(|| PathBuf::from("data"));
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::write(data_dir.join("update-error.txt"), msg);
}

fn do_install(
    url: &str,
    digest: &str,
    target: &Path,
    pid: u32,
    home: &str,
    hidden: bool,
    restart: bool,
) -> i32 {
    if url.trim().is_empty() || target.as_os_str().is_empty() {
        emit(&out_err("缺少下载地址或主程序路径"));
        return 1;
    }
    // 清掉上次失败遗留的提示文件
    let data_dir = target
        .parent()
        .map(|p| p.join("data"))
        .unwrap_or_else(|| PathBuf::from("data"));
    let _ = std::fs::remove_file(data_dir.join("update-error.txt"));

    let mut new_os = target.as_os_str().to_os_string();
    new_os.push(".new");
    let new_path = PathBuf::from(new_os);
    if let Err(e) = update::download_file(url, &new_path, digest) {
        emit(&out_err(e));
        return 1;
    }
    // 下载成功：先告诉主程序「包已就绪」，主程序随后会被退出事件收走。
    emit(&out_ok("更新包已下载并校验通过，正在退出主程序并替换"));
    stop_main(pid, target);

    let mut old_os = target.as_os_str().to_os_string();
    old_os.push(".old");
    let old_path = PathBuf::from(old_os);
    if old_path.exists() {
        let _ = std::fs::remove_file(&old_path);
    }
    let had_old = target.exists();
    if had_old {
        if let Err(e) = std::fs::rename(target, &old_path) {
            let msg = format!("备份旧主程序失败（文件仍被占用？）：{e}");
            let _ = std::fs::remove_file(&new_path);
            write_error_file(target, &msg);
            emit(&out_err(msg));
            return 1;
        }
    }
    if let Err(e) = std::fs::rename(&new_path, target) {
        if had_old && old_path.exists() {
            let _ = std::fs::rename(&old_path, target);
        }
        let _ = std::fs::remove_file(&new_path);
        let msg = format!("替换主程序失败：{e}");
        write_error_file(target, &msg);
        emit(&out_err(msg));
        return 1;
    }

    if restart {
        if let Err(e) = spawn_main(target, home, hidden) {
            // 新程序起不来：回滚到旧版本并重新拉起，别把用户晾在半空。
            let mut restored = false;
            if had_old && old_path.exists() {
                let _ = std::fs::remove_file(target);
                restored = std::fs::rename(&old_path, target).is_ok();
            }
            let _ = spawn_main(target, home, hidden);
            let msg = format!("{e}{}", if restored { "；已回滚到旧版本并重新启动" } else { "" });
            write_error_file(target, &msg);
            emit(&out_err(msg));
            return 1;
        }
    }
    emit(&out_ok("更新完成并已重启 HTTPcore"));
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = "";
    let mut mirror = String::new();
    let mut url = String::new();
    let mut digest = String::new();
    let mut target = String::new();
    let mut pid: u32 = 0;
    let mut home = String::new();
    let mut hidden = false;
    let mut restart = true;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--check" {
            mode = "check";
            i += 1;
            continue;
        }
        if a == "--install" {
            mode = "install";
            i += 1;
            continue;
        }
        if a == "--hidden" {
            hidden = true;
            i += 1;
            continue;
        }
        if a == "--no-restart" {
            restart = false;
            i += 1;
            continue;
        }
        if let Some(v) = a.strip_prefix("--home=") {
            home = v.to_string();
            i += 1;
            continue;
        }
        if let Some(v) = a.strip_prefix("--mirror=") {
            mirror = v.to_string();
            i += 1;
            continue;
        }
        if let Some(v) = a.strip_prefix("--url=") {
            url = v.to_string();
            i += 1;
            continue;
        }
        if let Some(v) = a.strip_prefix("--digest=") {
            digest = v.to_string();
            i += 1;
            continue;
        }
        if let Some(v) = a.strip_prefix("--target=") {
            target = v.to_string();
            i += 1;
            continue;
        }
        if let Some(v) = a.strip_prefix("--pid=") {
            pid = v.trim().parse().unwrap_or(0);
            i += 1;
            continue;
        }
        if a == "--mirror" || a == "--url" || a == "--digest" || a == "--target" || a == "--pid" || a == "--home" {
            let v = args.get(i + 1).cloned().unwrap_or_default();
            match a.as_str() {
                "--mirror" => mirror = v,
                "--url" => url = v,
                "--digest" => digest = v,
                "--target" => target = v,
                "--home" => home = v,
                "--pid" => pid = v.trim().parse().unwrap_or(0),
                _ => {}
            }
            i += 2;
            continue;
        }
        i += 1;
    }

    match mode {
        "check" => {
            let reply = match update::check(mirror.trim()) {
                Ok(data) => update::CheckReply { ok: true, data: Some(data), error: String::new() },
                Err(e) => update::CheckReply { ok: false, data: None, error: e },
            };
            emit(&reply);
        }
        "install" => {
            let code = do_install(
                url.trim(),
                digest.trim(),
                Path::new(target.trim()),
                pid,
                home.trim(),
                hidden,
                restart,
            );
            std::process::exit(code);
        }
        _ => {
            emit(&out_err("用法：httpcore-updater --check --mirror <镜像> | --install --url ... --target ... --pid ..."));
            std::process::exit(2);
        }
    }
}