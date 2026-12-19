//! 应用内配置教程（IPv6 DDNS / frp / Nginx 反代）。
//!
//! 教程直接编进程序，通过界面上的问号打开独立窗口查看，不依赖外部 TXT 文件。
//! 每节标题 + 若干行提示，内容以当前版本页面的实际字段名与行为为准。

pub struct GuideSection {
    pub title: &'static str,
    pub lines: &'static [&'static str],
}

pub struct Guide {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub sections: &'static [GuideSection],
}

pub const IPV6: Guide = Guide {
    title: "IPv6 DDNS 配置教程",
    subtitle: "适用：穿透 → IPv6 DDNS。让域名始终指向这台电脑的公网 IPv6。",
    sections: &[
        GuideSection {
            title: "开始前确认",
            lines: &[
                "· 确认宽带 / 光猫 / 路由器分配了公网 IPv6（通常以 2 或 3 开头，例如 2408:、2409:、240e: 开头）；fe80:、fc00:、fd00: 属于本地或内网地址，不能用于公网访问。",
                "· 在光猫 / 路由器里开启 IPv6（SLAAC / 前缀分发 / PD），并允许入站访问本机 HTTPcore 主端口（默认 48620）。",
                "· 准备一个支持 AAAA 记录的域名，以及 DDNS 服务商账号。",
            ],
        },
        GuideSection {
            title: "第 1 步 · 检测本机 IPv6",
            lines: &[
                "· 打开「穿透 → 总览」，勾选「启用内网穿透（总开关）」并保存。",
                "· 进入「穿透 → IPv6 DDNS」，点「检测本机 IPv6」；若「当前 IPv6」显示 2408:... 等公网地址，说明本机 IPv6 可用。",
                "· 如果没有公网 IPv6，DDNS 无法工作；可改用 frp（有公网 frps 节点即可，不要求家宽有 IPv6）。",
            ],
        },
        GuideSection {
            title: "第 2 步 · 选择服务商并填写参数",
            lines: &[
                "· 本页「服务商」选你的服务商，点「打开注册页」可直接打开注册 / 控制台页面。",
                "· DuckDNS：域名填子域名（不含 .duckdns.org），Token 填账号 Token；dynv6：域名填完整域名（例如 home.dynv6.net），Token 填 HTTP Token。",
                "· Cloudflare：填域名和 API Token（需要 Zone.DNS 编辑权限）；Zone ID、记录名可留空自动查找；Cloudflare 必须使用 HTTPS 更新。",
                "· 其他服务商按页面提示填写域名与 Token / 密码 / 用户名，以服务商控制台的实际字段为准。",
            ],
        },
        GuideSection {
            title: "第 3 步 · 保存并验证 DDNS",
            lines: &[
                "· 勾选「启用动态域名（DDNS）」，点「保存并应用」。",
                "· 页面出现「DDNS 正常」并显示「上次成功 <IPv6>」即已推送成功；失败时看页面错误信息，或到「设置 → 运行日志」查看。",
                "· 可在本机验证 AAAA 记录：nslookup -type=AAAA 你的域名 8.8.8.8，或 Resolve-DnsName 你的域名 -Type AAAA -Server 1.1.1.1。",
                "· 地址变化后程序会按「毫秒轮询地址」自动检测并推送；也可以点「立即更新 DNS」强制刷新。",
            ],
        },
        GuideSection {
            title: "第 4 步 · 使用域名访问",
            lines: &[
                "· 总览页会显示完整访问 URL（形如 https://你的域名:48620）；手机配对或「手动输入地址」直接粘贴这个完整地址。",
                "· 「强制更新」秒数控制即使地址没变也定期重发一次；修改域名会触发证书重签，已配对设备需要重新配对。",
                "· 默认自签证书在浏览器里会提示不受信任，手机 App 仍按证书指纹校验；想让浏览器绿锁，到「穿透 → 证书」配置 Let's Encrypt 或导入证书。",
            ],
        },
        GuideSection {
            title: "常见问题",
            lines: &[
                "· 没有公网 IPv6 / 只有内网 IPv4：IPv6 DDNS 不可用，改用 frp 或公网中转。",
                "· 状态显示 DDNS 异常：检查 Token 是否有更新权限、域名是否拼写正确、服务商是否强制 HTTPS。",
                "· 光猫重启后 IPv6 前缀变了：对外始终使用域名，不要写死 IPv6；程序会自动推送新地址。",
                "· 域名能解析但连不上：检查光猫 / 路由器 IPv6 防火墙是否放行 HTTPcore 主端口，以及 Windows 防火墙规则。",
            ],
        },
    ],
};

pub const FRP: Guide = Guide {
    title: "frp 内网穿透配置教程",
    subtitle: "适用：穿透 → frp。通过公网 frps 节点访问这台电脑，不需要家宽公网 IP。",
    sections: &[
        GuideSection {
            title: "角色与准备",
            lines: &[
                "· frps 跑在有公网 IP 的 VPS 或服务商节点上；frpc 运行在本机，由 HTTPcore 自动拉起。",
                "· 可以自建 frps（参考仓库 frp/frps.toml.example），也可以使用 frp 服务商分配的节点；优先使用服务商提供的「原版 FRPC 配置」。",
                "· 先准备：frps 地址、控制端口（常见 7000，但以服务商面板为准）、Token（没有就留空）、至少一个代理名和远程端口或域名。",
            ],
        },
        GuideSection {
            title: "第 1 步 · 填写 frp 服务端设置",
            lines: &[
                "· frps 地址：只填域名或 IP，不要带 https://、端口或路径。",
                "· 控制端口：frps 的 bindPort，不是远程映射端口；服务商面板写多少就填多少。",
                "· Token / 用户标识 user：服务商叫「访问密钥 / Token / 用户令牌」的通常填 Token；只有配置里明确是 user = ... 时才填用户标识。",
                "· 控制协议、TLS 开关、frpc.exe 路径、追加参数：没有特殊要求保持默认；frpc.exe 留空会自动查找程序目录 frp/frpc.exe。",
            ],
        },
        GuideSection {
            title: "第 2 步 · 配置本机文件服务连接",
            lines: &[
                "· 「frp 连接」里的「本机文件服务」是固定连接，不能删除；远程端口填服务商分配的端口（TCP 类型），代理名保持唯一。",
                "· 点「连接参数」展开，类型优先选 tcp（TLS 原样透传）；不要用 http 类型，因为 HTTPcore 只监听 HTTPS。",
                "· 远程桌面和文件服务共用 HTTPcore 主端口，已经包含在这条连接里，不要单独再映射 3389 或 /api/remote/ws。",
                "· 还要映射游戏 / NAS / 其他服务时，点「＋ 添加连接」逐条填写本地地址、本地端口、远程端口或域名。",
            ],
        },
        GuideSection {
            title: "第 3 步 · 保存并启动",
            lines: &[
                "· 打开「穿透 → 总览」总开关；frps 地址、至少一条启用的连接和远程端口都填好后，点「保存并应用」。",
                "· 状态变为「frpc 运行中」并显示 pid 即启动成功；失败时看「frp 消息」和 frpc 日志，或到「设置 → 运行日志」查看。",
                "· 总览会给出公网入口；手机 App 用这个远程入口地址访问即可。",
            ],
        },
        GuideSection {
            title: "第 4 步 · 验证与访问",
            lines: &[
                "· 用手机流量访问公网入口，或浏览器打开 https://节点:远程端口，能看到证书 / 连接响应说明外部可达。",
                "· 自签证书在浏览器里会警告，属正常现象；手机 App 使用配对时固定的证书指纹校验。",
                "· 需要域名 HTTPS 入口时用 https 类型，并在「连接参数」填内置域名 / 自定义域名；frp 每条连接可单独配置证书（穿透 → 证书）。",
            ],
        },
        GuideSection {
            title: "常见问题",
            lines: &[
                "· 连不上 / 认证失败：核对 Token 与 frps 完全一致、控制协议是否正确；确认服务商是否需要 user 字段，或只支持专用客户端（SakuraFrp / OpenFrp / ChmlFrp 等可能不兼容上游 frpc）。",
                "· 远程端口不可用：确认远程端口在服务商允许范围内、没有被其他连接占用；两条 tcp 连接不能用同一个远程端口。",
                "· 代理名冲突：frps 上代理名必须唯一，修改「frps 代理名」。",
                "· 不需要为本机 local_port 加入站防火墙：frpc 是主动出站连 frps；真正对外的是 frps 节点的端口或域名。",
            ],
        },
    ],
};

pub const NGINX: Guide = Guide {
    title: "Nginx 反代配置教程",
    subtitle: "适用：穿透 → Nginx 反代 → DDNS 代理配置。按域名 + 路径把请求转给本机其他服务。",
    sections: &[
        GuideSection {
            title: "开始前确认",
            lines: &[
                "· 已有可用的 DDNS 域名（在「穿透 → IPv6 DDNS」或「证书」里配置）；客户端通过 https://域名 访问。",
                "· 本机有 nginx.exe：随包在程序目录 nginx/nginx.exe，留空「nginx.exe 路径」会自动查找，也可以手动指定。",
                "· Nginx 外部端口不能等于文件服务主端口（默认 48620），默认用 443，也不能与 UDP 发现端口 48621 冲突。",
            ],
        },
        GuideSection {
            title: "第 1 步 · 基础设置",
            lines: &[
                "· 进入「穿透 → Nginx 反代 → DDNS 代理配置」，勾选「启用 DDNS 的 Nginx 转发」。",
                "· 外部 HTTPS 端口保持 443（或填已经放行的端口，例如 8443）；确保 Windows 防火墙和路由器允许访问该端口。",
                "· 证书复用「穿透 → 证书」里的主证书，不在这里单独维护；域名修改后如浏览器提示证书不符，到证书页重签或重新配对。",
                "· 如果 nginx.exe 不在默认位置，在「nginx.exe 路径」填完整路径后保存。",
            ],
        },
        GuideSection {
            title: "第 2 步 · 添加路径规则",
            lines: &[
                "· 点「＋ 添加规则」，在规则卡片里填写：名称（可选）、路径（如 /api）、目标主机（通常 127.0.0.1）、目标端口（本机服务实际监听端口）。",
                "· 默认保留完整路径：/api/xxx 转发到后端时仍是 /api/xxx；勾选「去掉路径前缀」后才会去掉 /api 前缀。",
                "· 路径必须以 / 开头，只支持字母 / 数字和 / - _ . ~ @ %，不能重复，不能包含 ..；每条规则可以单独启用或停用。",
                "· 目标端口不能指向 HTTPcore 文件服务主端口，也不能与 Nginx 外部端口相同（回环会形成循环）。",
            ],
        },
        GuideSection {
            title: "第 3 步 · 保存并应用",
            lines: &[
                "· 点「保存并应用」；程序生成 nginx.conf 并先执行 nginx -t 校验，校验失败不会覆盖正在工作的配置。",
                "· 状态变为「运行中」并显示 pid，说明 Nginx 已监听；失败时看页面「错误」、「配置」路径和「设置 → 运行日志」。",
                "· 修改规则、证书或域名后再次点「保存并应用」；需要强制重启时点「重新应用 / 重启 Nginx」。",
            ],
        },
        GuideSection {
            title: "第 4 步 · 验证与访问",
            lines: &[
                "· 用 https://你的域名/路径 访问对应规则；本机服务没启动或目标端口写错时 Nginx 会返回 502 / 504。",
                "· 没有匹配的路径会返回 404，不会误转发到文件服务，这是预期行为；需要根路径时给 / 添加一条规则。",
                "· 启用后 Nginx 端口会由防火墙逻辑自动放行（若接管防火墙）；未接管时请自行确认 Windows 防火墙允许该端口。",
            ],
        },
        GuideSection {
            title: "常见问题",
            lines: &[
                "· 状态「已启用 / 未运行」：查看错误里的 nginx 校验 / 启动日志；常见原因是端口被占用、nginx.exe 路径不对、证书副本读取失败。",
                "· 外部访问 404：检查路径写法和大小写、规则是否启用；location 匹配的是路径前缀。",
                "· 外部访问 502 / 504：目标服务没启动、目标主机或端口不对；目标主机只填主机名 / IP，不要带 http:// 或路径。",
                "· 外部访问不通：检查路由器 / 光猫端口转发、DDNS AAAA 记录、Windows 防火墙和运营商端口封禁。",
            ],
        },
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_cover_all_three_tunnels() {
        for guide in [&IPV6, &FRP, &NGINX] {
            assert!(!guide.title.is_empty());
            assert!(guide.sections.len() >= 4, "{} 教程小节太少", guide.title);
            for sec in guide.sections {
                assert!(!sec.title.is_empty());
                assert!(!sec.lines.is_empty(), "{} / {} 没有正文", guide.title, sec.title);
                assert!(sec.lines.iter().all(|l| !l.trim().is_empty()));
            }
        }
        assert!(IPV6.sections.iter().any(|s| s.lines.iter().any(|l| l.contains("AAAA"))));
        assert!(FRP.sections.iter().any(|s| s.lines.iter().any(|l| l.contains("frpc"))));
        assert!(NGINX.sections.iter().any(|s| s.lines.iter().any(|l| l.contains("nginx -t"))));
    }
}