# HTTPcore LAN Protocol v2

局域网内 Windows 服务端与 Android 客户端之间的私有协议。目标是**零配置**：手机不需要知道服务端 IP。

- 传输层：**仅 HTTPS / WSS**（TLS 1.2 或 1.3，自签证书 + 客户端固定指纹），端口不变；ALPN 只协商 `http/1.1`
- 会话恢复：服务端关闭 TLS 1.3 票据与 TLS 1.2 会话缓存，不复用旧会话
- 数据格式：JSON（UTF-8）
- 实时通道：WebSocket over TLS
- 默认端口：HTTPS `48620`，UDP 信标 `48621`
- mDNS 服务类型：`_httpcore._tcp.local.`
- 协议版本：`2`（不兼容 v1 的明文链路）

---

## 1. 发现（Discovery）

服务端 IP 由 DHCP 决定，随时可能变化，因此客户端**从不保存 IP**，只保存 `server_id`。

### 1.1 mDNS（首选）
服务端广播：

```
service type : _httpcore._tcp.local.
instance     : <device_name>._httpcore._tcp.local.
port         : 48620
TXT          : id=<server_id>
               name=<device_name>
               mac=<sha256(主网卡MAC)[0..16]>
               ver=1
               proto=2
               tls=1
               fp=<服务端证书 DER 的 SHA-256，小写 hex>
```

客户端解析 `_httpcore._tcp` 后，用 TXT 里的 `id` 与本地已配对记录比对，**只有 id 匹配才算"我的服务器"**。`mac` 用作二次校验（防止同 id 伪造），不做寻址。

### 1.2 UDP 广播（mDNS 被禁时兜底）
服务端每 3 秒向 `255.255.255.255:48621` 以及各网卡定向广播地址发送：

```json
{"hc":1,"id":"<server_id>","name":"<device_name>","port":48620,"mac":"<mac_hash>","ver":1,"tls":1,"fp":"<证书指纹>"}
```

客户端监听 48621（Android 需持有 WifiManager.MulticastLock）。收到后立即用 HTTPS `GET /api/info` 校验 `id` 与 `tls_fp`。

> 地址变化：服务端检测到局域网 IP 变化会立即刷新 mDNS 注册（UDP 广播每轮直接使用当前 IP）；
> 客户端发现候选后会用 `server_id` + 证书指纹校验，通过就切换到新地址。配对令牌不绑定 IP/端口，
> 因此局域网 IP 或端口变化都不需要重新配对；只有换证书或修改域名（证书重签）才需要重新配对。

### 1.3 手动兜底
服务端 UI 显示二维码 / `https://IP:端口`，客户端可扫码或手输。二维码内容：
`httpcore://pair?host=<ip>&port=<port>&code=<6位配对码>&fp=<证书指纹>`

---

## 2. 鉴权

- **先 TLS，后配对**：服务端只在同一端口监听 HTTPS/WSS，不接受明文 HTTP。客户端必须校验证书指纹，不能跳过。
- 首次运行生成 `server_id`（UUIDv4）、`pair_code`（**6 位大写字母+数字**，去掉易混淆的 I/O/0/1，UI 可见，每 30 秒自动刷新）和一张自签 ECDSA P-256 证书。
- `POST /api/pair` 用 `pair_code` 换取长期 `token`（32 字节随机，hex）和 `client_key`（32 字节随机，hex）。
- 配对码固定为 6 位大写字母+数字（每次轮换都生成此格式）；大小写不敏感，服务端转大写后校验/计算 HMAC。
- 服务端只存 `sha256(token)`；`client_key` 明文存在设备记录里，用于校验请求签名。
- 配对码动态轮换：当前码 + 最近 90 秒内的旧码都接受；已配对设备的令牌永久有效，只有手动删除设备才会失效。
- 之后所有请求带 `Authorization: Bearer <token>`。
- 失败返回 401 + `{"error":{"code":"unauthorized"}}`。

```
POST /api/pair
{"code":"123456","name":"Pixel 7","mac_hash":"ab12..."}
->
200 {"token":"<hex>","client_key":"<64 位 hex>","server_id":"<uuid>","server_name":"DESKTOP-XX",
     "root_name":"共享","protocol":2,"tls_fp":"<证书 SHA-256>",
     "fp_proof":"<HMAC-SHA256(配对码, server_id|tls_fp)>"}
```

每次成功配对都会下发 `client_key`（不再有「不支持签名」的旧客户端分支）。客户端必须保存它；
严格模式下所有已配对设备都要带请求签名。

**哪些变化需要重新配对**：局域网 IP、端口变化、仅调整 DDNS 服务商凭据（域名不变）都不改变令牌和证书，
手机靠 mDNS/UDP 发现新地址即可继续连接，无需重新配对。但**更换证书**（自签↔自动证书、重新生成、
导入新证书）或**修改 DDNS 域名**（自签证书 SAN 变化会重签、自动证书也要为新域名重签）会改变指纹，
必须重新配对。

### 2.1 客户端请求签名（可选，默认关闭）

服务端「安全 → 客户端准入」开启后，所有已配对设备的每个请求都要额外带三个头：

```
X-HC-Ts    : Unix 秒
X-HC-Nonce : 随机字符串（16~128 字符，服务端在时间窗内去重防重放）
X-HC-Sig   : hex(HMAC-SHA256(key = 32 字节设备密钥, msg = canonical))
canonical  = METHOD + "\n" + path_and_query + "\n" + X-HC-Ts + "\n" + X-HC-Nonce
```

（`client_key` 是 64 位 hex，HMAC 的 key 是它 hex 解码后的 32 字节原始密钥。）

- `path_and_query` 是请求行里的原样值（含 `?` 查询串，不含协议/主机）。
- 时间戳与服务端相差超过 `clock_skew_secs`（默认 120 秒）直接 403。
- nonce 在时间窗内重复出现视为重放，直接 403。
- 校验失败返回 403 + `{"error":{"code":"forbidden"}}`；判错原因只写服务端运行日志，不回给客户端。
- 只偷到 Bearer token 的设备没有 `client_key`，无法伪造签名；局域网和公网使用同一套校验。
- `/api/info` 会返回 `"signed_requests": true/false` 与 `"clock_skew_secs"`；客户端始终携带签名头
  （服务端未开启时签名头被忽略）。

### 2.2 证书来源

- 默认 **自签 ECDSA P-256 证书**（客户端按叶证书 SHA-256 指纹固定）。
- v1.30 起可选 **自动 Let's Encrypt**：内置 ACME 客户端（ES256 JWS + DNS-01/HTTP-01）签发并续期，
  证书写入 `data/tls/acme-cert.pem` / `acme-key.pem`，签发后热加载；也可以导入 CA 证书链 + 私钥。
- `/api/info` 下发 `tls_mode`（`acme` / `self_signed` / `import`）、`domain`（证书签给的域名，可能为空）、
  `cert_expire_ms`（到期毫秒时间戳，0=未知），客户端据此判断「这是可续期的公共 CA 证书」。
- 换证书会改变指纹：自签/导入证书变化后已配对设备必须重新配对；自动证书**续期**时，客户端只要
  通过系统根证书链校验且新证书 SAN 命中已记录域名，就可以确认 `/api/info` 后平滑更新指纹。

**证书固定（防中间人 / 防连接劫持）**：

1. 客户端在 TLS 握手中拿到服务端叶证书，计算 `observed_fp = SHA256(DER)`。
2. 响应里的 `tls_fp` 必须等于 `observed_fp`；如果二维码带 `fp`，也必须等于它。
3. 用用户输入的 6 位配对码计算 `HMAC-SHA256(code, server_id + "|" + tls_fp)`，与 `fp_proof` 常量时间比较。
4. 三条全过才把 `tls_fp` 写入本地，之后所有 HTTPS/WSS 连接只接受这张证书；证书变化立即报错并要求重新配对。

中间人即使能伪造 mDNS/UDP/`/api/info`，不知道配对码就无法生成第 3 步的证明，也就无法把自己的证书塞给客户端。

`/api/info` 额外返回 `"tls": true`、`"tls_fp": "<证书指纹>"`、`"tls_mode"`、`"domain"`、
`"cert_expire_ms"`，供发现阶段交叉校验和证书续期判断。

> 自动证书续期（v1.30）：Let's Encrypt 90 天换一次证书，指纹必然变化。客户端在指纹不匹配时，
> 允许「系统根证书链校验通过 + SAN == 已记录 domain」的证书临时握手，再用带令牌的 `/api/info`
> 确认 `server_id` 一致后更新本地指纹；自签、无链、别的域名一律拒绝，配对证明仍是首次信任的唯一入口。

### 2.3 异地配对：访问密钥（v1.21，v1.35 起界面叫「访问密钥」）

不在同一个局域网时，可以用电脑「安全」页展示的**远程访问密钥**直接配对，
不需要 6 位动态码，也不需要电脑端当场点确认：

```
POST /api/pair/remote
{"key":"0123456789abcdef0123456789abcdef","name":"家人手机","mac_hash":"ab12...","sig":true}
->
200 {"status":"approved","token":"<hex>","client_key":"<64 位 hex>",
     "server_id":"<uuid>","server_name":"DESKTOP-XX","root_name":"共享",
     "protocol":2,"tls_fp":"<证书 SHA-256>",
     "fp_proof":"<HMAC-SHA256(规范化密钥, server_id|tls_fp)>"}
```

- 密钥固定 32 位 hex（128 位随机）；输入可带空格/短横线，服务端会去掉后再比较。
- 电脑「安全 → 访问密钥」必须先勾选「允许异地设备用访问密钥直接配对」，否则返回 `403`。
- 密钥错误返回 `401`，连续失败会计入服务端失败计数；电脑上可随时「重新生成」，旧密钥立即作废。
- 客户端同样执行证书固定：TLS 叶证书指纹必须等于 `tls_fp`，且 `fp_proof` 必须能用密钥验证通过，
  三条全过才把指纹写进本地。之后与局域网配对完全一样（Bearer + `client_key` 签名）。
- 配对成功后，客户端再带令牌请求 `/api/info`，会自动拿到远程入口和密钥，无需手动配置。

### 2.1 已建立的实时连接

- WebSocket 升级请求同样要带 Bearer token；未配对连接直接 401。
- 服务端每 30 秒回库复核一次设备是否仍存在、是否被拉黑、来源 IP 是否被封；同时 75 秒收不到任何回包就主动断开，避免半开连接被长期占用/接管。
- 删除设备、拉黑设备或封 IP 时，服务端通过内部广播立即关闭对应的已建立 WebSocket，不等客户端下一次请求。

---

## 3. 通用约定

- 所有 `path` 为**相对共享根目录**的路径，分隔符统一 `/`，例如 `图片/2024/a.jpg`；根为 `""`。
- 服务端必须拒绝：绝对路径、盘符、`..`、以及 canonicalize 后逃出根目录的符号链接。
- 错误：

```json
{"error":{"code":"not_found|forbidden|conflict|bad_request|too_large|unauthorized","message":"人话"}}
```

- 时间戳统一为 Unix 毫秒（`i64`）。

### 文件类型推断（`kind`）
`dir | image | video | audio | text | pdf | archive | other`
客户端据此决定预览方式（图片查看器 / 文本编辑器 / 视频播放器 / PDF 渲染 / 交给系统 App）。

---

## 4. 服务信息

```
GET /api/info                      (无需鉴权；带 Bearer 时才下发远程入口/密钥)
->
{"server_id":"...","server_name":"DESKTOP-XX","version":"1.0.0",
 "port":48620,"mac_hash":"...","root_name":"共享","protocol":2,"time":1730000000000,
 "authenticated":true,
 "remote_endpoints":[
   {"kind":"ddns","label":"IPv6 DDNS","url":"https://home.duckdns.org:48620"}],
 "remote_access":{"enabled":true,"key":"0123456789abcdef0123456789abcdef"},
 "recent_days":7}
```

`remote_endpoints` 只在**带有效配对令牌**（`authenticated=true`）时下发；未配对/令牌无效时是空数组，
`remote_access` 字段直接不出现。**服务端不会把远程入口或密钥写进 mDNS / UDP 广播**，也不写进二维码。

`remote_endpoints` 只包含**稳定入口**：DDNS 域名，以及 frp 可用时映射「本机文件服务」的那条连接。直连 IP 与 IPv6 裸地址
会随重拨/前缀变化，不再下发；v1.23 起公网 IPv4 直连已从服务端移除，只剩 IPv6 DDNS。
用户需要时可在 App「连接方式 → 手动」里自己填 IP。
客户端在局域网配对成功后把它们存起来；离开局域网时按 **局域网 → DDNS → frp → 手动地址**
的顺序探测回连，`server_id` 与 TLS 指纹仍必须和配对时一致。
`kind` 目前只产生 `ddns`。

`remote_access` 是**异地直接配对**用的 128 位密钥，只在已配对 HTTPS 连接下下发；
电脑「安全 → 访问密钥」页可以关闭或重新生成。客户端把它存下来用于「访问密钥配对」（见 2.3），
也可以展示给家人，让对方在不连局域网的情况下直接配对。

---

## 5. 文件系统

### 5.1 列目录
```
GET /api/fs/list?path=<enc>&offset=0&limit=200&sort=new
->
{"path":"图片","entries":[
   {"name":"a.jpg","path":"图片/a.jpg","is_dir":false,"size":123456,
    "mtime":1730000000000,"created":1730000000000,"kind":"image","readonly":false}],
 "total":42,"next_offset":null}
```
排序参数 `sort`（默认 `new`，排序在分页之前做）：
- `new`：按 `max(mtime, created)` 从新到旧，**目录不置顶**。上传/编辑看 mtime；从旧目录复制进来的文件 mtime 可能很旧，但 created 是「刚创建」的时间，同样排在最前；
- `size`：按字节数从大到小（目录 size 为 0，排在后面）；
- `name`：按名称自然序（`图2` 在 `图10` 前面）。

`limit` 上限 1000，默认 200；`next_offset` 不为 null 时带上它继续取下一页。

### 5.2 元信息
```
GET /api/fs/stat?path=<enc>
->
{"name":"a.txt","path":"a.txt","is_dir":false,"size":12,"mtime":0,
 "kind":"text","etag":"<sha256 前16位>","readonly":false}
```

### 5.3 下载 / 预览原始内容
```
GET /api/fs/raw?path=<enc>[&download=1]
```
- 支持 `Range: bytes=start-end`（206），用于视频拖动、断点续传、图片分段加载。
- 响应头：`Content-Type`、`Content-Length`（始终给出，HTTP/1.1 不 chunked）、`Accept-Ranges: bytes`、`ETag`、`Last-Modified`。
- 如果服务端已有该文件的 SHA-256 缓存，响应头额外带 `X-Hc-Sha256: <hex>`；客户端可以边下边算、下完直接核对，不必再调 `/api/fs/hash`。
- `download=1` 时 `Content-Disposition: attachment; filename*=UTF-8''...`。

### 5.4 读取文本
```
GET /api/fs/text?path=<enc>&max=1048576
->
{"path":"notes.md","content":"...","etag":"...","mtime":0,
 "encoding":"utf-8","truncated":false}
```
非 UTF-8 时按 GB18030 兜底解码，`encoding` 字段回传实际编码。超过 `max` 截断并置 `truncated=true`（客户端此时代码只读）。

### 5.5 保存文本（带冲突检测）
```
PUT /api/fs/text
{"path":"notes.md","content":"...","etag":"<旧 etag 或 null>"}
->
200 {"etag":"<新>","mtime":0}
409 {"error":{"code":"conflict","message":"文件已被修改"}}
```
`etag` 为 null 表示强制覆盖。保存采用「写临时文件 + 原子 rename」，避免半截文件。

### 5.6 上传（可续传 + 内容校验 + 同名冲突策略）
```
POST /api/fs/upload?path=<enc>&offset=<u64>&total=<u64>[&on_conflict=rename|overwrite|skip]
X-Hc-Sha256: <整个文件的 SHA-256 小写 hex（可选）>
Content-Type: application/octet-stream
<二进制块>
->
200 {"path":"...","final_path":"...","name":"...","offset":<新偏移>,
     "size":<最终大小>,"done":true|false,"sha256":"<服务端算的 hex>",
     "renamed":true|false,"skipped":true|false}
422 {"error":{"code":"checksum_mismatch","message":"..."}}
```
- 客户端按 8 MiB 分块、串行发送；断线后 `GET /api/fs/upload/status` 拿到已收字节继续。
- 服务端写入 `<path>.hcupload` 临时文件，`done` 时原子 rename。
- **内容校验**：`X-Hc-Sha256` 通常只放在**最后一块**请求上（客户端边传边算）。服务端也边收边算，
  两边都在最后一块前拿到整文件摘要；对不上就删临时文件并回 `422 checksum_mismatch`，
  **绝不会用坏内容覆盖已有文件**。通过后回执里带服务端算出的 `sha256`，客户端可再和自己算的比一次。
  续传时客户端先补算已上传前缀；服务端按「临时文件 + 偏移」保存半截 hasher，偏移接不上就退回全量重算。
- **同名冲突** `on_conflict`（只在最后一块生效，续传中途不动目标文件）：
  - `rename`（默认）：另存为 `名字 (1).扩展名`，回执 `renamed=true` 且 `path` 是最终相对路径；
  - `overwrite`：覆盖旧文件（老行为）；
  - `skip`：同名就跳过，回执 `skipped=true`，不写任何文件。

### 5.6.1 文件摘要（下载后校验 / 上传回执核对）
```
GET /api/fs/hash?path=<enc>[&refresh=1]
->
200 {"path":"...","size":123,"mtime":0,"sha256":"<hex>","cached":true|false}
```
- 服务端按「大小 + 修改时间」缓存摘要，大文件只算一次；`refresh=1` 强制重算。
- 下载校验优先用 `/api/fs/raw` 的 `X-Hc-Sha256` 响应头（边下边算）；没带头时才调本接口取摘要，下完核对，对不上就删掉下载的文件并提示重试。

**取消上传（v1.11）**：
```http
POST /api/fs/upload/cancel?path=<enc>&delete_final=true|false
->
200 {"cancelled":true,"temp_removed":true,"final_removed":false}
```
- 总会删除 `<path>.hcupload` 临时文件。
- `delete_final=true` 仅在客户端确认「目标文件原本不存在、是本次上传新建」时传；服务端会删最终文件并清理引用它的文件消息。已存在的同名旧文件不会被误删。

### 5.7 其他操作
```
POST /api/fs/mkdir   {"path":"新目录"}
POST /api/fs/rename  {"from":"a.txt","to":"b.txt"}
POST /api/fs/delete  {"paths":["a.txt"]}     // 移入共享根的 .httpcore-trash，不物理删除
-> {"deleted":1,"messages":0,"failed":[]}    // failed 里是没移成功的 path/reason
```

---

## 6. 消息

消息是**服务端持久化**的，但按设备分会话：每台已配对手机一个聊天框（`device_id` = 设备
`token_hash`）。手机端 `/api/msg/list` 只返回自己的会话（含升级前同名设备发出的老消息），
WebSocket 的 `msg` 事件也只投给会话所属设备。

```
GET /api/msg/list?after=<id>&before=<id>&limit=100
->
{"messages":[{"id":1001,"ts":1730000000000,"from":"server|android|pc",
  "device":"Pixel 7","device_id":"<token_hash>","kind":"text|file","text":"...",
  "file":{"path":"...","name":"a.jpg","size":1,"kind":"image"}}],"has_more":false}

POST /api/msg/send
{"kind":"text","text":"https://example.com"}
或 {"kind":"file","path":"下载/x.zip"}     // 引用服务端已有文件
->
{"id":1002,"ts":...}

POST /api/msg/clear        // 只清空本设备自己的会话（电脑端删除设备会连带删除）
-> {"cleared":12}
```
- `from="android"` 的消息由手机发出，`from="pc"` 由桌面 UI 发出；服务端消息（系统提示、上传完成）为 `server`。
- `device_id` 为空表示升级前的老消息：桌面 UI 归到「旧版消息」会话，手机端不再展示。
- 收到 `kind=file` 且 `path` 为空时表示"客户端上传了文件"，服务端在 upload 完成后自动补一条消息。
- 删除设备（`POST /api/devices/revoke`）会同时删除该设备的整个会话；同一手机重新配对（同 MAC）
  时旧令牌的会话会迁移到新令牌，聊天记录不丢。

---

## 7. 事件通道

```
GET /api/ws        (WebSocket, 需 Bearer)
->
{"type":"hello","server_id":"..."}
{"type":"msg","data":{<同 msg/list 的元素>}}
{"type":"fs","data":{"op":"create|update|delete|rename","path":"...","is_dir":false}}
{"type":"device","data":{"action":"online|offline","device":"Pixel 7"}}
{"type":"progress","data":{"path":"...","done":123,"total":456}}
```
客户端断线后指数退避重连，并用 `msg/list?after=last_id` 补齐。
服务端每 20 秒主动发 WebSocket `Ping`（客户端回 `Pong`），防止手机 Wi-Fi / 路由器 NAT 把空闲连接悄悄回收。

---

## 8. 并发与限制

| 项 | 值 |
|---|---|
| 单文件最大 | 无硬限制（流式） |
| 文本读取上限 | 1 MiB（可调） |
| 同时上传 | 每设备 1 个 |
| 路径长度 | ≤ 1024 字符 |
| 请求体上限 | 文本 2 MiB，其余流式 |

---

## 9. 远程桌面（v1.29）

内置远程桌面不是 RDP，走主端口上的 WSS `/api/remote/ws`，所以局域网 / DDNS / frp 共用同一条连接入口。

### 9.1 状态

```http
GET /api/remote/info
Authorization: Bearer <token>
->
200 {"protocol":1,"enabled":true,"allowed":true,"input_enabled":true,"available":true,
     "screen":{"w":2560,"h":1440},
     "monitors":[{"index":0,"primary":true,"x":0,"y":0,"w":2560,"h":1440,"refresh_hz":60}],
     "monitor":0,"error":null,"refresh_hz":144,"codec":"auto",
     "defaults":{"fps":60,"max_width":0,"width":0,"bitrate":16000},
     "limits":{"max_fps":144,"max_width":3840,"max_bitrate":40000,"refresh_hz":144},
     "sessions":[],"busy":false}
```

- 未授权也返回 200，用 `enabled` / `allowed` / `available` 说明原因，方便客户端显示具体提示。
- `enabled` 是服务端总开关（默认开）；`allowed` 是这台设备的「允许远程控制」勾选（默认开）。
- 两者都通过才允许升级 `/api/remote/ws`，否则 403：`remote_disabled` / `remote_not_allowed`。

### 9.2 实时通道

```http
GET /api/remote/ws
Authorization: Bearer <token>
（开启客户端准入时同样带 X-HC-Ts / X-HC-Nonce / X-HC-Sig）
->
101 Switching Protocols
```

服务端第一条消息 `remote_hello` 带屏幕、显示器、默认 fps/码率/刷新率/编码配置/只读状态，随后发
`video_config` 告知最终编码（h264/jpeg）；帧头带 `codec` 与 `key`（是否关键帧），二进制负载对应
H.264 Annex B 或 JPEG。
之后每帧一条 `{"type":"frame",...}` 文本头 + 一条二进制 JPEG；画面没变时只发
`{"type":"cursor",...}`。客户端用 `view` / `monitor` / `mouse` / `key` / `text` / `ping`
发输入。字段、错误码、安全模型和排障见 [`REMOTE.md`](REMOTE.md)。

---

## 10. 兼容性

`proto=2`（远程桌面有独立的 `remote.protocol=1`）。服务端与安卓端只支持当前协议 v2：
v1.43 起移除了旧客户端的纯数字配对码模式、`sig` 能力声明、无 `client_key` 的设备分支，
以及旧的 `/api/fs/zip`、`/api/fs/upload/batch*` 打包接口与 `pack_threshold`/`pack_formats` 能力字段。
客户端不认识的版本应提示升级而不是崩溃。

> 历史数据兼容：升级前没有 `device_id` 的老消息仍归到桌面「旧版消息」只读会话；
> 这是用户数据保留，不再对应任何旧客户端协议。

---

# v1.1 新增接口

## A.1 配对改为「电脑端确认」

```http
POST /api/pair
{"code":"123456","name":"Pixel 7","mac_hash":"..."}
->
200 {"status":"pending","req":"<uuid>","timeout":20}      // 需要电脑端确认
200 {"status":"approved","token":"<hex>", ...}            // 关闭确认时直接通过
```

轮询：

```http
GET /api/pair/status?req=<uuid>
->
{"status":"pending"}
{"status":"denied"}                                        // 被拒绝或 20 秒超时
{"status":"approved","token":"...","server_id":"...", ...}
```

客户端应每秒轮询一次，直到 approved / denied，或超过 `timeout + 10` 秒放弃。

## A.2 断点续传

```http
GET /api/fs/upload/status?path=<enc>
->
{"path":"a.bin","uploaded":3145728,"size":null,"exists":true}
```

`uploaded` 是服务端临时文件（`<path>.hcupload`）已有字节数。客户端上传前先查它，
从该偏移继续 `POST /api/fs/upload?offset=<uploaded>&total=<total>` 即可。
下载续传直接用 `Range: bytes=<已有字节>-`（`/api/fs/raw` 已支持 206）。

## A.3 文件分类

```http
GET /api/fs/category?kind=<recent|image|video|audio|text|pdf|archive|package>&offset=0&limit=200
->
{"kind":"image","entries":[...同 fs/list...],"total":37,"next_offset":null}
```

服务端递归扫描共享目录（最大深度 8、最多 2 万项），按 `max(mtime, created)` 倒序。
`kind=recent` 只返回**最近 7 天**内修改/创建的文件（`/api/info` 的 `recent_days`）；
`package` 覆盖 apk/exe/msi/dmg 等安装包。

## A.4 文件夹 / 多选打包下载（v1.43 起已移除，当前走 A.12 清单逐文件下载）

```http
GET /api/fs/zip?path=<enc>[&password=<密码>]
->
200 application/zip，Content-Disposition: attachment
Transfer-Encoding: chunked（无 Content-Length），x-hc-zip-stream: 1

POST /api/fs/zip
{"paths":["a.txt","图片"],"name":"批量下载","password":"可选"}
->
200 application/zip
```

`password` 可选：带上时服务端用 **AES-256** 加密下载包；App 解压时会提示输入密码。

**流式打包（默认，无密码）**：服务端边读源文件边写 zip，字节直接进 HTTP 响应，
不先落 `data/tmp`。因此：
- 响应**没有 `Content-Length`**，进度只能按已收字节算；客户端不要等整个包压完才显示。
- 不支持 `Range`；请求带 `Range` 时服务端忽略并回 `200` 全量（客户端必须从头写，不能按 `206` 拼接）。
- 多选路径全部不存在 → `400 {"error":{"message":"没有可打包的文件…"}}`，不会回 200 空包。

**加密包（AES-256）**：AES 需要回头改写条目的 extra field，必须先落一个可 seek 的临时文件；
这条路径仍带 `Content-Length`，发完 / 客户端断开时立即删除临时包（不再等 1 小时清理）。

App 下载后自行解外层，解压成功会静默删除本地 zip；只有要密码/不支持的格式/解压失败才在
「下载」里保留原包。如果是单个压缩包（`.zip` / `.7z` / `.rar` / `.tar.gz`…）直接下载，
**不自动解压**。

## A.5 清空消息

```http
POST /api/msg/clear
->
{"cleared": 42}
```

同时通过 WS 广播 `{"type":"msg_clear"}`，各端应清空本地列表。

## A.6 设备与黑名单

```http
GET /api/devices
->
{"devices":[{"id":"<token_hash>","name":"Pixel 7","mac_hash":"...","last_seen":0,
             "last_ip":"192.168.1.9","created":0,"blocked":false}],
 "blocked":[{"key":"1.2.3.4","kind":"ip","note":"","created":0}]}

POST /api/devices/revoke      {"id":"<token_hash>"}          // 删除设备，令牌立即失效并断开该设备的实时连接
POST /api/devices/block       {"id":"<token_hash>","blocked":true}
POST /api/devices/blocklist   {"key":"1.2.3.4","kind":"ip","note":"可疑","blocked":true}
```

被拉黑的令牌或 IP 访问任何需要鉴权的接口都会得到 401。

## A.7 事件补充

```
{"type":"pair_request","data":{"id":"...","name":"Pixel 7","ip":"192.168.1.9"}}
{"type":"pair_timeout","data":{"id":"..."}}
{"type":"msg_clear"}
{"type":"fs","data":{"op":"create|update|delete|rename","path":"..."}}
```

客户端收到 `fs` 事件应刷新当前目录（手机端已实现自动刷新）。

## A.8 删除单条消息（v1.2）

```http
POST /api/msg/delete
{"id": 42}
->
200 {"ok": true, "id": 42}
404 不存在
```

同时广播 `{"type":"msg_delete","id":42}`，各端应把该条从本地列表移除。

## A.9 文件搜索（v1.8）

```http
GET /api/fs/search?q=<关键字>&limit=200
->
{"query":"报告","entries":[...同 fs/list...],"total":3,"next_offset":null}
```

在共享根目录内递归按文件名/路径做不区分大小写匹配，最多扫描 2000 项，按修改时间倒序。
服务端另有 4 秒轮询的目录变化侦测：外部程序写入共享目录时也会广播 `{"type":"fs","data":{"op":"scan"}}`。

## A.10 重命名（v1.8 桌面右键）

桌面文件页右键菜单「重命名」与 `POST /api/fs/rename` 使用同一套路径安全解析；成功后广播 `fs` 事件。

## A.11 自动打包上传 / 下载与解压（v1.9；v1.43 起打包接口已移除）

`/api/fs/zip`、`/api/fs/upload/batch`、`/api/fs/upload/batch/status`、`/api/fs/upload/batch/cancel`
以及 `/api/info` 里的 `pack_threshold` / `pack_format` / `pack_formats` 已在 v1.43 移除。
文件夹/多选传输统一走 A.12 的清单与逐文件接口；单个压缩包仍可上传后通过 `/api/fs/extract` 手动解压。

### 手动解压

```http
POST /api/fs/extract
{"path":"下载/a.zip","dest":"下载/a","password":null,"delete_after":false}
->
200 {"ok":true,"files":12,"dirs":1,"bytes":4567,"volumes":1,"format":"zip","warnings":[]}
```

- 支持 zip（含 AES/ZipCrypto 密码）、7z（含密码）、rar/rar5（含密码）、tar 家族、单文件 gz/bz2/xz/zst；
- 数字分卷（`.7z.001`、`.zip.001`、`.z01`）自动拼接；rar 分卷（`.part1.rar`、`.r00`）交给内置 unrar；
- 缺卷 → `409 missing_volume`；密码错误 → `400 bad_password`；格式不支持 → `415 unsupported`；
- 路径穿越、符号链接、条目数超过 20 万、解压总量超过 64GB 都会被拒绝。

---

## A.12 不打包传输与「下载到设备」（v1.31）

当前客户端与 v2 服务端一律走下面的清单与逐文件传输。

### 服务能力声明
`/api/info` 返回 `protocol=2`、`peer_max_file_bytes` 与远程桌面能力；
旧客户端专用字段已移除（见第 10 节）。

### 单文件上传（不变，强调续传语义）
```http
GET /api/fs/upload/status?path=<enc>
-> {"uploaded":3145728,"size":null,"exists":true}
POST /api/fs/upload?path=<enc>&offset=<uploaded>&total=<total>
```
- **先查状态再续传**。状态查询因断网/5xx 失败时，客户端必须保留任务重试，
  不能当作 `uploaded=0` 从头发送（服务端会把已有 `.hcupload` 截断）。
- 文件夹/多选上传 = 对每个文件重复上面两步；服务端不要求打包，也不限文件数。

### 文件夹 / 多选下载清单
```http
POST /api/fs/manifest
{"paths":["a.txt","照片"]}
->
200 {"files":12,"dirs":1,"total_bytes":456789,
     "items":[{"path":"照片/2024/a.jpg","dest":"照片/2024/a.jpg",
               "name":"a.jpg","size":321,"mtime":1765000000000,"is_dir":false},
              {"path":"照片/空目录","dest":"照片/空目录","name":"空目录",
               "size":0,"mtime":1765000000000,"is_dir":true}]}
```
- `path` 是共享目录内源路径（手机用 `GET /api/fs/raw?path=` 下载，支持 `Range`）；
- `dest` 是建议的落盘相对路径，保留选中文件夹结构与空目录；
- 多选时服务端会对顶层同名项自动加 ` (2)`；不生成 zip、不占临时磁盘；
- 超过 5 万项返回 `400 bad_request`，请分几次下载。

### 创建下发任务（电脑 → 手机）
```http
POST /api/push
{"device":"<token_hash>","paths":["照片","报告.pdf"],"title":"可选"}
->
200 {"ok":true,"job":{"id":7,"device":"<hash>","device_name":"Pixel 7",
     "title":"2 项文件","root":"下载到设备_1765000000000",
     "files":12,"dirs":1,"total_bytes":456789,"status":"sent",...}}
```
- `device` 来自 `GET /api/devices` 的 `id`；
- 设备在线：立即通过该设备的 WebSocket 定向发 `{"type":"push","data":{...}}`，状态 `sent`；
  若该设备 `push_auto=false`，则先发 `push_request` 并停在 `pending_consent`（见下一节）；
- 设备离线：任务落库，状态 `queued`。设备重连后服务端补发（`/api/ws` 建立时自动触发）；
- **每台设备串行**：同一设备已有 `sent` 任务时，新任务保持 `queued`，手机回执后才发下一条；
  不同设备各自独立，互不阻塞；
- 任务落红数据库，电脑重启不丢；设备被删除/拉黑时其排队任务自动 `cancelled`。

### 手机拉清单 / 回执
```http
GET /api/push/current
-> {"online":true,"queued":2,"job":{...}}          // 队头任务（没有则 job=null）

GET /api/push/items?id=7&offset=0&limit=500
-> {"id":7,"title":"...","root":"...","total":1200,"offset":0,
    "next_offset":500,"items":[...同 manifest items...]}

POST /api/push/ack
{"id":7,"state":"running|done|partial|failed|cancelled",
 "reason":"可选说明","failed":0,
 "files":3,"bytes":123456789}      // running 回执的实时进度（已完成文件数 / 字节数）
```
- 手机收到 `push` 事件后先回 `running`，再分页拉清单、逐文件 `Range` 续传；
- `running` 回执可反复发（建议 ≤1 次/秒），服务端更新任务摘要里的 `done_files` / `done_bytes`
  并广播 `push_update`，电脑端聊天框/设备页据此画进度条；
- 已完成文件序号由手机本地记录，断网/重启后重新拉清单并跳过已完成项；
- `done` / `partial` / `failed` 后服务端才会下发同设备的下一条任务（`done` 时进度自动补满）；
- 任务已取消/结束时 `/api/push/items` 返回 `400`。

### 手机要求「先问我」时：下发确认（v1.35）
手机端「设置 → 传输与存储」的**允许电脑直接向这台手机发送文件**默认勾选；取消后
App 会把偏好报给电脑，之后的下发任务先停在 `pending_consent`，等手机表态才真正开始。

```http
POST /api/push/pref
{"auto":false}
->
200 {"ok":true,"auto":false}
```
- 偏好写进设备记录（`push_auto`），`GET /api/devices` 里也带 `push_auto`；
- 手机连上 `/api/ws`、每次 `/api/info` 成功后、用户改勾选时各上报一次；
- 旧服务端没有这个接口会 404，客户端忽略即可（等同于「直接下发」）。

定向 WS 事件：
```
{"type":"push_request","data":{...}}     // 摘要与 push 相同，status = pending_consent，手机弹确认框
```

```http
POST /api/push/consent
{"id":7,"accept":true}
-> 200 {"ok":true,"job":{"id":7,"status":"sent",...}}       // 随后再发一条 push 事件
{"id":7,"accept":false,"reason":"没空"}
-> 200 {"ok":true,"job":{"id":7,"status":"cancelled","note":"手机拒绝：没空"}}
```
- 只有 `pending_consent` 状态能表态；接受后服务端把任务改成 `sent` 并补发 `push`；
- 拒绝后任务作废、让出队头，下一条排队任务继续走确认流程；
- 等同意期间同设备不会再下发第二条；`/api/push/current` 的队头优先顺序是
  `sent` → `pending_consent` → `queued`，手机重连后据此补弹确认框。

### WebSocket 事件（定向，仅目标设备收到）
```
{"type":"push","data":{"id":7,...}}      // 新任务/重连补发
{"type":"push_request","data":{...}}     // 手机关掉了「直接接收」：等同意的请求（v1.35）
{"type":"push_cancel","id":7}            // 电脑端点取消，手机应停止当前任务
{"type":"push_update","data":{...}}      // 广播给电脑端 UI，刷新任务状态
```

### 设备列表新增字段
```http
GET /api/devices
-> {"devices":[{"id":"...","name":"Pixel 7","online":true,"push_pending":2,
                "remote_allowed":true,"audio_allowed":true,"push_auto":true,...}]}
```
- `push_auto=false`：这台手机在设置里关了「允许电脑直接发送文件」，下发前要先等它同意
  （见上一节的 `push_request` / `/api/push/consent`）。

### 桌面右键入口
文件页右键单个文件/文件夹 →「下载到设备…」；多选工具栏「下载到设备」。
弹窗选择设备并显示在线/离线；离线时任务排队，设备上线后自动开始。

---

## A.13 多连接自适应传输（v1.32）

### 能力声明
```http
GET /api/info
-> {"parts":true, "manifest":true, "push":true, ...}
```
- `parts=true`：支持下面的大文件分片上传；
- 旧服务端没有该字段，客户端退回单连接 `/api/fs/upload`；
- 下载分段只依赖已有 `Range`，新服务端/旧服务端都支持。

### 连接数规则（客户端自适应，服务端再限流）
| 场景 | 客户端连接数 | 服务端每设备上限 |
|---|---|---|
| 外网（DDNS/frp/公网 IP/蜂窝） | **2**（可 1 个大文件分 2 段） | 公网来源 2 |
| 局域网 | 4~8（文件数 ≥32 给 8；最大文件 ≥512 MiB 至少 6；总量 ≥2 GiB +1） | 内网来源 8 |
| 全局 | 每设备最多 8 | 所有设备合计 128 |

- 多文件时按大小分配权重：每个文件至少 1 条；大文件拿多段；一个占主导的大文件与一堆小文件混合时，大文件拿一半连接。
- 服务端超限返回 `429 {"error":{"code":"busy"}}`，客户端按可重试处理，不要在服务端排队等待（会撞客户端 60 秒读超时）。

### 大文件分片上传
```http
POST /api/fs/upload/parts/start?session=<uuid>&path=<enc>&total=<u64>&part_size=<bytes>&on_conflict=rename
-> {"session":"<uuid>","total":123,"part_size":8388608,"received":[0,2],"done":false}

GET /api/fs/upload/parts/status?session=<uuid>
-> 同 start

POST /api/fs/upload/part?session=<uuid>&index=<n>&offset=<u64>&length=<u64>
Content-Type: application/octet-stream
<该分片的原始字节>
-> {"ok":true,"index":n,"offset":...,"bytes":...}

POST /api/fs/upload/parts/commit?session=<uuid>
-> {"done":true,"path":"a.bin","size":123,"sha256":"","renamed":false,"skipped":false,"parts":3}
```
- `part_size` 1 MiB ~ 64 MiB，分片数 ≤ 65536；客户端一般用 8 MiB。
- 服务端在目标目录预分配 `<name>.hcparts-<session>`，每个 part 直接写到自己的 offset；完成标记是 `data/tmp/parts-<session>/p<index>.done`。
- part 请求的 `offset/length` 必须严格等于 `index*part_size` 与对应片长；`Content-Length` 不一致直接 400。
- commit 检查所有标记与总长度，然后 `rename` 到最终文件（同名按策略 rename/overwrite/skip），**不复制整个文件**。
- 续传：重新 start 会返回 `received` 下标，客户端只补缺失片；`received` 里有的片服务端直接回 `already:true`。
- 已完成会话的回执缓存（`data/tmp/parts-done-<session>.json`）：commit 响应丢失后重试 start 直接返回 `done:true`，不会重传。缓存目前不会自动过期，服务端重启/清理 `data/tmp` 时一起清掉。
- 取消：`POST /api/fs/upload/parts/cancel?session=<uuid>`，删除临时数据与标记目录。

### 大文件分段下载
- 单文件 ≥32 MiB 时，客户端按 `Range: bytes=a-b` 开 2~8 条连接，分别写目标 `.hcseg.part` 的不同偏移；
- 每段进度保存在 `<part>.json`，换网/App 重启按段继续，不会从 0 开始；
- 全部完成后按整文件 SHA-256 校验，再 rename 成最终文件；

### 上传并发与取消
- `CancelToken` 现在跟踪**所有**并发 Call，暂停/取消会同时断开 2~8 条连接，不会留后台偷偷上传的连接。
- App 被杀后分片会话在服务端保留；下次上传同一路径会用 PlanItem 里持久化的 session 继续，完成标记不会丢。


---

## A.14 设备互聊 / 手动断开 / 多设备下发 / 客户端门禁（v1.39）

### 客户端门禁
- 除 TLS 外，每个 HTTP 请求（含 `/api/info`、`/api/pair*`、WebSocket 握手）必须带请求头：
  ```http
  X-HC-Client: 2
  ```
- 服务端在 TLS 握手之后、HTTP 解析之前读取首个请求头；缺少或值不合法时直接关闭连接，不返回任何 HTTP 响应
  （与来源无关：局域网 / DDNS / frp 共用同一监听端口和门禁）。
- 服务端 `/api/info` 返回 `"client_gate":true`、`"client_header":"X-HC-Client"` 供客户端确认。

### 手动断开 / 重连（保留配对）
- `POST /api/connection/disconnect`（需鉴权）：置位设备 `manual_disconnect=true`，踢掉实时连接并推
  `{"type":"manual_disconnect"}`。
- 处于手动断开时，除 `POST /api/connection/reconnect` 外，鉴权请求与 `/api/ws` 均返回：
  `403 {"error":{"code":"manual_disconnect","message":"..."}}`；`/api/info` 带该设备令牌时也返回同码。
- `POST /api/connection/reconnect`（需鉴权，允许在手动断开状态下调用）：清除标志，返回
  `{"ok":true,"manual_disconnect":false}`。
- 重新配对会继承通告/接收文件偏好并清除手动断开标志；普通断网不会写这个字段。

### 设备互聊
- `GET /api/peer/state` → `{self_id, self_name, announce, accept_files, peers:[{id,name,model,accept_files,online,last_seen}]}`
  - 只有 `announce=true` 且未拉黑的设备能看到 peers（也只被其他 announce 设备看到）。
- `POST /api/peer/pref` body `{"announce":bool?,"accept_files":bool?}` → 同 state；开关变更会向所有通告设备推
  `{"type":"peer_update","data":<state>}`。
- `GET /api/peer/messages?peer=<id>&after=<id>&limit=200` → `{self_id, peer, messages, max_id}`；
  双方都须仍处于通告状态且未被拉黑。
- `POST /api/peer/send` body `{"to":"<id>","text":"..."}` → `{ok:true, message}`；文本最长 8000 字、60 条/分钟限速。
- `POST /api/peer/files/start` body `{"to","name","size","mime"}` → `{ok,id,name,size}`；
  接收方 `accept_files=false` 时返回 `403 {"error":{"code":"peer_files_disabled","message":"对方不允许文件"}}`。
- `PUT /api/peer/files/{id}?offset=<u64>`（Content-Type: application/octet-stream，流式，可分段续传）→
  `{ok,id,received,size,done}`；只有发送方能上传，单文件上限 8 GiB。
- `POST /api/peer/files/finish` body `{"id":u64,"text":"附言"}` → `{ok,message}`；
  必须已实际上传满 size（预分配长度不算），客户端上传结束前不能 finish。
- `GET /api/peer/files/{id}`（支持 `Range`）→ 文件字节；仅会话双方，接收方下载时再次校验双方通告与 `accept_files`。
- WebSocket 事件（经 `/api/ws`）：`peer_msg`（`{type:"peer_msg","data":<PeerMessage>}`，同时推给发送方回显与接收方）、
  `peer_update`。
- `PeerMessage = {id,ts,from,from_name,to,to_name,kind:"text"|"file",text?,file?:{id,name,size}}`；
  消息落库 `peer_msg` 表，文件元信息落 `peer_file` 表，文件本体存私有目录 `data/peer-files/<id>.bin`，7 天清理。

### 多设备下发
- `POST /api/push` 只接受 `devices:[...]`：每台设备各创建一条独立任务，
  一次返回 `{ok,jobs:[summary...]}`。共享暂存目录在所有关联任务都结束后才清理。
