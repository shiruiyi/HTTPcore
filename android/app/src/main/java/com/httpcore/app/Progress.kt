package com.httpcore.app

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private fun downloadActive(d: DownloadItem?): Boolean =
    d != null && d.state != "完成" && d.state != "失败" && d.state != "等密码"

private fun pct(done: Long, total: Long): String =
    if (total > 0) "${(done * 100 / total).coerceIn(0L, 100L)}%" else ""

private fun bytesLine(done: Long, total: Long): String =
    if (total > 0) "${humanSize(done)} / ${humanSize(total)}" else if (done > 0) humanSize(done) else ""

private fun localTaskActive(t: LocalTask?): Boolean =
    t != null && t.status != "完成" && t.status != "失败"

/**
 * 顶部的进度浮层。
 *
 * 这里刻意分成两张卡：
 * - 「传输任务」= 走网络/服务端的：下载、排队下载、上传前打包、每个上传、服务端解压；
 * - 「本地任务」= 只在手机上干的：本地压缩、本地解压、本地删除。
 *
 * 以前本地解压也塞进「传输任务」里，用户看着以为文件在往电脑传，排查网络问题时会走错方向。
 */
@Composable
fun TransferProgressOverlay(vm: AppVm) {
    val download = vm.download
    val downloadOn = downloadActive(download)
    val queued = vm.queuedDownloads
    val pack = vm.packTask
    // 每个上传任务单独列出来；之前把一堆上传合成一行，看着永远像 1 项
    val uploads = vm.outbox.filter {
        (it.kind == "file" || it.kind == "batch") &&
            (it.status == "上传中" || it.status == "解压中" || it.status == "取消中" ||
                it.status == "已暂停" || it.status == "等待连接" || it.status == "等待上传")
    }
    val local = vm.localTask
    val netCount = (if (downloadOn) 1 else 0) + queued.size + (if (pack != null) 1 else 0) + uploads.size
    val localOn = localTaskActive(local)
    val activeCount = netCount + (if (localOn) 1 else 0)
    if (activeCount == 0) return

    var collapsed by remember { mutableStateOf(false) }
    var confirmAll by remember { mutableStateOf(false) }
    // 有新任务出现时自动展开，别让排队任务藏在胶囊里
    LaunchedEffect(activeCount) { collapsed = false }

    val labels = buildList {
        if (downloadOn && download != null) add(download.name)
        queued.forEach { add(it.name) }
        pack?.let { add(it.title) }
        uploads.forEach { add(it.name) }
        local?.let { add(it.title) }
    }

    Box(
        Modifier
            .fillMaxSize()
            .windowInsetsPadding(
                WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal),
            )
            .padding(horizontal = 12.dp, vertical = 4.dp),
        contentAlignment = Alignment.TopCenter,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (collapsed) {
                // 收起后的胶囊：显示真实任务数 + 前两个任务名，点一下展开全部
                val kind = when {
                    netCount > 0 && localOn -> "传输 + 本地处理"
                    localOn -> "本地处理中"
                    else -> "传输中"
                }
                Surface(
                    shape = RoundedCornerShape(16.dp),
                    color = CardWhite,
                    border = BorderStroke(1.dp, CardStroke),
                    shadowElevation = 5.dp,
                    modifier = Modifier.clickable { collapsed = false },
                ) {
                    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(Modifier.size(8.dp).background(Accent, RoundedCornerShape(4.dp)))
                            Spacer(Modifier.width(6.dp))
                            Text("$kind · $activeCount 个任务", fontSize = 12.5.sp, color = AccentDeep)
                            Spacer(Modifier.width(6.dp))
                            Text("展开", fontSize = 11.sp, color = Muted)
                        }
                        val preview = labels.take(2).joinToString(" · ")
                        if (preview.isNotEmpty()) {
                            Text(
                                preview + if (labels.size > 2) " 等 ${labels.size} 项" else "",
                                fontSize = 10.sp,
                                color = Muted,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(start = 14.dp, top = 1.dp),
                            )
                        }
                    }
                }
            } else {
                if (netCount > 0) {
                    NetTaskCard(
                        vm = vm,
                        download = download,
                        downloadOn = downloadOn,
                        queued = queued,
                        pack = pack,
                        uploads = uploads,
                        netCount = netCount,
                        onCollapse = { collapsed = true },
                        onCancelAll = { confirmAll = true },
                    )
                }
                if (localOn && local != null) {
                    LocalTaskCard(
                        vm = vm,
                        local = local,
                        onCollapse = { collapsed = true },
                    )
                }
            }
        }
    }

    if (confirmAll) {
        AlertDialog(
            onDismissRequest = { confirmAll = false },
            title = { Text("取消全部任务？", color = Info) },
            text = {
                Text(
                    "将取消正在下载、上传、打包的任务，并清空下载排队；手机上的本地压缩/解压/删除也会停。已完成的文件不会删除，源文件不受影响。",
                    color = Muted,
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmAll = false
                    vm.cancelAllTransfers()
                }) { Text("取消全部", color = Crashed) }
            },
            dismissButton = {
                TextButton(onClick = { confirmAll = false }) { Text("继续") }
            },
            containerColor = CardWhite,
        )
    }
}

@Composable
private fun NetTaskCard(
    vm: AppVm,
    download: DownloadItem?,
    downloadOn: Boolean,
    queued: List<QueuedDownload>,
    pack: PackTask?,
    uploads: List<PlanItem>,
    netCount: Int,
    onCollapse: () -> Unit,
    onCancelAll: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = CardWhite,
        border = BorderStroke(1.dp, CardStroke),
        shadowElevation = 8.dp,
        modifier = Modifier.fillMaxWidth().widthIn(max = 520.dp),
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("传输任务", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Info)
                Spacer(Modifier.width(3.dp))
                Text("$netCount 项", fontSize = 10.sp, color = Faint)
                Spacer(Modifier.weight(1f))
                Text(
                    "取消全部",
                    fontSize = 11.sp,
                    color = Crashed,
                    modifier = Modifier.clickable(onClick = onCancelAll).padding(4.dp),
                )
                Spacer(Modifier.width(2.dp))
                Text(
                    "收起",
                    fontSize = 11.sp,
                    color = Muted,
                    modifier = Modifier.clickable(onClick = onCollapse).padding(4.dp),
                )
            }
            // 任务多了只在这个区域滚，不把整块屏幕盖住（max 300dp）
            Column(
                Modifier
                    .fillMaxWidth()
                    .heightIn(max = 300.dp)
                    .verticalScroll(rememberScrollState()),
            ) {
                if (downloadOn && download != null) {
                    val done = download.done
                    val total = download.total
                    val paused = download.state == "已暂停" || download.state == "等待网络"
                    TaskRow(
                        title = download.name,
                        stage = download.state + (if (pct(done, total).isNotEmpty()) " · ${pct(done, total)}" else ""),
                        detail = bytesLine(done, total),
                        done = done,
                        total = total,
                        onCancel = { vm.cancelDownload() },
                        onPause = {
                            if (paused) vm.resumeDownload() else vm.pauseDownload()
                        },
                        pauseLabel = if (paused) "继续" else "暂停",
                        cancelEnabled = true,
                    )
                }
                queued.forEach { q ->
                    TaskRow(
                        title = q.name,
                        stage = "排队中" + if (q.files > 1) " · ${q.files} 项" else "",
                        detail = "当前任务完成后自动开始",
                        done = 0,
                        total = 0,
                        onCancel = {},
                        cancelEnabled = false,
                        showProgress = false,
                    )
                }
                if (pack != null) {
                    val useBytes = pack.totalBytes > 0
                    TaskRow(
                        title = pack.title,
                        stage = pack.stage + (if (pack.total > 0) " ${pack.done}/${pack.total}" else ""),
                        detail = when {
                            useBytes -> "${humanSize(pack.doneBytes)} / ${humanSize(pack.totalBytes)}"
                            pack.total > 0 -> "已处理 ${pack.done} / ${pack.total} 个文件"
                            else -> ""
                        },
                        done = if (useBytes) pack.doneBytes else pack.done.toLong(),
                        total = if (useBytes) pack.totalBytes else pack.total.toLong(),
                        onCancel = { vm.cancelPack() },
                        cancelEnabled = pack.cancellable,
                    )
                }
                uploads.forEach { p ->
                    val paused = p.status == "已暂停" || p.status == "等待连接"
                    TaskRow(
                        title = p.name,
                        stage = when (p.status) {
                            "取消中" -> "正在取消…"
                            "解压中" -> "服务端解压中…"
                            "已暂停" -> "已暂停（断点已保留）"
                            "等待连接" -> "等待网络，恢复后自动续传"
                            "等待上传" -> "等待上传"
                            else -> "上传中" +
                                (if (p.total > 0) " · ${p.done * 100 / p.total}%" else "")
                        },
                        detail = bytesLine(p.done, p.total) +
                            if (p.scanCount > 1) " · ${p.scanCount} 个文件" else "",
                        done = p.done,
                        total = p.total,
                        onCancel = { vm.cancelUploadTask(p.id) },
                        cancelEnabled = p.status != "取消中",
                        onPause = {
                            if (paused) vm.resumeUploads() else vm.pauseUploads()
                        },
                        pauseLabel = if (paused) "继续" else "暂停",
                    )
                }
            }
            Spacer(Modifier.height(2.dp))
            Text(
                "取消只清理本次未完成/已生成的部分，不会删除源文件；任务多时列表可上下滑。",
                fontSize = 9.sp,
                color = Faint,
            )
        }
    }
}

@Composable
private fun LocalTaskCard(
    vm: AppVm,
    local: LocalTask,
    onCollapse: () -> Unit,
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = CardWhite,
        border = BorderStroke(1.dp, CardStroke),
        shadowElevation = 8.dp,
        modifier = Modifier.fillMaxWidth().widthIn(max = 520.dp),
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("本地任务", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = AccentDeep)
                Spacer(Modifier.width(5.dp))
                Text("压缩 / 解压 / 删除 · 不走网络", fontSize = 9.sp, color = Faint)
                Spacer(Modifier.weight(1f))
                Text(
                    "收起",
                    fontSize = 11.sp,
                    color = Muted,
                    modifier = Modifier.clickable(onClick = onCollapse).padding(4.dp),
                )
            }
            val useBytes = local.totalBytes > 0 && local.status != "整理文件"
            val stage = when {
                local.status == "删除中" && local.total > 0 -> "删除中 · ${local.done}/${local.total} 项"
                local.status == "整理文件" && local.total > 0 -> "整理文件 · ${local.done}/${local.total}"
                local.status == "整理文件" && local.done > 0 -> "整理文件 · $local.done 项"
                local.done > 0 && local.total <= 0 -> "${local.status} · ${local.done} 个文件"
                local.total > 0 -> "${local.status} · ${local.done}/${local.total}"
                else -> local.status
            }
            val detail = local.detail.ifEmpty {
                when {
                    local.doneBytes <= 0 -> ""
                    useBytes -> "已处理 ${humanSize(local.doneBytes)} / ${humanSize(local.totalBytes)}"
                    local.status == "删除中" -> "已删除 ${local.doneBytes} 个文件"
                    else -> "已解压 ${humanSize(local.doneBytes)}"
                }
            }
            TaskRow(
                title = local.title,
                stage = stage,
                detail = detail,
                done = if (useBytes) local.doneBytes else local.done.toLong(),
                total = if (useBytes) local.totalBytes else local.total.toLong(),
                onCancel = { vm.cancelLocalTask() },
                cancelEnabled = local.status != "整理文件" &&
                    local.status != "正在取消" && local.status != "正在清理",
            )
            Spacer(Modifier.height(2.dp))
            Text(
                "本地任务只操作手机上的文件；「整理文件」阶段要把解压内容合并到目标目录，完成后会自动消失。",
                fontSize = 9.sp,
                color = Faint,
            )
        }
    }
}

@Composable
private fun TaskRow(
    title: String,
    stage: String,
    detail: String,
    done: Long,
    total: Long,
    onCancel: () -> Unit,
    cancelEnabled: Boolean = true,
    showProgress: Boolean = true,
    onPause: (() -> Unit)? = null,
    pauseLabel: String = "暂停",
) {
    Column(Modifier.fillMaxWidth().padding(top = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(
                    title,
                    fontSize = 12.sp,
                    color = Info,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    listOf(stage, detail).filter { it.isNotEmpty() }.joinToString(" · "),
                    fontSize = 10.sp,
                    color = Muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (onPause != null) {
                TextButton(onClick = onPause) {
                    Text(pauseLabel, fontSize = 11.sp, color = AccentDeep)
                }
            }
            TextButton(onClick = onCancel, enabled = cancelEnabled) {
                Text("取消", fontSize = 11.sp, color = if (cancelEnabled) Crashed else Faint)
            }
        }
        if (!showProgress) return@Column
        Spacer(Modifier.height(3.dp))
        if (total > 0) {
            LinearProgressIndicator(
                progress = { (done.toFloat() / total).coerceIn(0f, 1f) },
                modifier = Modifier.fillMaxWidth().height(5.dp),
                color = Accent,
                trackColor = Mint,
            )
        } else {
            LinearProgressIndicator(
                modifier = Modifier.fillMaxWidth().height(5.dp),
                color = Accent,
                trackColor = Mint,
            )
        }
    }
}