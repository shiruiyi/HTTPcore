//! 「下载到设备」：电脑端把文件/文件夹下发给已配对的手机。
//!
//! 设计要点（v1.31）：
//! - **不打包**：服务端只生成一份文件清单（源路径 + 手机落盘路径），手机逐文件
//!   走 `/api/fs/raw` 断点续传下载。文件夹、多选、混合选择都只是清单里多几行，
//!   不必先压一个 zip，也不会有「压到一半换网络重来」的问题。
//! - **任务落库**：手机不在线时任务排队，上线后自动补发；服务重启也不丢。
//! - **每台设备串行**：同一台设备同一时间只发送一条任务，手机回执（完成/部分
//!   失败）后才发下一条；不同设备互不影响。手机端下载本身也是串行的，避免
//!   多任务一起抢带宽把单文件进度拖成龟速。

use crate::db::{Message, PushItem, PushJob, PushRef};
use crate::state::AppState;
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 任务下发串行锁：两个并发请求（例如快速点两次「下发」）同时判断「没有 sent」
/// 会把两条任务都发出去，破坏「每台设备一次只发一条」的约定。
static DELIVER_LOCK: Mutex<()> = Mutex::new(());

/// 一次下发最多展开多少个文件：再多的目录更适合先压缩再传，
/// 清单本身也会变成几 MB 的 JSON，手机解析和界面都不划算。
pub const MAX_ITEMS: usize = 50_000;
/// 递归深度上限，防软链接/异常目录把服务端拖死。
const MAX_DEPTH: usize = 48;
/// 已完成任务保留数量（超出后清最旧的），避免数据库无限膨胀。
const KEEP_FINISHED: usize = 200;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn is_temp_name(name: &str) -> bool {
    name == ".httpcore-trash"
        || name.ends_with(".hcupload")
        || name.ends_with(".hctmp")
        || name.starts_with(".hcbatch-")
        || name.starts_with(".hcextract-")
}

fn norm_rel(s: &str) -> String {
    s.replace('\\', "/")
        .trim_start_matches('/')
        .trim_end_matches('/')
        .to_string()
}

/// 顶层重名时自动加 " (2)"、"(3)"，不覆盖用户原有的同名选择。
fn unique_top(name: &str, used: &mut HashSet<String>) -> String {
    if used.insert(name.to_string()) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 2..10_000 {
        let cand = format!("{stem} ({n}){ext}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
    format!("{name}_dup")
}

#[allow(clippy::too_many_arguments)]
fn walk_dir(
    canon_root: &Path,
    rel: &str,
    dest_prefix: &str,
    out: &mut Vec<PushItem>,
    dirs: &mut u64,
    bytes: &mut u64,
    depth: usize,
    seen: &mut HashSet<String>,
) -> Result<bool, String> {
    if depth > MAX_DEPTH {
        return Err(format!("目录层级过深（超过 {MAX_DEPTH} 层）：{rel}"));
    }
    let abs = if rel.is_empty() {
        canon_root.to_path_buf()
    } else {
        canon_root.join(rel)
    };
    let rd = std::fs::read_dir(&abs).map_err(|e| format!("读取目录失败 {rel}：{e}"))?;
    let mut entries: Vec<(String, PathBuf, std::fs::Metadata)> = Vec::new();
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        if is_temp_name(&name) {
            continue;
        }
        let p = ent.path();
        // 跟随符号链接后必须仍在共享根内，否则跳过（防止软链接把整盘带出去）
        let canon = match p.canonicalize() {
            Ok(c) => c,
            Err(_) => continue,
        };
        if !canon.starts_with(canon_root) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&canon) else { continue };
        entries.push((name, canon, meta));
    }
    entries.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    let mut any = false;
    for (name, _abs, meta) in entries {
        if out.len() >= MAX_ITEMS {
            return Err(format!(
                "一次最多下发 {MAX_ITEMS} 个文件，请分几次选择或先压缩"
            ));
        }
        let child_rel = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        let dest = if dest_prefix.is_empty() {
            name.clone()
        } else {
            format!("{dest_prefix}/{name}")
        };
        if meta.is_dir() {
            *dirs += 1;
            let had = walk_dir(
                canon_root,
                &child_rel,
                &dest,
                out,
                dirs,
                bytes,
                depth + 1,
                seen,
            )?;
            if !had {
                // 空目录也要在手机上建出来，不然「整个文件夹」会少一层
                out.push(PushItem {
                    path: child_rel,
                    dest,
                    name,
                    size: 0,
                    mtime: crate::fsops::mtime_ms(&meta),
                    is_dir: true,
                });
            }
            any = true;
        } else {
            let key = child_rel.clone();
            if !seen.insert(key) {
                continue;
            }
            let size = meta.len();
            *bytes = bytes.saturating_add(size);
            out.push(PushItem {
                path: child_rel,
                dest,
                name,
                size,
                mtime: crate::fsops::mtime_ms(&meta),
                is_dir: false,
            });
            any = true;
        }
    }
    Ok(any)
}

/// 展开用户选中的共享目录相对路径。返回（条目、文件数、目录数、总字节）。
pub fn expand_paths(
    st: &Arc<AppState>,
    paths: &[String],
) -> Result<(Vec<PushItem>, u64, u64, u64), String> {
    let cfg = st.cfg();
    let root = cfg.root();
    let canon_root = root
        .canonicalize()
        .map_err(|e| format!("共享目录不可用：{e}"))?;
    let mut out: Vec<PushItem> = Vec::new();
    let mut files = 0u64;
    let mut dirs = 0u64;
    let mut bytes = 0u64;
    let mut used_top: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();
    for raw in paths {
        let rel = norm_rel(raw);
        if rel.is_empty() {
            return Err("不能把整个共享目录下发给设备，请选择具体文件/文件夹".into());
        }
        let abs = crate::fsops::resolve(&root, &rel).map_err(|e| format!("路径不允许：{rel}（{e:?}）"))?;
        let meta = std::fs::metadata(&abs).map_err(|e| format!("文件/文件夹不存在：{rel}（{e}）"))?;
        let canon = abs
            .canonicalize()
            .map_err(|e| format!("无法读取路径：{rel}（{e}）"))?;
        if !canon.starts_with(&canon_root) {
            return Err(format!("路径不在共享目录内：{rel}"));
        }
        let base = rel.rsplit('/').next().unwrap_or(&rel).to_string();
        let top = unique_top(&base, &mut used_top);
        if meta.is_dir() {
            let had = walk_dir(
                &canon_root,
                &rel,
                &top,
                &mut out,
                &mut dirs,
                &mut bytes,
                0,
                &mut seen,
            )?;
            if !had {
                out.push(PushItem {
                    path: rel.clone(),
                    dest: top.clone(),
                    name: base,
                    size: 0,
                    mtime: crate::fsops::mtime_ms(&meta),
                    is_dir: true,
                });
            }
            dirs += 1;
        } else {
            if !seen.insert(rel.clone()) {
                continue;
            }
            let size = meta.len();
            bytes = bytes.saturating_add(size);
            files += 1;
            out.push(PushItem {
                path: rel.clone(),
                dest: top,
                name: base,
                size,
                mtime: crate::fsops::mtime_ms(&meta),
                is_dir: false,
            });
        }
        if out.len() > MAX_ITEMS {
            return Err(format!(
                "一次最多下发 {MAX_ITEMS} 个文件，请分几次选择或先压缩"
            ));
        }
    }
    if out.is_empty() {
        return Err("选中的内容为空，没有可下发的文件".into());
    }
    // 顶层文件和递归目录共用一份统计：统一按最终条目重算，避免两边各加一遍或漏加。
    let files = out.iter().filter(|i| !i.is_dir).count() as u64;
    Ok((out, files, dirs, bytes))
}

/// 创建下发任务：落库 -> 在线则立即发 -> 返回任务现状。
pub fn create(
    st: &Arc<AppState>,
    device: &str,
    paths: &[String],
    title: Option<String>,
) -> Result<PushJob, String> {
    create_with_staging(st, device, paths, title, "")
}

/// 同 [`create`]，另外记录「本任务用的临时暂存目录」：
/// 电脑端从共享目录之外选文件/拖拽下发时，先硬链接（同盘）或复制到
/// `.httpcore-send/<时间戳>/`，任务结束/取消后这里负责把这个目录清掉。
pub fn create_with_staging(
    st: &Arc<AppState>,
    device: &str,
    paths: &[String],
    title: Option<String>,
    staging: &str,
) -> Result<PushJob, String> {
    let mut jobs = create_multi_with_staging(st, &[device.to_string()], paths, title, staging)?;
    jobs.pop().ok_or_else(|| "没有创建任何下发任务".to_string())
}

/// 同一批文件同时下发给多台设备（多设备并发下发）：共享一次目录展开结果，
/// 每台设备各自一条独立任务队列，互不阻塞；暂存目录等所有任务结束后才清理。
pub fn create_multi_with_staging(
    st: &Arc<AppState>,
    devices: &[String],
    paths: &[String],
    title: Option<String>,
    staging: &str,
) -> Result<Vec<PushJob>, String> {
    // 去重并保持用户选择顺序
    let mut devs: Vec<String> = Vec::new();
    for d in devices {
        let d = d.trim();
        if !d.is_empty() && !devs.iter().any(|x| x == d) {
            devs.push(d.to_string());
        }
    }
    if devs.is_empty() {
        return Err("没有选择设备".into());
    }
    if paths.is_empty() {
        return Err("没有选择要下发的文件".into());
    }
    // 先全部校验，避免「发了前两台、第三台失败」的半成功状态。
    let mut dev_infos = Vec::new();
    for d in &devs {
        let dev = st
            .db
            .get_device(d)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "设备不存在（可能已被删除）".to_string())?;
        if dev.blocked {
            return Err(format!("设备 {} 已被拉黑", dev.display_name()));
        }
        dev_infos.push(dev);
    }
    let (items, files, dirs, total_bytes) = expand_paths(st, paths)?;
    let first_name = norm_rel(&paths[0])
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("文件")
        .to_string();
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            if paths.len() == 1 {
                first_name.clone()
            } else {
                format!("{} 项文件", paths.len())
            }
        });
    // 单个文件/文件夹不额外套一层「任务名」目录，保持用户熟悉的路径；
    // 多选/混合选择才放进一个带时间戳的目录，避免同名顶层互相覆盖。
    let root = if paths.len() > 1 {
        format!("下载到设备_{}", now_ms())
    } else {
        String::new()
    };
    let staging_rel = staging.trim().trim_matches('/').to_string();
    let now = now_ms();
    let mut jobs: Vec<PushJob> = Vec::with_capacity(dev_infos.len());
    for dev in &dev_infos {
        let job = PushJob {
            id: st.db.alloc_push_id(),
            device: dev.token_hash.clone(),
            device_name: dev.display_name(),
            title: title.clone(),
            created: now,
            updated: now,
            status: "queued".into(),
            files,
            dirs,
            total_bytes,
            root: root.clone(),
            failed_items: 0,
            note: String::new(),
            sent_at: 0,
            done_files: 0,
            done_bytes: 0,
            staging: staging_rel.clone(),
            items: items.clone(),
        };
        st.db
            .put_push(&job)
            .map_err(|e| format!("下发任务写入失败：{e}"))?;
        st.log(format!(
            "下发任务 #{}「{}」→ {}：{} 个文件{}，共 {}",
            job.id,
            title,
            dev.display_name(),
            files,
            if dirs > 0 {
                format!("（{} 个目录，不打包）", dirs)
            } else {
                String::new()
            },
            human_bytes(total_bytes)
        ));
        // v1.37：下发同时往这台手机的会话里留一条「下发卡片」消息。
        // v1.39：多设备下发时每台设备各留一条，互不串台。
        let summary = if dirs > 0 {
            format!(
                "电脑下发文件「{}」：{} 个文件 · {} 个文件夹 · {}",
                title,
                files,
                dirs,
                human_bytes(total_bytes)
            )
        } else {
            format!(
                "电脑下发文件「{}」：{} 个文件 · {}",
                title,
                files,
                human_bytes(total_bytes)
            )
        };
        st.push_message(Message {
            id: st.db.alloc_msg_id(),
            ts: now,
            from: "pc".into(),
            device: dev.display_name(),
            device_id: dev.token_hash.clone(),
            kind: "push".into(),
            text: Some(summary),
            file: None,
            push: Some(PushRef {
                id: job.id,
                title: title.clone(),
                files,
                dirs,
                bytes: total_bytes,
                root: job.root.clone(),
            }),
        });
        jobs.push(job);
    }
    prune_finished(st);
    for dev in &dev_infos {
        deliver_next(st, &dev.token_hash);
    }
    // 重新读一次：deliver_next 可能已经把状态改成 sent
    let mut out = Vec::with_capacity(jobs.len());
    for job in jobs {
        let fresh = st.db.get_push(job.id).ok().flatten().unwrap_or(job);
        out.push(fresh);
    }
    Ok(out)
}

/// 清理太旧的已完成任务，只保留最近 200 条。
fn prune_finished(st: &Arc<AppState>) {
    let Ok(jobs) = st.db.push_metas() else { return };
    let mut done: Vec<u64> = jobs
        .iter()
        .filter(|j| !matches!(j.status.as_str(), "queued" | "sent" | "pending_consent"))
        .map(|j| j.id)
        .collect();
    if done.len() <= KEEP_FINISHED {
        return;
    }
    done.sort_unstable();
    let cut = done.len() - KEEP_FINISHED;
    for id in done.into_iter().take(cut) {
        if let Some(meta) = jobs.iter().find(|j| j.id == id) {
            cleanup_staging(st, &meta.staging);
        }
        let _ = st.db.delete_push(id);
    }
}

fn emit_update(st: &Arc<AppState>, job: &PushJob) {
    st.emit(json!({"type":"push_update","data": job.summary()}));
    // 桌面 UI 靠版本号决定要不要重读任务表，不能每帧查库
    st.bump_push();
}

/// 删除本任务的临时暂存目录。只允许删共享目录下 `.httpcore-send/` 里的东西，
/// 防止历史数据里出现奇怪路径时误删用户文件。
pub fn cleanup_staging(st: &AppState, staging: &str) {
    let rel = staging.trim().trim_matches('/');
    if rel.is_empty() || !rel.starts_with(".httpcore-send/") {
        return;
    }
    // 多设备同时下发共用同一份暂存目录：只要还有任务在用就不能删，
    // 等最后一台设备完成/取消时再整体清理。
    if let Ok(jobs) = st.db.push_jobs() {
        let in_use = jobs.iter().any(|j| {
            j.staging.trim().trim_matches('/') == rel
                && matches!(j.status.as_str(), "queued" | "sent" | "pending_consent")
        });
        if in_use {
            return;
        }
    }
    if let Ok(p) = crate::fsops::resolve(&st.cfg().root(), rel) {
        if p.starts_with(st.cfg().root().join(".httpcore-send")) {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// 手机是否允许「电脑直接下发」：设备记录里的 `push_auto`（手机设置里默认勾选）。
fn device_auto_accept(st: &Arc<AppState>, device: &str) -> bool {
    st.db
        .get_device(device)
        .ok()
        .flatten()
        .map(|d| d.push_auto)
        .unwrap_or(true)
}

/// 给某台设备发送队头任务。已经有 `sent` / `pending_consent` 的任务时什么都不做。
///
/// 手机端关掉「允许电脑直接发送文件」时（`push_auto=false`），这里不再直接开始下载，
/// 而是把任务置为 `pending_consent` 并推一条 `push_request`；手机点「接受」后
/// 走 [`consent`] 才真正变成 `sent` 开始传。
pub fn deliver_next(st: &Arc<AppState>, device: &str) {
    if !st.is_online(device) {
        return;
    }
    // 全局串行（数据库操作很快）：保证「同一设备最多一条 sent」在并发创建下也成立。
    let _deliver = DELIVER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(jobs) = st.db.push_metas() else { return };
    if jobs.iter().any(|j| {
        j.device == device && matches!(j.status.as_str(), "sent" | "pending_consent")
    }) {
        return;
    }
    let Some(meta) = jobs
        .into_iter()
        .find(|j| j.device == device && j.status == "queued")
    else {
        return;
    };
    let Some(mut job) = st.db.get_push(meta.id).ok().flatten() else {
        return;
    };
    if !device_auto_accept(st, device) {
        // 手机要求「先问我」：停在待同意状态，等手机上的确认。
        job.status = "pending_consent".into();
        job.sent_at = 0;
        job.updated = now_ms();
        if st.db.put_push(&job).is_err() {
            return;
        }
        let msg = json!({"type":"push_request","data": job.summary()}).to_string();
        if st.send_to_device(device, &msg) == 0 {
            job.status = "queued".into();
            let _ = st.db.put_push(&job);
            return;
        }
        st.log(format!(
            "已请求 {} 同意接收任务 #{}「{}」（{} 个文件，共 {}）",
            job.device_name,
            job.id,
            job.title,
            job.files,
            human_bytes(job.total_bytes)
        ));
        emit_update(st, &job);
        return;
    }
    job.status = "sent".into();
    job.sent_at = now_ms();
    job.updated = job.sent_at;
    if st.db.put_push(&job).is_err() {
        return;
    }
    let msg = json!({"type":"push","data": job.summary()}).to_string();
    if st.send_to_device(device, &msg) == 0 {
        // 刚好断线：回到排队，等下次上线重发
        job.status = "queued".into();
        job.sent_at = 0;
        let _ = st.db.put_push(&job);
        return;
    }
    st.log(format!(
        "已通知 {} 接收任务 #{}「{}」（{} 个文件）",
        job.device_name, job.id, job.title, job.files
    ));
    emit_update(st, &job);
}

/// 设备上线：先补发没回执的 `sent` 任务；停在「等手机同意」的再问一次；
/// 都没有就发下一条排队任务。
pub fn on_device_online(st: &Arc<AppState>, device: &str) {
    let Ok(jobs) = st.db.push_metas() else { return };
    if let Some(meta) = jobs
        .iter()
        .find(|j| j.device == device && j.status == "pending_consent")
    {
        let msg = json!({"type":"push_request","data": serde_json::to_value(meta).unwrap_or_default()})
            .to_string();
        if st.send_to_device(device, &msg) > 0 {
            st.log(format!(
                "设备重新上线，重新请求同意任务 #{}「{}」",
                meta.id, meta.title
            ));
        }
        return;
    }
    if let Some(meta) = jobs
        .iter()
        .find(|j| j.device == device && j.status == "sent")
    {
        let msg = json!({"type":"push","data": serde_json::to_value(meta).unwrap_or_default()})
            .to_string();
        if st.send_to_device(device, &msg) > 0 {
            st.log(format!(
                "设备重新上线，补发任务 #{}「{}」",
                meta.id, meta.title
            ));
        }
        return;
    }
    deliver_next(st, device);
}

/// 手机回执：done / partial / failed。`running` 只用于刷新进度备注。
pub fn ack(
    st: &Arc<AppState>,
    device: &str,
    id: u64,
    state: &str,
    reason: &str,
    failed_items: u64,
    done_files: u64,
    done_bytes: u64,
) -> Result<PushJob, String> {
    let mut job = st
        .db
        .get_push(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "任务不存在".to_string())?;
    if job.device != device {
        return Err("任务不属于这台设备".into());
    }
    match state {
        "running" => {
            // 进度回执：手机边下边报，只更新进度/备注，不改状态。
            let files = done_files.min(job.files);
            let bytes = done_bytes.min(job.total_bytes);
            let note = reason.chars().take(200).collect::<String>();
            let changed = files != job.done_files
                || bytes != job.done_bytes
                || (!note.is_empty() && note != job.note);
            if changed {
                job.done_files = files;
                job.done_bytes = bytes;
                if !note.is_empty() {
                    job.note = note;
                }
                job.updated = now_ms();
                let _ = st.db.put_push(&job);
                emit_update(st, &job);
            }
            return Ok(job);
        }
        "done" | "partial" | "failed" | "cancelled" => {}
        other => return Err(format!("未知回执状态：{other}")),
    }
    if matches!(job.status.as_str(), "done" | "partial" | "failed" | "cancelled") {
        return Ok(job);
    }
    job.status = state.to_string();
    job.note = reason.chars().take(500).collect();
    job.failed_items = failed_items;
    if done_files > 0 {
        job.done_files = done_files.min(job.files);
    } else if state == "done" {
        job.done_files = job.files;
    }
    if done_bytes > 0 {
        job.done_bytes = done_bytes.min(job.total_bytes);
    } else if state == "done" {
        job.done_bytes = job.total_bytes;
    }
    job.updated = now_ms();
    st.db.put_push(&job).map_err(|e| e.to_string())?;
    // 任务结束：临时暂存目录（从共享目录外选的文件）该清了。
    cleanup_staging(st, &job.staging);
    let label = match state {
        "done" => "已完成",
        "partial" => "部分失败",
        "failed" => "失败",
        _ => "已取消",
    };
    st.log(format!(
        "下发任务 #{}「{}」{}（{} 个文件）",
        job.id, job.title, label, job.files
    ));
    if st.cfg().notify_message && crate::win::window_background() {
        crate::win::notify(
            "HTTPcore · 文件下发",
            &format!(
                "「{}」→ {}：{}（{} 个文件）",
                job.title, job.device_name, label, job.files
            ),
            None,
        );
    }
    emit_update(st, &job);
    deliver_next(st, device);
    Ok(job)
}

/// 手机对「等同意」的下发任务表态：接受则立即开始下载，拒绝则作废并让出队头。
///
/// 只有 `pending_consent` 状态能表态 —— `send` 事件已经发出去的（`sent`）不用再问，
/// 排队中的（`queued`）还没轮到，手机也点不到。
pub fn consent(
    st: &Arc<AppState>,
    device: &str,
    id: u64,
    accept: bool,
    reason: &str,
) -> Result<PushJob, String> {
    let mut job = st
        .db
        .get_push(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "任务不存在".to_string())?;
    if job.device != device {
        return Err("任务不属于这台设备".into());
    }
    if job.status != "pending_consent" {
        return Err("这个任务已经不在等待同意".into());
    }
    if !accept {
        job.status = "cancelled".into();
        job.note = if reason.trim().is_empty() {
            "手机拒绝了这次下发".into()
        } else {
            format!("手机拒绝：{}", reason.trim().chars().take(200).collect::<String>())
        };
        job.updated = now_ms();
        st.db.put_push(&job).map_err(|e| e.to_string())?;
        cleanup_staging(st, &job.staging);
        st.log(format!(
            "手机拒绝了任务 #{}「{}」（{} 个文件），已作废",
            job.id, job.title, job.files
        ));
        if st.cfg().notify_message && crate::win::window_background() {
            crate::win::notify(
                "HTTPcore · 文件下发",
                &format!(
                    "{} 拒绝接收「{}」（{} 个文件）",
                    job.device_name, job.title, job.files
                ),
                None,
            );
        }
        emit_update(st, &job);
        deliver_next(st, device);
        return Ok(job);
    }
    job.status = "sent".into();
    job.sent_at = now_ms();
    job.updated = job.sent_at;
    if st.db.put_push(&job).is_err() {
        return Err("任务状态写入失败".into());
    }
    let msg = json!({"type":"push","data": job.summary()}).to_string();
    if st.send_to_device(device, &msg) == 0 {
        // 同意的一瞬间断线：退回待同意，联网后 on_device_online 会再问一次。
        job.status = "pending_consent".into();
        job.sent_at = 0;
        let _ = st.db.put_push(&job);
        return Err("设备刚刚断线，同意没有送达；联网后会再次询问".into());
    }
    st.log(format!(
        "手机同意接收任务 #{}「{}」（{} 个文件，共 {}）",
        job.id,
        job.title,
        job.files,
        human_bytes(job.total_bytes)
    ));
    emit_update(st, &job);
    Ok(job)
}

/// 电脑端取消：排队中的直接作废；已通知手机的同时发 `push_cancel`。
pub fn cancel(st: &Arc<AppState>, id: u64) -> Result<(), String> {
    let mut job = st
        .db
        .get_push(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "任务不存在".to_string())?;
    if !matches!(job.status.as_str(), "queued" | "sent" | "pending_consent") {
        return Err("这个任务已经结束，不能取消".into());
    }
    let notified = matches!(job.status.as_str(), "sent" | "pending_consent");
    job.status = "cancelled".into();
    job.note = "电脑端取消".into();
    job.updated = now_ms();
    st.db.put_push(&job).map_err(|e| e.to_string())?;
    if notified {
        let _ = st.send_to_device(
            &job.device,
            &json!({"type":"push_cancel","id":job.id}).to_string(),
        );
    }
    cleanup_staging(st, &job.staging);
    st.log(format!("已取消下发任务 #{}「{}」", job.id, job.title));
    emit_update(st, &job);
    deliver_next(st, &job.device);
    Ok(())
}

/// 设备侧拉取：返回队头任务（sent/queued）与排队数量。
/// 手机重连后靠它补齐「通知丢了」的情况；任务本身幂等，重复收到只按 id 去重。
pub fn current_for_device(st: &Arc<AppState>, device: &str) -> serde_json::Value {
    let jobs = st.db.push_metas().unwrap_or_default();
    let mine: Vec<&crate::db::PushMeta> = jobs
        .iter()
        .filter(|j| {
            j.device == device && matches!(j.status.as_str(), "sent" | "pending_consent" | "queued")
        })
        .collect();
    // 队头优先「正在下载」，其次「等手机同意」，最后才是排队 —— 手机凭 status 决定
    // 是直接开始传，还是先弹窗问用户。
    let head = mine
        .iter()
        .find(|j| j.status == "sent")
        .or_else(|| mine.iter().find(|j| j.status == "pending_consent"))
        .or_else(|| mine.first());
    json!({
        "online": st.is_online(device),
        "queued": mine.len(),
        "job": head.map(|j| serde_json::to_value(j).unwrap_or_default()),
    })
}

/// 手机分页拉取清单：几万条一次性塞进 WS/JSON 会卡，按 500~2000 条一页给。
pub fn items_page(
    st: &Arc<AppState>,
    device: &str,
    id: u64,
    offset: usize,
    limit: usize,
) -> Result<serde_json::Value, String> {
    let job = st
        .db
        .get_push(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "任务不存在".to_string())?;
    if job.device != device {
        return Err("任务不属于这台设备".into());
    }
    if matches!(job.status.as_str(), "cancelled" | "done" | "failed" | "partial") {
        return Err("任务已结束或被取消".into());
    }
    let limit = limit.clamp(1, 2000);
    let start = offset.min(job.items.len());
    let end = (start + limit).min(job.items.len());
    let items = &job.items[start..end];
    Ok(json!({
        "id": job.id,
        "title": job.title,
        "root": job.root,
        "total": job.items.len(),
        "offset": start,
        "next_offset": if end < job.items.len() { json!(end) } else { json!(null) },
        "items": items,
    }))
}

/// 桌面 UI/日志用的体积文案（不引入额外依赖）。
pub fn human_bytes(n: u64) -> String {
    let f = n as f64;
    if n >= 1 << 30 {
        format!("{:.2} GB", f / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", f / (1u64 << 20) as f64)
    } else if n >= 1 << 10 {
        format!("{:.0} KB", f / (1u64 << 10) as f64)
    } else {
        format!("{n} B")
    }
}

/// 给桌面 UI 的任务列表（新的在前，最多 200 条）。
pub fn list(st: &Arc<AppState>, device: Option<&str>) -> Vec<serde_json::Value> {
    let mut jobs = st.db.push_metas().unwrap_or_default();
    jobs.retain(|j| device.map(|d| j.device == d).unwrap_or(true));
    jobs.reverse();
    jobs.into_iter()
        .take(200)
        .map(|j| serde_json::to_value(j).unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn add_device(st: &Arc<AppState>, token: &str, name: &str) {
        let dev = crate::db::Device {
            name: name.into(),
            custom_name: String::new(),
            remark: String::new(),
            token_hash: token.into(),
            mac_hash: None,
            created: now_ms(),
            last_seen: now_ms(),
            last_ip: "127.0.0.1".into(),
            blocked: false,
            client_key: String::new(),
            remote_allowed: true,
            audio_allowed: true,
            push_auto: true,
            announce: false,
            accept_files: false,
            manual_disconnect: false,
        };
        st.db.put_device(token, &dev).unwrap();
    }

    fn test_state(name: &str) -> (Arc<AppState>, PathBuf, String) {
        let root = std::env::temp_dir().join(format!(
            "hc-push-{}-{}-{}",
            name,
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut cfg = crate::config::Config::default();
        cfg.share_root = root.to_string_lossy().to_string();
        let st = Arc::new(AppState::open(cfg, &root.join("test.db")).unwrap());
        add_device(&st, "tok", "Pixel");
        (st, root, "tok".into())
    }

    #[test]
    fn expand_keeps_tree_and_empty_dirs_without_packing() {
        let (st, root, _) = test_state("expand");
        fs::write(root.join("a.txt"), b"hello").unwrap();
        fs::create_dir_all(root.join("dir/sub")).unwrap();
        fs::write(root.join("dir/sub/b.bin"), [7u8; 10]).unwrap();
        fs::create_dir_all(root.join("dir/empty")).unwrap();
        let (items, files, dirs, bytes) =
            expand_paths(&st, &["a.txt".into(), "dir".into()]).unwrap();
        assert_eq!(files, 2);
        assert_eq!(bytes, 15);
        assert!(dirs >= 3, "dir/sub/empty 都应计入目录数");
        assert!(items
            .iter()
            .any(|i| i.is_dir && i.dest == "dir/empty"));
        assert!(items
            .iter()
            .any(|i| !i.is_dir && i.path == "dir/sub/b.bin" && i.dest == "dir/sub/b.bin"));
        // 多选任务会带一个根目录，避免不同来源的同名顶层互相覆盖
        let job = create(&st, "tok", &["a.txt".into(), "dir".into()], None).unwrap();
        assert_eq!(job.status, "queued");
        assert!(job.root.starts_with("下载到设备_"));
        assert_eq!(job.files, 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn single_folder_has_no_extra_root_and_acks_advance() {
        let (st, root, _) = test_state("folder");
        fs::create_dir_all(root.join("照片/2024")).unwrap();
        fs::write(root.join("照片/2024/a.jpg"), [1u8; 3]).unwrap();
        let job = create(&st, "tok", &["照片".into()], None).unwrap();
        assert_eq!(job.root, "");
        assert_eq!(job.files, 1);
        assert!(job.items.iter().all(|i| i.dest.starts_with("照片/")));
        let done = ack(&st, "tok", job.id, "done", "", 0, 0, 0).unwrap();
        assert_eq!(done.status, "done");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn online_device_gets_one_job_at_a_time() {
        let (st, root, tok) = test_state("serial");
        fs::write(root.join("a.txt"), b"aaaa").unwrap();
        fs::write(root.join("b.txt"), b"bbbb").unwrap();
        let (_conn, mut rx) = st.register_ws(&tok, "127.0.0.1");
        assert!(st.is_online(&tok));

        let j1 = create(&st, &tok, &["a.txt".into()], None).unwrap();
        assert_eq!(j1.status, "sent");
        let msg: serde_json::Value =
            serde_json::from_str(&rx.try_recv().expect("第一任务应立刻送达")).unwrap();
        assert_eq!(msg["type"], "push");
        assert_eq!(msg["data"]["id"], j1.id);

        // 同一台设备：第二条必须排队，不能和第一条一起发
        let j2 = create(&st, &tok, &["b.txt".into()], None).unwrap();
        assert_eq!(j2.status, "queued");
        assert!(rx.try_recv().is_err(), "回执前不能下发第二条");

        // 手机回执完成后才发下一条
        ack(&st, &tok, j1.id, "done", "", 0, 0, 0).unwrap();
        let msg2: serde_json::Value =
            serde_json::from_str(&rx.try_recv().expect("回执后应下发第二条")).unwrap();
        assert_eq!(msg2["data"]["id"], j2.id);
        assert_eq!(st.db.get_push(j2.id).unwrap().unwrap().status, "sent");

        st.unregister_ws(&tok, _conn);
        assert!(!st.is_online(&tok));
        let _ = fs::remove_dir_all(&root);
    }

    fn set_push_auto(st: &Arc<AppState>, tok: &str, auto: bool) {
        let mut dev = st.db.get_device(tok).unwrap().unwrap();
        dev.push_auto = auto;
        st.db.put_device(tok, &dev).unwrap();
    }

    /// 手机关掉「允许电脑直接发送文件」后：任务先停在 pending_consent，
    /// 手机点接受才真正变成 sent；期间同设备的其他任务继续排队。
    #[test]
    fn consent_required_device_gets_request_then_starts_after_accept() {
        let (st, root, tok) = test_state("consent_accept");
        fs::write(root.join("a.txt"), b"aaaa").unwrap();
        fs::write(root.join("b.txt"), b"bbbb").unwrap();
        set_push_auto(&st, &tok, false);
        let (_conn, mut rx) = st.register_ws(&tok, "127.0.0.1");

        let j1 = create(&st, &tok, &["a.txt".into()], None).unwrap();
        assert_eq!(j1.status, "pending_consent");
        let msg: serde_json::Value =
            serde_json::from_str(&rx.try_recv().expect("应先发 push_request")).unwrap();
        assert_eq!(msg["type"], "push_request");
        assert_eq!(msg["data"]["id"], j1.id);

        // 等同意期间：手机重连拉到的队头就是它，界面据此弹确认框。
        let cur: serde_json::Value =
            serde_json::from_str(&current_for_device(&st, &tok).to_string()).unwrap();
        assert_eq!(cur["job"]["status"], "pending_consent");
        assert_eq!(cur["job"]["id"], j1.id);

        // 同设备第二条继续排队，不能越过「等同意」的那条。
        let j2 = create(&st, &tok, &["b.txt".into()], None).unwrap();
        assert_eq!(j2.status, "queued");
        assert!(rx.try_recv().is_err(), "等同意期间不能下发下一条");

        // 接受 → sent + 真正的 push 事件
        let started = consent(&st, &tok, j1.id, true, "").unwrap();
        assert_eq!(started.status, "sent");
        let msg2: serde_json::Value =
            serde_json::from_str(&rx.try_recv().expect("同意后应下发任务")).unwrap();
        assert_eq!(msg2["type"], "push");
        assert_eq!(msg2["data"]["id"], j1.id);

        // 第一条完成后，第二条才轮到（同样先问一次）
        ack(&st, &tok, j1.id, "done", "", 0, 0, 0).unwrap();
        let msg3: serde_json::Value =
            serde_json::from_str(&rx.try_recv().expect("完成后应请求下一条")).unwrap();
        assert_eq!(msg3["type"], "push_request");
        assert_eq!(msg3["data"]["id"], j2.id);

        st.unregister_ws(&tok, _conn);
        let _ = fs::remove_dir_all(&root);
    }

    /// 手机拒绝：任务作废并让出队头，下一条继续走确认流程。
    #[test]
    fn consent_reject_cancels_job_and_unblocks_queue() {
        let (st, root, tok) = test_state("consent_reject");
        fs::write(root.join("a.txt"), b"aaaa").unwrap();
        fs::write(root.join("b.txt"), b"bbbb").unwrap();
        set_push_auto(&st, &tok, false);
        let (_conn, mut rx) = st.register_ws(&tok, "127.0.0.1");

        let j1 = create(&st, &tok, &["a.txt".into()], None).unwrap();
        let _ = rx.try_recv().unwrap();
        let j2 = create(&st, &tok, &["b.txt".into()], None).unwrap();
        assert!(rx.try_recv().is_err());

        let rejected = consent(&st, &tok, j1.id, false, "现在没空").unwrap();
        assert_eq!(rejected.status, "cancelled");
        assert!(rejected.note.contains("手机拒绝"));
        // 拒绝后立刻轮到下一条：同样先发 push_request 等手机同意。
        let msg: serde_json::Value =
            serde_json::from_str(&rx.try_recv().expect("拒绝后应请求下一条")).unwrap();
        assert_eq!(msg["type"], "push_request");
        assert_eq!(msg["data"]["id"], j2.id);
        // 结束状态的任务不能再表态
        assert!(consent(&st, &tok, j1.id, true, "").is_err());
        // 也不能冒充别的任务
        assert!(consent(&st, &tok, 9999, true, "").is_err());

        st.unregister_ws(&tok, _conn);
        let _ = fs::remove_dir_all(&root);
    }

    /// 默认（勾选「允许电脑直接发送文件」）仍然是发到就开工，不要多一次确认。
    #[test]
    fn auto_accept_device_still_starts_immediately() {
        let (st, root, tok) = test_state("consent_auto");
        fs::write(root.join("a.txt"), b"aaaa").unwrap();
        let (_conn, mut rx) = st.register_ws(&tok, "127.0.0.1");
        let j1 = create(&st, &tok, &["a.txt".into()], None).unwrap();
        assert_eq!(j1.status, "sent");
        let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(msg["type"], "push");
        st.unregister_ws(&tok, _conn);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_device_push_sends_to_all_and_keeps_shared_staging_until_all_done() {
        let (st, root, tok1) = test_state("multi_device");
        let tok2 = "tok-2";
        add_device(&st, tok2, "Phone 2");
        let shared = root.join(".httpcore-send").join("batch");
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("a.txt"), b"aaaa").unwrap();
        let (_c1, mut rx1) = st.register_ws(&tok1, "127.0.0.1");
        let (_c2, mut rx2) = st.register_ws(tok2, "127.0.0.1");
        let staging = ".httpcore-send/batch";
        let rel = format!("{staging}/a.txt");
        let jobs = create_multi_with_staging(
            &st,
            &[tok1.clone(), tok2.to_string(), tok1.clone()], // 重复设备应去重
            &[rel],
            Some("多设备".into()),
            staging,
        )
        .unwrap();
        assert_eq!(jobs.len(), 2, "两台设备各一条任务，重复目标去重");
        assert_ne!(jobs[0].id, jobs[1].id);
        // 两台都在线：同时各收到一条 push，互不排队
        let m1: serde_json::Value = serde_json::from_str(&rx1.try_recv().unwrap()).unwrap();
        let m2: serde_json::Value = serde_json::from_str(&rx2.try_recv().unwrap()).unwrap();
        assert_eq!(m1["type"], "push");
        assert_eq!(m2["type"], "push");
        assert_eq!(m1["data"]["id"], jobs[0].id);
        assert_eq!(m2["data"]["id"], jobs[1].id);
        // 第一台完成：共享暂存目录还有第二台在用，不能删
        ack(&st, &tok1, jobs[0].id, "done", "", 0, 0, 0).unwrap();
        assert!(shared.exists(), "第二台还在用暂存目录，不能提前清理");
        // 第二台完成：所有任务结束，暂存目录一次性清理
        ack(&st, tok2, jobs[1].id, "done", "", 0, 0, 0).unwrap();
        assert!(!shared.exists(), "全部任务结束后应清理共享暂存目录");
        st.unregister_ws(&tok1, _c1);
        st.unregister_ws(tok2, _c2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_devices_have_independent_queues() {
        let (st, root, _) = test_state("multi");
        add_device(&st, "tok2", "Tablet");
        fs::write(root.join("x.bin"), b"xx").unwrap();
        let (_c1, mut r1) = st.register_ws("tok", "10.0.0.2");
        let (_c2, mut r2) = st.register_ws("tok2", "10.0.0.3");
        let a = create(&st, "tok", &["x.bin".into()], None).unwrap();
        let b = create(&st, "tok2", &["x.bin".into()], None).unwrap();
        assert_eq!(a.status, "sent");
        assert_eq!(b.status, "sent", "另一台设备不应被第一台的队列堵住");
        let m1: serde_json::Value = serde_json::from_str(&r1.try_recv().unwrap()).unwrap();
        let m2: serde_json::Value = serde_json::from_str(&r2.try_recv().unwrap()).unwrap();
        assert_eq!(m1["data"]["device"], "tok");
        assert_eq!(m2["data"]["device"], "tok2");
        st.unregister_ws("tok", _c1);
        st.unregister_ws("tok2", _c2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn running_ack_reports_progress_and_done_cleans_staging() {
        let (st, root, tok) = test_state("progress");
        fs::write(root.join("a.bin"), vec![7u8; 1000]).unwrap();
        let job = create(&st, &tok, &["a.bin".into()], None).unwrap();
        let running = ack(&st, &tok, job.id, "running", "正在下载", 0, 1, 600).unwrap();
        assert_eq!(running.done_files, 1);
        assert_eq!(running.done_bytes, 600);
        // running 只更新进度，不改状态（仍是排队/已下发）
        assert_eq!(running.status, "queued");

        // 共享目录外的选择会暂存到隐藏目录；任务结束必须自动清掉。
        let stage = root.join(".httpcore-send").join("s1");
        fs::create_dir_all(stage.join("sub")).unwrap();
        fs::write(stage.join("sub").join("f.txt"), b"x").unwrap();
        let job2 = create_with_staging(
            &st,
            &tok,
            &[".httpcore-send/s1".into()],
            None,
            ".httpcore-send/s1",
        )
        .unwrap();
        assert!(stage.exists(), "任务创建前后暂存目录应存在");
        ack(&st, &tok, job2.id, "done", "", 0, 1, 1).unwrap();
        assert!(!stage.exists(), "任务完成后暂存目录必须清掉");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unique_top_renames_duplicates() {
        let mut used = HashSet::new();
        assert_eq!(unique_top("照片", &mut used), "照片");
        assert_eq!(unique_top("照片", &mut used), "照片 (2)");
        assert_eq!(unique_top("a.txt", &mut used), "a.txt");
        assert_eq!(unique_top("a.txt", &mut used), "a (2).txt");
    }

    #[test]
    fn temp_names_are_hidden() {
        assert!(is_temp_name("a.hcupload"));
        assert!(is_temp_name(".hcbatch-123"));
        assert!(!is_temp_name("a.jpg"));
    }
}