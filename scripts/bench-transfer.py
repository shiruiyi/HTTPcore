"""传输链路基准（独立实例，循环回环，不碰本机配置）。

只测服务端这次改动相关的三段：
1) 打包上传分块：4 MiB×750 次请求 vs 8 MiB×375 次请求（同样 3 GB 的量级，这里按 1 GiB 实测）
2) 打包上传前的整包摘要预读 vs 边打包边算（客户端 CPU/IO 那段）
3) 大文件下载后的「摘要尾巴」：服务端边发边算（命中缓存）vs 从头重读一遍

用法：python scripts/bench-transfer.py [MiB]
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
import urllib.parse
import urllib.request
import uuid
import zipfile

PORT = 48731
BASE = f"https://127.0.0.1:{PORT}"
SSL_CTX = ssl._create_unverified_context()
HOME = os.path.join(tempfile.gettempdir(), "hc_bench_transfer")
EXE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                   "target", "x86_64-pc-windows-gnu", "debug", "httpcore.exe")

SIZE_MIB = int(sys.argv[1]) if len(sys.argv) > 1 else 1024


def req(method, path, data=None, headers=None, timeout=600):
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


def make_zip(path, size_mib):
    """一个「已经是压缩格式」的大文件打出来的 zip：内容全随机 → Stored，解压就是纯拷盘。
    返回 zip 里那个文件的 SHA-256（续传/解压正确性用）。"""
    block = os.urandom(4 * 1024 * 1024)
    md = hashlib.sha256()
    with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED, allowZip64=True) as z:
        with z.open("clip.bin", "w", force_zip64=True) as f:
            for _ in range(size_mib // 4):
                f.write(block)
                md.update(block)
    return md.hexdigest()


def upload_batch(token, zip_path, chunk_bytes, prehash, rel_dir, label):
    """模拟 App 的打包上传：prehash=True 是旧逻辑（先整包读一遍算摘要）。"""
    H = {"Authorization": f"Bearer {token}"}
    session = uuid.uuid4().hex
    total = os.path.getsize(zip_path)
    t0 = time.perf_counter()
    sha = None
    if prehash:
        md = hashlib.sha256()
        with open(zip_path, "rb") as f:
            while True:
                b = f.read(8 * 1024 * 1024)
                if not b:
                    break
                md.update(b)
        sha = md.hexdigest()
    t_hash = time.perf_counter() - t0

    md = None if prehash else hashlib.sha256()
    offset = 0
    requests = 0
    last_ms = 0.0
    done = False
    t_start = time.perf_counter()
    with open(zip_path, "rb") as f:
        while offset < total:
            f.seek(offset)
            data = f.read(chunk_bytes)
            if not data:
                break
            if md is not None:
                md.update(data)
            last = offset + len(data) >= total
            url = (f"/api/fs/upload/batch?path={urllib.parse.quote(rel_dir)}"
                   f"&offset={offset}&total={total}&session={session}"
                   f"&name={urllib.parse.quote(label)}&on_conflict=rename")
            if prehash:
                url += f"&hash={sha}"
            elif last:
                # 边传边算：最后一块收尾摘要，和这一块同车到（服务端收齐就核对并解压）
                sha = md.hexdigest()
                url += f"&hash={sha}"
            t1 = time.perf_counter()
            st, body = req("POST", url, data, H)
            last_ms = (time.perf_counter() - t1) * 1000
            requests += 1
            if st != 200:
                raise SystemExit(f"chunk {offset} failed: {st} {body[:200]}")
            o = json.loads(body)
            if o.get("done"):
                done = True
                break
            offset += len(data)
    load_ms = (time.perf_counter() - t_start) * 1000
    if not done:
        raise SystemExit("上传没返回 done")
    print(f"  {label}: 摘要预读 {t_hash*1000:.0f} ms | {requests} 个分块 "
          f"{load_ms:.0f} ms（末块 {last_ms:.0f} ms，含服务端解压）")
    return load_ms + t_hash * 1000


def main():
    if not os.path.isfile(EXE):
        raise SystemExit(f"找不到 {EXE}，先 cargo build")
    shutil.rmtree(HOME, ignore_errors=True)
    share = os.path.join(HOME, "share")
    os.makedirs(os.path.join(HOME, "data"), exist_ok=True)
    os.makedirs(share, exist_ok=True)
    cfg = {
        "server_id": "bench", "server_name": "BENCH", "port": PORT,
        "share_root": share, "pair_code": "123456", "autostart": False,
        "autostart_hidden": False, "config_version": 1, "video_decoder": "auto",
        "allow_edit": True, "text_max": 1048576, "notify_upload": False,
        "security": {"confirm_pair": False, "pair_timeout_secs": 20,
                     "tunnel": {"enabled": False, "provider": "none", "endpoint": "", "token": ""}},
    }
    with open(os.path.join(HOME, "data", "config.json"), "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False)

    env = dict(os.environ, HTTPCORE_HOME=HOME, HTTPCORE_HEADLESS="1", HTTPCORE_ALLOW_MULTI="1")
    log = open(os.path.join(HOME, "bench.log"), "wb")
    proc = subprocess.Popen([EXE], env=env, stdout=log, stderr=log, cwd=HOME)
    try:
        for _ in range(50):
            st, _ = jget("/api/info")
            if st == 200:
                break
            time.sleep(0.2)
        else:
            raise SystemExit("服务没起来")

        st, body = req("POST", "/api/pair", json.dumps({"code": "123456", "name": "BENCH"}).encode(),
                       {"Content-Type": "application/json"})
        token = json.loads(body).get("token")
        if not token:
            raise SystemExit("配对失败")

        zip_path = os.path.join(HOME, "payload.zip")
        print(f"生成 {SIZE_MIB} MiB 测试包…")
        make_zip(zip_path, SIZE_MIB)
        print(f"  包大小 {os.path.getsize(zip_path)/1024/1024:.0f} MiB")

        print("\n[1] 打包上传")
        old = upload_batch(token, zip_path, 4 * 1024 * 1024, True, "old", "old.zip")
        new = upload_batch(token, zip_path, 8 * 1024 * 1024, False, "new", "new.zip")
        print(f"  合计：旧 {old:.0f} ms → 新 {new:.0f} ms")

        # 下载 + 尾巴
        print("\n[2] 大文件下载 + 下完的摘要核对")
        H = {"Authorization": f"Bearer {token}"}
        target = "new/clip.bin"
        t0 = time.perf_counter()
        st, body = req("GET", f"/api/fs/raw?path={urllib.parse.quote(target)}", headers=H)
        dl = time.perf_counter() - t0
        print(f"  下载 {len(body)/1024/1024:.0f} MiB 用时 {dl:.1f}s（{len(body)/dl/1024/1024:.0f} MiB/s）")
        t0 = time.perf_counter()
        st, h = jget(f"/api/fs/hash?path={urllib.parse.quote(target)}", H)
        tail_cached = (time.perf_counter() - t0) * 1000
        t0 = time.perf_counter()
        st, h2 = jget(f"/api/fs/hash?path={urllib.parse.quote(target)}&refresh=1", H)
        tail_full = (time.perf_counter() - t0) * 1000
        print(f"  下完核对：命中缓存 {tail_cached:.0f} ms（新）| 从头重读 {tail_full:.0f} ms（旧）")
        print(f"  摘要正确：{h.get('sha256') == hashlib.sha256(body).hexdigest()}")

        # 断点续传：先传两块就「断线」，再从服务端已收偏移续上，最后一块带摘要收尾
        print("\n[3] 断点续传（新顺序：前面块不带摘要，最后一块才带）")
        small = os.path.join(HOME, "small.zip")
        inner_sha = make_zip(small, 24)
        total = os.path.getsize(small)
        session = uuid.uuid4().hex
        chunk = 8 * 1024 * 1024
        md = hashlib.sha256()
        with open(small, "rb") as f:
            data = f.read(chunk * 2)
        md.update(data)
        st, body2 = req("POST",
                        f"/api/fs/upload/batch?path=resume&offset=0&total={total}"
                        f"&session={session}&name=small.zip&on_conflict=rename", data, H)
        if st != 200 or json.loads(body2).get("done"):
            raise SystemExit(f"续传第一段失败: {st} {body2[:200]}")
        off = json.loads(body2).get("uploaded")
        print(f"  断线在 {off}/{total} 字节")
        # 新客户端：只补读已上传前缀，然后继续
        md = hashlib.sha256()
        with open(small, "rb") as f:
            left = off
            while left > 0:
                b = f.read(min(chunk, left))
                if not b:
                    break
                md.update(b)
                left -= len(b)
        done = False
        with open(small, "rb") as f:
            while off < total:
                f.seek(off)
                data = f.read(chunk)
                if not data:
                    break
                md.update(data)
                last = off + len(data) >= total
                url = (f"/api/fs/upload/batch?path=resume&offset={off}&total={total}"
                       f"&session={session}&name=small.zip&on_conflict=rename")
                if last:
                    url += f"&hash={md.hexdigest()}"
                st, body2 = req("POST", url, data, H)
                if st != 200:
                    raise SystemExit(f"续传失败: {st} {body2[:200]}")
                o = json.loads(body2)
                if o.get("done"):
                    done = True
                    break
                off += len(data)
        local = inner_sha
        st, hh = jget("/api/fs/hash?path=resume/clip.bin", H)
        print(f"  续传完成：done={done} 摘要一致={hh.get('sha256') == local}")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except Exception:
            proc.kill()
        log.close()
        shutil.rmtree(HOME, ignore_errors=True)


if __name__ == "__main__":
    main()