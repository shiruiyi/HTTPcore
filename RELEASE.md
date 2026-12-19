# HTTPcore v1.50.0 发布说明

HTTPcore 是一个在 Windows 上常驻的局域网文件 / 消息服务端，配套 Android 客户端。
它提供配对、文本与图片消息、共享目录浏览与传输、内网穿透（frp）、DDNS、
反向代理（nginx）、证书管理（自签 / 导入 / Let's Encrypt）和远程桌面等功能。
所有数据默认保存在本机，不需要浏览器，也不依赖第三方云存储。

> 这是 `shiruiyi/HTTPcore` 的首次公开发布。源码、构建脚本和第三方组件许可随源码包提供。

## 下载文件

| 文件 | 说明 |
| --- | --- |
| `HTTPcore-Setup-1.50.0.exe` | **Windows 服务端安装程序（推荐）**，已内置主程序、更新组件、`frp/` 和 `nginx/` |
| `HTTPcore-1.50.0.exe` | Windows 服务端主程序（便携版，需自行保持 `frp/frpc.exe` 在同目录的 `frp/` 中） |
| `HTTPcore-Updater-1.50.0.exe` | 自动更新组件，主程序自动调用；请和主程序放在同一目录 |
| `HTTPcore-1.50.0.apk` | Android 客户端，要求 Android 8.0（API 26）及以上 |
| `HTTPcore-1.50.0-source.zip` | 项目源码、构建脚本、文档和运行所需第三方二进制，**不含个人数据或签名密钥** |
| `README.md` | 完整项目文档（功能、协议、构建、测试等；在 Release 单独提供，也在源码包内） |
| `RELEASE.md` | 本发布说明（仓库根目录和源码包内；Release 页面正文同步展示） |
| `SHA256SUMS.txt` | 上述发布附件的 SHA-256 校验值 |

`HTTPcore-1.50.0.exe` 与 `HTTPcore-Updater-1.50.0.exe` 的文件名是自动更新约定的
发布资产名，请不要改名。

## 安装与首次使用

1. 下载后先核对 SHA-256（PowerShell）：

   ```powershell
   Get-FileHash .\HTTPcore-Setup-1.50.0.exe -Algorithm SHA256
   ```

   结果应与 `SHA256SUMS.txt` 中同名条目一致。
2. 运行 `HTTPcore-Setup-1.50.0.exe`。安装需要管理员权限。安装程序、主程序和更新器
   均使用项目自签名代码签名证书签名（公钥见 `installer/codesign/HTTPcore-codesign.cer`），
   但 Windows 默认不信任该自签证书，仍可能显示“未知发布者”或 SmartScreen 提示；
   请先核对哈希和下载来源，再决定是否信任该发布者。
3. 安装后首次启动会在程序目录生成 `data/config.json`、数据库和自签 TLS 证书。
   安装程序会创建一个空的 `share/` 共享目录和随机的 6 位配对码；**不会**带入
   开发者的配置、数据库、证书、日志或共享文件。
4. Android 手机安装 APK，允许“安装未知来源应用”。手机与电脑在同一局域网时，
   App 会发现服务端，输入电脑上显示的配对码并在电脑端确认配对。
5. 公网访问、DDNS、frp、nginx、远程桌面等功能默认不开启；需要时再在界面中配置，
   并阅读对应文档（`docs/FRP.md`、`docs/CERT.md`、`docs/REMOTE.md`）。

## 安全提示（请务必阅读）

- **只在可信环境运行。** 服务端所在电脑、登录账户、共享目录、配对码和远程访问
  密钥都应由你控制。不要在公共电脑、他人代管主机或不可信的免费穿透节点上运行。
- **只使用 HTTPS / WSS。** 服务端默认使用启动时生成的自签 ECDSA 证书，客户端按
  证书指纹固定信任；首次配对后，证书或设备记录变化需要重新配对。请勿把服务端
  改成明文 HTTP 或关闭客户端证书校验。
- **保护配对码和密钥。** 任何拿到配对码、访问令牌或已配对手机的人都可能读取、
  修改或删除共享目录中的文件；远程桌面还允许查看屏幕、注入键鼠和采集系统声音
  （不采集麦克风）。不用的设备请及时删除，配对码可手动刷新。
- **公网暴露会扩大攻击面。** 仅在确有需要时开启 frp / DDNS / nginx；使用强随机
  token、强密码和最小化开放端口，优先限制来源 IP，并避免把管理入口直接暴露给
  整个互联网。注意 frp 配置示例中的 `token`、nginx 示例中的密码都只是占位符。
- **做好备份。** 手机端的删除、覆盖、重命名直接作用于电脑共享目录，传输中断或
  磁盘故障也可能损坏文件。`data/` 保存配置、设备、消息、证书、日志等，请按需
  备份；重要数据不要只保留一份。
- **本发布不包含任何个人配置或签名材料。** 打包白名单会排除：`dist/data`、
  `dist/share`、项目内 `.dsh` / `_probe` / `_shots` / `_test*` 等调试和测试目录、
  运行日志、TLS 私钥、`android/httpcore.jks`、`android/keystore.properties`、
  `android/local.properties` 等。请勿把开发者个人配置用于生产。
- **Windows 安装程序使用自签名代码签名证书；APK 使用发布者自有密钥签名。**
  自签名证书默认不会被 Windows 信任，未手动信任前仍可能显示“未知发布者”提示。
  需要信任时，可将 `installer/codesign/HTTPcore-codesign.cer` 导入当前用户的
  “受信任的根证书颁发机构”和“受信任的发布者”，然后重新检查签名；不确定时
  不要导入。下载后请核对 `SHA256SUMS.txt`。对外分发建议使用受信任 CA 签发的
  代码签名证书和你的 Android 签名密钥重新签名；不要提交或分发 `.pfx`、`.jks`、
  `keystore.properties`、`data/`、`share/`。
- **第三方组件与素材。** frp、nginx、OpenH264、Rust / Android 依赖及图标 / 立绘
  素材分别遵循各自许可。角色立绘仅随项目作展示；再分发或商用前请自行确认并取得
  权利人许可。详见 `LICENSE`、`docs/TERMS.md` 和 `frp/`、`nginx/` 下的许可文件。

## 从源码构建

环境要求：Windows 10 / 11 x64；Rust stable GNU 工具链
（`x86_64-pc-windows-gnu`，见 `rust-toolchain.toml`、`.cargo/config.toml`）；
MinGW-w64 的 `dlltool.exe` / `gcc.exe` / `windres.exe` 在 `PATH` 中（`build.ps1`
会优先尝试加入 `E:\Toolchain\mingw64\bin`）；Inno Setup 6.7+ 的 `ISCC.exe`
（用于生成 Windows 安装程序）。

### Windows 服务端

```powershell
cd <项目目录>
.\build.ps1 build --release --locked --bin httpcore --bin httpcore-updater
# 产物：
# target\x86_64-pc-windows-gnu\release\httpcore.exe
# target\x86_64-pc-windows-gnu\release\httpcore-updater.exe

Copy-Item target\x86_64-pc-windows-gnu\release\httpcore.exe dist\HTTPcore-1.50.0.exe
Copy-Item target\x86_64-pc-windows-gnu\release\httpcore-updater.exe dist\HTTPcore-Updater-1.50.0.exe

# 生成安装程序（不带 -Build 时会校验 dist 二进制与 target 最新构建一致）
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
# 一步重新编译、签名（主程序 / 更新器 / 安装程序）并打包：
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1 -Build -Sign
# 产物：dist\HTTPcore-Setup-1.50.0.exe
```

默认 `build.ps1` 会自动构建到 `x86_64-pc-windows-gnu` 目标；若本机工具链路径不同，
请先自行设置 `PATH` / `WINDRES` / `CC`，或修改脚本中的工具链路径。

### Windows 代码签名（自签名证书）

发布资产中的主程序、更新器和安装程序均带 Authenticode 签名。本发布使用自签名
代码签名证书：

- 主题：`CN=shiruiyi`
- 指纹：`A366E6D39EC4474BF3F029D0E27479CDA3D927EB`
- 有效期：2026-12-19 至 2029-12-19
- 公钥证书：`installer/codesign/HTTPcore-codesign.cer`
- 私钥只保存在构建机的 `Cert:\CurrentUser\My`，**不随源码包或 Release 分发**

首次在构建机生成证书：

```powershell
powershell -ExecutionPolicy Bypass -File scripts\new-codesign-cert.ps1
```

`-Sign` 会自动选择 `Cert:\CurrentUser\My` 中最新且带 Code Signing EKU 的证书；
也可以用 `-SignThumbprint <指纹>` 或环境变量 `HTTPCORE_CODE_SIGN_THUMBPRINT` 指定。
签名对象包括签名前的 `target` 主程序 / 更新器（并复制到 `dist`）以及最终安装程序。
签名脚本为 `scripts\sign-windows.ps1`。

自签名证书默认不被 Windows 信任，需要本机信任时可将公钥证书导入当前用户的
“受信任的根证书颁发机构”和“受信任的发布者”：

```powershell
Import-Certificate -FilePath installer\codesign\HTTPcore-codesign.cer -CertStoreLocation Cert:\CurrentUser\Root
Import-Certificate -FilePath installer\codesign\HTTPcore-codesign.cer -CertStoreLocation Cert:\CurrentUser\TrustedPublisher
Get-AuthenticodeSignature .\HTTPcore-Setup-1.50.0.exe | Format-List Status,StatusMessage,SignerCertificate
```

只导入你确认信任的证书。公钥证书随源码包和 Release 提供；私钥、`.pfx`、`.p12`
永远不要上传或提交到仓库。

### Android 客户端

需要 JDK 17、Android SDK（platform 35 / build-tools 35）和 Gradle 8.11+。
仓库没有 Gradle Wrapper，`scripts/build-android.ps1` 会使用环境变量或本机
`E:\Android` 下的工具链：

```powershell
$env:JAVA_HOME='<你的 JDK 17 目录>'
$env:ANDROID_HOME='<你的 Android SDK 目录>'
$env:GRADLE_USER_HOME='<可选的 Gradle 缓存目录>'
cd <项目目录>\android

# 首次构建前，生成自己的签名密钥（示例；请使用强密码并妥善保管）
keytool -genkeypair -v -keystore my-release.jks -alias my-release-key `
  -keyalg RSA -keysize 2048 -validity 10000
Copy-Item keystore.properties.example keystore.properties
# 编辑 keystore.properties：storeFile=my-release.jks 以及口令 / alias

../scripts/build-android.ps1 :app:assembleRelease
# 或：gradle :app:assembleRelease（需要依赖可联网 / 已缓存）
# 产物：app\build\outputs\apk\release\app-release.apk
```

如果本地没有缓存依赖，请直接使用 Gradle（不要带 `--offline`）或先联网同步依赖。
未配置 `android/keystore.properties` 时仍会产出未签名 APK，只能用于本地验证，
不能直接分发给用户。签名文件和 `keystore.properties` 永远不要提交到仓库或打进
源码压缩包。

### 生成不含个人配置的源码包

项目根目录提供了白名单打包脚本：

```powershell
python scripts\package-source.py
# 默认输出：dist\HTTPcore-1.50.0-source.zip
```

脚本按显式白名单收集源码、文档、构建脚本和运行所需的 `frp/`、`nginx/`，并强制
排除运行数据、共享文件、测试 / 调试目录、日志、TLS 私钥、安卓签名密钥与本地
路径配置。发布前可用以下命令再次检查压缩包内容：

```powershell
tar -tf dist\HTTPcore-1.50.0-source.zip
# 或
python -c "import zipfile; z=zipfile.ZipFile(r'dist\HTTPcore-1.50.0-source.zip'); print('\n'.join(z.namelist()))"
```

## 发布资产校验

发布时同时上传 `SHA256SUMS.txt`。校验单个文件：

```powershell
Get-FileHash .\HTTPcore-1.50.0.apk -Algorithm SHA256
```

校验值仅保证你下载到的内容与本次发布一致；它不能替代对发布者身份的信任。
发现哈希不一致、文件被替换或来源可疑时，请不要安装。

## 许可与反馈

- 项目代码以 MIT License 分发，见 `LICENSE`；使用条款、免责声明与第三方许可见
  `docs/TERMS.md`。
- 问题反馈、版本更新与完整变更记录：<https://github.com/shiruiyi/HTTPcore/releases>。
