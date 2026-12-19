use crate::state::AppState;
use anyhow::Result;
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub const BEACON_PORT: u16 = 48621;
pub const SERVICE_TYPE: &str = "_httpcore._tcp.local.";

/// mDNS 注册后在运行中换证书（自动续期）时要能重新广播新指纹，
/// 所以把守护进程和完整服务名留在这里，而不是 leak 掉。
static MDNS: std::sync::OnceLock<(Arc<mdns_sd::ServiceDaemon>, String)> = std::sync::OnceLock::new();

fn service_info(st: &AppState) -> Result<mdns_sd::ServiceInfo> {
    let cfg = st.cfg();
    let listening_port = st.bound_port.load(Ordering::SeqCst);
    let port = if listening_port != 0 { listening_port } else { cfg.port };
    let ip = crate::config::lan_ip();
    let host = format!("{}.local.", sanitize_host(&cfg.server_name));
    let instance = format!("HTTPcore-{}", cfg.server_id.get(..8).unwrap_or("server"));
    let mut props: HashMap<String, String> = HashMap::new();
    props.insert("id".into(), cfg.server_id.clone());
    props.insert("name".into(), cfg.server_name.clone());
    props.insert("mac".into(), st.mac_hash.clone());
    props.insert("ver".into(), env!("CARGO_PKG_VERSION").to_string());
    props.insert("proto".into(), crate::net::PROTO.to_string());
    // 只广播指纹，不广播任何私钥材料；客户端仍必须用配对证明校验它。
    props.insert("tls".into(), "1".into());
    props.insert("fp".into(), st.tls_fingerprint());
    mdns_sd::ServiceInfo::new(SERVICE_TYPE, &instance, &host, ip.as_str(), port, Some(props))
        .map_err(|e| anyhow::anyhow!("ServiceInfo: {e}"))
}

/// 启动 mDNS 广播（失败不致命，还有 UDP 广播兜底）。
pub fn start_mdns(st: Arc<AppState>) -> Result<()> {
    let info = service_info(&st)?;
    let fullname = info.get_fullname().to_string();
    let daemon = Arc::new(
        mdns_sd::ServiceDaemon::new().map_err(|e| anyhow::anyhow!("mDNS 守护线程: {e}"))?,
    );
    daemon
        .register(info)
        .map_err(|e| anyhow::anyhow!("mDNS 注册: {e}"))?;
    let _ = MDNS.set((daemon, fullname));
    st.log(format!("mDNS 已广播 {SERVICE_TYPE}"));
    Ok(())
}

/// 证书换了（自动续期 / 手动切换）时刷新 mDNS TXT 里的 `fp`。
/// 广播失败不影响服务，只是发现阶段会短暂带着旧指纹——客户端真正配对时
/// 仍以 TLS 握手拿到的实际证书为准。
pub fn refresh(st: &AppState) {
    let Some((daemon, fullname)) = MDNS.get() else {
        return;
    };
    let Ok(info) = service_info(st) else {
        return;
    };
    let _ = daemon.unregister(fullname);
    if let Err(e) = daemon.register(info) {
        st.log(format!("mDNS 证书指纹刷新失败（不影响连接）: {e}"));
    }
}

fn sanitize_host(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
        .collect();
    if s.is_empty() {
        "httpcore".into()
    } else {
        s
    }
}

/// UDP 广播兜底：mDNS 被路由器禁用时仍能被发现。
pub fn spawn_beacon(st: Arc<AppState>) {
    tokio::spawn(async move {
        let sock = match tokio::net::UdpSocket::bind("0.0.0.0:0").await {
            Ok(s) => s,
            Err(e) => {
                st.log(format!("UDP 广播绑定失败: {e}"));
                return;
            }
        };
        if let Err(e) = sock.set_broadcast(true) {
            st.log(format!("UDP 广播开关失败: {e}"));
            return;
        }
        let mut tick: u64 = 0;
        let mut last_ip = String::new();
        let mut last_port: u16 = 0;
        loop {
            let cfg = st.cfg();
            let listening_port = st.bound_port.load(Ordering::SeqCst);
            let port = if listening_port != 0 { listening_port } else { cfg.port };
            let ip = crate::config::lan_ip();
            // DHCP 换了地址（或启动后首次拿到真实局域网 IP）时，mDNS 注册里的地址/端口
            // 还是启动那一刻的旧值；UDP 广播虽然会带新 IP，但 mDNS 是首选发现通道，
            // 不刷新的话手机只认旧地址、一直连不上，看起来像“IP 一变就要重新配对”。
            // 配对令牌与证书都跟 IP 无关，这里只需把发现信息换成新地址，设备不用重新配对。
            if last_ip != ip || last_port != port {
                if !last_ip.is_empty() {
                    st.log(format!(
                        "局域网地址变更：{last_ip}:{last_port} → {ip}:{port}（刷新 mDNS，已配对设备无需重新配对）"
                    ));
                    refresh(&st);
                }
                last_ip = ip.clone();
                last_port = port;
            }
            let body = json!({
                "hc": 1,
                "id": cfg.server_id,
                "name": cfg.server_name,
                "port": port,
                "mac": st.mac_hash,
                "ip": ip,
                "ver": env!("CARGO_PKG_VERSION"),
                "tls": 1,
                "fp": st.tls_fingerprint(),
            })
            .to_string();
            let mut targets: Vec<String> = vec![format!("255.255.255.255:{BEACON_PORT}")];
            if let Some(subnet) = subnet_broadcast(&ip) {
                targets.push(format!("{subnet}:{BEACON_PORT}"));
            }
            for t in targets {
                let _ = sock.send_to(body.as_bytes(), t).await;
            }
            // 前 30 秒每 1.5 秒发一次，之后 5 秒一次，省电
            tick += 1;
            let wait = if tick < 20 { 1500 } else { 5000 };
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
    });
}

fn subnet_broadcast(ip: &str) -> Option<String> {
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    Some(format!("{}.{}.{}.255", parts[0], parts[1], parts[2]))
}
