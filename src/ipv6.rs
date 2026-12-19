//! 本机 IPv6 地址枚举与「最新前缀」挑选。
//!
//! 为什么不能随便拿一个 IPv6 地址去更新 DDNS：
//! 上游路由器重新拨号/重启后，运营商可能重新下发一整个 /64 前缀。Windows 会把
//! 新前缀的地址加进来，但**旧地址在租期到期前仍然存在**，甚至还是 Preferred
//! 状态。如果 DDNS 抓到旧的，外网就会解析到一个已经不通的地址。
//!
//! 这里用三层信号判断「最新」：
//! 1. **CreationTimeStamp**（`GetUnicastIpAddressTable`）：同一次 RA 生成的地址
//!    时间戳相同，换前缀后新地址的时间戳更大。这是唯一可靠的「前缀代际」信号，
//!    只看剩余寿命会被「路由器静默撤前缀、旧地址寿命还没掉」骗过去。
//! 2. **GetBestInterfaceEx**：只考虑系统真正会用来访问公网的那块网卡，避免
//!    VMware/Hyper-V/VPN 的地址抢走 DDNS。
//! 3. 寿命 / metric / 接口类型作为同代际内的次级排序。
//!
//! 硬过滤：
//! - 非 2000::/3、Teredo、6to4、ISATAP、文档段、链路本地、ULA、回环；
//! - 隐私/临时地址：`SuffixOrigin == Random` **且** `PrefixOrigin == RA`；
//! - `PreferredLifetime == 0` 或 DadState 为 Deprecated/Tentative/Duplicate/Invalid；
//! - `SkipAsSource`、未启用、隧道/回环网卡。

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub address: String,
    pub if_name: String,
    pub if_index: u32,
    pub description: String,
    pub prefix_origin: String,
    pub suffix_origin: String,
    pub valid_secs: u32,
    pub preferred_secs: u32,
    pub dad_state: String,
    pub on_link_prefix: u8,
    pub temporary: bool,
    pub deprecated: bool,
    pub skip_as_source: bool,
    /// 该地址首次被系统创建的时间（Unix 毫秒）；0 表示没查到
    pub created_ms: i64,
    pub metric: u32,
    pub if_type: u32,
    /// 是否是系统默认出口网卡
    pub best_if: bool,
    /// 综合分：越大越优先
    pub score: i64,
    /// 给人看的筛选/排序理由
    pub reason: String,
    #[serde(default)]
    pub selected: bool,
}

impl Candidate {
    /// 是否是可对外服务的全球单播地址（已通过全部过滤）。
    pub fn usable(&self) -> bool {
        !self.temporary
            && !self.deprecated
            && !self.skip_as_source
            && self.preferred_secs > 0
            && self.dad_state == "preferred"
            && is_global_unicast_str(&self.address)
    }
}

/// 2000::/3，并额外排出 6to4(2002::/16)、Teredo(2001::/32)、文档地址段。
/// 判定顺序必须先特殊后通用，否则 Teredo/6to4 会被 2000::/3 一口吞掉。
pub fn is_global_unicast_str(s: &str) -> bool {
    let Ok(ip) = s.parse::<std::net::Ipv6Addr>() else { return false };
    let b = ip.octets();
    if ip.is_loopback() || ip.is_unspecified() {
        return false;
    }
    // v4-mapped
    if b[..10].iter().all(|x| *x == 0) && b[10] == 0xff && b[11] == 0xff {
        return false;
    }
    if b[0] & 0xE0 != 0x20 {
        return false;
    }
    // Teredo 2001:0000::/32
    if b[0] == 0x20 && b[1] == 0x01 && b[2] == 0 && b[3] == 0 {
        return false;
    }
    // 6to4
    if b[0] == 0x20 && b[1] == 0x02 {
        return false;
    }
    // 2001:db8::/32 文档地址
    if b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0d && b[3] == 0xb8 {
        return false;
    }
    // ISATAP：IID 里带 0:5efe: / 200:5efe:
    let iid = &b[8..12];
    if iid == [0x00, 0x00, 0x5e, 0xfe] || iid == [0x02, 0x00, 0x5e, 0xfe] {
        return false;
    }
    true
}

fn suffix_name(v: i32) -> &'static str {
    match v {
        1 => "manual",
        2 => "well-known",
        3 => "dhcp",
        4 => "link-layer",
        5 => "random",
        _ => "other",
    }
}

fn prefix_name(v: i32) -> &'static str {
    match v {
        1 => "manual",
        2 => "well-known",
        3 => "dhcp",
        4 => "router-advertisement",
        _ => "other",
    }
}

fn dad_name(v: i32) -> &'static str {
    match v {
        1 => "tentative",
        2 => "duplicate",
        3 => "deprecated",
        4 => "preferred",
        _ => "invalid",
    }
}

/// 粗略判断虚拟/隧道网卡，避免它们的地址抢走 DDNS。
/// IfType 挡不住 VMware/Hyper-V（它们也报 Ethernet），所以再加一层名字过滤；
/// 真正的兜底是 `best_if`（只有系统默认出口网卡才优先）。
fn virtual_adapter(desc: &str, if_type: u32, tunnel_type: i32) -> bool {
    if if_type == 131 || if_type == 24 {
        return true;
    }
    if tunnel_type != 0 {
        return true;
    }
    let d = desc.to_ascii_lowercase();
    [
        "teredo",
        "isatap",
        "6to4",
        "vpn",
        "tap-",
        "tun ",
        "wintun",
        "wireguard",
        "tailscale",
        "zerotier",
        "vmware",
        "virtualbox",
        "hyper-v",
        "vethernet",
        "wsl",
        "loopback",
        "docker",
    ]
    .iter()
    .any(|k| d.contains(k))
}

/// 给一个候选打分。同代际（created_ms 相同）内用它排序。
fn score_of(c: &Candidate) -> i64 {
    let mut s: i64 = 0;
    // 剩余优先寿命：全新前缀 3 天 ≈ 259200 秒。按小时计，封顶 30 天。
    s += (c.preferred_secs as i64 / 3600).min(720) * 10;
    s += (c.valid_secs as i64 / 3600).min(720);
    // metric 越小越优先（默认路由优先级）
    s -= (c.metric as i64).min(8000) / 4;
    match c.prefix_origin.as_str() {
        "router-advertisement" => s += 60,
        "dhcp" => s += 40,
        "manual" => s += 10,
        _ => {}
    }
    match c.if_type {
        6 => s += 40,  // Ethernet
        71 => s += 35, // Wi-Fi
        _ => {}
    }
    if c.suffix_origin == "link-layer" || c.suffix_origin == "dhcp" {
        s += 15;
    }
    if c.best_if {
        s += 1_000_000;
    }
    s
}

/// 从全部候选里挑「最应该写进 DDNS 的那一个」。
///
/// 排序键（从高到低）：
/// 1. 可用（全球单播、非临时、非废弃、Preferred、非 SkipAsSource）
/// 2. 默认出口网卡（best_if）
/// 3. CreationTimeStamp（越大越新 = 前缀代际越新）
/// 4. score（寿命 / metric / 接口类型）
/// 5. 保持上一次已推送的地址（同代际不折腾）
pub fn choose(cands: &[Candidate], _seen: &[(String, i64)], last_pushed: &str) -> Option<Candidate> {
    let usable: Vec<&Candidate> = cands.iter().filter(|c| c.usable()).collect();
    if usable.is_empty() {
        return None;
    }
    // 优先只在默认出口网卡里选；没有标记（API 失败）时退回全部可用地址。
    let pool: Vec<&Candidate> = if usable.iter().any(|c| c.best_if) {
        usable.iter().copied().filter(|c| c.best_if).collect()
    } else {
        usable.clone()
    };

    let max_ts = pool.iter().map(|c| c.created_ms).max().unwrap_or(0);
    let newest: Vec<&Candidate> = if max_ts > 0 {
        pool.iter().copied().filter(|c| c.created_ms == max_ts).collect()
    } else {
        pool.clone()
    };

    // 同代际里优先保持已经推送过的那个：避免每次轮询都在两个地址之间跳。
    if !last_pushed.is_empty() {
        if let Some(c) = newest.iter().find(|c| c.address == last_pushed) {
            let mut c = (*c).clone();
            c.selected = true;
            c.reason = "地址未变化，保持当前 DDNS 记录".to_string();
            return Some(c);
        }
    }

    let best = newest.iter().copied().max_by(|a, b| {
        a.score
            .cmp(&b.score)
            .then_with(|| a.created_ms.cmp(&b.created_ms))
            .then_with(|| a.address.cmp(&b.address))
    })?;
    let mut c = (*best).clone();
    c.selected = true;
    c.reason = if last_pushed.is_empty() {
        if max_ts > 0 {
            "首次识别到可用的全球 IPv6 地址".to_string()
        } else {
            "识别到可用的全球 IPv6 地址（无法读取创建时间，按寿命排序）".to_string()
        }
    } else if max_ts > 0 && pool.iter().any(|x| x.address == last_pushed && x.created_ms < max_ts) {
        format!("检测到更新的前缀地址（上一个：{last_pushed}），立即切换")
    } else if !usable.iter().any(|x| x.address == last_pushed) {
        format!("原地址 {last_pushed} 已失效（过期/被撤销/不再 Preferred），切换到当前最优地址")
    } else {
        format!("当前最优地址（上一次 {last_pushed}）")
    };
    Some(c)
}

/// 把候选按「可用优先、创建时间新、分数高」排好（UI 展示用）。
pub fn sort_candidates(cands: &mut [Candidate]) {
    cands.sort_by(|a, b| {
        b.usable()
            .cmp(&a.usable())
            .then_with(|| b.best_if.cmp(&a.best_if))
            .then_with(|| b.created_ms.cmp(&a.created_ms))
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| a.address.cmp(&b.address))
    });
}

/// 概览页/顶栏展示用的「本机当前全球 IPv6」。
///
/// 不写 DDNS、不改任何状态，只是把 [`choose`] 的结果拿出来：
/// - `Ok(Some(addr))`：有可公网路由的全球单播地址；
/// - `Ok(None)`：网卡没有 2000::/3 地址（当前网络环境不支持 IPv6）；
/// - `Err(..)`：枚举 API 本身失败（极少见，UI 会按「不支持」处理并附上原因）。
pub fn best_local() -> Result<Option<String>, String> {
    let mut cands = enumerate()?;
    sort_candidates(&mut cands);
    Ok(choose(&cands, &[], "").map(|c| c.address))
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
pub fn enumerate() -> Result<Vec<Candidate>, String> {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetUnicastIpAddressTable, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GET_ADAPTERS_ADDRESSES_FLAGS, IF_TYPE_SOFTWARE_LOOPBACK,
        IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_IPV6_ENABLED,
        MIB_UNICASTIPADDRESS_TABLE,
    };
    use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, TUNNEL_TYPE_NONE};
    use windows::Win32::Networking::WinSock::{
        AF_INET6, AF_UNSPEC, IpDadStateDeprecated, IpDadStatePreferred,
        IpPrefixOriginRouterAdvertisement, IpSuffixOriginRandom, SOCKADDR_IN6,
    };

    // 1) 默认出口网卡：等价于「有默认路由」，不用自己解析路由表。
    let best_if = best_ipv6_if_index();

    // 2) 补 GetAdaptersAddresses 拿不到的三样：CreationTimeStamp / SkipAsSource / ScopeId
    let mut stamps: HashMap<(u32, std::net::Ipv6Addr), (i64, bool, u32)> = HashMap::new();
    unsafe {
        let mut table: *mut MIB_UNICASTIPADDRESS_TABLE = std::ptr::null_mut();
        if GetUnicastIpAddressTable(AF_INET6, &mut table) == ERROR_SUCCESS && !table.is_null() {
            let n = (*table).NumEntries as usize;
            for r in std::slice::from_raw_parts((*table).Table.as_ptr(), n) {
                let ip = std::net::Ipv6Addr::from(r.Address.Ipv6.sin6_addr.u.Byte);
                stamps.insert(
                    (r.InterfaceIndex, ip),
                    (
                        filetime_to_unix_ms(r.CreationTimeStamp),
                        r.SkipAsSource.0 != 0,
                        r.ScopeId.Anonymous.Value,
                    ),
                );
            }
            FreeMibTable(table as *const c_void);
        }
    }

    // 3) 适配器 + unicast 列表
    let flags = GET_ADAPTERS_ADDRESSES_FLAGS(
        GAA_FLAG_SKIP_ANYCAST.0 | GAA_FLAG_SKIP_MULTICAST.0 | GAA_FLAG_SKIP_DNS_SERVER.0,
    );
    let buf = query_adapter_buffer(AF_UNSPEC.0 as u32, flags)?;

    let mut out: Vec<Candidate> = Vec::new();
    unsafe {
        let mut p = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            let a = &*p;
            p = a.Next;
            let if_name = pwstr_to_string(a.FriendlyName);
            let desc = pwstr_to_string(a.Description);
            let up = a.OperStatus == IfOperStatusUp;
            let tunnel_type = a.TunnelType.0;
            let adapter_flags = a.Anonymous2.Flags;
            let if_type = a.IfType;
            if if_type == IF_TYPE_TUNNEL || if_type == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            if tunnel_type != TUNNEL_TYPE_NONE.0 {
                continue;
            }
            // 网卡没启用 IPv6 时 unicast 列表里也不会有全球地址，这里只是省点事。
            if !up || (adapter_flags & IP_ADAPTER_IPV6_ENABLED) == 0 {
                continue;
            }
            let virt = virtual_adapter(&desc, if_type, tunnel_type);
            let metric = a.Ipv6Metric;

            let mut ua = a.FirstUnicastAddress;
            while !ua.is_null() {
                let u = &*ua;
                ua = u.Next;
                let sa = u.Address;
                if sa.lpSockaddr.is_null() || (*sa.lpSockaddr).sa_family != AF_INET6 {
                    continue;
                }
                let sin6 = &*(sa.lpSockaddr as *const SOCKADDR_IN6);
                let bytes = sin6.sin6_addr.u.Byte;
                let ip = std::net::Ipv6Addr::from(bytes);
                let (created_ms, skip_as_source, _scope) = stamps
                    .get(&(a.Ipv6IfIndex, ip))
                    .copied()
                    .unwrap_or((0, false, 0));
                // 隐私/临时地址 = RA 前缀 + 随机后缀（RFC 4941），不能只用“寿命短”猜。
                let temp = u.SuffixOrigin == IpSuffixOriginRandom
                    && u.PrefixOrigin == IpPrefixOriginRouterAdvertisement;
                let deprecated = (u.PreferredLifetime == 0 && u.ValidLifetime > 0)
                    || u.DadState == IpDadStateDeprecated;
                let mut c = Candidate {
                    address: ip.to_string(),
                    if_name: if_name.clone(),
                    if_index: a.Ipv6IfIndex,
                    description: desc.clone(),
                    prefix_origin: prefix_name(u.PrefixOrigin.0).to_string(),
                    suffix_origin: suffix_name(u.SuffixOrigin.0).to_string(),
                    valid_secs: u.ValidLifetime,
                    preferred_secs: u.PreferredLifetime,
                    dad_state: dad_name(u.DadState.0).to_string(),
                    on_link_prefix: u.OnLinkPrefixLength,
                    temporary: temp,
                    deprecated,
                    skip_as_source,
                    created_ms,
                    metric,
                    if_type,
                    best_if: best_if == Some(a.Ipv6IfIndex),
                    score: 0,
                    reason: String::new(),
                    selected: false,
                };
                c.score = score_of(&c);

                let mut reasons: Vec<String> = Vec::new();
                if ip.is_loopback() || ip.is_unspecified() {
                    reasons.push("回环/未指定地址".into());
                }
                if is_link_local(&bytes) {
                    reasons.push("链路本地 fe80::/10".into());
                } else if is_ula(&bytes) {
                    reasons.push("私有 ULA fc00::/7".into());
                } else if !is_global_unicast_str(&c.address) {
                    reasons.push("非全球单播（Teredo/6to4/ISATAP/文档段）".into());
                }
                if temp {
                    reasons.push("隐私/临时地址（会频繁变化，不能用于 DDNS）".into());
                }
                if u.DadState == IpDadStateDeprecated || (u.PreferredLifetime == 0 && u.ValidLifetime > 0)
                {
                    reasons.push("已废弃：上游已换新前缀或优先寿命归零".into());
                } else if u.DadState != IpDadStatePreferred {
                    reasons.push(format!("DAD 状态 {}", dad_name(u.DadState.0)));
                }
                if skip_as_source {
                    reasons.push("SkipAsSource（系统明确不让用它当源地址）".into());
                }
                if virt {
                    reasons.push("虚拟/隧道网卡".into());
                }
                if !up {
                    reasons.push("网卡未启用".into());
                }
                if reasons.is_empty() {
                    c.reason = format!(
                        "{}（{}，前缀 {}，后缀 {}，优先寿命 {}h，新建 {}，metric {}）",
                        c.if_name,
                        if c.best_if { "默认出口" } else { "非默认出口" },
                        c.prefix_origin,
                        c.suffix_origin,
                        c.preferred_secs / 3600,
                        short_ts(c.created_ms),
                        c.metric
                    );
                } else {
                    c.reason = reasons.join("；");
                }
                out.push(c);
            }
        }
    }
    sort_candidates(&mut out);
    Ok(out)
}

#[cfg(windows)]
fn pwstr_to_string(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let mut n = 0usize;
        while *p.0.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p.0, n))
    }
}

/// FILETIME（1601 起的 100ns）转 Unix 毫秒。
#[cfg(windows)]
fn filetime_to_unix_ms(ft: i64) -> i64 {
    if ft <= 0 {
        return 0;
    }
    // 116444736000000000 = 1970-01-01 相对 1601 的 100ns 数
    ft / 10_000 - 11_644_473_600_000
}

#[cfg(windows)]
fn short_ts(ms: i64) -> String {
    if ms <= 0 {
        return "未知".into();
    }
    let secs = ms / 1000;
    let days = secs / 86400;
    let rem = secs % 86400;
    format!("{}d {:02}:{:02}", days, rem / 3600, (rem % 3600) / 60)
}

#[cfg(windows)]
fn query_adapter_buffer(
    family: u32,
    flags: windows::Win32::NetworkManagement::IpHelper::GET_ADAPTERS_ADDRESSES_FLAGS,
) -> Result<Vec<u64>, String> {
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    let mut size: u32 = 0;
    let mut rc = unsafe { GetAdaptersAddresses(family, flags, None, None, &mut size) };
    if rc == ERROR_NO_DATA.0 {
        return Ok(Vec::new());
    }
    if rc != ERROR_BUFFER_OVERFLOW.0 {
        return Err(format!("GetAdaptersAddresses 取大小失败：{rc}"));
    }
    for _ in 0..3 {
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let mut size2 = (buf.len() * 8) as u32;
        rc = unsafe {
            GetAdaptersAddresses(
                family,
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size2,
            )
        };
        match rc {
            r if r == ERROR_SUCCESS.0 => return Ok(buf),
            r if r == ERROR_NO_DATA.0 => return Ok(Vec::new()),
            r if r == ERROR_BUFFER_OVERFLOW.0 => size = size2,
            _ => return Err(format!("GetAdaptersAddresses 失败：{rc}")),
        }
    }
    Err(format!("GetAdaptersAddresses 缓冲区反复不足：{rc}"))
}

/// 系统去公网 IPv6 时会走哪块网卡？返回 IfIndex。
#[cfg(windows)]
fn best_ipv6_if_index() -> Option<u32> {
    use windows::Win32::NetworkManagement::IpHelper::GetBestInterfaceEx;
    use windows::Win32::Networking::WinSock::{
        AF_INET6, IN6_ADDR, IN6_ADDR_0, SOCKADDR, SOCKADDR_IN6, SOCKADDR_IN6_0,
    };
    let probe = std::net::Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888);
    let sin6 = SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_port: 0,
        sin6_flowinfo: 0,
        sin6_addr: IN6_ADDR { u: IN6_ADDR_0 { Byte: probe.octets() } },
        Anonymous: SOCKADDR_IN6_0 { sin6_scope_id: 0 },
    };
    let mut if_index: u32 = 0;
    let rc = unsafe { GetBestInterfaceEx(&sin6 as *const _ as *const SOCKADDR, &mut if_index) };
    if rc == 0 && if_index != 0 {
        Some(if_index)
    } else {
        None
    }
}

#[cfg(windows)]
fn is_link_local(b: &[u8; 16]) -> bool {
    b[0] == 0xfe && (b[1] & 0xc0) == 0x80
}

#[cfg(windows)]
fn is_ula(b: &[u8; 16]) -> bool {
    (b[0] & 0xfe) == 0xfc
}

// ---------------------------------------------------------------- 非 Windows

#[cfg(not(windows))]
pub fn enumerate() -> Result<Vec<Candidate>, String> {
    let mut out = Vec::new();
    for (name, ip) in local_ip_address::list_afinet_netifas().unwrap_or_default() {
        if let std::net::IpAddr::V6(v6) = ip {
            if !is_global_unicast_str(&v6.to_string()) {
                continue;
            }
            let mut c = Candidate {
                address: v6.to_string(),
                if_name: name.clone(),
                if_index: 0,
                description: name,
                prefix_origin: "other".into(),
                suffix_origin: "other".into(),
                valid_secs: 3600,
                preferred_secs: 3600,
                dad_state: "preferred".into(),
                on_link_prefix: 64,
                temporary: false,
                deprecated: false,
                skip_as_source: false,
                created_ms: 0,
                metric: 0,
                if_type: 0,
                best_if: true,
                score: 0,
                reason: String::new(),
                selected: false,
            };
            c.score = score_of(&c);
            out.push(c);
        }
    }
    sort_candidates(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(addr: &str, pref: u32, temp: bool, dep: bool, score: i64, ts: i64) -> Candidate {
        Candidate {
            address: addr.into(),
            if_name: "eth".into(),
            if_index: 1,
            description: "Realtek".into(),
            prefix_origin: "router-advertisement".into(),
            suffix_origin: if temp { "random".into() } else { "link-layer".into() },
            valid_secs: pref,
            preferred_secs: pref,
            dad_state: if dep { "deprecated".into() } else { "preferred".into() },
            on_link_prefix: 64,
            temporary: temp,
            deprecated: dep,
            skip_as_source: false,
            created_ms: ts,
            metric: 10,
            if_type: 6,
            best_if: true,
            score,
            reason: String::new(),
            selected: false,
        }
    }

    #[test]
    fn filters_privacy_and_deprecated() {
        let cands = vec![
            c("2001:db8:1::5", 3600, true, false, 5000, 1), // 文档段也会被过滤
            c("2408:8000:1::5", 0, false, true, 6000, 2),
            c("2408:8000:2::5", 7200, false, false, 100, 3),
        ];
        let picked = choose(&cands, &[], "").unwrap();
        assert_eq!(picked.address, "2408:8000:2::5");
    }

    #[test]
    fn prefers_newer_creation_time_even_if_old_still_preferred() {
        let cands = vec![
            // 旧前缀：寿命还很多、分数更高，但创建时间更早
            c("2408:8000:1::5", 100000, false, false, 900, 1_700_000_000_000),
            // 新前缀：分数低一点，但创建时间更新
            c("2408:8000:2::5", 259000, false, false, 800, 1_800_000_000_000),
        ];
        let picked = choose(&cands, &[], "2408:8000:1::5").unwrap();
        assert_eq!(picked.address, "2408:8000:2::5");
        assert!(picked.selected);
        assert!(picked.reason.contains("更新的前缀"));
    }

    #[test]
    fn keeps_last_when_same_generation() {
        let cands = vec![
            c("2408:8000:1::5", 100000, false, false, 900, 1_800_000_000_000),
            c("2408:8000:2::5", 90000, false, false, 800, 1_800_000_000_000),
        ];
        let picked = choose(&cands, &[], "2408:8000:2::5").unwrap();
        assert_eq!(picked.address, "2408:8000:2::5");
    }

    #[test]
    fn global_unicast_rules() {
        assert!(is_global_unicast_str("2408:8000::1"));
        assert!(!is_global_unicast_str("fe80::1"));
        assert!(!is_global_unicast_str("fd00::1"));
        assert!(!is_global_unicast_str("2002:1234::1"));
        assert!(!is_global_unicast_str("2001:db8::1"));
        assert!(!is_global_unicast_str("::1"));
    }

    /// 冒烟测试：真机枚举一次，把候选和过滤理由打出来（不做环境断言）。
    /// `cargo test ipv6::tests::enumerate_smoke -- --nocapture`
    #[test]
    fn enumerate_smoke() {
        if !cfg!(windows) {
            return;
        }
        match enumerate() {
            Ok(list) => {
                println!("IPv6 候选 {} 个", list.len());
                for c in &list {
                    println!(
                        "{} usable={} best_if={} created={} pref={}h temporary={} deprecated={} :: {}",
                        c.address,
                        c.usable(),
                        c.best_if,
                        c.created_ms,
                        c.preferred_secs / 3600,
                        c.temporary,
                        c.deprecated,
                        c.reason
                    );
                }
                let chosen = choose(&list, &[], "");
                println!("选中：{:?}", chosen.as_ref().map(|c| (&c.address, &c.reason)));
            }
            Err(e) => println!("枚举失败（不视为测试失败）：{e}"),
        }
    }
}