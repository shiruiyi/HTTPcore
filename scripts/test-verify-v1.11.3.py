"""服务端校验与同名冲突的端到端测试（独立实例，不碰本机配置）。

覆盖：
- /api/fs/hash 摘要接口 + 缓存
- 上传带 X-Hc-Sha256：正确摘要通过、错误摘要 422 且不落盘坏文件
- 同名冲突 rename / skip / overwrite 三种策略
- 打包上传的整包摘要校验
"""
import hashlib
import json
import os
import shutil
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import urllib.parse
import uuid
import zipfile
import io

PORT = 48721
BASE = f"https://127.0.0.1:{PORT}"
SSL_CTX = ssl._create_unverified_context()
HOME = os.path.join(tempfile.gettempdir(), "hc_e2e_verify")
EXE = r"E:\HTTPcore\dist\httpcore.exe"


def req(method, path, data=None, headers=None, timeout=30):
    r = urllib.request.Request(BASE + path, data=data, method=method, headers=headers or {})
    try:
        with urllib.request.urlopen(r, timeout=timeout, context=SSL_CTX) as resp:
            return resp.status, resp.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def jget(path, headers=None):
    st, body = req("GET", path, headers=headers)
    try:
        return st, json.loads(body)
    except Exception:
        return st, {"raw": body.decode("utf-8", "ignore")[:200]}


def main():
    shutil.rmtree(HOME, ignore_errors=True)
    share = os.path.join(HOME, "share")
    os.makedirs(os.path.join(HOME, "data"), exist_ok=True)
    os.makedirs(share, exist_ok=True)
    cfg = {
        "server_id": "e2e-verify",
        "server_name": "E2E",
        "port": PORT,
        "share_root": share,
        "pair_code": "123456",
        "autostart": False,
        "autostart_hidden": False,
        "config_version": 1,
        "video_decoder": "auto",
        "allow_edit": True,
        "text_max": 1048576,
        "notify_upload": False,
        "security": {"confirm_pair": False, "pair_timeout_secs": 20,
                     "tunnel": {"enabled": False, "provider": "none", "endpoint": "", "token": ""}},
    }
    with open(os.path.join(HOME, "data", "config.json"), "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False)

    env = dict(os.environ, HTTPCORE_HOME=HOME, HTTPCORE_HEADLESS="1", HTTPCORE_ALLOW_MULTI="1")
    log = open(os.path.join(HOME, "e2e.log"), "wb")
    proc = subprocess.Popen([EXE], env=env, stdout=log, stderr=log, cwd=HOME)
    ok = True
    try:
        # 等端口起来
        for _ in range(50):
            st, _ = jget("/api/info")
            if st == 200:
                break
            time.sleep(0.2)
        else:
            print("FAIL: 服务没起来")
            return 1

        # 配对（confirm_pair=false，直接用当前配对码换令牌）
        code = json.load(open(os.path.join(HOME, "data", "config.json"), encoding="utf-8"))["pair_code"]
        st, body = req("POST", "/api/pair", json.dumps({"code": code, "name": "E2E"}).encode(),
                       {"Content-Type": "application/json"})
        pr = json.loads(body)
        token = pr.get("token")
        if not token:
            print("FAIL: 配对没拿到令牌:", pr)
            return 1
        H = {"Authorization": f"Bearer {token}"}

        def check(name, cond, extra=""):
            nonlocal ok
            print(("PASS " if cond else "FAIL ") + name + (f"  {extra}" if extra and not cond else ""))
            if not cond:
                ok = False

        data = os.urandom(300_000)
        sha = hashlib.sha256(data).hexdigest()

        # 1. 上传（正确摘要）
        st, body = req("POST", f"/api/fs/upload?path=verify.bin&offset=0&total={len(data)}&on_conflict=rename",
                       data, {**H, "X-Hc-Sha256": sha})
        r = json.loads(body)
        check("上传成功且摘要一致", st == 200 and r.get("sha256") == sha and r.get("done") is True, f"{st} {r}")

        # 2. /api/fs/hash 与缓存
        st, h1 = jget("/api/fs/hash?path=verify.bin", H)
        st2, h2 = jget("/api/fs/hash?path=verify.bin", H)
        check("hash 接口一致", st == 200 and h1.get("sha256") == sha, str(h1))
        check("第二次走缓存", h2.get("cached") is True, str(h2))

        # 3. 同名冲突 rename
        st, body = req("POST", f"/api/fs/upload?path=verify.bin&offset=0&total={len(data)}&on_conflict=rename",
                       data, {**H, "X-Hc-Sha256": sha})
        r = json.loads(body)
        check("同名自动改名", st == 200 and r.get("renamed") is True and r.get("path") == "verify (1).bin",
              f"{st} {r}")
        st, h = jget("/api/fs/hash?path=" + urllib.parse.quote("verify (1).bin"), H)
        check("改名后的文件内容正确", st == 200 and h.get("sha256") == sha, str(h))

        # 4. 错误摘要：422，且不能破坏已有文件
        bad = hashlib.sha256(b"wrong-content").hexdigest()
        st, body = req("POST", f"/api/fs/upload?path=verify.bin&offset=0&total={len(data)}&on_conflict=overwrite",
                       data, {**H, "X-Hc-Sha256": bad})
        r = json.loads(body)
        check("错误摘要返回 422", st == 422 and r.get("error", {}).get("code") == "checksum_mismatch",
              f"{st} {r}")
        st, h = jget("/api/fs/hash?path=verify.bin", H)
        check("坏文件没覆盖旧文件", st == 200 and h.get("sha256") == sha, str(h))
        leftovers = [n for n in os.listdir(share) if n.endswith(".hcupload")]
        check("失败后不留临时文件", leftovers == [], str(leftovers))

        # 5. skip 策略
        st, body = req("POST", f"/api/fs/upload?path=verify.bin&offset=0&total={len(data)}&on_conflict=skip",
                       data, {**H, "X-Hc-Sha256": sha})
        r = json.loads(body)
        check("同名跳过", st == 200 and r.get("skipped") is True, f"{st} {r}")

        # 6. overwrite 策略
        data2 = os.urandom(120_000)
        sha2 = hashlib.sha256(data2).hexdigest()
        st, body = req("POST", f"/api/fs/upload?path=verify.bin&offset=0&total={len(data2)}&on_conflict=overwrite",
                       data2, {**H, "X-Hc-Sha256": sha2})
        r = json.loads(body)
        check("显式覆盖换内容", st == 200 and r.get("path") == "verify.bin" and r.get("renamed") is False,
              f"{st} {r}")
        st, h = jget("/api/fs/hash?path=verify.bin", H)
        check("覆盖后摘要更新", st == 200 and h.get("sha256") == sha2, str(h))

        # 7. 打包上传：整包摘要正确 / 错误
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr("a.txt", "hello-a")
            z.writestr("b.txt", "hello-b")
        zbytes = buf.getvalue()
        zsha = hashlib.sha256(zbytes).hexdigest()
        sess = uuid.uuid4().hex
        q = f"/api/fs/upload/batch?path=batch&offset=0&total={len(zbytes)}&session={sess}&name=demo&hash={zsha}&on_conflict=rename"
        st, body = req("POST", q, zbytes, H)
        r = json.loads(body)
        check("打包上传解压成功", st == 200 and r.get("done") is True and r.get("files") == 2, f"{st} {r}")
        check("解出来的文件存在",
              open(os.path.join(share, "batch", "a.txt"), encoding="utf-8").read() == "hello-a")

        # 再传一次同名内容：应自动改名
        sess2 = uuid.uuid4().hex
        q2 = q.replace(f"session={sess}", f"session={sess2}")
        st, body = req("POST", q2, zbytes, H)
        r = json.loads(body)
        check("打包同名自动改名", st == 200 and r.get("renamed", 0) >= 2, f"{st} {r}")

        # 错误摘要的包：不解析
        sess3 = uuid.uuid4().hex
        q3 = q.replace(f"session={sess}", f"session={sess3}").replace(zsha, hashlib.sha256(b"x").hexdigest())
        st, body = req("POST", q3, zbytes, H)
        r = json.loads(body)
        check("坏包 422", st == 422 and r.get("error", {}).get("code") == "checksum_mismatch", f"{st} {r}")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except Exception:
            proc.kill()
        log.close()
        shutil.rmtree(HOME, ignore_errors=True)
    print("全部通过" if ok else "有失败项")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())