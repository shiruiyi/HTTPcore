HTTPcore · frp 配置简明说明
============================

适用：HTTPcore 1.29+，内置 frp v0.72.1（frpc.exe / frps.exe）
完整版：仓库 docs/FRP.md

先记住一句话
--------------
frp 有“两端”：frps（服务端，跑在有公网 IP 的机器/服务商节点上）和
frpc（客户端，就是本程序启动的那个）。两端要连上，必须满足：
  地址对、端口对、token 对（如果服务端启用了 token）、隧道名不重复。

本程序的“穿透 → frp”页只负责客户端这一端：生成 frpc.toml、启动/停止 frpc、
显示日志和公网地址。frps 那一端要么自己搭（frp/frps.toml.example），
要么用服务商现成的节点。

不知道每个字段填什么？
--------------------
到对应服务商控制面板**导出/查看你的节点配置（客户端配置）**：
serverAddr、serverPort、Token/user、控制协议、远程端口都以导出配置为准。
隧道创建面板通常只给隧道参数，不一定给 FRPS 连接端口和密钥。


一、Token 到底是什么
--------------------
1) 本程序里的 Token = frp 的 auth.token，是 frpc 和 frps 之间的“暗号”，
   不是 HTTPcore 的配对码，也不是你的账号密码。
2) 服务端 frps.toml 里写：
       auth.method = "token"
       auth.token  = "一串随机字符"
   客户端 frpc.toml 里写同样的值，才能登录成功。
3) 服务商面板里它常叫“访问密钥 / 访问 Token / 用户令牌 / Token”，
   在“用户中心 / 密钥管理 / 隧道详情”里复制。
4) 有的服务商“没有 Token”，通常属于下面几种情况：
   - 公共/测试 frps 根本没启用认证：留空即可，本程序不会写 auth 段；
   - 服务商把用户令牌放在 frp 的 user 字段（例如 LoCyanFrp 的
     user = 用户Token），Token 可能是服务商固定的值或不需要；
   - 服务商要求用自己的专用客户端（SakuraFrp、OpenFrp、ChmlFrp 等），
     认证在客户端内部完成，标准 frpc.toml 里看不到 token；
   - 服务商使用 OIDC/账号绑定，本程序不支持，直接用它的客户端。
5) 安全：token 泄露 = 别人可以用你的隧道额度/远程端口。别截图、别发群；
   怀疑泄露就去面板重置，并同步改 frps.toml 后重启两端。
6) 本程序把 token 写在 data/frp/frpc.toml（明文）里，导出日志时会打码
   token、user（有些服务商把用户令牌放 user）和 STCP/XTCP 访问密码。


二、本程序会生成什么
--------------------
在“穿透 → frp”页填完点“保存并启动”，程序生成 data/frp/frpc.toml，
大致长这样（TCP 隧道）：

    serverAddr = "节点地址"
    serverPort = 7000
    loginFailExit = false
    auth.method = "token"
    auth.token = "服务商访问密钥"
    transport.tls.enable = true

    [[proxies]]
    name = "httpcore"
    type = "tcp"
    localIP = "127.0.0.1"
    localPort = 48620
    remotePort = 10000

要同时映射别的服务，就再加一条（一个本地端口 = 一个服务）：

    [[proxies]]
    name = "minecraft"
    type = "tcp"
    localIP = "127.0.0.1"
    localPort = 25565
    remotePort = 10001

注意：本程序只负责把端口穿透出去，不代理、也不校验其他服务的登录/密钥。
除“本机文件服务”外，游戏 / NAS / 面板等请在该服务自己的后端配置认证方式；
也可以裸奔，但不建议。非文件服务可以自己起名字，服务页按名称显示。
内置远程桌面不是另一个端口：它和文件服务共用主端口（WSS /api/remote/ws），
已在主端口那条 TCP 隧道里，不要再加 3389/RDP 或 type="http" 的连接。

对应关系：
  frps 地址 / 端口  ← 面板的“节点地址 / 节点端口”（多数是 7000）
  Token            ← 面板的“访问密钥 / Token”；没有就留空
  用户标识(user)    ← 少数服务商要求；填了以后代理名会变成 user.name
  隧道类型          ← tcp/udp/http/https/stcp/xtcp；手机远程推荐 TCP
  隧道名称          ← frps 上唯一，默认 httpcore；多台机器要改名
  本地端口          ← 每条连接各填一个：文件服务填 HTTPcore 端口（默认 48620，0=跟随主端口）；
                      映射其他服务填它实际监听的端口；服务商面板照抄这个数
  frps 端口         ← 面板通常不显示，保持默认 7000；没给就别改
  远程端口          ← 面板给的“外网端口”，TCP/UDP 必填
  内置域名/自定义域名 ← HTTP/HTTPS 用；两个都写进 customDomains，可同时填
  子域名/子域后缀    ← 可选；frps 配了 subDomainHost 时用
  加密传输/压缩数据  ← frp 对代理数据再加密/压缩；HTTPS 一般不用再加密
  控制协议          ← tcp 默认；服务商支持时才改 kcp/quic/websocket/wss
  TLS 控制连接      ← 默认开；关掉等于 token 和流量裸奔
  URL 路由/Host重写 ← 只有 http 类型有效；https 是 SNI 透传，不支持
  请求来源          ← 写 metadatas.source；http 还会加 X-Request-Source 头
  访问密码          ← 仅 stcp/xtcp 的 secretKey；访问端 visitor 要填相同值

UDP/STCP/XTCP 的代理配置也能生成，但要注意：
  - UDP 只能映射 UDP 本地服务，HTTPcore 是 TCP/HTTPS，手机端用不上；
  - STCP/XTCP 没有公网地址，需要在访问端再跑 frpc visitor；
    手机 App 不能直接当 visitor，手机远程请用 TCP 或 HTTPS。
本程序不生成 [[visitors]]（访问端）、插件、PROXY protocol、带宽/健康检查配置。


三、创建隧道 + 连接隧道（通用步骤）
----------------------------------
A. 先在服务商面板创建隧道（不要先在本程序里瞎填）：
   1. 注册/实名（国内节点通常要实名；HTTP/HTTPS 用大陆节点通常要备案域名）。
   2. 选节点：优先离你近、支持你要的隧道类型、在线负载低的。
   3. 隧道类型：
      - 推荐 TCP：公网地址是 https://节点地址:远程端口，不需要域名；
      - 或者 HTTPS：需要域名，且 frps 开了 vhostHTTPSPort；
      - 不要选 HTTP：HTTPcore 本地只有 HTTPS，http 隧道会 502/连不上；
      - UDP/STCP/XTCP：用于其他服务或私密访问，手机直连不要选。
   4. 本地地址 127.0.0.1，本地端口填 HTTPcore 的端口（默认 48620，
      以“设置 → 服务器”里显示的为准；本程序默认已经填好，直接照抄到面板）。
   5. TCP/UDP 记下“远程端口”；HTTP/HTTPS 记下“绑定域名”。
   6. 保存后到“隧道详情/配置文件”复制：节点地址、端口、Token/访问密钥。
B. 回到本程序：
   1. “穿透 → frp”，把上面四项填进去；
   2. TCP/UDP 填远程端口；HTTP/HTTPS 填内置域名或自定义域名；
   3. 点“保存并启动”，看页面状态和最近日志；
   4. 日志出现 “start proxy success” / “隧道启动成功” 即连上；
   5. 页面会显示最终地址，手机在外网用这个地址连接。
C. 域名（仅 HTTP/HTTPS 隧道）：
   在域名商处把域名 CNAME 到服务商给的“节点域名”，或用 A 记录指向节点 IP。
   TCP 隧道可以不用域名，直接 https://节点:端口 访问。
D. 防火墙：
   frps 那端要放行 bindPort（TCP 7000）、需要时放行 UDP（kcp/quic）、
   vhost 80/443、以及远程端口段；本机（frpc 这端）不需要开公网入站，
   frpc 是主动往外连的。


四、常见服务商怎么填（以官方文档为准，会变）
------------------------------------------
1) 自建 frps（VPS / 家里的公网机器）
   - 最推荐、最可控。用 frp/frps.toml.example 改好，frps.exe -c frps.toml；
   - token 自己定，至少 16 位随机；frpc 填同一个；
   - 标准 frpc.toml，本程序可完整托管。
2) SakuraFrp（樱花）
   - 面板“用户信息”里复制“访问密钥”；隧道详情给启动参数
     frpc -f 访问密钥:隧道ID；
   - 官方要求用它分发的 frpc（版本号带 sakura），上游 frpc 不保证兼容；
   - 建议用 SakuraFrp 启动器；若坚持本程序托管，把“frpc 路径”指向
     Sakura 版 frpc，但本程序生成的 TOML 不含 sakura_mode 等私有字段，
     可能连不上——先在命令行验证。
3) OpenFrp
   - “访问密钥”+“隧道 ID”，官方客户端是 OpenFrpc（-u 密钥 -p 隧道ID）；
   - 上游 frpc 不兼容它的 -u/-p 启动方式；优先用它的启动器；
     若面板提供“原版 frpc 配置”，按那份配置往本程序里抄。
4) LoCyanFrp（乐青）
   - 面板/配置文件里通常：user = 用户Token，token = 服务商固定值
     （示例写作 LoCyanToken），protocol = tcp，tls_enable = false；
   - 本程序：用户标识填用户Token，Token 填面板给的固定值（没有就留空），
     控制协议 tcp；若面板要求关 TLS，把“控制连接加密”取消；
   - 以“隧道详情 → 配置文件”为准。
5) ChmlFrp（初梦）
   - 用户令牌 + 面板“配置文件”生成的 frpc.ini；
   - 官方推荐 ChmlFrp 启动器；它的配置是 INI/专用客户端，上游 TOML 不保证；
     用启动器最稳。
6) LoliaFRP
   - 隧道详情有“原版 FRPC 配置”，节点 Token 直接填 Token；
   - 支持标准 frpc，可把节点地址/端口/Token/远程端口抄进本程序。
7) FreeFRP / 其他标准 frps 服务商
   - 面板给 token 和节点地址，标准 frpc.toml，直接填即可。
8) 1Panel / 宝塔 / Lucky / frp-panel / AcePanel 自建面板
   - 都是标准 frps，按面板生成的客户端配置填；token 在服务端实例里看。


五、自建 frps 最短路径
---------------------
1. 把 frp/frps.exe 和 frps.toml.example 放到服务器同一目录；
2. 复制一份 frps.toml，改三处：bindPort、auth.token、allowPorts；
3. frps.exe verify -c frps.toml 先自检；
4. frps.exe -c frps.toml 启动；Windows 可用任务计划/NSSM 做服务，
   Linux 用 systemd；
5. 云安全组 + 系统防火墙放行 bindPort、远程端口段；
6. 本程序填：地址=服务器公网 IP/域名，端口=bindPort，Token=frps 的
   auth.token，类型 TCP，远程端口=allowPorts 里的一个；
7. 日志成功即通。可选：webServer 看在线代理（只监听 127.0.0.1）。


六、常见问题
------------
- 登录失败/authorization failed：token 两端不一致，或服务端没启用 token
  但客户端填了；也可能服务商要求专用客户端。
- connection refused / actively refused：目标端口没有监听，或防火墙直接
  拒绝；这不是 token 问题。核对服务商「客户端配置」里的节点地址/端口
  （面板没给端口才用 7000），自建 frps 还要确认进程在跑、bindAddr 是
  0.0.0.0、安全组/防火墙放行；节点只开 websocket/kcp 时切控制协议。
- connection refused/timeout：地址/端口错、安全组没放行、节点要求
  websocket/kcp 而你还用 tcp。
- 隧道名冲突：frps 上已有同名代理；改“隧道名称”，或加“用户标识”。
- 远程端口被占用：换一个远程端口，或看 frps 的 allowPorts。
- 连上了但打不开：TCP 用 https://节点:远程端口；HTTPS 检查域名解析、
  vhostHTTPSPort、frps 的 subDomainHost；HTTPcore 自签证书浏览器会警告，
  手机 App 用证书指纹固定，能正常连。
- 502/连不上且选了 HTTP 类型：HTTPcore 只监听 HTTPS，换 TCP 或 HTTPS。
- 日志在哪：本程序“穿透 → frp”页底部显示最近 12 行；完整文件在
  data/frp/frpc.log。


七、安全提醒
------------
- Token 不是 HTTPcore 的配对码；frp 只负责把流量搬到公网，HTTPcore 的
  HTTPS、配对令牌、客户端签名仍然生效。
- 不要把 frps Dashboard、allowPorts 全开、无 token 的 frps 直接暴露公网。
- 国内节点穿透网页通常要求实名 + 备案域名；TCP 穿透 HTTP(S) 内容可能违规，
  按服务商条款来。
- 服务商条款/端口/客户端要求随时会变，以你面板里的“配置文件”为准。