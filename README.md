# HTTPcore

局域网里的「文件 + 消息」服务端：Windows 上常驻一个 Rust 小服务，手机 App 、Windows客户端直接连，
发文本/链接/图片、传文件、浏览和修改电脑上的共享目录、远程桌面。**不需要浏览器，不需要公网，不怕路由器换 IP，处于服务端下的其他设备之间可以互相通信，支持frp、局域网、ipv6ddns（ipv4自行配置端口转发）、nginx转发可接入其他自定义服务。**windws客户端开发中....

```
手机 (Kotlin/Compose)  ──mDNS/UDP 发现──▶  电脑 (Rust + egui, 托盘常驻)
        └──────────── HTTPS + WSS ────────────┘
```

## 为什么不是 chfs / LocalSend

| | chfs | LocalSend | 本项目 |
|---|---|---|---|
| 传输方式 | 必须开浏览器 | 手机 App | 手机 App |
| 文本/链接 | 手输到网页 | 能发，但不入库 | 手机直接发，服务端存历史 |
| 手机浏览电脑文件 | 浏览器 | 不支持（只能推） | 原生 App 浏览/下载/预览/编辑 |
| 常驻服务端 | 是 | 否（点对点） | 是（托盘 + 开机自启） |
| 动态 IP | 手输地址 | mDNS | mDNS + UDP 广播 + MAC 指纹校验 |
| 远程桌面 | 无 | 无 | 支持 |
| ipv6ddns | 无 | 无 | 支持ipv6+frp+证书管理+nginx转发 |

## 功能清单（v1.50.0）

**v1.32 重点（大文件跑满局域网，外网限 2 路）**
- **自适应连接数**：外网固定 **2 路**；局域网按文件数 4~8 路，再按总大小/最大文件加档。同一设备最多 8 条传输连接，服务端还会再卡一道（局域网 8、公网 2、全局 48），多台手机不会互相抢死。
- **大文件分段下载**：单文件 ≥32 MiB 时开 2~8 条 Range 连接写同一目标文件的不同偏移；每段进度落盘（`.hcseg.json`），换网/重进按段续传。
- **大文件分片上传**：服务端预分配目标临时文件，客户端把文件切成 8 MiB 片并发写不同偏移；每片完成留标记，commit 只 `rename` 不复制。断网后重新查已收分片，只补缺的。
- **混合场景权重**：1 个 5 GB + 200 个小文件时，大文件拿一半连接，小文件用剩下的并发；1000 个小文件则 6~8 个并发文件。小文件不会因为大文件独占而排队到天荒地老。
- **客户端/服务端双层限流**：OkHttp 每主机并发从默认 5 提到 16；服务端对每设备/全局传输槽做 429 快速拒绝（不是排队等 60 秒超时），客户端按可重试处理。
- 服务端与安卓端统一使用当前协议（protocol v2）；v1.43 起不再兼容旧客户端/旧打包接口。

## 目录结构

```
E:\HTTPcore
├─ src/                 服务端（Rust）
│  ├─ main.rs           入口：托盘 UI + 后台 tokio 服务
│  ├─ net.rs            HTTP/WS 接口（协议实现）
│  ├─ remote.rs         远程桌面：抓屏、输入注入、会话登记
│  ├─ acme.rs           自动证书：Let's Encrypt（ACME v2）+ 续期
│  ├─ tls.rs            证书加载 / 热替换 / 到期解析
│  ├─ discovery.rs      mDNS 广播 + UDP 信标
│  ├─ fsops.rs          路径安全、类型识别、文本读写
│  ├─ db.rs             redb 存储（消息/设备/黑名单）
│  ├─ ui.rs             egui 界面
│  └─ tray.rs / win.rs  托盘、开机自启
├─ android/             手机端（Kotlin + Jetpack Compose）
│  └─ app/src/main/java/com/httpcore/app/
│     ├─ Screens.kt     主界面 / 共享文件 / 预览 / 设置 / 远程桌面
│     ├─ Remote.kt      远程桌面客户端（WSS 收帧、触摸/键盘事件）
│     ├─ LocalFiles.kt  本地文件 / 压缩解压菜单 / 通用文本编辑器
│     └─ Archive.kt     App 内置压缩解压工具链
├─ docs/PROTOCOL.md     协议说明（接第三方客户端看这个）
├─ docs/REMOTE.md       远程桌面：权限、网络、协议、安全、排障
├─ docs/FRP.md          frp 双端配置、token、通用服务商与建/连隧道指南
├─ docs/CERT.md         证书：自签 / 自动 Let's Encrypt / dynv6 手动 TXT 步骤
├─ frp/                 内置 frpc/frps、示例配置、README.txt（随包简明说明）
├─ scripts/             构建/测试/截图脚本
└─ target/              编译产物（在 E 盘）
```

## 构建

### 系统要求
- **Windows 10 / 11 x64**（当前 Rust 工具链最低；Windows 7/8.1 需要旧工具链，本版不承诺）。
- Windows **N / KN** 版：不再因为缺少 `mfplat.dll` / Media Feature Pack 而启动失败；只有内置视频播放会提示不可用，HTTP/文件/消息/压缩功能正常。
- 32 位 Windows 不在本产物支持范围（当前 exe 是 x86_64）。

### 服务端

Rust（gnu toolchain）+ MinGW 的 `dlltool.exe`（本机在 `E:\Toolchain\mingw64\bin`）。
`rust-toolchain.toml` / `.cargo/config.toml` 已固定 target 与链接器。

```powershell
cd E:\HTTPcore
.\build.ps1 build --release --bin httpcore --bin httpcore-updater
# 产物：target\x86_64-pc-windows-gnu\release\httpcore.exe
#       target\x86_64-pc-windows-gnu\release\httpcore-updater.exe（发版时复制为 dist\HTTPcore-Updater-<版本>.exe）

# 生成带 Authenticode 签名的安装程序（主程序 / 更新器 / 安装程序）
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1 -Build -Sign
# 产物：dist\HTTPcore-Setup-<版本>.exe
```

Windows 签名使用 `scripts\sign-windows.ps1`，默认选用 `Cert:\CurrentUser\My` 中
带 Code Signing EKU 的最新证书。没有证书时先运行
`powershell -ExecutionPolicy Bypass -File scripts\new-codesign-cert.ps1` 生成自签名证书；
公钥证书在 `installer\codesign\HTTPcore-codesign.cer`，私钥与 `.pfx` 不随源码包或
Release 分发。自签名证书默认不会被其他 Windows 信任，相关信任步骤和完整说明见
[RELEASE.md](RELEASE.md)。

### 手机端

JDK 17 / Android SDK / Gradle 全在 E 盘（`E:\Android`）。

```powershell
$env:JAVA_HOME='E:\Android\jdk\home'
$env:ANDROID_HOME='E:\Android\sdk'
$env:GRADLE_USER_HOME='E:\Android\gradle-home'
cd E:\HTTPcore
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-android.ps1 :app:assembleRelease
# 产物：android\app\build\outputs\apk\release\app-release.apk
# 发布包：dist\HTTPcore-<版本>.apk（手机端）、dist\HTTPcore-<版本>.exe（主程序）
# 安装程序：dist\HTTPcore-Setup-<版本>.exe（已内置 frp/ 与 nginx/）
```

签名凭据不再写进构建脚本。准备自己的 keystore 后，把
`android\keystore.properties.example` 复制为 `android\keystore.properties`
并填好 `storeFile` / `storePassword` / `keyAlias` / `keyPassword`。
`keystore.properties` 和 `.jks` 属于个人签名材料，**不要提交或打进源码包**；
未配置时 `assembleRelease` 仍可产出未签名 APK，但不能直接安装分发。
发布用包的源码压缩和敏感文件排除见 [RELEASE.md](RELEASE.md)。

图标素材只有 `assets/ui/nahida_log.png` 一张立绘：改完素材后跑一次
`python scripts/make-icons.py`，会同时生成 `assets/icon.png` / `assets/icon.ico`
和安卓 `mipmap-*/ic_launcher.png`（exe 资源图标需要构建机上有 `windres`）。

## 使用

1. 双击 `httpcore.exe`：普通权限启动，**不会**一开就弹 UAC；托盘出现图标，概览页显示配对码和二维码。
   接管防火墙在「安全」页：勾选接管、填好开放端口，点一次「保存并应用」；
   开启接管会先确认再请求一次管理员授权（之后启动/自启不再弹）。
2. 手机装 APK，同一 WiFi 打开，会自动列出电脑；点它、输配对码。
3. 电脑会弹出「设备配对请求」，点**允许**（20 秒不点自动拒绝）。
4. 之后：消息页发文本/图片，文件页浏览/预览/编辑/上传/下载。

关窗 = 收进托盘（任务栏图标仍在）；托盘菜单：显示窗口、打开共享目录、退出。
设置页可开关「开机自启」（v1.19 起默认开启）。

## 第三方运行时组件

除了 Windows 自带组件，服务端只有一个需要额外分发的可执行文件，已经提前下载好放进目录：

| 组件 | 版本 | 位置 | 许可 |
|---|---|---|---|
| frp / `frpc.exe` + `frps.exe` | **v0.72.1**（windows_amd64） | 仓库 `frp/`、发布包 `dist/frp/` | Apache-2.0（`frp/LICENSE`） |

- 程序启动时按「手填路径 → 程序目录/frp → data/frp → 仓库 frp → PATH」查找，正常解压发布包即可直接用 frp，不用再手动下载。
- `frpc.exe` 是客户端（程序运行必需）；`frps.exe` 只是给「想自己搭 frps 服务器」的人准备的，不启动也不影响本机。
- 其余运行时依赖都是系统自带：DDNS 走 Windows 10 1803+ 的 `curl.exe`，视频解码走 Media Foundation，压缩/解压（zip/7z/rar/tar）已编译进 exe，不落地第三方二进制。
- 想升级 frp 时：把新版 `frpc.exe` / `frps.exe`（以及 `LICENSE`）覆盖到 `frp/`，或直接下载 zip 后在页面「frpc 路径」里手选。

## 实测资源占用（release 构建）

| 项 | 数值 |
|---|---|
| `httpcore.exe` | **10.0 MB**，单文件、静态 CRT、无运行时依赖 |
| `frp/frpc.exe` | **16.6 MB**（frp v0.72.1，随包分发） |
| `frp/frps.exe` | **20.3 MB**（可选，自建 frps 时用） |
| 常驻内存 | 约 **104 MB**（大头是 egui/OpenGL 与 19 MB 中文字体） |
| 空闲 CPU（前台） | ≈ **0.8%**（400ms 重绘 + 文件变化侦测） |
| 后台 CPU（托盘/最小化） | ≈ **0%**（60 秒兜底重绘；实测最小化 10 秒 CPU 增量 0） |
| APK | **17.1 MB**（内置 zip/7z/rar/tar 工具链 + ExoPlayer） |

## 测试

v1.19 的隔离实例端到端回归（配对 → 签名准入 → nonce 重放/坏签名/过期时间戳 → 删除进回收站）：

```powershell
cargo build                      # 先产出 target\x86_64-pc-windows-gnu\debug\httpcore.exe
python scripts\test-v1.19-e2e.py
# 也可以指定 release exe / 端口：
python scripts\test-v1.19-e2e.py --exe target\x86_64-pc-windows-gnu\release\httpcore.exe --port 48661
```

脚本使用独立 `target/e2e-home`（`HTTPCORE_TRASH_INTERNAL=1`，不会往开发机系统回收站里塞测试文件）；
全过后自动清理，失败时保留目录并打印服务端日志末尾。

> v1.18 起服务端只监听 HTTPS，所有回归脚本都改走 `https://`；自签证书在脚本里用
> `curl -k` / Python `ssl._create_unverified_context()` 跳过公网 CA 校验（业务校验不变）。

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-api.ps1 -Dir <服务端目录>
```

共 36 项：配对/鉴权/路径穿越/中文路径/文本读写与 etag 冲突/分块上传/**断点续传**/
Range/消息持久化/分类/打包下载/清空消息/重命名/回收站删除。

v1.9 的打包上传 / 自动解压 / 只解外层 / 密码 / 分卷 / 打包下载有独立回归脚本（55 项，只测服务端）：

```powershell
# 服务端需先启动；脚本会自己读配置里的配对码
$env:HTTPCORE_HEADLESS = 1     # 可选：无界面跑服务端
python scripts\test-server-v1.9.py --share <共享目录> --config <data\config.json>
```

压缩包夹具用 Python 生成；RAR 密码/分卷用例需要 WinRAR 的 `Rar.exe`（没有会自动 SKIP）。

HTTPS / 证书指纹 / 配对证明 / WSS 撤销的专项回归（隔离实例即可）：

```powershell
python scripts\\test-tls.py --base https://127.0.0.1:48620 --config <data\\config.json>
```

v1.11 的取消语义有独立回归脚本（19 项：单文件临时/最终文件清理、批量临时包清理、解压暂存不落盘）：

```powershell
python scripts\test-cancel-v1.11.py --share <共享目录> --home <服务端 home>
# 若已有生产实例占着 48620，可给测试服务端换端口并加 --base：
$env:HTTPCORE_ALLOW_MULTI = 1
python scripts\test-cancel-v1.11.py --share <共享目录> --home <home> --base https://127.0.0.1:48630
```

服务端单元测试：`cargo test --bin httpcore`（压缩 / 分卷 / 密码 / 只解外层 / 上传流式摘要与续传 / 已压缩格式 Store / 消息选区复制 / 通知合并 / frp 多连接配置与 verify / 旧配置迁移 / 自定义服务名称 / 配对码 / 界面锁 / 远程权限与参数 clamp，共 116 项）。

远程桌面独立端到端（隔离实例，只依赖 Python 标准库）：
```powershell
# 默认不注入鼠标键盘；加 --inputs 才会真的操作当前前台窗口
python scripts\test-remote-e2e.py
python scripts\test-remote-e2e.py --exe target\x86_64-pc-windows-gnu\release\httpcore.exe --port 48673
```
覆盖：配对 → `/api/remote/info` 默认允许 → WSS 101 + `remote_hello` + JPEG 帧 →
`view` 参数夹取 → 双显示器切换（含负坐标副屏）→ ping/pong → 断开清会话 →
总开关关闭时 info 显示关闭、WS 返回 403 `remote_disabled`。

> 注意：`test-api.ps1` 依赖「配对无需确认」，请先把服务端配置里的
> `security.confirm_pair` 设为 `false` 再跑（默认是 `true`，给日常使用）。

## 已知限制

- 公网直连/DDNS/frp 已实现；服务端只用 HTTPS/WSS（TLS 1.2/1.3 + 证书指纹固定），不提供明文 HTTP 兼容口。
- 服务端会接管 Windows 防火墙（默认开，v1.24 起）：只放行主端口 + 白名单，其余入站 TCP 阻断；关闭接管后完全不碰防火墙。
- frp 已内置 `frpc.exe`（frp v0.72.1，Apache-2.0），但仍需要一台公网可达的 frps；DDNS 的域名/Token 需要用户自己在服务商注册。
- frp 页只生成**上游标准 frpc.toml**：标准 frps、LoliaFRP、LoCyanFrp 这类可直接用；SakuraFrp / OpenFrp / ChmlFrp 等魔改客户端服务商请优先用它们自己的启动器（本程序无法生成其私有字段），详见 [`docs/FRP.md`](docs/FRP.md)。
- STCP/XTCP 只生成**服务端代理**，不生成 `[[visitors]]`；访问端要另跑 frpc visitor，手机 App 不能直接当 visitor，手机远程请用 TCP/HTTPS。
- 公网直连只支持 IPv6 DDNS（v1.23 起移除公网 IPv4 直连与端口转发）；系统没有可公网路由的 IPv6 时请用 frp。
- 防火墙接管需要管理员权限：v1.28 起发布版启动时自动用 UAC 拉起管理员副本，取消授权仍可运行但规则不生效；
  开机自启优先用「计划任务 + 最高权限」，登录时不弹 UAC。调试构建默认不提权（需 `--elevate`）。
- 接管只改入站：阻断所有未放行的入站 TCP（未放行的 80/443、RDP、SMB）；要保留的服务把端口填到「安全 → 开放端口」。
- HTTPcore 不代理、也不鉴权其他本地服务（v1.28 补丁）：游戏 / NAS / 面板等需要认证时，
  请在该服务自己的后端配置登录密码、访问密钥或来源限制（**内置远程桌面除外**：它走 HTTPcore
  自己的配对令牌 + 设备「允许远程控制」勾选 + 界面密码权限校验）；frp 页的服务名称只是展示标签，
  不是安全边界，HTTPcore 只负责把本地端口穿透出去和按端口放行。
- 界面密码保护（v1.28）只保护本机窗口和**远程权限修改**，不改变手机端/API 的鉴权；
  忘记密码需手动编辑 `data/config.json` 关闭 `ui_lock.enabled`。
- 远程桌面（v1.29）仅服务端 Windows、手机 Android：不传声音/剪贴板/文件拖拽，不支持 RDP 客户端；
  UAC 安全桌面/锁屏抓不到画面；以普通权限运行时，注入的键盘鼠标受 Windows UIPI 限制，不能操作
  管理员权限窗口（发布版以管理员启动时通常可以）。
- 客户端严格签名需要 1.19+ APK；旧 APK 仍可配对，但只能走纯 Bearer，不会自动升级。
- 手机端后台通知依赖系统放行（v1.37）：开启「后台运行」并允许通知后，App 退到后台仍会
  后台保持 WebSocket 实时连接（通知通常不到 1 秒，另有 30 秒 HTTP 兜底轮询）；被厂商省电策略冻结时按设置页引导把
  电池优化设为「无限制」、允许自启动。App 进程被系统强杀且未恢复服务时，要等下次打开 App 才同步。
- 视频/音频解码依赖系统组件：视频用 Media Foundation（HEVC 等格式需系统已装解码器），音频用 rodio/symphonia。
- PDF 仍走「下载后用系统应用打开」。
- 文本编辑上限 1 MB（服务端 `text_max` 可调），超出自动转只读预览；本地文本同样 1 MB。
- 「本地」页在 Android 11+ 需要「所有文件访问」权限；这是系统特殊权限，部分机型入口较深。本地文件删除是直接删除；共享文件删除进 Windows 系统回收站（网络盘/U 盘回退 `.httpcore-trash`）。
- 取消上传时如果手机正好断网，服务端 `.hcupload` 临时文件可能来不及删；它不会出现在文件列表里，但会占一点共享目录空间。
- 手机端尚未在真机上跑过（本机无设备），首次安装请自测。
