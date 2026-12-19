HTTPcore · 托管 Nginx 说明
==========================

版本：nginx 1.31.11（Windows x86_64，mainline，官方原版）
来源：https://nginx.org/en/download.html
许可证：BSD-2-Clause（见同目录 LICENSE）

HTTPcore 的「服务 → Nginx 反代（测试）」会生成配置并直接托管这个 nginx.exe：
  - 只监听 HTTPS（外部端口默认 443，可改，不能与文件服务端口相同）；
  - 按路径把域名请求转给本机其他服务（例如 https://域名/api → http://127.0.0.1:8080），
    默认保留完整路径，可选去掉路径前缀；
  - 不代理文件服务自身端口（文件服务端口由文件服务自己监听/管理）；
  - 证书复用文件服务统一管理的域名证书（data/nginx/conf/tls 只是给 nginx 读的明文副本，
    停用/退出时清理）；
  - 开启时 Windows 防火墙自动放行外部端口（默认 443，需要管理员权限）。

不需要手动改 Nginx 配置。自动查找顺序：
  1. 页面手选的 nginx.exe
  2. 程序目录/nginx/nginx.exe
  3. 程序目录/nginx.exe
  4. data/nginx/nginx.exe
  5. PATH 里的 nginx.exe

配置、日志都在 data/nginx/ 下：conf/nginx.conf、logs/error.log、logs/access.log、logs/console.log。
程序退出时会清理托管的 nginx 子进程。