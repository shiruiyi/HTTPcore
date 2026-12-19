#!/usr/bin/env python3
"""HTTPcore v1.11 取消语义回归：单文件上传取消 / 批量上传取消 / 解压暂存合并。

用法（服务端需先启动，security.confirm_pair=false）：
    python scripts/test-cancel-v1.11.py --share <共享目录> --home <服务端 home>
"""
import argparse
import io
import json
import os
import ssl
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile

BASE = "https://127.0.0.1:48620"
SSL_CTX = ssl._create_unverified_context()
TOKEN = ""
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


def http(method, path, data=None, json_body=None, raw=False):
    h = {}
    if TOKEN:
        h["Authorization"] = "Bearer " + TOKEN
    body = None
    if json_body is not None:
        body = json.dumps(json_body, ensure_ascii=False).encode()
        h["Content-Type"] = "application/json"
    elif data is not None:
        body = data
        h["Content-Type"] = "application/octet-stream"
    req = urllib.request.Request(BASE + path, data=body, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=120, context=SSL_CTX) as r:
            text = r.read()
            return r.status, (text if raw else json.loads(text or b"{}"))
    except urllib.error.HTTPError as e:
        text = e.read()
        try:
            parsed = json.loads(text or b"{}") if text else {}
        except Exception:
            parsed = text.decode("utf-8", "replace")
        return e.code, (text if raw else parsed)


def pair(cfg):
    global TOKEN
    code, body = http("POST", "/api/pair", json_body={
        "code": cfg["pair_code"], "name": "取消测试", "mac_hash": "aabbccdd",
    })
    if code == 200 and body.get("token"):
        TOKEN = body["token"]
        return True
    print("配对失败", code, body)
    return False


def up_chunk(path, data, offset, total):
    q = urllib.parse.urlencode({"path": path, "offset": offset, "total": total})
    return http("POST", f"/api/fs/upload?{q}", data=data)


def up_batch_chunk(path, data, offset, total, session, name):
    q = urllib.parse.urlencode({
        "path": path, "offset": offset, "total": total,
        "session": session, "name": name,
    })
    return http("POST", f"/api/fs/upload/batch?{q}", data=data)


def cancel_single(path, delete_final):
    q = urllib.parse.urlencode({"path": path, "delete_final": "true" if delete_final else "false"})
    return http("POST", f"/api/fs/upload/cancel?{q}", data=b"")


def cancel_batch(session, path):
    q = urllib.parse.urlencode({"session": session, "path": path})
    return http("POST", f"/api/fs/upload/batch/cancel?{q}", data=b"")


def zip_bytes(files):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in files:
            z.writestr(name, data)
    return buf.getvalue()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--share", required=True)
    ap.add_argument("--home", required=True)
    ap.add_argument("--base", default="https://127.0.0.1:48620")
    a = ap.parse_args()
    global BASE
    BASE = a.base
    share = a.share
    home = a.home
    cfg = json.load(open(os.path.join(home, "data", "config.json"), encoding="utf-8"))
    if not pair(cfg):
        sys.exit(2)

    print("== 1. 单文件上传取消，删除临时文件 ==")
    path = "cancel-temp.bin"
    total = 8 * 1024 * 1024
    code, body = up_chunk(path, b"A" * (4 * 1024 * 1024), 0, total)
    check("第一块未完成", code == 200 and body.get("done") is False, f"code={code} {body}")
    tmp = os.path.join(share, path + ".hcupload")
    check("服务端已有 .hcupload", os.path.exists(tmp))
    code, body = cancel_single(path, False)
    check("取消接口 200", code == 200, str(body))
    check(".hcupload 已删除", not os.path.exists(tmp))
    check("最终文件不存在", not os.path.exists(os.path.join(share, path)))

    print("== 2. 单文件已完成上传后取消，删除最终文件 ==")
    path = "cancel-final.bin"
    payload = b"B" * (1024 * 1024)
    code, body = up_chunk(path, payload, 0, len(payload))
    check("上传完成", code == 200 and body.get("done") is True)
    dest = os.path.join(share, path)
    check("最终文件已存在", os.path.exists(dest))
    code, body = cancel_single(path, True)
    check("取消接口 200", code == 200, str(body))
    check("最终文件已删除", not os.path.exists(dest))

    print("== 3. delete_final=0 不误删已有最终文件 ==")
    path = "preserve.bin"
    dest = os.path.join(share, path)
    with open(dest, "wb") as f:
        f.write(b"OLD")
    payload = b"C" * (512 * 1024)
    up_chunk(path, payload, 0, len(payload))
    cancel_single(path, False)
    check("原有同名文件保留", os.path.exists(dest))

    print("== 4. 批量上传半包取消，临时包删除 ==")
    session = "canceltest" + str(int(time.time()))
    zdata = zip_bytes([("only.txt", b"hello")])
    half = len(zdata) // 2
    code, body = up_batch_chunk("", zdata[:half], 0, len(zdata), session, "取消测试包")
    check("半包未完成", code == 200 and body.get("done") is False, str(body))
    btmp = os.path.join(home, "data", "tmp", f"batch-{session}")
    check("服务端已有批量临时包", os.path.exists(btmp))
    code, body = cancel_batch(session, "")
    check("取消接口 200", code == 200, str(body))
    time.sleep(2.6)
    check("批量临时包已删除", not os.path.exists(btmp))

    print("== 5. 批量上传成功后落盘，暂存目录不残留 ==")
    session = "oktest" + str(int(time.time()))
    zdata = zip_bytes([("d1/hello.txt", b"hello")])
    code, body = up_batch_chunk("", zdata, 0, len(zdata), session, "正常包")
    check("批量上传完成", code == 200 and body.get("done") is True, str(body))
    check("文件已合并到共享目录", os.path.exists(os.path.join(share, "d1", "hello.txt")))
    leftovers = [n for n in os.listdir(share) if n.startswith(".hcbatch-")]
    check("没有暂存目录残留", not leftovers, str(leftovers))

    print("== 6. 解压过程中取消，不把暂存合并进共享目录 ==")
    session = "slowtest" + str(int(time.time()))
    files = [(f"d2/f{i}.txt", b"x" * 256) for i in range(4000)]
    zdata = zip_bytes(files)
    result = {}

    def do_upload():
        result["r"] = up_batch_chunk("", zdata, 0, len(zdata), session, "慢解压包")

    t = threading.Thread(target=do_upload)
    t.start()
    # 等隐藏暂存目录出现（说明服务端开始解压），立刻取消
    staging = None
    for _ in range(200):
        cands = [n for n in os.listdir(share) if n.startswith(".hcbatch-")]
        if cands:
            staging = os.path.join(share, cands[0])
            break
        time.sleep(0.02)
    if staging:
        cancel_batch(session, "")
        time.sleep(0.3)
    t.join(timeout=180)
    # 给解压线程收尾时间
    time.sleep(1.5)
    d2 = os.path.join(share, "d2")
    check("取消后没有 d2 输出", not os.path.exists(d2) or not os.listdir(d2))
    leftovers = [n for n in os.listdir(share) if n.startswith(".hcbatch-")]
    check("没有暂存目录残留（取消后）", not leftovers, str(leftovers))

    print(f"\n结果：PASS={PASS} FAIL={FAIL}")
    sys.exit(0 if FAIL == 0 else 1)


if __name__ == "__main__":
    main()