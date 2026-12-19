#!/usr/bin/env python3
"""HTTPcore v1.9 服务端回归测试：打包上传 / 自动解压 / 只解外层 / 密码 / 分卷 / 打包下载。

用法（服务端需先启动，且配置 security.confirm_pair=false）：
    python scripts/test-server-v1.9.py --share _srvtest\\share \
        --config _srvtest\\data\\config.json

只测服务端，不碰手机 App。
"""
import argparse
import io
import json
import os
import random
import shutil
import ssl
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
import zipfile

BASE = "https://127.0.0.1:48620"
# 服务端用的是自签证书；回归脚本自己验证业务，不校验公网 CA。
SSL_CTX = ssl._create_unverified_context()
TOKEN = ""
PASS = 0
FAIL = 0
SKIP = 0


def check(name, cond, detail=""):
    global PASS, FAIL
    if cond:
        PASS += 1
        print(f"  PASS  {name} {detail}")
    else:
        FAIL += 1
        print(f"  FAIL  {name} {detail}")


def skip(name, why):
    global SKIP
    SKIP += 1
    print(f"  SKIP  {name}（{why}）")


def http(method, path, data=None, json_body=None, headers=None, raw=False):
    url = BASE + path
    h = dict(headers or {})
    if TOKEN:
        h["Authorization"] = "Bearer " + TOKEN
    body = None
    if json_body is not None:
        body = json.dumps(json_body, ensure_ascii=False).encode()
        h.setdefault("Content-Type", "application/json")
    elif data is not None:
        body = data
        h.setdefault("Content-Type", "application/octet-stream")
    req = urllib.request.Request(url, data=body, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=120, context=SSL_CTX) as r:
            b = r.read()
            return r.status, (b if raw else b.decode("utf-8", "replace"))
    except urllib.error.HTTPError as e:
        b = e.read()
        return e.code, (b if raw else b.decode("utf-8", "replace"))


def jbody(text):
    try:
        return json.loads(text)
    except Exception:
        return {}


def pair(config):
    global TOKEN
    cfg = json.load(open(config, encoding="utf-8"))
    code, txt = http("POST", "/api/pair", json_body={
        "code": cfg.get("pair_code"), "name": "测试脚本", "mac_hash": "aabbccdd"
    })
    j = jbody(txt)
    check("配对", code == 200 and bool(j.get("token")), f"code={code}")
    TOKEN = j.get("token", "")


def qs(p, **kw):
    return p + "?" + urllib.parse.urlencode({k: v for k, v in kw.items() if v is not None})


def batch_upload(payload, path, name, session=None, password=None, offset=0):
    s = session or uuid.uuid4().hex
    url = qs("/api/fs/upload/batch", path=path, offset=offset, total=len(payload),
             session=s, name=name, password=password)
    code, txt = http("POST", url, data=payload)
    return code, jbody(txt), s


def upload_single(rel, blob):
    code, txt = http("POST", qs("/api/fs/upload", path=rel, offset=0, total=len(blob)), data=blob)
    return code, jbody(txt)


def make_zip(entries):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in entries:
            z.writestr(name, data)
    return buf.getvalue()


def rar_create(out, files, password=None, volume=None, header_pw=False):
    cwd = os.path.dirname(os.path.abspath(files[0]))
    names = [os.path.basename(f) for f in files]
    cmd = [RAR, "a", "-idq"]
    if password:
        cmd.append(("-hp" if header_pw else "-p") + password)
    if volume:
        cmd.append("-v" + volume)
    cmd += [out] + names
    p = subprocess.run(cmd, capture_output=True, text=True, encoding="gbk",
                       errors="replace", cwd=cwd)
    return p.returncode == 0


RAR = r"C:\Program Files\WinRAR\Rar.exe"


def main():
    global RAR, BASE
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", default=BASE)
    ap.add_argument("--share", required=True)
    ap.add_argument("--config", required=True)
    ap.add_argument("--rar", default=RAR)
    a = ap.parse_args()
    BASE = a.base.rstrip("/")
    RAR = a.rar

    print("== 环境 ==")
    code, txt = http("GET", "/api/info")
    info = jbody(txt)
    check("服务端在线", code == 200 and info.get("version"), info.get("version", ""))
    check("pack_threshold=10（超过 10 个也打包）", info.get("pack_threshold") == 10, str(info.get("pack_threshold")))
    check("pack_formats 公布 zip", info.get("pack_formats") == ["zip"], str(info.get("pack_formats")))
    check("archive 格式清单", "zip" in info.get("archive", []) and "7z" in info.get("archive", []), "")

    pair(a.config)

    stamp = time.strftime("%H%M%S")
    root = f"v19test_{stamp}"
    base_dir = os.path.join(a.share, root)
    shutil.rmtree(base_dir, ignore_errors=True)
    os.makedirs(base_dir, exist_ok=True)
    work = os.path.join(os.environ.get("TEMP", "."), "hc_v19_" + stamp)
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work, exist_ok=True)

    # ------------------------------------------------------------ 1. 12 个单文件打包上传
    print("== 1. 12 个单文件批量上传（自动打包 → 自动解外层） ==")
    files = [(f"f{i:02}.txt", f"content-{i}".encode()) for i in range(12)]
    outer = make_zip(files)
    before = jbody(http("GET", "/api/msg/list?limit=200")[1]).get("messages", [])
    max_id = max([m.get("id", 0) for m in before] or [0])
    code, j, sess = batch_upload(outer, root, "测试12个文件")
    check("批量上传 200", code == 200, f"code={code} {j.get('error','')}")
    check("解出 12 个文件", j.get("files") == 12, str(j.get("files")))
    check("外层包已删除（只留解压结果）", not os.path.exists(os.path.join(base_dir, f"batch-{sess}")), "")
    check("12 个文件都落盘", all(os.path.isfile(os.path.join(base_dir, f"f{i:02}.txt")) for i in range(12)), "")
    check("kept_inner_archives=false", j.get("kept_inner_archives") is False, "")
    check("saved_archive 为空", not j.get("saved_archive"), str(j.get("saved_archive")))

    code, st = jbody(http("GET", qs("/api/fs/upload/batch/status", session=sess))[1]), None
    code2, sttxt = http("GET", qs("/api/fs/upload/batch/status", session=sess))
    st = jbody(sttxt)
    check("批次状态可回查 done", code2 == 200 and st.get("done") is True and st.get("files") == 12, sttxt[:120])

    after = jbody(http("GET", "/api/msg/list?limit=200")[1]).get("messages", [])
    fresh = [m for m in after if m.get("id", 0) > max_id]
    check("消息不刷屏：12 个文件只生成 1 条汇总", len(fresh) == 1, f"新消息 {len(fresh)} 条")
    check("汇总文案是压缩包内容", bool(fresh) and "收到压缩包内容" in (fresh[0].get("text") or ""),
          (fresh[0].get("text") if fresh else ""))

    # ------------------------------------------------------------ 2. 11 个压缩包打包上传：只解外层
    print("== 2. 批量全是压缩包：照打外层，解压保留内层原包 ==")
    inner_entries = []
    for i in range(11):
        inner_entries.append((f"压缩包/inner{i:02}.zip", make_zip([("x.txt", f"inner-{i}".encode())])))
    code, j, _ = batch_upload(make_zip(inner_entries), root, "压缩包11个")
    check("批量上传 200", code == 200, f"code={code} {j.get('error','')}")
    check("解出 11 个内层压缩包", j.get("files") == 11, str(j.get("files")))
    check("kept_inner_archives=true", j.get("kept_inner_archives") is True, "")
    all_ok = all(os.path.isfile(os.path.join(base_dir, "压缩包", f"inner{i:02}.zip")) for i in range(11))
    check("内层压缩包原样保留", all_ok, "")
    check("没有递归解内层", not os.path.exists(os.path.join(base_dir, "压缩包", "inner00", "x.txt")), "")

    # ------------------------------------------------------------ 3. 单个压缩包上传：不自动解压
    print("== 3. 单个压缩包上传 ==")
    single = make_zip([("only.txt", b"single-archive")])
    code, j = upload_single(f"{root}/单个包.zip", single)
    check("单文件上传 200", code == 200 and j.get("done") is True, f"code={code}")
    check("压缩包原样保留", os.path.isfile(os.path.join(base_dir, "单个包.zip")), "")
    check("单个压缩包不自动解压", not os.path.exists(os.path.join(base_dir, "only.txt")), "")

    # ------------------------------------------------------------ 4. 解压失败保留原包
    print("== 4. 坏包：解压失败保留原压缩包 ==")
    junk = bytes(random.getrandbits(8) for _ in range(4096))
    code, j, _ = batch_upload(junk, root, "坏包测试")
    saved = j.get("saved_archive")
    check("不是 500，返回 done", code == 200 and j.get("done") is True, f"code={code}")
    check("返回 saved_archive", bool(saved), str(saved))
    saved_abs = os.path.join(os.path.dirname(os.path.abspath(base_dir)), saved or "")
    check("坏包被完整保存", bool(saved) and os.path.isfile(os.path.join(base_dir, os.path.basename(saved))), saved)
    check("错误信息可读", bool(j.get("error")), str(j.get("error"))[:80])

    # ------------------------------------------------------------ 5. 密码 / RAR / 分卷
    print("== 5. 带密码压缩包 + RAR 分卷 ==")
    if not os.path.isfile(RAR):
        skip("密码 RAR / 分卷 RAR", "未找到 WinRAR 的 Rar.exe")
    else:
        src = os.path.join(work, "rar_src")
        os.makedirs(src, exist_ok=True)
        for i in range(3):
            with open(os.path.join(src, f"big{i}.bin"), "wb") as f:
                f.write(bytes(random.getrandbits(8) for _ in range(3000)))

        pwd_rar = os.path.join(work, "pwd.rar")
        ok = rar_create(pwd_rar, [os.path.join(src, f"big{i}.bin") for i in range(3)], password="s3cret")
        check("生成加密 RAR 夹具", ok and os.path.isfile(pwd_rar), pwd_rar)
        pw_blob = open(pwd_rar, "rb").read()
        # 作为「批量包」上传：服务端识别 RAR → 需要密码；同一 session 带密码重试
        code, j, sess = batch_upload(pw_blob, f"{root}/密码RAR", "加密RAR")
        check("无密码返回 400 password_required",
              code == 400 and j.get("error", {}).get("code") == "password_required",
              f"code={code} {j.get('error', {}).get('code')}")
        code, j, _ = batch_upload(pw_blob, f"{root}/密码RAR", "加密RAR", session=sess, password="s3cret")
        check("带密码重试成功", code == 200 and j.get("files") == 3, f"code={code} files={j.get('files')} {j.get('error','')}")
        check("解出 RAR 内容", all(os.path.isfile(os.path.join(base_dir, "密码RAR", f"big{i}.bin")) for i in range(3)), "")

        # -hp：连文件头都加密的 RAR，打开阶段就要密码（unrar 回调）
        hdr_rar = os.path.join(work, "hdr.rar")
        ok = rar_create(hdr_rar, [os.path.join(src, f"big{i}.bin") for i in range(3)],
                        password="s3cret", header_pw=True)
        check("生成加密文件头 RAR", ok and os.path.isfile(hdr_rar), hdr_rar)
        upload_single(f"{root}/hdr.rar", open(hdr_rar, "rb").read())
        code, txt = http("POST", "/api/fs/extract", json_body={
            "path": f"{root}/hdr.rar", "dest": f"{root}/hdr_out"})
        j = jbody(txt)
        check("加密文件头：无密码要密码",
              code == 400 and j.get("error", {}).get("code") == "password_required",
              f"code={code} {j.get('error', {}).get('code')}")
        code, txt = http("POST", "/api/fs/extract", json_body={
            "path": f"{root}/hdr.rar", "dest": f"{root}/hdr_out", "password": "s3cret"})
        j = jbody(txt)
        check("加密文件头：密码解压成功", code == 200 and j.get("files") == 3,
              f"code={code} files={j.get('files')} {j.get('error', '')}")
        check("加密文件头内容正确",
              all(os.path.isfile(os.path.join(base_dir, "hdr_out", f"big{i}.bin")) for i in range(3)), "")

        # 分卷 RAR：逐卷单文件上传，再解压（WinRAR 用 part1/part2 命名）
        vol = os.path.join(work, "split.rar")
        ok = rar_create(vol, [os.path.join(src, f"big{i}.bin") for i in range(3)],
                        password="s3cret", volume="1k")
        vols = sorted([f for f in os.listdir(work) if f.startswith("split") and f.endswith(".rar")],
                      key=lambda x: int("".join(c for c in x if c.isdigit()) or 0))
        check("生成 RAR 分卷", ok and len(vols) > 2, f"{len(vols)} 卷")
        for v in vols:
            code, _ = upload_single(f"{root}/rar/{v}", open(os.path.join(work, v), "rb").read())
            if code != 200:
                break
        first_vol = f"{root}/rar/{vols[0]}"
        code2, txt2 = http("POST", "/api/fs/extract", json_body={
            "path": first_vol, "dest": f"{root}/rar/out"})
        j = jbody(txt2)
        check("分卷 RAR 无密码要密码", code2 == 400 and j.get("error", {}).get("code") == "password_required",
              f"code={code2} {j.get('error', {}).get('code')}")
        code3, txt3 = http("POST", "/api/fs/extract", json_body={
            "path": first_vol, "dest": f"{root}/rar/out", "password": "s3cret"})
        j3 = jbody(txt3)
        check("分卷 RAR 合并解压成功", code3 == 200 and j3.get("files") == 3 and j3.get("volumes", 0) > 1,
              f"code={code3} files={j3.get('files')} volumes={j3.get('volumes')} {j3.get('error','')}")
        check("分卷输出内容完整", all(os.path.isfile(os.path.join(base_dir, "rar", "out", f"big{i}.bin")) for i in range(3)), "")

        # 缺卷：删掉中间一卷再解，必须明确报 missing_volume
        mid = vols[len(vols) // 2]
        os.remove(os.path.join(base_dir, "rar", mid))
        code4, txt4 = http("POST", "/api/fs/extract", json_body={
            "path": first_vol, "dest": f"{root}/rar/out2", "password": "s3cret"})
        j4 = jbody(txt4)
        check("缺卷报 missing_volume", code4 == 409 and j4.get("error", {}).get("code") == "missing_volume",
              f"code={code4} {j4.get('error', {}).get('code')}")

    # ------------------------------------------------------------ 5b. 加密 ZIP / 7z 分卷
    print("== 5b. 加密 ZIP 批量包 / 7z 分卷 ==")
    try:
        import pyzipper
    except Exception:
        pyzipper = None
    if pyzipper is None:
        skip("加密 ZIP", "未安装 pyzipper")
    else:
        zbuf = io.BytesIO()
        with pyzipper.AESZipFile(zbuf, "w", compression=pyzipper.ZIP_DEFLATED,
                                 encryption=pyzipper.WZ_AES) as z:
            z.setpassword(b"z1p")
            for i in range(3):
                z.writestr(f"secret{i}.txt", f"secret-{i}".encode())
        zblob = zbuf.getvalue()
        code, j, sess = batch_upload(zblob, f"{root}/加密ZIP", "加密ZIP")
        check("加密 ZIP 无密码要密码",
              code == 400 and j.get("error", {}).get("code") == "password_required",
              f"code={code} {j.get('error', {}).get('code')}")
        code, j, _ = batch_upload(zblob, f"{root}/加密ZIP", "加密ZIP", session=sess, password="wrong")
        check("加密 ZIP 密码错误仍可重试",
              code == 400 and j.get("error", {}).get("code") == "password_required",
              f"code={code} {j.get('error', {}).get('code')}")
        code, j, _ = batch_upload(zblob, f"{root}/加密ZIP", "加密ZIP", session=sess, password="z1p")
        check("加密 ZIP（AES）带密码解压成功", code == 200 and j.get("files") == 3,
              f"code={code} files={j.get('files')} {j.get('error', '')}")
        check("加密 ZIP 内容正确",
              os.path.isfile(os.path.join(base_dir, "加密ZIP", "secret2.txt")), "")

        # 手动解压：密码错误必须是 bad_password（区别于「还没给密码」）
        upload_single(f"{root}/pwd.zip", zblob)
        code, txt = http("POST", "/api/fs/extract", json_body={
            "path": f"{root}/pwd.zip", "dest": f"{root}/pwd_out", "password": "wrong"})
        j = jbody(txt)
        check("加密 ZIP 提取密码错误报 bad_password",
              code == 400 and j.get("error", {}).get("code") == "bad_password",
              f"code={code} {j.get('error', {}).get('code')}")

    try:
        import py7zr
    except Exception:
        py7zr = None
    if py7zr is None:
        skip("7z 分卷 + 密码", "未安装 py7zr")
    else:
        seven_src = os.path.join(work, "7z_src")
        os.makedirs(seven_src, exist_ok=True)
        for i in range(3):
            with open(os.path.join(seven_src, f"seven{i}.bin"), "wb") as f:
                f.write(bytes(random.getrandbits(8) for _ in range(2000)))
        p7 = os.path.join(work, "p.7z")
        with py7zr.SevenZipFile(p7, "w", password="s3cret") as z:
            for i in range(3):
                z.write(os.path.join(seven_src, f"seven{i}.bin"), f"seven{i}.bin")
        data = open(p7, "rb").read()
        cut = max(1, len(data) // 2)
        code, _ = upload_single(f"{root}/7z/p.7z.001", data[:cut])
        code2, _ = upload_single(f"{root}/7z/p.7z.002", data[cut:])
        check("上传 7z 分卷", code == 200 and code2 == 200, f"{code}/{code2}")
        code, txt = http("POST", "/api/fs/extract", json_body={
            "path": f"{root}/7z/p.7z.001", "dest": f"{root}/7z/out"})
        j = jbody(txt)
        check("7z 分卷无密码要密码",
              code == 400 and j.get("error", {}).get("code") == "password_required",
              f"code={code} {j.get('error', {}).get('code')}")
        code, txt = http("POST", "/api/fs/extract", json_body={
            "path": f"{root}/7z/p.7z.001", "dest": f"{root}/7z/out", "password": "s3cret"})
        j = jbody(txt)
        check("7z 分卷带密码解压成功",
              code == 200 and j.get("files") == 3 and j.get("volumes", 0) >= 2,
              f"code={code} files={j.get('files')} volumes={j.get('volumes')} {j.get('error', '')}")
        check("7z 分卷内容正确",
              all(os.path.isfile(os.path.join(base_dir, "7z", "out", f"seven{i}.bin")) for i in range(3)), "")

    # ------------------------------------------------------------ 6. tar.gz 解压
    print("== 6. tar.gz 解压 ==")
    tgz = os.path.join(work, "t.tar.gz")
    with tarfile.open(tgz, "w:gz") as t:
        data = b"tar content"
        ti = tarfile.TarInfo("tar/a.txt")
        ti.size = len(data)
        t.addfile(ti, io.BytesIO(data))
    code, _ = upload_single(f"{root}/t.tar.gz", open(tgz, "rb").read())
    code, txt = http("POST", "/api/fs/extract", json_body={"path": f"{root}/t.tar.gz", "dest": f"{root}/t"})
    j = jbody(txt)
    check("tar.gz 解压成功", code == 200 and j.get("files") == 1, f"code={code} {j.get('error','')}")
    check("tar.gz 内容正确", os.path.isfile(os.path.join(base_dir, "t", "tar", "a.txt")), "")

    # ------------------------------------------------------------ 7. 打包下载
    print("== 7. 打包下载（文件夹 / 多选） ==")
    code, blob = http("GET", qs("/api/fs/zip", path=f"{root}"), raw=True)
    ok_zip = False
    names = []
    if code == 200 and blob[:2] == b"PK":
        with zipfile.ZipFile(io.BytesIO(blob)) as z:
            names = z.namelist()
            ok_zip = len(names) >= 12
    check("文件夹打包下载是 zip", ok_zip, f"code={code} entries={len(names)}")
    check("zip 里含 12 个文件", all(f"f{i:02}.txt" in names for i in range(12)), str(names[:3]))

    code, blob = http("POST", "/api/fs/zip", json_body={"paths": [f"{root}/f00.txt", f"{root}/f01.txt"], "name": "多选"}, raw=True)
    ok_zip = False
    if code == 200 and blob[:2] == b"PK":
        with zipfile.ZipFile(io.BytesIO(blob)) as z:
            ok_zip = sorted(z.namelist()) == [f"{root}/f00.txt", f"{root}/f01.txt"]
    check("多选打包下载是 zip 且路径正确", ok_zip, f"code={code}")

    # 下载包也能带密码（AES-256）
    try:
        import pyzipper
    except Exception:
        pyzipper = None
    if pyzipper is None:
        skip("加密打包下载", "未安装 pyzipper")
    else:
        code, blob = http("POST", "/api/fs/zip", json_body={
            "paths": [f"{root}/f00.txt"], "name": "加密下载", "password": "d1p"}, raw=True)
        can_read = False
        if code == 200 and blob[:2] == b"PK":
            try:
                with pyzipper.AESZipFile(io.BytesIO(blob)) as z:
                    z.setpassword(b"d1p")
                    can_read = z.read(f"{root}/f00.txt") == b"content-0"
            except Exception:
                can_read = False
        check("加密打包下载可用密码解开", can_read, f"code={code}")

        # 加密打包整个文件夹（含目录条目）也要能被标准工具读
        code, blob = http("POST", "/api/fs/zip", json_body={
            "paths": [f"{root}/压缩包"], "name": "加密文件夹", "password": "d1p"}, raw=True)
        folder_ok = False
        if code == 200 and blob[:2] == b"PK":
            try:
                with pyzipper.AESZipFile(io.BytesIO(blob)) as z:
                    z.setpassword(b"d1p")
                    folder_ok = z.read(f"{root}/压缩包/inner00.zip")[:2] == b"PK"
            except Exception as e:
                folder_ok = False
        check("加密打包文件夹可解开", folder_ok, f"code={code}")

    print(f"\n结果：PASS={PASS} FAIL={FAIL} SKIP={SKIP}")
    return 1 if FAIL else 0


if __name__ == "__main__":
    sys.exit(main())