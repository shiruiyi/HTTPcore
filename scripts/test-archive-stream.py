"""打包下载回归：边打包边发（chunked）、空路径明确 400、加密包仍可解、临时包自动清理。

独立 HOME/端口，不碰本机配置。用法：python scripts/test-archive-stream.py
"""
import hashlib
import io
import json
import os
import shutil
import subprocess
import ssl
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile

PORT = 48741
BASE = f"https://127.0.0.1:{PORT}"
SSL_CTX = ssl._create_unverified_context()
HOME = os.path.join(tempfile.gettempdir(), "hc_archive_stream")
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.environ.get("HC_EXE") or os.path.join(ROOT, "target", "x86_64-pc-windows-gnu", "debug", "httpcore.exe")

PASS = FAIL = 0


def check(name, cond, detail=""):
    global PASS, FAIL
    if cond:
        PASS += 1
        print(f"  PASS  {name}")
    else:
        FAIL += 1
        print(f"  FAIL  {name}  {detail}")


def http(method, path, data=None, headers=None, raw=False):
    r = urllib.request.Request(BASE + path, data=data, method=method, headers=headers or {})
    try:
        with urllib.request.urlopen(r, timeout=120, context=SSL_CTX) as resp:
            b = resp.read()
            return resp.status, dict(resp.headers), (b if raw else b.decode("utf-8", "replace"))
    except urllib.error.HTTPError as e:
        b = e.read()
        return e.code, dict(e.headers), (b if raw else b.decode("utf-8", "replace"))


def main():
    if not os.path.isfile(EXE):
        raise SystemExit(f"missing {EXE}; run cargo build first")
    shutil.rmtree(HOME, ignore_errors=True)
    share = os.path.join(HOME, "share")
    os.makedirs(os.path.join(HOME, "data"), exist_ok=True)
    os.makedirs(share, exist_ok=True)
    cfg = {
        "server_id": "arc-stream", "server_name": "ARC", "port": PORT,
        "share_root": share, "pair_code": "123456", "autostart": False,
        "autostart_hidden": False, "config_version": 1, "video_decoder": "auto",
        "allow_edit": True, "text_max": 1048576, "notify_upload": False,
        "security": {"confirm_pair": False, "pair_timeout_secs": 20,
                     "tunnel": {"enabled": False, "provider": "none", "endpoint": "", "token": ""}},
    }
    with open(os.path.join(HOME, "data", "config.json"), "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False)

    env = dict(os.environ, HTTPCORE_HOME=HOME, HTTPCORE_HEADLESS="1", HTTPCORE_ALLOW_MULTI="1")
    log = open(os.path.join(HOME, "arc.log"), "wb")
    proc = subprocess.Popen([EXE], env=env, stdout=log, stderr=log, cwd=HOME)
    try:
        for _ in range(60):
            st, _, _ = http("GET", "/api/info")
            if st == 200:
                break
            time.sleep(0.2)
        else:
            raise SystemExit("server did not start")

        st, _, body = http("POST", "/api/pair",
                           json.dumps({"code": "123456", "name": "ARC-test"}).encode(),
                           {"Content-Type": "application/json"})
        token = json.loads(body).get("token")
        if not token:
            raise SystemExit(f"pair failed: {body}")
        H = {"Authorization": f"Bearer {token}"}

        # 目录：10 个小文本 + 1 个 24MiB 随机（Stored）文件
        folder = os.path.join(share, "样例 文件夹")
        os.makedirs(folder, exist_ok=True)
        for i in range(10):
            with open(os.path.join(folder, f"t{i:02}.txt"), "w", encoding="utf-8") as f:
                f.write(f"content-{i}")
        blob = os.urandom(24 * 1024 * 1024)
        with open(os.path.join(folder, "big.bin"), "wb") as f:
            f.write(blob)

        # 1) 文件夹流式打包：不应该有 Content-Length，但必须是完整可解 zip
        t0 = time.perf_counter()
        st, headers, body = http("GET", "/api/fs/zip?path=" + urllib.parse.quote("样例 文件夹"),
                                 headers=H, raw=True)
        dt = time.perf_counter() - t0
        check("文件夹打包 200", st == 200, st)
        check("流式：没有 Content-Length", not any(k.lower() == "content-length" for k in headers), headers)
        check("流式标记 x-hc-zip-stream=1", headers.get("x-hc-zip-stream") == "1", headers.get("x-hc-zip-stream"))
        ok = False
        names = []
        if body[:2] == b"PK":
            with zipfile.ZipFile(io.BytesIO(body)) as z:
                names = z.namelist()
                ok = (len(names) == 11
                      and z.read("big.bin") == blob
                      and z.read("t00.txt") == b"content-0")
        check("流式 zip 能解且内容正确", ok, f"{len(names)} entries, {len(body)} bytes, {dt:.2f}s")

        # 2) 多选打包：路径正确 + chunked
        paths = json.dumps({"paths": ["样例 文件夹/t00.txt", "样例 文件夹/t01.txt"],
                            "name": "多选测试"}, ensure_ascii=False).encode()
        st, headers, body = http("POST", "/api/fs/zip", paths,
                                 {**H, "Content-Type": "application/json"}, raw=True)
        ok = False
        if st == 200 and body[:2] == b"PK":
            with zipfile.ZipFile(io.BytesIO(body)) as z:
                ok = sorted(z.namelist()) == ["样例 文件夹/t00.txt", "样例 文件夹/t01.txt"]
        check("多选流式打包内容正确", ok, st)

        # 3) 全部路径都不存在：400 + 明确错误，不再回 200 空包
        paths = json.dumps({"paths": ["不存在/a.txt"], "name": "空包"}).encode()
        st, _, body = http("POST", "/api/fs/zip", paths,
                           {**H, "Content-Type": "application/json"})
        j = json.loads(body or b"{}")
        check("空路径返回 400", st == 400, st)
        check("错误信息可读", "没有可打包" in json.dumps(j, ensure_ascii=False), j)

        # 4) 加密包：仍然走临时文件 + Content-Length，响应体可解；发完临时包应被删
        paths = json.dumps({"paths": ["样例 文件夹/t00.txt"], "name": "加密测试", "password": "pw1"}).encode()
        st, headers, body = http("POST", "/api/fs/zip", paths,
                                 {**H, "Content-Type": "application/json"}, raw=True)
        check("加密打包 200", st == 200, st)
        check("加密包带 Content-Length", any(k.lower() == "content-length" for k in headers), headers)
        check("加密包是 zip", body[:2] == b"PK", body[:2])
        time.sleep(0.4)
        tmpdir = os.path.join(HOME, "data", "tmp")
        leftovers = [n for n in os.listdir(tmpdir) if n.endswith(".zip")] if os.path.isdir(tmpdir) else []
        check("加密临时包发完自动删除", leftovers == [], leftovers)

        print(f"\n结果：PASS={PASS} FAIL={FAIL}")
        return 1 if FAIL else 0
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()
        log.close()


if __name__ == "__main__":
    sys.exit(main())
