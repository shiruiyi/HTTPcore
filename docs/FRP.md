# frp 双端配置、Token 与通用服务商指南

> 适用：HTTPcore v1.29.0 基线，内置 **frp v0.72.1（windows_amd64）**。
> 对应文件：`frp/frpc.exe`、`frp/frps.exe`、`frp/frpc.toml.example`、`frp/frps.toml.example`、`frp/README.txt`。
> 本程序只托管 **frpc（客户端）**；frps（服务端）要么自建，要么用服务商节点。

## 0. 先看结论

### 0.1 一分钟版

1. **frp 是双端的**：`frps` 跑在有公网入口的机器/服务商节点上，`frpc` 跑在 HTTPcore 这台电脑上。
2. **Token = frps 的 `auth.token`**，是 frpc ↔ frps 控制连接的共享密钥，**不是** HTTPcore 的配对码/登录密码。
3. Token 在 frp 里**本来就是可选的**：服务端没启用认证、或改用 `user`/专用客户端认证时，客户端留空即可。
4. HTTPcore 只监听 HTTPS，所以**优先用 TCP 隧道**（TLS 原样透传）；要用域名就用 **HTTPS 隧道**；**不要用 HTTP 隧道**（本地没有明文 HTTP）。
5. 正确顺序：**先在服务商面板创建隧道 → 抄下节点地址/端口/Token/远程端口或域名 → 再到本程序「穿透 → frp」填 → 保存并启动 → 看日志**。
6. 服务商如果要求专用客户端（SakuraFrp / OpenFrp / ChmlFrp 等），上游 frpc 不一定能用；优先用它们自己的启动器，或使用面板提供的「原版 FRPC 配置」。
7. **frp 不需要为本机 `local_port` 加入站防火墙规则**：frpc 是从本机主动连 frps（出站），本地那一段走回环；真正对外的是 frps 的 `remote_port`/域名。HTTPcore 的防火墙接管只改入站、保持出站全允许，所以 frp 不受影响；「服务 → frp」页会直接显示这个结论。
7. **不清楚每个字段填什么**：到对应服务商控制面板导出/查看你的**节点配置**；`serverAddr`、`serverPort`、Token/user、控制协议、远程端口都以导出配置为准，不要拿 7000 或面板字段瞎猜。
8. **一个 frpc 可以挂多条连接**：每条连接 = 一个本地端口 → 一个公网入口，例如文件服务 + 游戏服 + NAS 同时映射。条目之间只是共用一个 frps 和服务端参数。内置远程桌面已经包含在「本机文件服务」主端口那条连接里，不需要单独加。
9. **HTTPcore 不替其他服务鉴权**：只有「本机文件服务」和内置「远程桌面」走 HTTPcore 的配对/签名；游戏、NAS、面板等请在该服务后端配置认证，也可以裸奔但不建议。每条非文件连接的服务名称由用户自己起，只是展示标签，不是安全边界。
10. **远程桌面不用单独映射**：内置远程桌面和文件服务共用 HTTPcore 主端口的 WSS 通道（`/api/remote/ws`），已在主端口那条 TCP 隧道里。不要再为它加一条 3389/RDP 或 `type = "http"` 的隧道；局域网/DDNS/frp 的配置细节见 [`REMOTE.md`](REMOTE.md)。

### 0.2 这次双端检查发现并修掉的点

| 端 | 原来的问题 | 现在 |
|---|---|---|
| frpc | 代理名写死 `httpcore`，多台机器/多个隧道会撞名 | 新增「隧道名称」，默认 `httpcore`，空格自动换成 `-` |
| frpc | 没有 `user`，LoCyanFrp 这类把用户令牌放 `user` 的服务商没法填 | 新增「用户标识」 |
| frpc | 控制连接协议只有默认 tcp，服务商要求 kcp/quic/websocket/wss 时没法切 | 新增「控制协议」 |
| frpc | 不能关/显式控制 TLS；老服务商要求关 TLS 时没法配 | 新增「控制连接加密（TLS）」开关，默认开 |
| frpc | 本地端口写死成 HTTPcore 端口，没法映射别的本地服务 | 新增「本地端口」：默认就是 HTTPcore 的实际端口，可改成其他本地服务 |
| frpc | 面板的「内置域名」没有独立字段 | 新增「内置域名」，与自定义域名一起写进 `customDomains`（去重） |
| frpc | 隧道类型只有 tcp/http/https，面板的 UDP/STCP/XTCP 用不了 | 六种类型全部支持：tcp/udp/http/https/stcp/xtcp |
| frpc | 面板的「访问密码」没有对应项 | 新增「访问密码」→ `secretKey`，并支持 `allowUsers` |
| frpc | 面板的「加密传输 / 压缩数据」没对应项 | 新增 `use_encryption` / `use_compression` |
| frpc | 面板的「URL 路由 / Host 重写」没对应项 | 新增 `locations` / `hostHeaderRewrite`（仅 http 类型） |
| frpc | 面板的「请求来源」没对应项 | 新增「请求来源」，写 `metadatas.source`；http 类型还会加 `X-Request-Source` 请求头 |
| frpc | 自定义域名只能填一个 | 支持英文/中文逗号分隔多个，按 `customDomains` 数组生成 |
| frpc | 子域名拼访问地址时直接用 `serverAddr`，服务商节点地址与子域后缀不同就会显示错 | 新增「子域后缀」；留空才回退 `serverAddr` |
| frpc | tcp 远程端口为 0 时仍写 `remotePort = 0`，但启动校验又拒绝 0，前后矛盾 | 生成时不再写 0；启动校验明确要求填服务商给的实际端口 |
| frpc | https 类型若带 `locations`/`hostHeaderRewrite`，frpc v0.72.1 会报 `unknown field` | 生成时按类型过滤，并加真实 `frpc verify` 单元测试 |
| frps | `frps.toml.example` 只有一行 `bindPort = 7000`，没有 token/端口白名单/Dashboard/TLS | 换成完整可用的自建模板（已用 `frps verify` 验证） |
| 文档 | 没有 token 解释、没有面板字段对照、没有服务商差异说明 | 新增本文 + `frp/README.txt` + README 摘要 |
| UI | Token 提示只写「frps 的 auth.token」，不知道服务商叫什么、没有时怎么办 | 提示改成「auth.token / 服务商访问密钥；没有就留空」，并加服务商流程说明 |

> **没有做**的：不生成 `[[visitors]]`（STCP/XTCP 的访问端）、客户端插件、PROXY protocol、带宽限制、健康检查、OIDC。STCP/XTCP 的 **server 端代理**会生成，但访问端仍需另一台设备跑 frpc visitor；原因见 [4.4](#44-本程序不生成的字段及原因)。

### 0.3 v1.36 的固定连接与证书拆分

- **本机文件服务那条连接由程序托管**：永远存在且只有一条；服务名称固定显示「本机文件服务」，
  类型固定 `tcp`，本地地址固定 `127.0.0.1`，本地端口固定 = HTTPcore 主端口（配置里存 0，
  主端口改了自动跟随）；界面置灰、不能删除。其他连接完全自定义。
- **「隧道名称」输入框**（类型下拉左边）加了灰色提示「创建隧道时填写的名称」，并写明它就是
  服务商面板创建隧道时填的名字、frps 上必须唯一；自定义连接同样有这条提示。
- **证书拆成两套**：DDNS 主证书（自签 / Let's Encrypt / 导入）和 **frp 每条连接自己的证书**
  （自签默认 / 手工导入，**不支持 Let's Encrypt**），在「证书」页分开显示与配置。frp 证书按
  连接独立存放 `data/tls/frp/<连接 id>/`，按 SNI 匹配连接自己的域名；裸 IP/节点域名入口仍用
  主证书。详见 [`CERT.md`](CERT.md) 第 0 节。
- **tcp 连接也可以填「自定义域名 / 内置域名」**：这两项在 tcp 下不会写进 `frpc.toml`（frp 的
  `customDomains` 只对 http/https 生效），但会写进这条连接的证书 SAN，用来按域名（SNI）选中
  它自己的证书。所以「裸 IP + tcp」的连接，证书永远是 DDNS 主证书；想要这条连接自己的证书，
  就把它对外使用的域名填进去（域名解析到 frps 即可）。两条连接声明同一个域名会互相抢证书，
  frp 页会标红。
- **敏感配置加密**：token、STCP 密码、证书/私钥、设备签名密钥全部密文落盘（Windows DPAPI）；
  `frpc.toml` 里只留 `{{ .Envs.XXX }}` 模板，凭据在拉起 frpc 时通过环境变量注入。

---

## 1. 两端、端口与数据流

```
手机 / 浏览器
   │  HTTPS（或 WSS）
   ▼
frps（公网 IP 或服务商节点）
   │  控制连接：bindPort（默认 7000，TCP/UDP）
   │  数据通道：frp 隧道
   ▼
frpc（HTTPcore 这台电脑，程序自动拉起）
   │  HTTPS
   ▼
HTTPcore 服务 127.0.0.1:48620（默认端口，可在「设置 → 服务器」改）
```

| 角色 | 跑在哪 | 谁负责 | 关键配置 |
|---|---|---|---|
| `frps` | 有公网 IP 的 VPS / 服务商节点 | 你（自建）或服务商 | `bindPort`、`auth.token`、`allowPorts`、`vhostHTTPSPort`、`subDomainHost` |
| `frpc` | HTTPcore 所在电脑 | **本程序** | `serverAddr`、`serverPort`、`auth.token`/`user`、`[[proxies]]` |
| HTTPcore | 同一台电脑 | 本程序 | 监听端口（默认 48620）、HTTPS 证书 |

- **控制连接**：frpc 主动连 frps 的 `bindPort`，方向是「内网 → 公网」，所以本机**不需要**开公网入站端口。
- **数据连接**：TCP 隧道用 `remotePort`；HTTP/HTTPS 隧道用 frps 的 `vhostHTTPPort`/`vhostHTTPSPort` 按域名分流。
- **两端都要对**：地址/端口对、token（如果启用了）对、代理名不重复、远程端口在 `allowPorts` 内。

---

## 2. Token 到底是什么

### 2.1 三个“Token”别混

| 名称 | 配在哪 | 作用 | 泄露会怎样 |
|---|---|---|---|
| **HTTPcore 配对令牌**（Bearer token） | 手机配对后自动保存 | 调 HTTPcore 的 API/WS | 别人能读写你的文件/消息（还有客户端签名兜底） |
| **frp `auth.token`** | `frps.toml` 和 `frpc.toml` **两端相同** | 证明 frpc 有权连 frps | 别人能用你的 frps 开隧道、占端口/流量 |
| **服务商账号密码** | 服务商网页登录 | 登录面板 | 账号被接管；和 frp token 不是一回事 |

> 服务商面板里的「访问密钥 / Token / 用户令牌」通常就是 **frp `auth.token`**；但个别服务商把它放在 `user` 字段，见 [2.3](#23-为什么有的服务商没有-token)。

### 2.2 frp token 的规则（v0.72.1）

服务端 `frps.toml`：

```toml
auth.method = "token"          # 默认就是 token，可以不写
auth.token  = "至少16位随机串"   # 不写 = 不校验 token
```

客户端 `frpc.toml`：

```toml
auth.method = "token"
auth.token  = "和 frps 完全一样的值"
```

- 两端值**必须逐字符一致**（大小写、空格都算）。
- `auth.token` 也可以用 `auth.tokenSource` 从文件读（本程序不生成，手动改配置才用）。
- `auth.method = "oidc"` 是另一套 OIDC 认证；本程序不支持，别把 OIDC 的字段硬填进 Token。
- **没有 token 时**：本程序不写 `auth` 段，frpc 用默认的「token 方式 + 空 token」去连；frps 如果也没配 token，就能连上。
- **Token 不是代理名的前缀**：想让代理名带用户前缀，用 `user`（见下）。

### 2.3 为什么有的服务商“没有 Token”

这不是 bug，常见有 5 种情况：

1. **服务端没启用认证**：公共/测试 frps 为了降低门槛不配 `auth.token`。客户端留空即可。
2. **服务商把用户令牌放在 `user`**：例如 LoCyanFrp 的官方配置示例是
   `user = 用户Token`、`token = 服务商固定值`。这时本程序「用户标识」填用户 Token，「Token」填面板给的固定值（没有就留空）。
3. **服务商用自己的专用客户端**：SakuraFrp、OpenFrp、ChmlFrp 等对 frp 做了二次开发，认证在客户端内部完成，标准 `frpc.toml` 里看不到 token。上游 frpc 不保证兼容。
4. **账号绑定 / 面板下发配置**：服务商只允许它的客户端登录，配置由服务端下发；标准 frpc 连不上。
5. **OIDC / 企业 SSO**：用 `auth.method = "oidc"`，需要 IdP 参数；本程序不支持。

判断方法：看服务商「配置文件/启动命令」里有没有 `token` 或 `-u`/`-f`：

- 有 `token = "..."` → 填到本程序 **Token**；
- 有 `user = "..."` → 填到 **用户标识**，Token 看同一份配置；
- 只有 `-f 密钥:隧道ID` / `-u 密钥 -p 隧道ID` → 专用客户端，别硬套本程序；
- 什么都没有 → 先留空试连，日志会告诉你是不是认证失败。

### 2.4 本程序 Token 输入框怎么填

| 服务商给的叫法 | 本程序字段 | 备注 |
|---|---|---|
| 访问密钥 / 访问 Token / Token / 用户令牌（在“配置文件”里是 `token =`） | **Token** | 最常见的填法 |
| `user = 用户Token`（LoCyanFrp 等） | **用户标识** | 同时看 `token =` 填 **Token** |
| 没有 / 空 / “无需认证” | 留空 | 页面会提示「仅当 frps 没启用 auth.token 时才可以」 |
| 账号密码 / OIDC | 不填 | 用服务商专用客户端 |

### 2.5 生成与轮换

生成一个 32 位十六进制串（PowerShell）：

```powershell
powershell -NoProfile -Command "-join ((1..32) | ForEach-Object { '{0:x}' -f (Get-Random -Max 16) })"
```

轮换步骤：

1. 改 `frps.toml` 的 `auth.token`；
2. 重启 frps；
3. 把新值填到每个 frpc（本程序 → 保存并启动）；
4. 确认日志重新出现 `start proxy success`；
5. 旧 token 立即作废。

> 本程序把 token 写在 `data/frp/frpc.toml`（明文）。导出运行日志时会打码（`***`），但本机文件仍要按凭据保护。

---

## 3. 服务端 frps（自建）

### 3.1 最小可用

```toml
bindPort = 7000
auth.token = "换成至少16位随机串"
```

只有 TCP 隧道时，这三行就够；但**公网暴露 `bindPort` 且不设 `allowPorts`** 等于把 frps 借给别人开代理，强烈建议看 3.2。

### 3.2 完整模板（`frp/frps.toml.example`）

```toml
bindAddr = "0.0.0.0"
bindPort = 7000

auth.method = "token"
auth.token = "请换成至少16位随机字符串"

allowPorts = [
  { start = 10000, end = 10100 },
  { single = 48620 },
]
maxPortsPerClient = 8

# 需要 HTTP/HTTPS 隧道时再开：
# vhostHTTPPort = 80
# vhostHTTPSPort = 443
# subDomainHost = "frp.example.com"

# Dashboard 只监听本机：
webServer.addr = "127.0.0.1"
webServer.port = 7500
webServer.user = "admin"
webServer.password = "请换成强密码"

transport.tls.force = true
log.to = "./frps.log"
log.level = "info"
log.maxDays = 7
```

### 3.3 frps 字段逐项

| 字段 | 默认 | 说明 | 建议 |
|---|---|---|---|
| `bindAddr` | `0.0.0.0` | frpc 连接监听地址 | 公网机器用 `0.0.0.0`；只给内网用可 `127.0.0.1` |
| `bindPort` | `7000` | 控制端口（TCP） | 安全组/防火墙放行；可改非默认降低扫描 |
| `kcpBindPort` | 未启用 | KCP 控制端口（UDP） | 客户端用 kcp 时才需要，放行 UDP |
| `quicBindPort` | 未启用 | QUIC 控制端口（UDP） | 客户端用 quic 时才需要，放行 UDP |
| `proxyBindAddr` | 同 `bindAddr` | 代理数据监听地址 | 一般不用改 |
| `vhostHTTPPort` | 未启用 | HTTP 隧道入口 | 用 http 代理才需要；80 被占可改 8080 |
| `vhostHTTPSPort` | 未启用 | HTTPS 隧道入口 | 用 https 代理才需要；443 被占可改 8443 |
| `subDomainHost` | 空 | 子域后缀 | 用 `subdomain` 时必配，客户端拼出 `xxx.subDomainHost` |
| `auth.method` | `token` | 认证方式 | 保持 token；OIDC 场景看官方文档 |
| `auth.token` | 空 | 共享密钥 | **必填**；至少 16 位随机；客户端一致 |
| `auth.tokenSource` | 空 | 从文件读 token | 不想把 token 写进配置文件时用（与 `auth.token` 互斥） |
| `allowPorts` | 不限 | 允许注册的远程端口 | **强烈建议配**；只放行实际要用的端口/段 |
| `maxPortsPerClient` | 不限 | 单客户端最大代理数 | 建议 4–8，防止 token 被滥用 |
| `webServer.*` | 未启用 | Dashboard（在线代理/流量） | 只监听 `127.0.0.1`，用 SSH 隧道看；别公网裸奔 |
| `transport.tls.force` | `false` | 只接受 TLS 客户端 | 建议 `true`（frp v0.50+ 客户端默认开 TLS） |
| `transport.maxPoolCount` | `5` | 客户端连接池上限 | 一般不用改 |
| `log.to` | 控制台 | 日志文件 | 自建建议落文件 + 轮转 |
| `log.level` | `info` | 日志级别 | 排错临时 `debug`，别长期开 |
| `udpPacketSize` | `1500` | UDP 包大小 | 用 UDP 代理时两端一致 |

> 服务商的“创建隧道”面板通常只给隧道参数，**不给 frps 端口**；客户端填地址后端口保持默认 `7000` 即可。只有服务商的“客户端配置”里明确写了别的端口时才改。面板里也没有 Token 时，说明认证在它的客户端/账号层，按 [2.3](#23-为什么有的服务商没有-token) 处理。

### 3.4 启动方式

**Windows（本仓库自带 `frps.exe`）**

```powershell
cd E:\HTTPcore\frp
copy frps.toml.example frps.toml
notepad frps.toml          # 改 token / allowPorts
.\frps.exe verify -c frps.toml
.\frps.exe -c frps.toml
```

防火墙放行（管理员 PowerShell）：

```powershell
New-NetFirewallRule -DisplayName "frps" -Direction Inbound -Protocol TCP -LocalPort 7000 -Action Allow
New-NetFirewallRule -DisplayName "frps-remote" -Direction Inbound -Protocol TCP -LocalPort 10000-10100 -Action Allow
```

开机自启可用「任务计划程序」或 NSSM 把 `frps.exe -c frps.toml` 注册成服务；不要用 `start` 弹个黑框了事。

**Linux（systemd）**

```ini
# /etc/systemd/system/frps.service
[Unit]
Description=frp server
After=network.target

[Service]
Type=simple
ExecStart=/usr/local/bin/frps -c /etc/frp/frps.toml
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now frps
sudo systemctl status frps
```

**Docker（官方镜像）**

```bash
docker run -d --name frps --restart unless-stopped \
  -p 7000:7000 -p 10000-10100:10000-10100 \
  -v /etc/frp/frps.toml:/frps.toml \
  fatedier/frps:v0.72.1 -c /frps.toml
```

### 3.5 自建检查清单

- [ ] 云服务器安全组 + 系统防火墙放行 `bindPort`、远程端口段；用 kcp/quic 再放行对应 UDP。
- [ ] `auth.token` 已改，且和每个 frpc 一致。
- [ ] `allowPorts` 只放行实际端口，没写「全开」。
- [ ] Dashboard 只监听 `127.0.0.1`（或干脆不开）。
- [ ] 用 `frps verify -c` 自检过。
- [ ] 日志落盘且轮转，知道去哪看。
- [ ] frp 版本与客户端大版本接近（本程序内置 v0.72.1）。

---

## 4. 客户端 frpc（本程序生成）

### 4.1 生成规则

本程序在「穿透 → frp」点「保存并启动」时：

1. 逐条校验**启用中**的连接（地址、远程端口/域名、URL 路由格式、名称不重复、wss+TLS 冲突等）；
2. 生成 `data/frp/frpc.toml`（覆盖旧文件）：**每条启用的连接写一个 `[[proxies]]`**；
3. 启动 `frpc.exe -c <该文件>`，stdout/stderr 写到 `data/frp/frpc.log`；
4. 页面显示状态、pid、最近 12 行日志和每条连接的公网地址。

生成时**只写你填了的东西**：

- Token 空 → 不写 `auth` 段；
- 加密/压缩没勾 → 不写；
- TLS 总是显式写出（`true`/`false`），排错时不用猜默认值；
- 每条连接的本地端口独立：`0` = 跟随 HTTPcore 主端口（文件服务），其他数字 = 映射那个本地端口对应的服务；
- 停用的连接不写进 `frpc.toml`，但配置保留；
- 内置域名 + 自定义域名 → 合并去重后写 `customDomains`；
- `https` 类型 → 自动丢弃 `locations` / `hostHeaderRewrite` / `requestHeaders`（frpc 不认识这些字段）；
- `tcp/udp` 且远程端口 0 → 不写 `remotePort`（但启动校验会要求填，避免你不知道随机端口）；
- `stcp/xtcp` → 写 `secretKey` / `allowUsers`，不写远程端口和域名；
- 请求来源 → 所有类型写 `metadatas.source`；`http` 类型再加 `requestHeaders.set.X-Request-Source`。

> **服务名称**由用户自己填（例如「我的世界」「远程桌面」「NAS 面板」），只用于 HTTPcore
> 的界面展示和筛选，不会写进 `frpc.toml`。映射 HTTPcore 主端口的那条固定显示「本机文件服务」。
> 名称**不代表鉴权**：只有本机文件服务由 HTTPcore 的配对/签名保护，其他服务必须由服务自己的
> 后端配置登录密码、访问密钥或来源限制。

### 4.2 完整示例（TCP）

```toml
serverAddr = "frp.example.com"
serverPort = 7000
loginFailExit = false

# 可选：用户命名空间 / 某些服务商的用户令牌
user = "alice"

auth.method = "token"
auth.token = "和 frps 一致"

transport.protocol = "kcp"        # 仅当不是 tcp 才写
transport.tls.enable = true       # 总是显式写出（默认开）

[[proxies]]
name = "httpcore"
type = "tcp"
localIP = "127.0.0.1"
localPort = 48620
remotePort = 10000
transport.useEncryption = true
transport.useCompression = true
metadatas.source = "frp_node_1"
```

同一个 frpc 映射多条连接（一个本地端口对应一个服务）：

```toml
# 第 1 条：本机文件服务（HTTPcore）
[[proxies]]
name = "httpcore"
type = "tcp"
localIP = "127.0.0.1"
localPort = 48620
remotePort = 10000

# 第 2 条：游戏服 / 远程桌面 / NAS 等（示例为 Minecraft）
# HTTPcore 只负责穿透；这里的服务必须自己配置登录/白名单/密钥。
[[proxies]]
name = "minecraft"
type = "tcp"
localIP = "127.0.0.1"
localPort = 25565
remotePort = 10001
```

HTTPS 隧道（域名）示例：

```toml
[[proxies]]
name = "httpcore-web"
type = "https"
localIP = "127.0.0.1"
localPort = 48620
# 面板的“内置域名”和“自定义域名”都进 customDomains，可同时写
customDomains = ["abc.provider.com", "home.example.com"]
subdomain = "home"                 # 可选：frps 配了 subDomainHost 时用
```

HTTP 隧道（仅当本地有明文 HTTP 入口）：

```toml
[[proxies]]
name = "httpcore-http"
type = "http"
localIP = "127.0.0.1"
localPort = 8080                   # 本程序里默认就是 HTTPcore 的实际端口
customDomains = ["plain.example.com"]
locations = ["/", "/pic"]
hostHeaderRewrite = "dev.example.com"
requestHeaders.set.X-Request-Source = "frp_node_1"   # “请求来源”
```

UDP 隧道（映射其他 UDP 服务，不是 HTTPcore）：

```toml
[[proxies]]
name = "udp-service"
type = "udp"
localIP = "127.0.0.1"
localPort = 25565
remotePort = 10001
```

STCP / XTCP（私密访问；访问端还要跑 frpc visitor）：

```toml
[[proxies]]
name = "httpcore-private"
type = "stcp"                      # 或 xtcp
localIP = "127.0.0.1"
localPort = 48620
secretKey = "访问密码"
allowUsers = ["alice", "*"]        # 可选；空 = 同一 user 下的 visitor
```

### 4.3 frpc 字段逐项

| 字段 | 本程序对应 | 说明 |
|---|---|---|
| `serverAddr` | frps 地址 | 域名或 IP，**不要带 `https://` 和端口** |
| `serverPort` | frps 端口 | 服务商面板通常**不显示**；默认 7000，面板没给就保持默认，给了别的才改 |
| `loginFailExit` | 固定 `false` | 第一次登录失败不退出，frps 掉线自动重试 |
| `user` | 用户标识 | 可选；frps 把代理名改成 `{user}.{name}`；部分服务商放用户令牌 |
| `auth.method` | Token 非空时写 | 默认 token |
| `auth.token` | Token | 两端一致；空则不写 |
| `transport.protocol` | 控制协议 | tcp/kcp/quic/websocket/wss；默认 tcp |
| `transport.tls.enable` | 控制连接加密 | 默认 true；显式写出；只有服务商明确要求才关 |
| `name` | 隧道名称 | frps 上唯一；默认 `httpcore`；**填服务商面板创建隧道时写的名字**（界面灰色提示：创建隧道时填写的名称） |
| `type` | 隧道类型 | tcp/udp/http/https/stcp/xtcp；**文件服务那条固定 tcp，不可改** |
| `localIP` | 本地地址 | 一般 `127.0.0.1`；文件服务那条固定回环 |
| `localPort` | 本地端口 | 普通连接：填这个本地服务实际监听的端口；**文件服务那条固定跟随 HTTPcore 主端口**（改主端口会自动跟过来，不能手改） |
| `remotePort` | 远程端口 | tcp/udp 必填；服务商面板给的外网端口 |
| `customDomains` | 内置域名 + 自定义域名 | 两个字段合并去重后写；多个逗号分隔 |
| `subdomain` | 子域名 | 可选；需 frps 配 `subDomainHost` |
| `transport.useEncryption` | 加密传输 | 代理数据再加密；HTTPS 一般不用 |
| `transport.useCompression` | 压缩数据 | 省流量、增延迟；静态资源收益大 |
| `locations` | URL 路由 | **仅 http**；每项以 `/` 开头 |
| `hostHeaderRewrite` | Host 重写 | **仅 http**；https 是 SNI 透传，改不了 Host |
| `requestHeaders.set.X-Request-Source` | 请求来源 | **仅 http**；本程序自动加这个请求头 |
| `metadatas.source` | 请求来源 | 所有类型都写；给 frps 服务端插件读 |
| `secretKey` | 访问密码 | 仅 STCP/XTCP；访问端要填相同值 |
| `allowUsers` | 允许访问用户 | 仅 STCP/XTCP；逗号分隔，空 = 同一 user |
| 命令行 `extra_args` | 额外参数 | 本程序按空白切分追加；复杂参数/引号会拆错，**不要在这里放 token** |

### 4.4 本程序不生成的字段及原因

| 字段 | 为什么不做 |
|---|---|
| `[[visitors]]` | STCP/XTCP 的访问端；需要另一台设备跑 frpc（手机 App 不能直接当 visitor） |
| `plugin` / `plugin_*` | 会把本地端口换成插件处理，和 HTTPcore 的 TLS 监听冲突 |
| `transport.proxyProtocolVersion` | HTTPcore 的 TLS 监听不解析 PROXY protocol，开了会直接握手失败 |
| `transport.bandwidthLimit` | 服务商面板/套餐通常已限速；需要时手动改配置 |
| `healthCheck` | 可加，但 HTTPcore 进程本身挂了 frpc 也连不上；本程序只做基础校验 |
| `auth.method = "oidc"` | 需要 IdP 参数，UI 没有对应输入；用服务商客户端 |
| 服务鉴权（`plugin`、登录页、访问密钥） | 不是 frp 的职责。HTTPcore 只穿透端口，认证必须由被映射的服务自己做 |

> UDP / STCP / XTCP **代理本身**已经支持（见 4.2 示例），只是 HTTPcore 的手机端直连场景推荐 tcp/https；STCP/XTCP 还需要访问端 visitor。

### 4.5 文件位置与手动自检

| 文件 | 位置 |
|---|---|
| 生成的客户端配置 | `data/frp/frpc.toml`（程序数据目录，通常是 exe 同级的 `data`） |
| 客户端日志 | `data/frp/frpc.log` |
| 服务端示例 | 程序目录 `frp/frps.toml.example` |
| 客户端示例 | 程序目录 `frp/frpc.toml.example` |
| 简明说明 | 程序目录 `frp/README.txt`（页面「配置 / 服务商说明」按钮直接打开） |

手动检查生成结果：

```powershell
cd <程序目录>\frp
.\frpc.exe verify -c ..\data\frp\frpc.toml
```

`verify` 只检查语法/字段名，不联网；能不能登录要看 frpc 日志。

---

## 5. 面板字段 ↔ 本程序 ↔ frpc.toml

对照你给的表（`table_20261214..csv`）：

| 面板分类 | 面板字段 | 面板含义 | 本程序字段 | frpc.toml | 要不要改 / 注意 |
|---|---|---|---|---|---|
| 基础 | 隧道名称 | 3–15 字符，中英文/数字/下划线 | 隧道名称 | `name` | 已支持；默认 `httpcore`，多台机器要改，空格自动换 `-` |
| 基础 | 隧道类型 | TCP/UDP/HTTP/HTTPS/STCP/XTCP | 隧道类型 | `type` | 六种都支持；HTTPcore 手机端选 **TCP** 最稳，HTTPS 需域名；HTTP 要求本地明文；UDP/STCP/XTCP 用于其他服务/私密访问 |
| 基础 | 本地地址 | 默认 `127.0.0.1` | 本地地址 | `localIP` | 已支持 |
| 基础 | 本地端口 | 本地服务端口（如 80） | 本地端口 | `localPort` | 程序默认已填 HTTPcore 的实际端口；**服务商面板的本地端口照抄这个数** |
| 基础 | 远程端口 | 外网访问端口 | 远程端口 | `remotePort` | 已支持；TCP/UDP 必填；服务商面板给什么填什么 |
| 基础 | 内置域名（可选） | 系统解析的子域名/服务商域名 | 内置域名 | `customDomains` | 已支持；与自定义域名合并去重，可同时填 |
| 基础 | 自定义域名（可选） | 自己的域名 | 自定义域名 | `customDomains` | 已支持多个（逗号分隔） |
| 高级 | 加密传输 | 提高安全性但增加消耗 | 加密传输 | `transport.useEncryption` | 已支持；HTTPS 流量已加密，一般不用再开 |
| 高级 | 压缩数据 | 降流量但增延迟 | 压缩数据 | `transport.useCompression` | 已支持；文本/静态资源收益大，视频/图片收益小 |
| 高级 | URL 路由 | 仅 HTTP，指定转发路径 | URL 路由 | `locations` | 已支持（仅 http）；每项 `/` 开头 |
| 高级 | Host 重写 | 仅 HTTP，改 Host 头 | Host 重写 | `hostHeaderRewrite` | 已支持（仅 http）；https 透传不支持，填了也不会生成 |
| 高级 | 请求来源 | 给后端区分请求来源 | 请求来源 | `metadatas.source` + `requestHeaders.set.X-Request-Source` | 所有类型写元数据；http 还会加请求头。**不是 frp 的固定字段名**，服务商插件/后端要按约定读 |
| 高级 | 访问密码 | 仅 STCP/XTCP，访客连接密码 | 访问密码 | `secretKey` | 已支持；访问端 visitor 要填相同值，手机 App 不能直接当 visitor |

**结论**：面板里真正需要你在本程序填的，是：地址、frps 端口（默认 7000，面板没给就不用改）、Token（如果有），以及**每条连接**的隧道名、隧道类型、本地端口、远程端口/域名。多条连接共用同一组 frps 参数；映射其他服务时各填各的本地端口。只有 STCP/XTCP 才需要「访问密码」，HTTPcore 的 TCP/HTTPS 场景用不到。

---

## 6. 创建隧道 + 连接隧道（照做）

### 6.1 选哪种隧道

| 隧道类型 | 公网访问形式 | 需要域名 | 适合 HTTPcore？ |
|---|---|---|---|
| **TCP** | `https://节点:远程端口` | 否 | ✅ **首选**：TLS 原样透传，手机 App 直接连 |
| **HTTPS** | `https://你的域名` | 是 | ✅ 可用：frps 按 SNI 分流；不能改 Host |
| HTTP | `http://你的域名` | 是 | ❌ 本地必须是明文 HTTP；HTTPcore 只有 HTTPS |
| UDP | `节点:远程端口/UDP` | 否 | ⚠️ 配置能生成，但 HTTPcore 是 TCP/HTTPS；只用于映射其他 UDP 服务 |
| STCP / XTCP | 访问端也要 frpc | 否 | ⚠️ 配置能生成，但没有公网地址；需要另一台设备跑 visitor，手机 App 不能直接当 visitor |

> 每条连接单独填「本地端口」：文件服务填 HTTPcore 的实际端口（48620，或 0 跟随主端口）；映射其他本地服务时填那个服务自己的端口，**服务商面板填同一个数**。其他服务的认证由它自己的后端负责。
>
> **TCP + HTTPS 勾选**：映射的对象自己就是 HTTPS（NAS 面板、其他 HTTPcore、带证书的 Web 后台）时，在连接行勾上「HTTPS」，公网地址就按 `https://节点:远程端口` 展示；没勾时只显示 `节点:远程端口`，不冒充协议。frp 的 tcp 类型只做端口透传，TLS 由后端自己终止，**这个勾选不会改写 frpc.toml**。
>
> **字段不再藏起来**：连接编辑行会把内置域名、自定义域名、子域名、URL 路由、Host 重写、访问密码、加密/压缩全部列出来（和服务商面板一致），当前隧道类型用不到的字段置灰并标注「仅 HTTP」「仅 STCP/XTCP」等，避免"填了却不生效"。

### 6.2 TCP 隧道（推荐流程）

1. **面板创建**：类型 TCP；本地地址 `127.0.0.1`；本地端口 = HTTPcore 端口（默认 48620）；远程端口选面板给的空闲端口（或随机后记下）。
2. **抄参数**：节点地址（`serverAddr`）、节点端口（面板通常不显示，保持默认 7000；给了别的才改）、Token/访问密钥、远程端口。**不确定字段去哪找，就在服务商控制面板导出节点配置查看**；导出配置里的 `serverAddr/serverPort/auth/user` 才是准的。
3. **本程序填写**：穿透 → frp → 地址/端口/Token，再在「frp 连接」里给文件服务那条连接填类型 TCP/远程端口 → 保存并启动。
4. **看日志**：出现 `start proxy success`（或服务商自定义的“启动成功”）即通。
5. **验证**：浏览器打开 `https://节点:远程端口`。自签证书会提示不安全，选继续；手机 App 走证书指纹固定，不受浏览器警告影响。
6. **手机端**：同一局域网先配对；离开局域网后 App 会按「局域网 → DDNS → frp → 手动」选路（`/api/info` 下发 frp 地址）。

### 6.3 HTTPS 隧道（域名流程）

1. **面板创建**：类型 HTTPS；本地 `127.0.0.1:48620`；绑定域名（服务商要求已备案/已验证）。
2. **DNS**：域名 CNAME 到服务商给的节点域名（或 A 到节点 IP）。服务商给的是子域后缀时，用「子域名 + 子域后缀」拼。
3. **frps 侧**：自建时要 `vhostHTTPSPort`（默认 443）和 `subDomainHost`；服务商节点通常已配好。
4. **本程序填写**：类型 HTTPS；内置域名（服务商分配）或自定义域名；Token；保存并启动。
5. **验证**：`https://你的域名`；如果 404/证书不对，先查 DNS 和 `subDomainHost`。

### 6.4 域名解析速查

| 记录 | 主机记录 | 值 | 用在哪 |
|---|---|---|---|
| CNAME | `home`（或 `@`/`www`） | 服务商节点域名 | HTTPS/HTTP 隧道最常用 |
| A | `home` | 节点公网 IPv4 | 节点只给 IP 时 |
| AAAA | `home` | 节点公网 IPv6 | 节点支持 IPv6 时 |

> TCP 隧道**可以不用域名**，直接 `https://节点:远程端口`；域名只影响“好不好记”，不影响连通性。

### 6.5 本机/服务端防火墙

| 位置 | 要放行 |
|---|---|
| frps 云安全组 | `bindPort`（TCP）、kcp/quic（UDP，若用）、`vhostHTTPPort`/`vhostHTTPSPort`、远程端口段 |
| frps 系统防火墙 | 同上 |
| 本机（frpc） | **不需要**公网入站；frpc 主动出站即可。本机 Windows 防火墙只需放行 HTTPcore 自己的端口给局域网 |

### 6.6 证书与 HTTPS：frp 只管透传，别为它单独折腾

- **TCP 隧道不改 TLS**：证书仍由本机 HTTPcore 提供。浏览器访问 `https://节点:远程端口`
  时证书是签给域名的、与「节点 IP/端口」对不上，所以**一定会提示不受信任**——正常现象；
  手机 App 用证书指纹固定，连接照常安全，不受浏览器警告影响。
- **HTTPS/http 隧道**：TLS 在 frps/服务商侧终结，证书由服务商或你的 frps 配置决定，
  和本机证书无关；这种模式不要指望「本机自动证书」生效。
- **想让浏览器也绿锁**（必须是公网地址 = 证书域名）：
  1. 自己的域名 + 自建 frps：域名 A/CNAME 指到 frps，证书页把「域名」设成它
     （DNS-01 可自动签），frp 用 tcp 透传；
  2. 同时要 DDNS 域名和 frp 域名都绿锁：用 acme.sh/certbot 签一张**多域名证书**，
     在证书页「导入证书链 + 私钥」；
  3. 免费服务商分配的域名（`*.sakurafrp.com` 等）你没有 DNS 控制权，签不了公共证书，
     保持自签即可。
- **一条自动证书只覆盖一个域名**，别指望它同时认 DDNS 和 frp 两个名字。
- **切换线路不会影响 App 认证**：证书属于服务器本身，局域网/DDNS/frp 走的是同一张证书；
  frp tcp 只是原样转发。只有「换证书」（自签↔自动、导入、过期回退）才会换指纹，
  需要手机重新配对一次；自动 Let's Encrypt 的常规续期会由 App 自动更新指纹。

**保存并启动前会自动检查这些「会互相顶掉」的冲突**（页面动作条下方标红，并阻止启动）：

| 冲突 | 结果 | 怎么改 |
|---|---|---|
| 代理名重复 | frps 上同名代理互相顶掉 | 给其中一条改名（默认会自动编号） |
| 两条 tcp/udp 远程端口相同 | 只有一条能连上 | 换一个远程端口 |
| 两条同类型 http/https 域名 + URL 路由相同 | frps 拒绝/冲突 | 换域名，或给 http 隧道分不同 `locations` |
| frp 域名和 IPv6 DDNS 域名相同 | 同一个域名两种解析来源，忽好忽坏 | frp 用另一个二级域名（如 `frp.example.com`） |

> 这些检查只拦「确定撞车」的配置，不会拦合法的同本地端口多入口、同域名不同路径。
> tcp/udp 隧道本身不记录公网域名（只有 `节点:端口`），所以「你给节点端口另绑的域名」程序查不到：
> 自己注意别把同一个域名同时用于 IPv6 DDNS 和 frp 入口。

---

## 7. 通用服务商覆盖

> 服务商政策/客户端/端口随时会变，**以你面板里的「配置文件 / 隧道详情」为准**。下表是 2026-12 的常见情况。

| 服务商 | Token 叫什么 / 在哪 | 客户端 | 上游 frpc 兼容 | 本程序建议 |
|---|---|---|---|---|
| **自建 frps** | 自己定 `auth.token` | 上游 frpc | ✅ | 完整托管，最推荐 |
| **SakuraFrp 樱花** | 访问密钥（用户信息页） | Sakura 版 frpc / 启动器 | ⚠️ 官方不支持上游 | 用启动器；或用其 frpc 但本程序 TOML 不含私有字段，先命令行验证 |
| **OpenFrp** | 访问密钥 + 隧道 ID | OpenFrpc（`-u`/`-p`） | ⚠️ 需专用客户端 | 用启动器；有“原版配置”就照抄 |
| **LoCyanFrp 乐青** | 用户 Token（`user`）+ 固定 token | 上游/其纯应用 | ✅ 通常可用 | 用户标识填用户 Token，Token 按配置，协议 tcp，必要时关 TLS |
| **ChmlFrp 初梦** | 用户令牌 | ChmlFrp 客户端 / 生成 ini | ⚠️ 不保证 | 用启动器最稳 |
| **LoliaFRP** | 节点 Token | 原版 frpc / CLI | ✅ | 隧道详情有“原版 FRPC 配置”，直接抄 |
| **FreeFRP / 标准 frps** | 面板 token | 上游 frpc | ✅ | 直接填 |
| **1Panel / 宝塔 / Lucky / frp-panel / AcePanel** | 服务端实例里的 token | 上游 frpc | ✅ | 自建标准 frps，按面板配置填 |

> 「原生 frpc 兼容」的判断标准很简单：服务商给你的配置里只有 `serverAddr/serverPort/auth/user/[[proxies]]` 这些标准字段。只要它提供“原版 frpc 配置”，本程序就能按表照抄；如果它只给 `-f` / `-u -p` 或私有 ini，就用它自己的启动器。

### 7.1 自建 frps

见 [3.4](#34-启动方式)。frpc 端只需要：地址、端口、token、远程端口。

### 7.2 SakuraFrp（樱花）

- 面板「用户信息 → 查看访问密钥」拿 **访问密钥**；它不是账号密码。
- 创建隧道：隧道管理 → 新建 → 类型 TCP → 本地 `127.0.0.1:48620` → 记下节点、远程端口。
- 官方连接方式：`frpc -f 访问密钥:隧道ID`（Sakura 版 frpc / 启动器）。
- 官方明确要求客户端版本带 `sakura`；上游 frpc 会失去优化/支持，且本程序生成的 TOML 不含 `sakura_mode` 等字段，**不保证能连**。
- 结论：**优先用 SakuraFrp 启动器**。如果坚持本程序托管：把「frpc 路径」指向 Sakura 版 frpc，先在命令行确认它能读标准 TOML；不行就回到启动器，手机端用「手动地址」填公网地址。

### 7.3 OpenFrp

- 控制台拿 **访问密钥**；隧道列表拿 **隧道 ID**。
- 创建隧道：类型 TCP；本地 `127.0.0.1:48620`；远程端口自动/手填；大陆节点通常要实名，HTTP/HTTPS 还要备案域名。
- 官方客户端：`frpc -u 访问密钥 -p 隧道ID`（OpenFrpc / 启动器）。
- 上游 frpc 不认 `-u`/`-p`；除非面板提供“原版 frpc 配置”，否则用它的启动器。
- 用启动器时，本程序的 frp 页可不填；手机端用「手动地址」填 `https://节点:远程端口`。

### 7.4 LoCyanFrp（乐青）

- 面板/API 的配置示例（会随版本变）：

```ini
[common]
server_addr = 节点地址
server_port = 7000
tcp_mux = true
protocol = tcp
user = 用户Token
token = 服务商固定值（示例写作 LoCyanToken）
tls_enable = false
```

- 对应本程序：**用户标识** = 用户Token；**Token** = 面板给的固定值（没有就留空）；**控制协议** = tcp；如果配置写 `tls_enable = false`，把「控制连接加密」取消。
- 以「隧道详情 → 配置文件」为准；不同节点/版本可能要求不同。

### 7.5 ChmlFrp（初梦）

- 面板「隧道管理 → 配置文件」生成 `frpc.ini`；用户令牌在账户/密钥页。
- 官方推荐 ChmlFrp 启动器；其客户端/配置格式与上游不完全一致。
- 上游 frpc 不保证兼容；用启动器，手机端手动填地址。

### 7.6 LoliaFRP

- 隧道详情页提供「**原版 FRPC 配置**」和「LoliaFRP-CLI 快捷启动」。
- 选原版配置：把 `serverAddr`、`serverPort`、`auth.token`/`user`、`remotePort`/域名抄进本程序。
- 支持标准 frpc，可直接托管。

### 7.7 FreeFRP / 其他标准 frps 服务商

- 面板给 token + 节点地址，配置文件是标准 `frpc.toml`/`frpc.ini`。
- 本程序按字段填即可；INI 里的 `[common]` 对应 TOML 的顶层键。

### 7.8 1Panel / 宝塔 / Lucky / frp-panel / AcePanel

- 这些是“自建 frps 的管理面板”，底层是标准 frp。
- 在面板里建 frps 实例 → 看 `bindPort`/`token`/`allowPorts`；建客户端配置 → 抄地址/端口/token。
- 本程序可直接用；注意面板可能默认给你一个非 7000 的端口。

---

## 8. 和 HTTPcore 的配合

1. **本地端口怎么填**：每条连接各填一个。映射本机文件服务时填 HTTPcore 的 HTTPS 端口（默认 48620，或留 0 跟随主端口）；映射游戏/远程桌面/NAS 等其他服务时填那个服务实际监听的端口，**服务商面板的“本地端口”照抄这个数**。
2. **HTTPcore 只监听 HTTPS**：所以 `http` 隧道会 502/连不上；`tcp` 是 TLS 原样透传，最稳；`https` 是 frps 按 SNI 分流，也能用。`udp` 只能映射其他 UDP 服务；`stcp/xtcp` 私密访问需要 visitor。
3. **证书**：默认自签 ECDSA；浏览器会警告，手机 App 在配对时固定证书指纹，远程访问仍能校验。想让浏览器也信任，先在「穿透 → 证书」导入 CA 证书链/私钥。
4. **端点下发**：本程序 `/api/info` 的 `remote_endpoints` 只下发稳定入口（DDNS / frp）；frp 地址由 `frp_public_url` 生成（文件服务 TCP 用 `https://地址:远程端口`，HTTPS/HTTP 用域名）。**只有本地端口指向 HTTPcore 的那条连接**才会下发；映射游戏/远程桌面等其他服务的连接不会冒充远程入口，页面展示时也不会硬加 `https://`。
5. **服务商专用客户端**：如果 frp 不由本程序托管（Sakura/OpenFrp/ChmlFrp 启动器），`/api/info` 不会自动带出 frp 地址；手机端用「手动输入地址」粘贴公网完整地址 + 访问密钥（如已开启）。
6. **WSS 也能过**：HTTPcore 的 WebSocket 走 WSS（TLS），在 TCP/HTTPS 隧道里就是普通 TLS 字节，不需要额外配置。
7. **STCP/XTCP 怎么连**：本程序只生成 server 端代理；访问端还要跑 frpc visitor，填相同 `secretKey`，然后访问 visitor 的本地绑定端口。手机 App 不能直接当 visitor，所以手机远程请用 TCP/HTTPS。
8. **App 端同步**：frp 配置和 frpc 进程都在电脑端，App 不保存它们；App 只使用 `/api/info` 下发的 frp 入口和手动地址。App 的手动地址/访问密钥页已加“到服务商控制面板导出节点配置查看”的提示，线路列表会显示服务端下发的 `frp TCP` / `frp 域名` / `frp 子域名` 标签。

---

## 9. 排查表

| 现象 | 可能原因 | 处理 |
|---|---|---|
| `authorization failed` / 登录失败 | 两端 token 不一致；服务端没启用但客户端填了；用了 OIDC | 对齐 token；不需要就留空；OIDC 用专用客户端 |
| `connectex ... actively refused` / `connection refused` | 目标端口没有监听，或被防火墙直接 RST；**不是 token 问题** | 用 `Test-NetConnection 节点IP -Port 端口` 确认；核对服务商「客户端配置」里的端口（面板没给才用 7000）；自建查 `frps` 是否在跑、`bindAddr` 是否 `0.0.0.0`、安全组是否放行；节点只开 websocket/kcp 时切控制协议 |
| `connect timeout` / 无响应 | 地址/端口错；安全组丢包；节点要求 ws/kcp | 核对地址端口；放行；换控制协议 |
| `TLS handshake error` | frps 开了 `transport.tls.force`，客户端关了 TLS | 打开「控制连接加密」 |
| `proxy name already exists` | frps 上已有同名代理（同 user 下） | 改「隧道名称」；多台机器加「用户标识」或不同名字 |
| `port not allowed` / 远程端口被拒 | 不在 `allowPorts`；被占用 | 换端口；改 frps `allowPorts` |
| 日志成功但打不开 | 用了 HTTP 类型；域名没解析；vhost 端口没开；防火墙 | 换 TCP/HTTPS；查 DNS；查 frps `vhostHTTPSPort`/`subDomainHost` |
| 打开是 404 / 别的网站 | 域名与 `subDomainHost`/`customDomains` 不匹配；多个隧道抢域名 | 对齐域名；检查 frps dashboard 的代理列表 |
| 浏览器证书警告 | HTTPcore 自签证书 | 正常；导入 CA 证书可消除；App 走指纹固定 |
| 手机外网连不上，局域网正常 | frp 地址没下发/没配对；手机还在旧线路 | 手动填地址；重配对；看 `/api/info` 的 `remote_endpoints` |
| `frpc` 启动即退出（code 1） | 配置字段错；frpc 路径不对；端口被占 | 看 `data/frp/frpc.log`；`frpc verify -c`；换端口 |
| 服务商客户端能连、本程序不能 | 服务商魔改协议/私有字段 | 用服务商启动器；或换标准 frps 服务商 |
| STCP/XTCP visitor 连不上 | 两边 `secretKey` 不一致；`allowUsers` 不允许；没有 visitor | 对齐密码/用户；在访问端另跑 frpc visitor |
| UDP 隧道没反应 | 把 HTTPcore 的 TCP 端口当 UDP 映射；节点不支持 UDP | 只映射 UDP 服务；换支持 UDP 的节点 |

常用命令：

```powershell
# 语法/字段自检
.\frpc.exe verify -c .\data\frp\frpc.toml
.\frps.exe verify -c .\frps.toml

# 端口连通性（在能出网的机器上）
Test-NetConnection frp.example.com -Port 7000

# 看域名解析
nslookup home.example.com

# 验证 HTTPS（-k 忽略自签证书）
curl.exe -vk https://frp.example.com:10000/
```

frps Dashboard（如果开了且只监听本机）：SSH 隧道到服务器后访问 `http://127.0.0.1:7500`，看代理是否在线、远程端口、流量。

---

## 10. 安全与合规

1. **Token 当密码管**：不要截图、不要发群、不要写进公开仓库；泄露后立即重置。
2. **frps 不要裸奔**：`auth.token` + `allowPorts` + `maxPortsPerClient` + `transport.tls.force`，Dashboard 只监听本机。
3. **frp token ≠ HTTPcore 安全**：frp 只是搬运字节；HTTPcore 的 HTTPS、配对令牌、客户端签名仍然生效。不要因为“有 frp”就关掉 HTTPcore 的准入/签名。
4. **不要把 RDP/SMB/数据库直接挂到公网**：本程序默认映射 HTTPcore；「本地端口」覆盖后也能映射其他服务，但安全策略要自己负责。
5. **国内节点合规**：大陆节点通常要实名；HTTP/HTTPS 建站通常要备案域名；用 TCP 穿透 HTTP(S) 内容可能违反服务商条款，按面板提示选节点。
6. **版本**：frp 更新较快，升级时同步替换 `frpc.exe`/`frps.exe` 和 `LICENSE`，并跑一遍 `verify`。
7. **日志**：`data/frp/frpc.log` 可能含服务器地址/代理名，不含 token（frpc 不会打印 token）；导出运行日志会打码配置里的 token、`user`（有些服务商把用户令牌放 user）和 STCP/XTCP 访问密码。

---

## 11. 参考

- frp 官方文档：<https://gofrp.org/zh-cn/docs/>
- 服务端配置：<https://gofrp.org/zh-cn/docs/reference/server-configures/>
- 客户端配置：<https://gofrp.org/zh-cn/docs/reference/client-configures/>
- 代理配置：<https://gofrp.org/zh-cn/docs/reference/proxy/>
- 身份认证（token/OIDC）：<https://gofrp.org/zh-cn/docs/features/common/authentication/>
- 修改 HTTP Header（Host 重写/请求头）：<https://gofrp.org/zh-cn/docs/features/http-https/header/>
- SakuraFrp frpc 手册：<https://doc.natfrp.com/frpc/manual.html>
- OpenFrp 文档：<https://docs.openfrp.net/>
- LoCyanFrp API（隧道配置）：<https://api-docs.locyanfrp.cn/>
- ChmlFrp 文档：<https://docs.chmlfrp.net/>
- LoliaFRP 创建隧道：<https://docs.lolia.link/tutorials/dashboard/create-tunnel>
- FreeFRP：<https://freefrp.net/docs>

---

## 12. 本次改动的文件

| 文件 | 改动 |
|---|---|
| `src/config.rs` | `FrpCfg` 新增 user/proxy_name/proxy_type/local_port/builtin_domain/protocol/tls_enable/use_encryption/use_compression/subdomain_host/locations/host_header_rewrite/source_tag/secret_key/allow_users，旧配置靠 serde 默认值兼容 |
| `src/tunnel.rs` | 重写 `render_frpc_toml`、新增 `validate_frp` / `frp_public_url`；访问地址统一；新增 frpc/frps `verify` 单元测试 |
| `src/ui.rs` | frp 页新增字段/高级设置/服务商提示；「配置 / 服务商说明」按钮；访问地址改用统一推导 |
| `frp/frpc.toml.example` | 完整注释示例 |
| `frp/frps.toml.example` | 完整自建模板（verify 通过） |
| `frp/README.txt` | 随包简明说明（页面按钮直接打开） |
| `README.md` | frp 功能说明、token/服务商摘要、文档入口 |
| `docs/FRP.md` | 本文 |