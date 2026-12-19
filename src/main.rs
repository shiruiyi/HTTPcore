#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod acme;
mod archive;
mod audio;
mod certs;
mod config;
mod db;
mod ddns;
mod discovery;
mod fsops;
mod exposure;
mod firewall;
mod icon;
mod icons;
mod ipv6;
mod logging;
mod net;
mod nginx;
mod preview;
mod gate;
mod guides;
mod peer;
mod push;

mod remote;
mod secret;
mod state;
mod terms;
mod tls;
mod tray;
mod tunnel;
mod ui;
mod update;
mod venc;
mod video;
mod watch;
mod win;

use std::sync::Arc;

fn main() -> anyhow::Result<()> {
    // 提权副本拿不到父进程的环境变量（ShellExecuteW 的行为），
    // 便携目录用 --home= 显式带过来，必须赶在所有 config::app_dir() 调用之前。
    for arg in std::env::args().skip(1) {
        if let Some(p) = arg.strip_prefix("--home=") {
            if !p.trim().is_empty() {
                std::env::set_var("HTTPCORE_HOME", p);
            }
        }
    }
    // v1.27 的发布版清单本想直接 requireAdministrator，但 windres 缺失时清单根本没链进 exe：
    // 实际双击还是普通权限，防火墙规则时而写不进去。这里改成运行时显式提权：
    // - 发布版：非管理员启动就 ShellExecuteW("runas") 拉起自己（带 --elevate-tried 防循环），
    //   用户取消 UAC 就继续以普通权限运行，界面顶部会给出提示和重试按钮；
    // - 调试/测试：默认不提权（cargo test / e2e 不能被 UAC 挡住），只有显式 --elevate 才试。
    // - 开机自启改由「计划任务 + 最高权限」拉起，登录时不会弹 UAC。
    let args: Vec<String> = std::env::args().skip(1).collect();
    if should_elevate(&args) && !win::is_elevated() {
        match win::relaunch_elevated() {
            Ok(()) => return Ok(()),
            Err(e) => eprintln!("[HTTPcore] 提权失败，继续以普通权限运行: {e}"),
        }
    }
    // 单实例：已有实例时把它叫到前台并退出本进程。
    // HTTPCORE_ALLOW_MULTI=1 只给自动化测试用：允许并行起一个不同端口的服务端。
    if !allow_multi_instance() && !win::acquire_single_instance() {
        return Ok(());
    }
    // 更新子进程（无界面）更新前会触发这个事件，让本进程走正常退出清理。
    win::init_quit_event();
    if cfg!(debug_assertions) {
        win::fix_console_encoding();
    }
    // 运行日志：文件（data/logs）+ 控制台双写，并自动记录 panic。
    // 初始化失败也继续启动，只是没有落盘日志，不影响文件传输主流程。
    if let Err(e) = logging::init() {
        eprintln!("[HTTPcore] 日志初始化失败: {e:#}");
    }

    let mut cfg = config::Config::load_or_create()?;
    // 自启注册表每次都按当前 exe 路径和前台/后台模式刷新一遍：
    // 用户改了「后台启动」后不需要手动取消/重开自启，也不会因为程序挪目录而失效。
    let autostart_ok = if no_autostart_management() {
        true
    } else if cfg.autostart {
        win::set_autostart(true, cfg.autostart_hidden)
    } else {
        // 配置里关了自启也要把旧启动项删掉：以前只写不删，安装器/旧版本留下的
        // Run 项会在用户以为「已关闭」时继续开机拉起（还可能因为没有 --hidden 变成前台启动）。
        if win::autostart_registered() {
            win::set_autostart(false, false);
        }
        true
    };
    // 注册 Toast 的 AUMID，否则桌面应用的通知会被系统静默丢弃
    win::ensure_aumid();
    // 先加密好 data/tls 下遗留的明文 PEM（老版本写的、用户手工放进来的），
    // 再准备证书：二维码/概览页要立刻显示指纹；证书生成失败就不启动服务，
    // 绝不回退到明文 HTTP。
    tls::init_crypto();
    let sealed = secret::seal_pem_tree(&tls::tls_dir());
    if sealed > 0 {
        eprintln!("[HTTPcore] 已把 {sealed} 个明文证书/私钥文件加密保存");
    }
    let st = Arc::new(state::AppState::new(cfg.clone())?);
    // 上次更新子进程失败留下的提示（替换/重启失败等），下次启动时提示一次后删除。
    {
        let err_path = config::data_dir().join("update-error.txt");
        if let Ok(msg) = std::fs::read_to_string(&err_path) {
            let msg = msg.trim().to_string();
            if !msg.is_empty() {
                st.log(format!("上次更新失败：{msg}"));
                st.add_notice("上次更新失败", &msg, None);
            }
            let _ = std::fs::remove_file(&err_path);
        }
    }
    // 更新子进程（无界面）更新/重启前发退出信号：后台线程立刻走正常收尾，
    // 不依赖 UI 重绘频率（窗口收进托盘时也能马上退出）。
    {
        let st_quit = st.clone();
        std::thread::Builder::new()
            .name("httpcore-quit-wait".into())
            .spawn(move || {
                if win::wait_external_quit_blocking() {
                    st_quit.log("收到管理程序退出请求，HTTPcore 正在退出");
                    tunnel::kill_global_frp();
                    win::exit_app();
                }
            })
            .ok();
    }
    let tls_identity = match certs::sync_initial(&st) {
        Ok(id) => id,
        Err(e) => {
            eprintln!("[HTTPcore] TLS 初始化失败，服务不会启动: {e:#}");
            st.log(format!("TLS 初始化失败，HTTPS 服务未启动: {e:#}"));
            if !headless() {
                // 让用户能看到错误原因；无界面模式下直接退出。
                ui::run(st, win::start_hidden_requested())?;
            }
            return Err(e);
        }
    };
    certs::spawn(st.clone());
    let cs = certs::state();
    st.log(format!(
        "TLS 已启用（主证书 {}，指纹 {}；frp 连接证书 {} 张，各自独立）",
        match cs.ddns.actual.as_str() {
            "acme" => "自动证书 Let's Encrypt",
            "import" => "手工导入证书",
            _ => "自签证书",
        },
        tls_identity.fingerprint,
        cs.frp.len()
    ));
    // 正在用的自动证书可能被外部替换（手工拷贝/回滚）：以文件里的 notAfter 为准，
    // 免得 UI 显示一个和真实证书不一致的到期日，续期判断也跟着错。
    if cfg.cert.mode == "acme" {
        if let Some(ms) = secret::read_sealed(&tls::acme_cert_path())
            .ok()
            .and_then(|pem| tls::cert_not_after_ms(&pem))
        {
            if (cfg.cert.acme_expire_ms - ms).abs() > 1000 {
                cfg.cert.acme_expire_ms = ms;
                let _ = cfg.save();
                st.set_cfg(cfg.clone());
            }
        }
    }
    // 自动证书没就绪（还没签发 / 过期 / 加载失败）时仍在用自签：明确说清楚，
    // 免得用户看到浏览器报错以为程序坏了。后台线程会自动申请并热加载。
    if cfg.cert.mode == "acme" && cs.ddns.actual != "acme" {
        st.log(format!("自动证书尚未就绪：{}", cs.ddns.note));
    }
    acme::spawn_renewer(st.clone());
    st.log(format!("HTTPcore v{} 启动", env!("CARGO_PKG_VERSION")));
    {
        let c = st.cfg();
        st.log(format!(
            "运行环境: {} {} · 模式: {} · 端口 {}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            if headless() { "无界面" } else { "图形界面" },
            c.port
        ));
        st.log(format!(
            "运行目录: {} · 数据目录: {}",
            config::app_dir().display(),
            config::data_dir().display()
        ));
        st.log(format!(
            "日志目录: {}（保留 14 天，设置页可导出）",
            logging::log_dir().display()
        ));
        st.log(format!("共享目录: {}", c.share_root));
    }
    if !autostart_ok {
        st.log("开机自启注册失败（可能被安全软件拦截）");
    }

    let st2 = st.clone();
    std::thread::spawn(move || {
        // 使用条款闸门：图形界面在用户点「同意」之前不监听任何端口。
        // 用户不同意会直接退出进程（条款页有「不同意并退出」），这里不需要超时；
        // headless（自动化/守护进程）不显示条款页，视为已同意，否则 CI 根本跑不起来。
        if !headless() {
            let mut logged = false;
            while !st2.cfg().terms.accepted {
                if !logged {
                    st2.log("使用条款尚未同意：服务端未启动监听，等待用户在条款页确认");
                    logged = true;
                }
                std::thread::sleep(std::time::Duration::from_millis(1000));
            }
            if logged {
                st2.log("使用条款已同意：开始启动服务监听");
            }
        }
        let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                st2.log(format!("Tokio 运行时创建失败: {e}"));
                return;
            }
        };
        rt.block_on(async move {
            if let Err(e) = serve(st2.clone(), tls_identity).await {
                // 「服务未监听」不能只躺在日志里：界面顶部的状态胶囊会一直显示
                // 未监听，但用户看不出原因。这里同时弹一条桌面通知，说明是端口
                // 被占用还是其他启动失败，便于立刻定位（例如另一个 HTTPcore 还开着）。
                let msg = format!("{e:#}");
                st2.log(format!("服务启动失败: {msg}"));
                st2.add_notice("HTTPcore 服务未监听", &msg, None);
            }
        });
    });

    if headless() {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }
    ui::run(st, win::start_hidden_requested())
}

/// 服务端无界面模式：只跑 HTTP/WS/发现，不开窗口、不碰托盘。
/// 给自动化测试和「把服务端当守护进程」的场景用；普通双击运行不受影响。
fn headless() -> bool {
    matches!(
        std::env::var("HTTPCORE_HEADLESS").as_deref(),
        Ok("1") | Ok("true") | Ok("yes") | Ok("on")
    )
}

/// 测试模式：允许多实例（不同端口），不抢生产实例的单实例互斥量。
fn allow_multi_instance() -> bool {
    matches!(
        std::env::var("HTTPCORE_ALLOW_MULTI").as_deref(),
        Ok("1") | Ok("true") | Ok("yes") | Ok("on")
    )
}

/// 自动化/截图模式：不碰用户真实的开机自启注册表/计划任务。
fn no_autostart_management() -> bool {
    matches!(
        std::env::var("HTTPCORE_NO_AUTOSTART").as_deref(),
        Ok("1") | Ok("true") | Ok("yes") | Ok("on")
    )
}

/// 这次启动要不要尝试提权。
fn should_elevate(args: &[String]) -> bool {
    if args.iter().any(|a| a == "--no-elevate" || a == "/no-elevate") || headless() {
        return false;
    }
    if matches!(
        std::env::var("HTTPCORE_NO_ELEVATE").as_deref(),
        Ok("1") | Ok("true") | Ok("yes") | Ok("on")
    ) {
        return false;
    }
    // 已经试过一次（UAC 被取消/系统拒绝）就不要再循环拉起自己
    if args.iter().any(|a| a == "--elevate-tried" || a == "/elevate-tried") {
        return false;
    }
    if cfg!(debug_assertions) {
        // 调试构建默认不提权：cargo test / e2e 直接跑。需要验证提权链路时手动加 --elevate。
        args.iter().any(|a| a == "--elevate" || a == "/elevate")
    } else {
        true
    }
}

async fn serve(st: Arc<state::AppState>, tls: tls::TlsIdentity) -> anyhow::Result<()> {
    // 动态配对码：服务起来后每 30 秒自动轮换一次
    state::spawn_pair_code_rotator(st.clone());
    // 上传通知汇总：批量上传只弹一条通知（原来每个文件一个 PowerShell，直接卡死）
    state::spawn_upload_notify_worker(st.clone());
    // 内网穿透：DDNS 地址监听 / frp 进程管理
    tunnel::spawn(st.clone());
    // 入站暴露面体检：只读枚举监听端口，配合防火墙接管让用户看到实际暴露面
    exposure::spawn(st.clone());
    // Windows 防火墙接管：启动即按配置应用（应用以管理员运行，netsh 静默执行）
    firewall::spawn(st.clone());
    // Nginx 反向代理（测试）：配置/证书变化时自动重启，退出时清理子进程
    nginx::spawn(st.clone());
    
    // 文件变化侦测：外部程序往共享目录里放东西，手机和桌面都会及时刷新
    watch::spawn(st.clone());
    // 设备间互传文件的过期/残留清理
    peer::spawn_cleanup(st.clone());
    let cfg = st.cfg();
    let port = cfg.port;
    // 主端口必须双栈监听：DDNS（dynv6/DuckDNS 等）下发的是本机 IPv6（AAAA），
    // 只绑 0.0.0.0 的话，域名/裸 IPv6 从外面永远连不上——本机浏览器走回环当然正常。
    //
    // 先绑 [::] 再补 0.0.0.0：
    // - Windows 的 IPv6 套接字默认只收 IPv6（v6only），两个监听可共存；
    // - Linux 默认双栈，[::] 已经收 IPv4，0.0.0.0 会绑定失败，这时只留 IPv6 监听；
    // - 系统禁用 IPv6 时 [::] 失败，退回 IPv4，并在日志里明确写出来。
    let v6_listener = std::net::TcpListener::bind((::std::net::Ipv6Addr::UNSPECIFIED, port)).ok();
    let v4_listener = std::net::TcpListener::bind((::std::net::Ipv4Addr::UNSPECIFIED, port)).ok();
    if v6_listener.is_none() && v4_listener.is_none() {
        return Err(anyhow::anyhow!(
            "端口 {} 绑定失败：IPv4/IPv6 都不可用（可能被其他程序占用，例如另一个 HTTPcore 进程还没退出；也可以是端口被占用/权限不足）",
            port
        ));
    }
    let tls_cfg = tls::rustls_config().await?;
    st.bound_port.store(port, std::sync::atomic::Ordering::SeqCst);
    st.up.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut listening: Vec<String> = Vec::new();
    if v4_listener.is_some() {
        listening.push(format!("0.0.0.0:{port}"));
    }
    if v6_listener.is_some() {
        listening.push(format!("[::]:{port}"));
    }
    st.log(format!(
        "HTTPS 已监听 {}（局域网 https://{}:{}，仅 TLS 1.2/1.3，证书指纹 {}）",
        listening.join(" + "),
        config::lan_ip(),
        port,
        tls.fingerprint
    ));
    if v6_listener.is_none() {
        st.log(
            "IPv6 监听不可用：IPv6 DDNS 入口会连不上。请检查系统是否禁用 IPv6，或改用 frp。",
        );
    }
    if v4_listener.is_none() {
        st.log("IPv4 监听不可用（仅 IPv6 双栈生效）：使用 frp 时请把 local_host 改成 ::1 或改用双栈。");
    }

    if let Err(e) = discovery::start_mdns(st.clone()) {
        st.log(format!("mDNS 启动失败（将依赖 UDP 广播）: {e}"));
    }
    discovery::spawn_beacon(st.clone());

    let app = net::router(st.clone());
    // axum-server 的默认 acceptor 会给每条 TCP 连接设置 TCP_NODELAY，
    // 上传「一块 → 等回执」不会被 Nagle 多拖一个 ACK。
    let v6_task = if let Some(l6) = v6_listener {
        let app6 = app.clone();
        let tls6 = tls_cfg.clone();
        let st6 = st.clone();
        Some(tokio::spawn(async move {
            // 客户端门禁：非 HTTPcore 客户端（浏览器/扫描器/curl）在拿到任何
            // HTTP 响应之前就断开，局域网/DDNS/frp 都在同一道门禁后面。
            let svc = gate::tls_server(l6, tls6)
                .serve(app6.into_make_service_with_connect_info::<std::net::SocketAddr>());
            if let Err(e) = svc.await {
                st6.log(format!("IPv6 监听已退出: {e:#}"));
            }
        }))
    } else {
        None
    };
    match v4_listener {
        Some(l4) => {
            gate::tls_server(l4, tls_cfg)
                .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
                .await?;
        }
        None => {
            // Linux 双栈：只有 [::] 这一个监听，等它退出即可。
            if let Some(t) = v6_task {
                let _ = t.await;
            }
        }
    }
    Ok(())
}
