use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon-debug.rc");
    println!("cargo:rerun-if-changed=assets/icon-release.rc");
    println!("cargo:rerun-if-changed=assets/app-asinvoker.manifest");
    println!("cargo:rerun-if-changed=assets/app-admin.manifest");
    println!("cargo:rerun-if-env-changed=PATH");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=CC");

    // unrar_sys 的 build.rs 会 `cargo:rustc-link-lib=powrprof`，但 rust-lld 只搜索
    // rust 自带的 self-contained 目录，里面没有 libpowrprof.a。
    //
    // 注意不能把 MinGW 的整个 lib 目录加进搜索路径：那里还有 MinGW 版的
    // libmsvcrt.a / libmingwex.a，会把 rust 静态 CRT 和 MinGW CRT 混在一起，
    // 进程启动时 atexit/onexit 互相递归直接栈溢出。这里只把 powrprof 这一个
    // 库复制到独立目录，再把那个干净目录加进搜索路径。
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let gcc = std::env::var("CC").unwrap_or_else(|_| "gcc".to_string());
        if let Ok(out) = Command::new(&gcc)
            .args(["-print-file-name=libpowrprof.a"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if s != "libpowrprof.a" {
                    if let (Some(dir), Ok(out_dir)) = (std::path::Path::new(&s).parent(), std::env::var("OUT_DIR")) {
                        let clean = std::path::Path::new(&out_dir).join("powrprof");
                        let _ = std::fs::create_dir_all(&clean);
                        let dst = clean.join("libpowrprof.a");
                        if !dst.exists() {
                            let _ = std::fs::copy(dir.join("libpowrprof.a"), &dst);
                        }
                        println!("cargo:rustc-link-search=native={}", clean.display());
                    }
                } else {
                    println!("cargo:warning=找不到 libpowrprof.a（RAR 模块可能链接失败）");
                }
            }
        }
    }

    #[cfg(windows)]
    {
        // 直接用 MinGW 的 windres 编出 COFF 资源对象，再交给链接器：
        // 比 winres 可靠（我们用的是 rust-lld + gnu target）。
        let Ok(out) = std::env::var("OUT_DIR") else { return };
        let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") else { return };
        let obj = format!("{out}\\\\resource.o");
        // 发布版和调试版都保持 asInvoker：提权由运行时 ShellExecuteW("runas") 负责。
        // 这样 --no-elevate / headless / 自动化测试既不会被清单强制 UAC，也保留自提权链路。
        let rc_name = "icon-release.rc";
        let rc = format!("{manifest}\\\\assets\\\\{rc_name}");
        let inc = format!("{manifest}\\\\assets");
        let windres = std::env::var("WINDRES").unwrap_or_else(|_| "windres".to_string());
        let ok = Command::new(&windres)
            .args(["-I", &inc, "-i", &rc, "-o", &obj, "-O", "coff"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            println!("cargo:rustc-link-arg={obj}");
        } else {
            println!("cargo:warning=windres 不可用，exe 将没有自定义图标（可用 WINDRES 指定路径）");
        }
    }
}
