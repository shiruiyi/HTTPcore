#!/usr/bin/env python3
"""证书烟雾测试（隔离目录，不碰真实配置）：

1) 默认配置（没写 cert 段）→ 必须是自签证书，/api/info 的 tls_mode=self_signed；
2) 手动把 cert.mode 改成 acme 但没配域名 → 回退自签继续提供 HTTPS，
   配置里的 mode 保持 acme（后台还有机会自动升级），匿名 info 不泄露域名。

用法：python scripts/smoke-acme.py [exe 路径]
"""
import json, os, shutil, socket, ssl, subprocess, sys, time, uuid, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
    ROOT, "target", "x86_64-pc-windows-gnu", "debug", "httpcore.exe")
PORT = 48771
HOME = os.path.join(ROOT, "target", "acme-smoke")


def base_cfg(cert=None):
    share = os.path.join(HOME, "share")
    os.makedirs(share, exist_ok=True)
    cfg = {
        "server_id": str(uuid.uuid4()),
        "server_name": "ACME-SMOKE",
        "port": PORT,
        "share_root": share,
        "pair_code": "654321",
        "autostart": False,
        "autostart_hidden": False,
        "config_version": 9,
        "video_decoder": "auto",
        "allow_edit": True,
        "text_max": 1048576,
        "notify_upload": False,
        "security": {"confirm_pair": False, "pair_timeout_secs": 20,
                     "client_gate": {"require_signature": False, "skew_secs": 120}},
        "tunnel": {"enabled": False, "mode": "direct"},
        "remote": {"enabled": False},
    }
    if cert is not None:
        cfg["cert"] = cert
    return cfg


def start(cfg):
    shutil.rmtree(HOME, ignore_errors=True)
    os.makedirs(os.path.join(HOME, "data"), exist_ok=True)
    with open(os.path.join(HOME, "data", "config.json"), "w", encoding="utf-8") as f:
        json.dump(base_cfg(cfg), f, ensure_ascii=False, indent=2)
    env = dict(os.environ, HTTPCORE_HOME=HOME, HTTPCORE_HEADLESS="1",
               HTTPCORE_ALLOW_MULTI="1", HTTPCORE_NO_AUTOSTART="1",
               HTTPCORE_NO_ELEVATE="1")
    log = open(os.path.join(HOME, "server.log"), "wb")
    proc = subprocess.Popen([EXE], env=env, stdout=log, stderr=subprocess.STDOUT)
    for _ in range(80):
        try:
            socket.create_connection(("127.0.0.1", PORT), timeout=0.4).close()
            return proc, log
        except OSError:
            time.sleep(0.25)
    proc.terminate()
    raise AssertionError("服务没有起来")


def stop(proc, log):
    proc.terminate()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        proc.kill()
    log.close()
    time.sleep(0.3)
    with open(os.path.join(HOME, "server.log"), "rb") as f:
        return f.read().decode("utf-8", "replace")


def info(token=None):
    ctx = ssl._create_unverified_context()
    req = urllib.request.Request(f"https://127.0.0.1:{PORT}/api/info")
    if token:
        req.add_header("Authorization", "Bearer " + token)
    with urllib.request.urlopen(req, context=ctx, timeout=10) as r:
        return json.loads(r.read())


def pair():
    ctx = ssl._create_unverified_context()
    req = urllib.request.Request(
        f"https://127.0.0.1:{PORT}/api/pair",
        data=json.dumps({"code": "654321", "name": "smoke"}).encode(),
        method="POST")
    req.add_header("Content-Type", "application/json")
    with urllib.request.urlopen(req, context=ctx, timeout=10) as r:
        return json.loads(r.read())


# ---------------------------------------------------------------- 1) 默认自签
proc, log = start(None)  # 不写 cert 段：走程序默认值
try:
    i = info()
    print("[1] tls_mode =", i.get("tls_mode"), "| expire =", i.get("cert_expire_ms"))
    assert i.get("tls_mode") == "self_signed", "新装默认必须是自签证书"
    assert i.get("tls") is True and i.get("tls_fp"), "HTTPS 必须可用"
    assert i.get("cert_expire_ms") == 0, "自签不该有 ACME 到期时间"
    assert i.get("domain") in (None, ""), "匿名 info 不应带域名"
    tok = pair().get("token")
    assert tok, "配对失败"
    auth = info(tok)
    assert auth.get("authenticated") is True
    assert "domain" in auth, "已认证 info 应有 domain 字段"
finally:
    text = stop(proc, log)
with open(os.path.join(HOME, "data", "config.json"), encoding="utf-8") as f:
    saved = json.load(f)
assert saved["cert"]["mode"] == "self_signed", "默认配置应写成 self_signed"
assert "自签证书" in text, "日志应说明 TLS 用的是自签证书"
print("[1] PASS：默认自签证书")

# ---------------------------------------------------------------- 2) acme 无域名回退
proc, log = start({"mode": "acme", "acme_auto": False})
try:
    i = info()
    print("[2] tls_mode =", i.get("tls_mode"), "| expire =", i.get("cert_expire_ms"))
    assert i.get("tls_mode") == "acme", "配置里仍应记住用户选了 acme"
    assert i.get("tls") is True and i.get("tls_fp"), "必须回退自签后继续提供 HTTPS"
    assert i.get("cert_expire_ms") == 0
finally:
    text = stop(proc, log)
with open(os.path.join(HOME, "data", "config.json"), encoding="utf-8") as f:
    saved = json.load(f)
assert saved["cert"]["mode"] == "acme", "回退自签时不要覆盖用户选择"
assert "自动证书尚未就绪" in text, "日志应说明自动证书还没就绪"
print("[2] PASS：acme 未配域名 → 自签回退，配置不被改写")
print("ALL PASS")