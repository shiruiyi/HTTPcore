#!/usr/bin/env python3
"""远程桌面端到端回归（隔离实例，只依赖 Python 标准库）。

用法（仓库根目录）：
    python scripts\\test-remote-e2e.py
    python scripts\\test-remote-e2e.py --exe target\\x86_64-pc-windows-gnu\\debug\\httpcore.exe --port 48671

覆盖：
1. 配对拿令牌（confirm_pair=false）；
2. GET /api/remote/info：默认允许、屏幕尺寸可读；
3. WSS /api/remote/ws 升级成功，收到 remote_hello + 第一张 JPEG 帧；
4. 客户端 view 参数被夹在上限内；鼠标/键盘/滚轮输入被接受；
5. ping → pong；断开后会话表清空；
6. 第二个实例把 remote.enabled 设为 false：info 显示关闭，WS 升级直接 403
   （错误码 remote_disabled）。

注意：抓屏需要交互式桌面。脚本在没有桌面的环境（例如纯服务/会话 0）会
把 info.available=false 视为失败并打印日志路径，方便区分「代码坏了」和
「环境没桌面」。
"""

import argparse
import base64
import hashlib
import http.client
import json
import os
import shutil
import socket
import ssl
import struct
import subprocess
import sys
import time
import uuid

# Windows 控制台默认 GBK，测试结论里带中文时容易乱码；显式切 UTF-8。
try:
    sys.stdout.reconfigure(encoding="utf-8")
except Exception:
    pass

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_EXE = os.path.join(ROOT, "target", "x86_64-pc-windows-gnu", "debug", "httpcore.exe")


class WsClient:
    """最小 WebSocket 客户端：够读 hello/帧、发文本、回 pong。"""

    def __init__(self, port, token, timeout=10.0):
        ctx = ssl.create_default_context()
        ctx.check_hostname = False
        ctx.verify_mode = ssl.CERT_NONE
        raw = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        self.sock = ctx.wrap_socket(raw, server_hostname="127.0.0.1")
        self.buf = b""
        key = base64.b64encode(os.urandom(16)).decode()
        req = (
            "GET /api/remote/ws HTTP/1.1\r\n"
            f"Host: 127.0.0.1:{port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            f"Authorization: Bearer {token}\r\n"
            "\r\n"
        )
        self.sock.sendall(req.encode())
        head = b""
        while b"\r\n\r\n" not in head:
            chunk = self.sock.recv(4096)
            if not chunk:
                break
            head += chunk
        head, _, rest = head.partition(b"\r\n\r\n")
        self.buf = rest
        self.status = int(head.split(b" ")[1]) if head.startswith(b"HTTP/") else 0
        self.body = b""
        if self.status != 101:
            # 被拒时服务端回的是普通 HTTP 响应：按 Content-Length 读完 JSON。
            headers = {}
            for line in head.split(b"\r\n")[1:]:
                if b":" in line:
                    k, v = line.split(b":", 1)
                    headers[k.strip().lower()] = v.strip()
            self.body = rest
            n = int(headers.get(b"content-length", b"0") or b"0")
            while len(self.body) < n:
                chunk = self.sock.recv(4096)
                if not chunk:
                    break
                self.body += chunk

    def _read(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(max(4096, n - len(self.buf)))
            if not chunk:
                raise EOFError("连接已关闭")
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def frame(self, timeout=10.0):
        self.sock.settimeout(timeout)
        b1, b2 = self._read(2)
        op = b1 & 0x0F
        masked = b2 & 0x80
        n = b2 & 0x7F
        if n == 126:
            n = struct.unpack(">H", self._read(2))[0]
        elif n == 127:
            n = struct.unpack(">Q", self._read(8))[0]
        mask = self._read(4) if masked else b""
        payload = self._read(n)
        if masked:
            payload = bytes(c ^ mask[i % 4] for i, c in enumerate(payload))
        if op == 0x9:  # ping
            self.send_frame(0xA, payload)
            return self.frame(timeout)
        return op, payload

    def send_frame(self, op, payload):
        mask = os.urandom(4)
        n = len(payload)
        if n < 126:
            head = bytes([0x80 | op, 0x80 | n])
        elif n < 65536:
            head = bytes([0x80 | op, 0x80 | 126]) + struct.pack(">H", n)
        else:
            head = bytes([0x80 | op, 0x80 | 127]) + struct.pack(">Q", n)
        masked = bytes(c ^ mask[i % 4] for i, c in enumerate(payload))
        self.sock.sendall(head + mask + masked)

    def send_text(self, text):
        self.send_frame(0x1, text.encode())

    def close(self):
        try:
            self.send_frame(0x8, b"")
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass


def parse_packed_frame(payload: bytes):
    """解析合并帧 HCF1：4 字节魔数 + 4 字节大端头长 + JSON 头 + 负载。"""
    if len(payload) < 8 or payload[:4] != b"HCF1":
        return None, None
    n = struct.unpack(">I", payload[4:8])[0]
    if n <= 0 or n > 64 * 1024 or 8 + n > len(payload):
        return None, None
    try:
        header = json.loads(payload[8 : 8 + n].decode("utf-8"))
    except ValueError:
        return None, None
    return header, payload[8 + n :]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", default=DEFAULT_EXE)
    ap.add_argument("--port", type=int, default=48671)
    ap.add_argument(
        "--inputs",
        action="store_true",
        help="真的向桌面注入鼠标/键盘（会操作当前前台窗口；默认只测协议收包，不注入）",
    )
    ap.add_argument("--keep", action="store_true", help="测试结束保留目录/日志")
    args = ap.parse_args()

    exe = os.path.abspath(args.exe)
    port = args.port
    if not os.path.isfile(exe):
        print(f"找不到服务端：{exe}")
        return 2
    procs = []
    ok = True

    def check(name, cond, detail=""):
        nonlocal ok
        print(("PASS " if cond else "FAIL ") + name + ((" :: " + detail) if detail else ""))
        if not cond:
            ok = False

    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE

    def request(p, method="GET", body=None, token=None):
        c = http.client.HTTPSConnection("127.0.0.1", p, context=ctx, timeout=10)
        data = None
        headers = {}
        if body is not None:
            data = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        if token:
            headers["Authorization"] = f"Bearer {token}"
        c.request(method, "/api/remote/info" if p == port else "/api/info", body=data, headers=headers)
        r = c.getresponse()
        raw = r.read()
        try:
            js = json.loads(raw or b"{}")
        except ValueError:
            js = {}
        return r.status, js, raw

    def start(tag, p, remote_enabled):
        home = os.path.join(ROOT, "target", f"remote-e2e-{tag}")
        shutil.rmtree(home, ignore_errors=True)
        os.makedirs(os.path.join(home, "data"), exist_ok=True)
        share = os.path.join(home, "share")
        os.makedirs(share, exist_ok=True)
        cfg = {
            "server_id": str(uuid.uuid4()),
            "server_name": f"REMOTE-{tag}",
            "port": p,
            "share_root": share,
            "pair_code": "654321",
            "autostart": False,
            "autostart_hidden": False,
            "config_version": 7,
            "video_decoder": "auto",
            "allow_edit": True,
            "text_max": 1048576,
            "notify_upload": False,
            "security": {
                "confirm_pair": False,
                "pair_timeout_secs": 20,
                "client_gate": {"require_signature": False, "skew_secs": 120},
            },
            "tunnel": {"enabled": False, "mode": "direct"},
            "cert": {"mode": "self_signed"},
            "remote": {
                "enabled": remote_enabled,
                "input_enabled": True,
                "max_fps": 15,
                "max_width": 1600,
                "quality": 70,
                "max_sessions": 1,
            },
        }
        with open(os.path.join(home, "data", "config.json"), "w", encoding="utf-8") as f:
            json.dump(cfg, f, ensure_ascii=False, indent=2)
        env = dict(
            os.environ,
            HTTPCORE_HOME=home,
            HTTPCORE_HEADLESS="1",
            HTTPCORE_ALLOW_MULTI="1",
            HTTPCORE_NO_AUTOSTART="1",
            # 跑 release exe 时不要弹 UAC / 重启成管理员副本
            HTTPCORE_NO_ELEVATE="1",
        )
        log = open(os.path.join(home, "server.log"), "wb")
        proc = subprocess.Popen([exe], env=env, stdout=log, stderr=subprocess.STDOUT)
        procs.append((proc, log, home))
        end = time.time() + 20
        while time.time() < end:
            try:
                socket.create_connection(("127.0.0.1", p), timeout=0.4).close()
                return home
            except OSError:
                time.sleep(0.2)
        return None

    def pair(p, name):
        c = http.client.HTTPSConnection("127.0.0.1", p, context=ctx, timeout=10)
        body = json.dumps({"code": "654321", "name": name, "sig": False}).encode()
        c.request("POST", "/api/pair", body=body, headers={"Content-Type": "application/json"})
        r = c.getresponse()
        js = json.loads(r.read() or b"{}")
        return r.status, js

    try:
        home = start("on", port, True)
        check("服务端启动", home is not None)
        if not home:
            return 1
        st, pr = pair(port, "Pixel-E2E")
        token = pr.get("token", "")
        check("配对成功", st == 200 and bool(token), f"HTTP {st}")

        # 直接查 info
        info = None
        for _ in range(20):
            c = http.client.HTTPSConnection("127.0.0.1", port, context=ctx, timeout=10)
            c.request("GET", "/api/remote/info", headers={"Authorization": f"Bearer {token}"})
            r = c.getresponse()
            js = json.loads(r.read() or b"{}")
            if r.status == 200:
                info = js
                break
            time.sleep(0.2)
        check("远程 info 200", info is not None)
        check("默认允许访问", bool(info and info.get("allowed")), str(info))
        check("全局开启", bool(info and info.get("enabled")))
        available = bool(info and info.get("available"))
        check("抓屏可用", available, f"screen={info.get('screen') if info else None} error={info.get('error') if info else None}")

        if not available:
            print(f"提示：当前环境没有交互式桌面，抓屏用例跳过。日志：{os.path.join(home, 'server.log')}")
        else:
            ws = WsClient(port, token)
            check("WSS 升级 101", ws.status == 101, f"status={ws.status} body={ws.body[:200]!r}")
            hello = None
            frame_header = None
            jpeg = None
            codec = None
            end = time.time() + 15
            while time.time() < end and (hello is None or jpeg is None):
                op, payload = ws.frame(15)
                if op != 0x1:
                    continue
                js = json.loads(payload)
                t = js.get("type")
                if t == "remote_hello":
                    hello = js
                elif t == "video_config":
                    codec = js.get("codec")
                elif t == "frame":
                    frame_header = js
                    codec = js.get("codec", codec)
                    op2, bin_payload = ws.frame(15)
                    if op2 == 0x2:
                        jpeg = bin_payload
                elif t == "remote_error":
                    print("服务端错误：", js)
            check("收到 remote_hello", hello is not None, str(hello))
            if codec == "h264":
                ok_frame = bool(jpeg) and (jpeg[:3] == b"\x00\x00\x01" or jpeg[:4] == b"\x00\x00\x00\x01")
                check("收到 H.264 帧", ok_frame, f"codec={codec} bytes={len(jpeg) if jpeg else 0}")
            else:
                check("收到 JPEG 帧", bool(jpeg) and jpeg[:2] == b"\xff\xd8", f"codec={codec} bytes={len(jpeg) if jpeg else 0}")
            if frame_header:
                check(
                    "帧头带屏幕尺寸",
                    frame_header.get("screen_w", 0) > 0 and frame_header.get("w", 0) > 0,
                    str({k: frame_header.get(k) for k in ("w", "h", "screen_w", "screen_h")}),
                )

            # 手机画布 vw/vh：自适应编码宽度应跟着画布走（不再固定 1920 放大发糊）。
            screen_w = int(((info or {}).get("screen") or {}).get("w") or 0)
            want_w = min(2400, screen_w) if screen_w > 0 else 2400
            want_w -= want_w % 2
            ws.send_text(json.dumps({"t": "view", "w": 0, "vw": 2400, "vh": 1350, "bitrate": 16000, "fps": 60}))
            canvas_ok = False
            last_w = 0
            end = time.time() + 15
            while time.time() < end:
                op, payload = ws.frame(10)
                if op == 0x1:
                    js = json.loads(payload)
                    if js.get("type") == "frame":
                        ws.frame(10)  # 丢掉画面负载
                        last_w = js.get("w", 0)
                        if js.get("w") == want_w:
                            canvas_ok = True
                            break
            # v1.30.5 起有个「小幅缩放交给手机 GPU」的规则：目标宽度和显示器宽度差 10% 以内时
            # 服务端直接按显示器原始宽度编码（1:1 零插值最快）。所以 2400 画布在 2560 屏上
            # 实际会编 2560，这里两种都算通过。
            canvas_ok = canvas_ok or last_w == screen_w
            check("手机画布决定自适应宽度", canvas_ok, f"期望 {want_w}px（或 {screen_w}px）实际 {last_w}px")

            # 调画质/尺寸，下一次帧头应生效（w <= 960）。刚改参数时可能先收到一张
            # 改参数前就排队好的旧帧，所以这里允许连续读几帧。
            ws.send_text(json.dumps({"t": "view", "w": 960, "bitrate": 4000, "fps": 60}))
            got = False
            end = time.time() + 12
            while time.time() < end:
                op, payload = ws.frame(10)
                if op == 0x1:
                    js = json.loads(payload)
                    if js.get("type") == "frame":
                        ws.frame(10)  # 丢掉 JPEG
                        if js.get("w", 9999) <= 960:
                            check("view 参数生效", True, str(js.get("w")))
                            got = True
                            break
            if not got:
                check("view 参数生效", False, "12 秒内没有按新参数出帧")

            # 声明 pack=true 后，帧头 + 画面合并成一条 HCF1 二进制消息（每帧少一次 WS/TLS 帧）。
            ws.send_text(json.dumps({"t": "view", "w": 960, "bitrate": 4000, "fps": 60, "pack": True}))
            packed_ok = False
            end = time.time() + 12
            while time.time() < end:
                op, payload = ws.frame(10)
                if op != 0x2:
                    continue
                hdr, body = parse_packed_frame(payload)
                if hdr is None:
                    continue
                ok = (
                    hdr.get("type") == "frame"
                    and hdr.get("codec") in ("h264", "jpeg")
                    and len(body) > 0
                    and hdr.get("w", 9999) <= 960
                )
                check("合并帧 HCF1 解析", ok, str({k: hdr.get(k) for k in ("codec", "w", "h")}) + f" body={len(body)}")
                packed_ok = True
                break
            if not packed_ok:
                check("合并帧 HCF1 解析", False, "12 秒内没收到 HCF1 合并帧")

            # 强制关键帧：服务端应尽快补一个 key=true 的帧，而不是靠重建编码器慢慢等。
            ws.send_text(json.dumps({"t": "keyframe"}))
            got_key = False
            end = time.time() + 8
            while time.time() < end:
                op, payload = ws.frame(8)
                if op != 0x2:
                    continue
                hdr, body = parse_packed_frame(payload)
                if hdr is not None and body:
                    if hdr.get("codec") == "jpeg" or hdr.get("key") is True:
                        got_key = True
                        break
            check("keyframe 请求及时出关键帧", got_key)

            # 切回非打包帧，后面的多显示器用例继续走旧的文本头 + 二进制协议。
            ws.send_text(json.dumps({"t": "view", "w": 960, "bitrate": 4000, "fps": 60, "pack": False}))
            end = time.time() + 8
            switched_unpacked = False
            while time.time() < end:
                op, payload = ws.frame(8)
                if op == 0x1 and b'"type":"frame"' in payload:
                    op2, _ = ws.frame(8)
                    if op2 == 0x2:
                        switched_unpacked = True
                        break
            check("可回退到文本头+二进制帧", switched_unpacked)

            # 多显示器：切到第二块屏，帧头 screen_w 应变成那块屏的宽度；
            # 这一步同时验证 BitBlt 对负坐标（左侧副屏）的处理。
            monitors = (info or {}).get("monitors") or []
            if len(monitors) > 1:
                want = monitors[1]["w"]
                ws.send_text(json.dumps({"t": "monitor", "i": 1}))
                switched = False
                end = time.time() + 12
                while time.time() < end:
                    op, payload = ws.frame(10)
                    if op == 0x1:
                        js = json.loads(payload)
                        if js.get("type") == "frame":
                            ws.frame(10)
                            if js.get("screen_w") == want:
                                switched = True
                                check("切换第二块显示器", True, f"{js.get('screen_w')}x{js.get('screen_h')}")
                                break
                if not switched:
                    check("切换第二块显示器", False, f"12 秒内没拿到 {want}px 的帧")
                ws.send_text(json.dumps({"t": "monitor", "i": 0}))
                time.sleep(0.8)

            # 输入：移动 + 左键按下/抬起 + 滚轮 + 键盘 + 文本。真实注入会操作当前前台
            # 窗口（可能把文字打进别的程序里），所以默认不做，--inputs 才执行。
            if args.inputs:
                for msg in (
                    {"t": "move", "x": 0.5, "y": 0.5},
                    {"t": "down", "x": 0.5, "y": 0.5, "b": "left"},
                    {"t": "up", "b": "left"},
                    {"t": "wheel", "x": 0.5, "y": 0.5, "d": 120},
                    {"t": "key", "vk": 0x0D, "action": "tap"},
                    {"t": "text", "s": "HTTPcore 远程桌面"},
                ):
                    ws.send_text(json.dumps(msg))
            else:
                print("SKIP 真实输入注入（加 --inputs 才执行；避免打进其他窗口）")
            ws.send_text(json.dumps({"t": "ping", "ts": 20261215}))
            pong = None
            errs = []
            end = time.time() + 8
            while time.time() < end and pong is None:
                op, payload = ws.frame(8)
                if op != 0x1:
                    continue
                js = json.loads(payload)
                if js.get("type") == "pong":
                    pong = js
                elif js.get("type") == "remote_error":
                    errs.append(js)
            check("ping → pong", pong is not None and pong.get("ts") == 20261215)
            if args.inputs:
                check("输入无拒绝", not errs, str(errs[:2]))

            ws.close()
            time.sleep(1.0)
            c = http.client.HTTPSConnection("127.0.0.1", port, context=ctx, timeout=10)
            c.request("GET", "/api/remote/info", headers={"Authorization": f"Bearer {token}"})
            r = c.getresponse()
            js = json.loads(r.read() or b"{}")
            check("断开后无残留会话", js.get("sessions") == [], str(js.get("sessions")))

        # 关闭总开关的实例：升级必须 403 remote_disabled
        port2 = port + 1
        home2 = start("off", port2, False)
        check("第二个实例启动", home2 is not None)
        if home2:
            st2, pr2 = pair(port2, "Pixel-E2E-2")
            tok2 = pr2.get("token", "")
            check("第二个实例配对成功", st2 == 200 and bool(tok2), f"HTTP {st2}")
            c = http.client.HTTPSConnection("127.0.0.1", port2, context=ctx, timeout=10)
            c.request("GET", "/api/remote/info", headers={"Authorization": f"Bearer {tok2}"})
            r = c.getresponse()
            js2 = json.loads(r.read() or b"{}")
            check("总开关关闭时 info.enabled=false", js2.get("enabled") is False, str(js2.get("enabled")))

            ws2 = WsClient(port2, tok2)
            check("总开关关闭时 WS 被拒", ws2.status == 403, f"status={ws2.status}")
            code = ""
            try:
                code = (json.loads(ws2.body or b"{}").get("error") or {}).get("code", "")
            except ValueError:
                pass
            check("拒绝码 remote_disabled", code == "remote_disabled", code)
            ws2.close()
    finally:
        for proc, log, home in procs:
            try:
                proc.terminate()
                proc.wait(timeout=8)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass
            log.close()
        if not args.keep:
            for _, _, home in procs:
                pass  # 保留 target/remote-e2e-*，方便失败时查日志

    print("结果：" + ("全部通过" if ok else "有失败"))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())