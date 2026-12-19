// 共享目录变更侦测：轮询元信息，发现「别的程序 / 资源管理器」写入的新文件也通知两端刷新。
// 只做轻量元信息对比（路径 + mtime + 大小），不读文件内容。
use crate::state::AppState;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const SCAN_INTERVAL: Duration = Duration::from_secs(4);
const SCAN_BUDGET: usize = 12_000;
const SCAN_DEPTH: usize = 8;

type Snap = HashMap<String, (bool, u64, i64)>;

/// 常驻线程：每 4 秒扫一次共享目录，有变化就广播 fs 事件。
pub fn spawn(st: Arc<AppState>) {
    std::thread::spawn(move || {
        let mut prev = snapshot(&st);
        loop {
            std::thread::sleep(SCAN_INTERVAL);
            let cur = snapshot(&st);
            if cur != prev {
                prev = cur;
                // 只广播「有事发生」；手机端/桌面端各自刷新当前目录
                st.touch_fs("scan", "");
            }
        }
    });
}

fn snapshot(st: &Arc<AppState>) -> Snap {
    let root = st.cfg().root();
    let mut out = HashMap::new();
    let mut budget = SCAN_BUDGET;
    if root.is_dir() {
        walk(&root, &root, 0, &mut budget, &mut out);
    }
    out
}

fn walk(root: &Path, dir: &Path, depth: usize, budget: &mut usize, out: &mut Snap) {
    if *budget == 0 || depth > SCAN_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        if *budget == 0 {
            return;
        }
        let name = e.file_name().to_string_lossy().to_string();
        // 隐藏目录（含回收站）和上传临时文件不参与变更判断，避免自己写自己触发
        if name.starts_with('.') || name.ends_with(".hcupload") || name.ends_with(".hctmp") || name.contains(".hcparts-") {
            continue;
        }
        let p = e.path();
        let Ok(meta) = e.metadata() else {
            continue;
        };
        *budget -= 1;
        let rel = crate::fsops::rel_of(root, &p);
        let mtime = crate::fsops::mtime_ms(&meta);
        if meta.is_dir() {
            out.insert(rel, (true, 0, mtime));
            walk(root, &p, depth + 1, budget, out);
        } else {
            out.insert(rel, (false, meta.len(), mtime));
        }
    }
}