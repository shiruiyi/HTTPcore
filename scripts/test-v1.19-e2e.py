#!/usr/bin/env python3
"""v1.19 端到端回归：客户端签名准入 + 文件删除进回收站（隔离实例）。

用法（仓库根目录）：
    python scripts\\test-v1.19-e2e.py
    python scripts\\test-v1.19-e2e.py --exe target\\x86_64-pc-windows-gnu\\debug\\httpcore.exe --port 48661

脚本会：
1. 在 target/e2e-home 下写一份独立配置（confirm_pair=false、require_signature=true、autostart=false）；
2. 用 HTTPCORE_ALLOW_MULTI=1 / HTTPCORE_HEADLESS=1 起一个服务端；
3. 配对拿到 token + client_key；
4. 验证：无签名 403、签名 200、nonce 重放 403、坏签名 403、过期时间戳 403；
5. 上传一个测试文件，调 /api/fs/delete，确认进回收站（测试用例通过 HTTPCORE_TRASH_INTERNAL=1
   强制走共享目录 .httpcore-trash，避免污染开发机的系统回收站）；
6. 结束时停止服务端、清理测试目录。

只依赖 Python 标准库。退出码 0 = 全过。
"""

import argparse
import hashlib
import hmac
import http.client
import json
import os
import shutil
import socket
import ssl
import subprocess
import sys
import time
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_EXE = os.path.join(ROOT, "target", "x86_64-pc-windows-gnu", "debug", "httpcore.exe")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", default=DEFAULT_EXE)
    ap.add_argument("--home", default=os.path.join(ROOT, "target", "e2e-home"))
    ap.add_argument("--port", type=int, default=48661)
    args = ap.parse_args()

    exe = os.path.abspath(args.exe)
    home = os.path.abspath(args.home)
    port = args.port
    share = os.path.join(home, "share")
    if not os.path.isfile(exe):
        print(f"找不到服务端：{exe}（先 cargo build 或 --exe 指定）")
        return 2

    shutil.rmtree(home, ignore_errors=True)
    os.makedirs(os.path.join(home, "data"), exist_ok=True)
    os.makedirs(share, exist_ok=True)
    cfg = {
        "server_id": str(uuid.uuid4()),
        "server_name": "E2E-Test",
        "port": port,
        "share_root": share,
        "pair_code": "654321",
        "autostart": False,
        "autostart_hidden": False,
        "config_version": 2,
        "video_decoder": "auto",
        "allow_edit": True,
        "text_max": 1048576,
        "notify_upload": False,
        "security": {
            "confirm_pair": False,
            "pair_timeout_secs": 20,
            "client_gate": {"require_signature": True, "skew_secs": 120},
        },
        "tunnel": {"enabled": False, "mode": "direct"},
        "cert": {"mode": "self_signed"},
    }
    with open(os.path.join(home, "data", "config.json"), "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False, indent=2)

    env = dict(
        os.environ,
        HTTPCORE_HOME=home,
        HTTPCORE_HEADLESS="1",
        HTTPCORE_ALLOW_MULTI="1",
        # 测试不要往开发机的系统回收站里塞临时文件
        HTTPCORE_TRASH_INTERNAL="1",
    )
    log_path = os.path.join(home, "server.log")
    log = open(log_path, "wb")
    proc = subprocess.Popen([exe], env=env, stdout=log, stderr=subprocess.STDOUT)
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    ok = True

    def check(name, cond, detail=""):
        nonlocal ok
        print(("PASS " if cond else "FAIL ") + name + ((" :: " + detail) if detail else ""))
        if not cond:
            ok = False

    def wait_port(deadline=20):
        end = time.time() + deadline
        while time.time() < end:
            try:
                socket.create_connection(("127.0.0.1", port), timeout=0.5).close()
                return True
            except OSError:
                time.sleep(0.2)
        return False

    def request(method, path, body=None, headers=None):
        c = http.client.HTTPSConnection("127.0.0.1", port, context=ctx, timeout=10)
        data = None
        h = dict(headers or {})
        if body is not None:
            data = json.dumps(body).encode()
            h["Content-Type"] = "application/json"
        c.request(method, path, body=data, headers=h)
        r = c.getresponse()
        raw = r.read()
        c.close()
        return r.status, raw

    def signed(method, path, token, key, nonce=None, ts=None):
        ts = str(int(time.time()) if ts is None else ts)
        nonce = nonce or uuid.uuid4().hex
        msg = f"{method}\n{path}\n{ts}\n{nonce}".encode()
        sig = hmac.new(bytes.fromhex(key), msg, hashlib.sha256).hexdigest()
        return {
            "Authorization": f"Bearer {token}",
            "X-HC-Ts": ts,
            "X-HC-Nonce": nonce,
            "X-HC-Sig": sig,
        }

    try:
        check("服务端端口可用", wait_port(), str(port))
        st, raw = request("GET", "/api/info")
        info = json.loads(raw)
        check("/api/info 200 + HTTPS", st == 200 and info.get("tls") is True, f"status={st}")
        check("/api/info 下发签名要求", info.get("signed_requests") is True)

        st, raw = request(
            "POST",
            "/api/pair",
            {"code": "654321", "name": "e2e-python", "mac_hash": "deadbeef", "sig": True},
        )
        pair = json.loads(raw)
        token = pair.get("token", "")
        key = pair.get("client_key", "")
        check("配对成功", st == 200 and pair.get("status") == "approved", f"status={st}")
        check("配对返回 client_key", len(key) == 64, key[:12])

        st, _ = request("GET", "/api/devices", headers={"Authorization": f"Bearer {token}"})
        check("无签名请求被拒 403", st == 403, f"status={st}")

        st, _ = request("GET", "/api/devices", headers=signed("GET", "/api/devices", token, key))
        check("签名请求通过 200", st == 200, f"status={st}")

        h = signed("GET", "/api/devices", token, key, nonce="fixednonce123456")
        st1, _ = request("GET", "/api/devices", headers=h)
        st2, _ = request("GET", "/api/devices", headers=h)
        check("nonce 重放被拒", st1 == 200 and st2 == 403, f"{st1} then {st2}")

        bad = signed("GET", "/api/devices", token, key)
        bad["X-HC-Sig"] = "00" * 32
        st, _ = request("GET", "/api/devices", headers=bad)
        check("坏签名被拒 403", st == 403, f"status={st}")

        old = signed("GET", "/api/devices", token, key, ts=str(int(time.time()) - 3600))
        st, _ = request("GET", "/api/devices", headers=old)
        check("过期时间戳被拒 403", st == 403, f"status={st}")

        # 旧客户端（不声明 sig）配对：不下发 client_key，严格模式不应误伤
        try:
            with open(os.path.join(home, "data", "config.json"), encoding="utf-8") as f:
                rotated = json.load(f).get("pair_code", "")
        except OSError:
            rotated = ""
        st, raw = request(
            "POST", "/api/pair", {"code": rotated, "name": "legacy-client", "mac_hash": "cafe"}
        )
        legacy = json.loads(raw)
        legacy_token = legacy.get("token", "")
        check("旧客户端配对成功", st == 200 and legacy.get("status") == "approved", f"status={st}")
        check("旧客户端不下发 client_key", legacy.get("client_key", "") == "")
        st, _ = request("GET", "/api/devices", headers={"Authorization": f"Bearer {legacy_token}"})
        check("旧客户端仍可用 Bearer（兼容）", st == 200, f"status={st}")

        path = os.path.join(share, "to-delete.txt")
        with open(path, "w", encoding="utf-8") as f:
            f.write("delete me")
        st, raw = request(
            "GET", "/api/fs/list?path=", headers=signed("GET", "/api/fs/list?path=", token, key)
        )
        check("文件列表包含测试文件", st == 200 and "to-delete.txt" in raw.decode())

        st, raw = request(
            "POST",
            "/api/fs/delete",
            {"paths": ["to-delete.txt"]},
            signed("POST", "/api/fs/delete", token, key),
        )
        check("删除接口 200", st == 200, raw.decode()[:160])
        check("原文件已消失", not os.path.exists(path))
        found = False
        trash_root = os.path.join(share, ".httpcore-trash")
        for base, _dirs, files in os.walk(trash_root):
            if "to-delete.txt" in files:
                found = True
        check("进入共享目录回收站（测试模式）", found)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
        log.close()
        if not ok:
            print("--- 服务端日志末尾 ---")
            try:
                with open(log_path, "rb") as f:
                    for line in f.read().decode("utf-8", "replace").splitlines()[-15:]:
                        print("  " + line)
            except OSError:
                pass
        if ok:
            shutil.rmtree(home, ignore_errors=True)

    print("RESULT:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())