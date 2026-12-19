#!/usr/bin/env python3
"""HTTPcore v1.18 TLS 专项回归：HTTPS-only / 证书指纹 / 配对证明 / WSS 撤销。

用法（服务端需先启动；默认要求 security.confirm_pair=false 才能自动拿到 token）：
    python scripts/test-tls.py --base https://127.0.0.1:48620 --config <home>\\data\\config.json
"""
import argparse
import base64
import hashlib
import hmac
import json
import os
import socket
import ssl
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

BASE = "https://127.0.0.1:48620"
SSL_CTX = ssl._create_unverified_context()
PASS = 0
FAIL = 0


def check(name, cond, detail=""):
    global PASS, FAIL
    if cond:
        PASS += 1
        print(f"  PASS  {name} {detail}")
    else:
        FAIL += 1
        print(f"  FAIL  {name} {detail}")


def http(method, path, body=None, token=None, timeout=15):
    data = json.dumps(body, ensure_ascii=False).encode() if body is not None else None
    r = urllib.request.Request(BASE + path, data=data, method=method)
    if body is not None:
        r.add_header("Content-Type", "application/json")
    if token:
        r.add_header("Authorization", "Bearer " + token)
    try:
        with urllib.request.urlopen(r, timeout=timeout, context=SSL_CTX) as resp:
            raw = resp.read()
            return resp.status, raw
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def jbody(raw):
    try:
        return json.loads(raw or b"{}")
    except Exception:
        return {}


def host_port():
    u = urllib.parse.urlparse(BASE)
    return u.hostname or "127.0.0.1", u.port or 48620


def cert_fp_from_server(host, port):
    """用标准库直接拉一次证书，和 /api/info 的 tls_fp 对比。"""
    pem = ssl.get_server_certificate((host, port))
    der = ssl.PEM_cert_to_DER_cert(pem)
    return hashlib.sha256(der).hexdigest()


def ws_connect(host, port, token):
    ctx = ssl._create_unverified_context()
    s = socket.create_connection((host, port), timeout=10)
    s = ctx.wrap_socket(s, server_hostname=host)
    key = base64.b64encode(os.urandom(16)).decode()
    req = (
        f"GET /api/ws HTTP/1.1\r\n"
        f"Host: {host}:{port}\r\n"
        f"Upgrade: websocket\r\n"
        f"Connection: Upgrade\r\n"
        f"Sec-WebSocket-Key: {key}\r\n"
        f"Sec-WebSocket-Version: 13\r\n"
        f"Authorization: Bearer {token}\r\n\r\n"
    )
    s.sendall(req.encode())
    buf = b""
    while b"\r\n\r\n" not in buf:
        chunk = s.recv(4096)
        if not chunk:
            raise RuntimeError("WebSocket 握手被关闭")
        buf += chunk
    head, rest = buf.split(b"\r\n\r\n", 1)
    if b"101" not in head.split(b"\r\n")[0]:
        raise RuntimeError("WebSocket 升级失败: " + head.decode("utf-8", "replace")[:200])
    return s, rest


def main():
    global BASE
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default=BASE)
    ap.add_argument("--config", required=True)
    ap.add_argument("--code", default="", help="不传则读 config 里的 pair_code")
    a = ap.parse_args()
    BASE = a.base.rstrip("/")
    cfg = json.load(open(a.config, encoding="utf-8"))
    code = a.code or str(cfg.get("pair_code", ""))
    confirm = bool(cfg.get("security", {}).get("confirm_pair", True))

    # 1. /api/info：声明 TLS，并且指纹是 64 位 hex
    st, raw = http("GET", "/api/info")
    info = jbody(raw)
    check("/api/info 200", st == 200, st)
    check("声明 tls=true", info.get("tls") is True)
    fp = info.get("tls_fp", "")
    check("tls_fp 是 SHA-256 hex", len(fp) == 64 and all(c in "0123456789abcdef" for c in fp), fp)
    check("protocol >= 2", int(info.get("protocol", 0)) >= 2, info.get("protocol"))

    # 2. 实际证书指纹 == /api/info 声明（中间人改 info 会对不上）
    host, port = host_port()
    try:
        actual = cert_fp_from_server(host, port)
        check("实际证书指纹 == 服务端声明", actual == fp, actual)
    except Exception as e:
        check("能读到服务端证书", False, repr(e))

    # 3. TLS 版本 >= 1.2
    try:
        ctx = ssl._create_unverified_context()
        s = ctx.wrap_socket(socket.create_connection((host, port), timeout=5), server_hostname=host)
        ver = s.version()
        s.close()
        check("TLS 版本 >= 1.2", ver in ("TLSv1.2", "TLSv1.3"), ver)
    except Exception as e:
        check("TLS 版本 >= 1.2", False, repr(e))

    # 4. 明文 HTTP 必须被拒绝（不能悄悄退回明文）
    try:
        plain = socket.create_connection((host, port), timeout=5)
        plain.sendall(b"GET /api/info HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        plain.settimeout(5)
        got = plain.recv(64)
        plain.close()
        # TLS 端口收到明文会回一个 TLS alert（0x15 0x03 ...）后关闭，绝不会回 HTTP 响应。
        check("明文 HTTP 被拒绝", not got.startswith(b"HTTP/"), repr(got))
    except Exception:
        check("明文 HTTP 被拒绝", True, "连接被关闭/拒绝")

    # 5. 配对证明：HMAC-SHA256(code, server_id|tls_fp)
    st, raw = http("POST", "/api/pair", {"code": code, "name": "TLS-Test", "mac_hash": "tls-test"})
    pr = jbody(raw)
    check("配对接口 200", st == 200, st)
    if confirm:
        check("配对需要电脑确认，跳过后续自动用例", pr.get("status") == "pending")
        print(f"\n{PASS} passed, {FAIL} failed")
        return 0 if FAIL == 0 else 1
    token = pr.get("token", "")
    check("拿到 token", bool(token), len(token))
    check("配对响应带 tls_fp", pr.get("tls_fp") == fp, pr.get("tls_fp"))
    want = hmac.new(code.encode(), f"{info.get('server_id')}|{fp}".encode(), hashlib.sha256).hexdigest()
    check("fp_proof 与本地复算一致", hmac.compare_digest(want, pr.get("fp_proof", "")))

    # 6. 错误配对码必须 401
    st, _ = http("POST", "/api/pair", {"code": "000000", "name": "bad"})
    check("错误配对码 401", st == 401, st)

    # 7. 已建立 WSS：删除设备后必须被服务端立即踢断
    ws = None
    try:
        ws, rest = ws_connect(host, port, token)
        if not rest:
            rest = ws.recv(4096)
        check("WSS 鉴权通过并收到 hello", b"hello" in rest, rest[:80])
        st, raw = http("GET", "/api/devices", token=token)
        devs = jbody(raw).get("devices", [])
        check("设备列表能查到当前设备", len(devs) >= 1, len(devs))
        if devs:
            did = devs[0]["id"]
            st, _ = http("POST", "/api/devices/revoke", {"id": did}, token=token)
            check("撤销设备 200", st == 200, st)
            ws.settimeout(5)
            closed = False
            deadline = time.time() + 5
            while time.time() < deadline:
                try:
                    b = ws.recv(4096)
                except socket.timeout:
                    break
                if b == b"" or (b and (b[0] & 0x0F) == 0x8):
                    closed = True
                    break
            check("撤销后已建立的 WSS 被立即关闭", closed)
    except Exception as e:
        check("WSS 撤销链路", False, repr(e))
    finally:
        if ws is not None:
            try:
                ws.close()
            except Exception:
                pass

    # 8. 撤销后的 token 立刻 401
    st, _ = http("GET", "/api/devices", token=token)
    check("撤销后的 token 立即失效", st == 401, st)

    print(f"\n{PASS} passed, {FAIL} failed")
    return 0 if FAIL == 0 else 1


if __name__ == "__main__":
    sys.exit(main())