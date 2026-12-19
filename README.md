# HTTPcore

HTTPcore 是一个在 Windows 上常驻的局域网文件 / 消息服务端，配套 Android 客户端。
它提供设备配对、文本与图片消息、共享目录浏览与传输、内网穿透（frp）、DDNS、反向代理（nginx）、证书管理（自签 / 导入 / Let's Encrypt）和远程桌面等功能。所有数据默认保存在本机，不需要浏览器，也不依赖第三方云存储。

## 下载

预编译安装程序、Android APK、源码压缩包、完整项目文档和发布说明见 [Releases](https://github.com/shiruiyi/HTTPcore/releases)：

- `HTTPcore-Setup-<版本>.exe`：Windows 服务端安装程序（推荐，已内置 `frp/` 与 `nginx/`）
- `HTTPcore-<版本>.apk`：Android 客户端（Android 8.0+）
- `HTTPcore-<版本>-source.zip`：完整项目源码、构建脚本与文档（不含个人配置或签名密钥）
- `README.md`：完整功能、协议、测试与故障排查文档

## 快速开始

1. 运行 Windows 安装程序，按向导完成安装（需要管理员权限）。首次启动会在程序目录生成自己的配置、数据库和自签证书，安装程序只创建空的 `share/` 目录和随机配对码。
2. 在 Android 8.0+ 手机上安装 APK，允许“安装未知来源应用”。
3. 手机与电脑处于同一局域网，打开 App，输入电脑显示的 6 位配对码并在电脑端确认。
4. 公网访问、DDNS、frp、nginx、远程桌面等功能默认不开启；需要时再在界面中配置。

## 构建（简要）

Windows 服务端需要 Rust GNU 工具链、MinGW-w64 与 Inno Setup 6.7+：

```powershell
.\build.ps1 build --release --locked --bin httpcore --bin httpcore-updater
Copy-Item target\x86_64-pc-windows-gnu\release\httpcore.exe dist\HTTPcore-1.50.0.exe
Copy-Item target\x86_64-pc-windows-gnu\release\httpcore-updater.exe dist\HTTPcore-Updater-1.50.0.exe
powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
```

Android 客户端需要 JDK 17、Android SDK 与 Gradle 8.11+。先按 `android/keystore.properties.example` 配置自己的签名密钥，再运行 `scripts/build-android.ps1 :app:assembleRelease`。未配置签名时只能得到未签名 APK。

生成不含个人配置的源码包：

```powershell
python scripts\package-source.py
```

完整工具链要求、签名配置与源码打包方式见 [Releases](https://github.com/shiruiyi/HTTPcore/releases) 中的 `RELEASE.md`。

## 安全提示

- **只在可信环境运行。** 服务端所在电脑、登录账户、共享目录、配对码和远程访问密钥都应由你控制；不要在公共电脑、他人代管主机或不可信的免费穿透节点上运行。
- **保护配对码和密钥。** 任何拿到配对码、访问令牌或已配对手机的人都可能读取、修改或删除共享目录文件；远程桌面还允许查看屏幕、注入键鼠和采集系统声音。不用的设备请及时删除。
- **公网暴露会扩大攻击面。** 仅在确有需要时开启 frp / DDNS / nginx；使用强随机 token、强密码，限制开放端口与来源 IP；示例配置里的 token / password 都只是占位符。
- **做好备份。** 手机端的删除、覆盖、重命名直接作用于电脑真实文件；`data/` 保存配置、设备、消息、证书和日志，重要数据请自行备份。
- **发布包不含个人配置或签名材料。** 打包白名单排除 `dist/data`、`dist/share`、`.dsh` / `_probe` / `_shots` / `_test*` 等调试测试目录、日志、TLS 私钥、`android/httpcore.jks`、`android/keystore.properties` 与 `android/local.properties`。不要把开发者的 `data/`、`share/` 或签名密钥用于生产。
- **安装包未做 Authenticode 签名，APK 使用发布者自有密钥签名。** 请核对 Release 中的 `SHA256SUMS.txt`；对外分发建议用自己的证书重新签名。
- **第三方组件与素材。** frp、nginx、OpenH264、Rust / Android 依赖及图标 / 立绘素材分别遵循各自许可；角色立绘仅随项目展示，再分发或商用前请自行确认并取得权利人许可。

## 许可

项目代码以 MIT License 分发，见 [LICENSE](LICENSE)；使用条款、免责声明与第三方许可见源码包内 `docs/TERMS.md`。
