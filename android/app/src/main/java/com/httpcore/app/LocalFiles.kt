package com.httpcore.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import android.webkit.MimeTypeMap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items as gridItems
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.Audiotrack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.InsertDriveFile
import androidx.compose.material.icons.filled.List
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.OpenInNew
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Unarchive
import androidx.compose.material.icons.filled.VolumeOff
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.Charset
import java.nio.charset.CodingErrorAction
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

// ===================================================================== 本地文件模型 / 工具

internal val LOCAL_TEXT_EXT = setOf(
    "txt", "md", "markdown", "json", "jsonc", "json5", "toml", "yaml", "yml", "xml", "html", "htm",
    "css", "scss", "less", "js", "mjs", "cjs", "ts", "jsx", "tsx", "vue", "svelte", "rs", "py",
    "java", "kt", "kts", "go", "c", "h", "cpp", "hpp", "cc", "cs", "php", "rb", "sh", "bash", "zsh",
    "bat", "ps1", "cmd", "log", "ini", "cfg", "conf", "csv", "tsv", "srt", "ass", "vtt", "sql",
    "gradle", "properties", "env", "diff", "patch", "tex", "rst", "m3u", "m3u8", "plist", "lua",
    "dart", "swift", "scala", "groovy", "makefile", "dockerfile", "gitignore", "editorconfig",
)

private val LOCAL_IMAGE_EXT = setOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "ico", "svg", "avif", "heic", "heif")
private val LOCAL_VIDEO_EXT = setOf("mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "3gp")
private val LOCAL_AUDIO_EXT = setOf("mp3", "flac", "wav", "m4a", "ogg", "aac", "opus", "wma", "amr")
private val LOCAL_PACKAGE_EXT = setOf("apk", "msi", "exe", "dmg", "pkg", "deb", "rpm", "appx", "ipa", "aab")
private val LOCAL_TEXT_NAMES = setOf(
    "readme", "license", "makefile", "dockerfile", "gitignore", "editorconfig", ".env",
    ".gitignore", ".editorconfig", ".npmrc", ".prettierrc", ".babelrc",
)

internal fun localTextLikeName(name: String): Boolean {
    val n = name.lowercase(Locale.US).trim()
    if (n.isEmpty()) return false
    if (n in LOCAL_TEXT_NAMES) return true
    if (n.startsWith(".") && n.substring(1) in LOCAL_TEXT_NAMES) return true
    val ext = n.substringAfterLast('.', "")
    return ext.isNotEmpty() && ext in LOCAL_TEXT_EXT
}

/** 没扩展名 / 生僻扩展名时，读前 4KB 看是否像文本（有 NUL 就当二进制）。 */
internal fun localLooksLikeText(file: File): Boolean {
    if (localTextLikeName(file.name)) return true
    if (!file.isFile || file.length() > 8L * 1024 * 1024) return false
    return runCatching {
        file.inputStream().use { ins ->
            val buf = ByteArray(4096)
            val n = ins.read(buf)
            if (n <= 0) return@use true
            // UTF-16 文本里 NUL 很常见，先按 BOM 放行
            if (n >= 2 && ((buf[0] == 0xFF.toByte() && buf[1] == 0xFE.toByte()) ||
                    (buf[0] == 0xFE.toByte() && buf[1] == 0xFF.toByte()))
            ) {
                return@use true
            }
            (0 until n).none { buf[it] == 0.toByte() }
        }
    }.getOrDefault(false)
}

internal fun localKindOf(file: File): String {
    if (file.isDirectory) return "dir"
    if (isArchiveFileName(file.name)) return "archive"
    val ext = file.extension.lowercase(Locale.US)
    return when (ext) {
        in LOCAL_IMAGE_EXT -> "image"
        in LOCAL_VIDEO_EXT -> "video"
        in LOCAL_AUDIO_EXT -> "audio"
        "pdf" -> "pdf"
        in LOCAL_PACKAGE_EXT -> "package"
        in LOCAL_TEXT_EXT -> "text"
        else -> if (localLooksLikeText(file)) "text" else "other"
    }
}

internal fun localKindIcon(kind: String) = when (kind) {
    "image" -> Icons.Default.Image
    "audio" -> Icons.Default.Audiotrack
    "video" -> Icons.Default.Movie
    "archive" -> Icons.Default.Archive
    "text" -> Icons.Default.Edit
    "dir" -> Icons.Default.Folder
    else -> Icons.Default.InsertDriveFile
}

internal fun localKindLabel(kind: String) = when (kind) {
    "image" -> "图片"
    "audio" -> "音频"
    "video" -> "视频"
    "archive" -> "压缩包"
    "text" -> "文本"
    "package" -> "安装包"
    "pdf" -> "PDF"
    "dir" -> "文件夹"
    else -> "文件"
}

data class LocalEntry(
    val file: File,
    val isDir: Boolean = file.isDirectory,
    val size: Long = if (file.isDirectory) 0 else file.length(),
    val mtime: Long = file.lastModified(),
    val kind: String = localKindOf(file),
) {
    val name: String get() = file.name
    val path: String get() = file.absolutePath
}

private fun File.toLocalEntry() = LocalEntry(this)

internal fun hasLocalStorageAccess(ctx: Context): Boolean =
    if (Build.VERSION.SDK_INT >= 30) {
        Environment.isExternalStorageManager()
    } else {
        ContextCompat.checkSelfPermission(ctx, Manifest.permission.READ_EXTERNAL_STORAGE) ==
            PackageManager.PERMISSION_GRANTED
    }

internal fun localStorageSettingsIntent(ctx: Context): Intent? {
    if (Build.VERSION.SDK_INT < 30) return null
    val app = Intent(
        Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
        Uri.parse("package:${ctx.packageName}"),
    )
    val all = Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)
    return if (runCatching { ctx.packageManager.resolveActivity(app, 0) }.getOrNull() != null) app else all
}

/** 统一申请本地文件权限：Android 11+ 走「所有文件访问」，旧系统走读写权限。 */
@Composable
internal fun rememberLocalAccessRequest(onResult: () -> Unit): () -> Unit {
    val ctx = LocalContext.current
    val manage = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        onResult()
    }
    val legacy = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        onResult()
    }
    return {
        if (Build.VERSION.SDK_INT >= 30) {
            val intent = localStorageSettingsIntent(ctx)
            if (intent == null) {
                ctx.startActivity(
                    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                        .setData(Uri.parse("package:${ctx.packageName}")),
                )
            } else {
                runCatching { manage.launch(intent) }.onFailure {
                    runCatching {
                        ctx.startActivity(
                            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                                .setData(Uri.parse("package:${ctx.packageName}")),
                        )
                    }
                }
            }
        } else {
            legacy.launch(
                arrayOf(
                    Manifest.permission.READ_EXTERNAL_STORAGE,
                    Manifest.permission.WRITE_EXTERNAL_STORAGE,
                ),
            )
        }
    }
}

/** 默认打开本 App 的下载目录：Android 10+ 是公共「下载/<子目录>」，旧系统是应用外部下载目录。 */
internal fun defaultLocalDir(ctx: Context, subdir: String): File {
    val sub = normDownloadDir(subdir)
    val base = if (Build.VERSION.SDK_INT >= 29) {
        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
    } else {
        ctx.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
            ?: Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
    }
    var dir = File(base, sub)
    while (!dir.exists() && dir.parentFile != null && dir != base) {
        dir = dir.parentFile!!
    }
    return dir
}

internal fun localStorageRoot(): File = Environment.getExternalStorageDirectory()

/**
 * 返回上一级，但最多退到外部存储根目录（/storage/emulated/0）。
 *
 * Android 上 /storage/emulated、/storage 是系统挂给 App 看的壳，普通应用访问会直接
 * 「没有读取权限」；系统文件管理器同样停在 /storage/emulated/0。所以这里在根目录
 * 处把「上一级」按钮吃掉，而不是让用户退到一个一定读不了的目录后再弹错。
 */
internal fun localParentDir(dir: File): File? {
    val root = runCatching { localStorageRoot().canonicalFile }.getOrElse { localStorageRoot() }
    val cur = runCatching { dir.canonicalFile }.getOrElse { dir.absoluteFile }
    val rootPath = root.path.trimEnd(File.separatorChar)
    val curPath = cur.path
    if (curPath == rootPath || !curPath.startsWith(rootPath + File.separator)) return null
    return cur.parentFile
}

internal fun openLocalFile(ctx: Context, file: File): Boolean {
    if (!file.isFile) return false
    return runCatching {
        val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", file)
        val mime = MimeTypeMap.getSingleton()
            .getMimeTypeFromExtension(file.extension.lowercase(Locale.US))
            ?: "application/octet-stream"
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, mime)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        ctx.startActivity(intent)
        true
    }.getOrDefault(false)
}

internal fun naturalLocalCompare(a: String, b: String): Int {
    val ai = a.lowercase(Locale.US)
    val bi = b.lowercase(Locale.US)
    var i = 0
    var j = 0
    while (i < ai.length && j < bi.length) {
        val ca = ai[i]
        val cb = bi[j]
        if (ca.isDigit() && cb.isDigit()) {
            var ni = i
            var nj = j
            while (ni < ai.length && ai[ni].isDigit()) ni++
            while (nj < bi.length && bi[nj].isDigit()) nj++
            val na = ai.substring(i, ni).trimStart('0').ifEmpty { "0" }
            val nb = bi.substring(j, nj).trimStart('0').ifEmpty { "0" }
            if (na.length != nb.length) return na.length - nb.length
            val c = na.compareTo(nb)
            if (c != 0) return c
            i = ni
            j = nj
            continue
        }
        if (ca != cb) return ca.compareTo(cb)
        i++
        j++
    }
    return (a.length - i).compareTo(b.length - j)
}

private fun localReadError(e: Throwable): String =
    when (e) {
        is SecurityException -> "没有读取权限，请先授予「所有文件访问」"
        is java.io.FileNotFoundException -> "文件不存在或已被移动"
        else -> e.message ?: e.javaClass.simpleName
    }

// ===================================================================== 本地文件页

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun LocalFilesScreen(vm: AppVm) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    var granted by remember { mutableStateOf(hasLocalStorageAccess(ctx)) }
    var accessTick by remember { mutableStateOf(0) }
    val requestAccess = rememberLocalAccessRequest {
        granted = hasLocalStorageAccess(ctx)
        accessTick++
    }

    var cwd by remember { mutableStateOf(defaultLocalDir(ctx, vm.store.downloadSubdir)) }
    var query by remember { mutableStateOf("") }
    var category by remember { mutableStateOf("") }
    var entries by remember { mutableStateOf<List<LocalEntry>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    var err by remember { mutableStateOf<String?>(null) }
    var gridMode by remember { mutableStateOf(false) }
    var selecting by remember { mutableStateOf(false) }
    val selected = remember { mutableStateListOf<String>() }
    var showBatchMenu by remember { mutableStateOf(false) }
    var viewing by remember { mutableStateOf<LocalEntry?>(null) }
    var extractReq by remember { mutableStateOf<List<File>?>(null) }
    var compressReq by remember { mutableStateOf<List<File>?>(null) }
    var renameTarget by remember { mutableStateOf<LocalEntry?>(null) }
    var deleteTarget by remember { mutableStateOf<LocalEntry?>(null) }
    var confirmBatchDelete by remember { mutableStateOf(false) }
    var jumpMenu by remember { mutableStateOf(false) }

    LaunchedEffect(granted, cwd, query, category, vm.localFsTick, accessTick) {
        if (!granted) {
            entries = emptyList()
            loading = false
            return@LaunchedEffect
        }
        loading = true
        err = null
        val res = runCatching {
            withContext(Dispatchers.IO) { loadLocalEntries(cwd, query.trim(), category) }
        }
        res.onSuccess { entries = it }
            .onFailure { err = localReadError(it) }
        loading = false
    }

    val pickedFiles = { entries.filter { selected.contains(it.path) }.map { it.file } }
    val allPickedArchives = {
        val list = pickedFiles()
        list.isNotEmpty() && list.all { it.isFile && isArchiveFileName(it.name) }
    }

    if (!granted) {
        PermissionCard(
            onRequest = { requestAccess() },
            onRecheck = {
                granted = hasLocalStorageAccess(ctx)
                accessTick++
            },
        )
        return
    }

    Column(Modifier.fillMaxSize()) {
        HcCard(Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Default.List, null, tint = Muted, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(8.dp))
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it; selected.clear() },
                    modifier = Modifier.weight(1f),
                    placeholder = { Text("在当前目录内搜索文件名…", fontSize = 12.sp) },
                    singleLine = true,
                    shape = RoundedCornerShape(10.dp),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = {
                        focus.clearFocus(force = true)
                        keyboard?.hide()
                    }),
                )
                if (query.isNotEmpty()) {
                    IconButton(onClick = { query = "" }) {
                        Icon(Icons.Default.Close, "清空搜索", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                }
            }
        }

        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            CATEGORIES.forEach { (k, label) ->
                val on = category == k && query.isEmpty()
                Box(
                    Modifier
                        .background(if (on) Accent else Mint, RoundedCornerShape(16.dp))
                        .clickable { category = k; query = ""; selected.clear(); focus.clearFocus(force = true); keyboard?.hide() }
                        .padding(horizontal = 12.dp, vertical = 6.dp),
                ) {
                    Text(label, fontSize = 12.sp, color = if (on) Color.White else Info)
                }
            }
        }

        HcCard(Modifier.fillMaxWidth().weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (
                    category.isEmpty() && query.isEmpty() && !selecting &&
                    localParentDir(cwd) != null
                ) {
                    IconButton(onClick = { localParentDir(cwd)?.let { cwd = it }; selected.clear() }) {
                        Icon(Icons.Default.ArrowBack, "返回上一级", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                }
                Text(
                    when {
                        query.isNotEmpty() -> "搜索：$query（${entries.size} 项）"
                        category.isNotEmpty() -> "分类：${CATEGORIES.firstOrNull { it.first == category }?.second ?: category}（当前目录内）"
                        else -> cwd.absolutePath
                    },
                    fontSize = 12.sp,
                    color = Muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (selecting) {
                    val allSelected = entries.isNotEmpty() && entries.all { selected.contains(it.path) }
                    TextButton(onClick = {
                        if (allSelected) selected.clear()
                        else {
                            selected.clear()
                            selected.addAll(entries.map { it.path })
                        }
                    }) { Text(if (allSelected) "取消全选" else "全选", fontSize = 12.sp, color = Accent) }
                    TextButton(onClick = { selecting = false; selected.clear() }) {
                        Text("取消", fontSize = 12.sp, color = Muted)
                    }
                } else {
                    IconButton(onClick = { vm.refreshLocal() }) {
                        Icon(Icons.Default.Refresh, "刷新", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                    Box {
                        IconButton(onClick = { jumpMenu = true }) {
                            Icon(Icons.Default.Folder, "切换目录", tint = Muted, modifier = Modifier.size(18.dp))
                        }
                        DropdownMenu(expanded = jumpMenu, onDismissRequest = { jumpMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("App 下载目录") },
                                onClick = {
                                    jumpMenu = false
                                    category = ""; query = ""
                                    selected.clear()
                                    cwd = defaultLocalDir(ctx, vm.store.downloadSubdir)
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("存储根目录") },
                                onClick = {
                                    jumpMenu = false
                                    category = ""; query = ""
                                    selected.clear()
                                    cwd = localStorageRoot()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("上一级") },
                                enabled = localParentDir(cwd) != null,
                                onClick = {
                                    jumpMenu = false
                                    selected.clear()
                                    localParentDir(cwd)?.let { cwd = it }
                                },
                            )
                        }
                    }
                    ViewModeButton(Icons.Default.List, "列表视图", !gridMode) { gridMode = false }
                    ViewModeButton(Icons.Default.GridView, "平铺视图", gridMode) { gridMode = true }
                    IconButton(onClick = { selecting = true }) {
                        Icon(Icons.Default.Checklist, "多选", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                }
            }

            if (loading) LinearProgressIndicator(Modifier.fillMaxWidth(), color = Accent, trackColor = Mint)

            if (!loading && err != null) {
                Text(
                    "读取失败：$err",
                    color = Crashed,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(vertical = 16.dp),
                )
            } else if (!loading && entries.isEmpty()) {
                Text(
                    when {
                        query.isNotEmpty() -> "没有匹配的文件或文件夹"
                        category.isNotEmpty() -> "当前目录内没有这类文件"
                        else -> "这个文件夹是空的"
                    },
                    color = Faint,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(vertical = 20.dp),
                )
            }

            val onClickEntry: (LocalEntry) -> Unit = { e ->
                focus.clearFocus(force = true)
                keyboard?.hide()
                if (selecting) {
                    if (selected.contains(e.path)) selected.remove(e.path) else selected.add(e.path)
                } else if (e.isDir) {
                    cwd = e.file
                    query = ""
                    category = ""
                    selected.clear()
                } else {
                    viewing = e
                }
            }

            if (gridMode) {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(minSize = LocalHcWindow.current.gridMin),
                    modifier = Modifier.weight(1f),
                    contentPadding = PaddingValues(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    gridItems(entries, key = { it.path }) { e ->
                        LocalEntryCard(
                            e = e,
                            selecting = selecting,
                            checked = selected.contains(e.path),
                            onClick = { onClickEntry(e) },
                            onCheck = {
                                if (selected.contains(e.path)) selected.remove(e.path) else selected.add(e.path)
                            },
                            onOpen = { onClickEntry(e) },
                            onCompress = { compressReq = listOf(e.file) },
                            onExtract = { extractReq = listOf(e.file) },
                            onCopyPath = { vm.copyText(e.path, "文件路径") },
                            onRename = { renameTarget = e },
                            onDelete = { deleteTarget = e },
                            onEnterSelect = {
                                selecting = true
                                if (!selected.contains(e.path)) selected.add(e.path)
                            },
                            onBatchMenu = { showBatchMenu = true },
                        )
                    }
                }
            } else {
                LazyColumn(Modifier.weight(1f)) {
                    items(entries, key = { it.path }) { e ->
                        LocalEntryRow(
                            e = e,
                            selecting = selecting,
                            checked = selected.contains(e.path),
                            onClick = { onClickEntry(e) },
                            onCheck = {
                                if (selected.contains(e.path)) selected.remove(e.path) else selected.add(e.path)
                            },
                            onCompress = { compressReq = listOf(e.file) },
                            onExtract = { extractReq = listOf(e.file) },
                            onCopyPath = { vm.copyText(e.path, "文件路径") },
                            onRename = { renameTarget = e },
                            onDelete = { deleteTarget = e },
                            onEnterSelect = {
                                selecting = true
                                if (!selected.contains(e.path)) selected.add(e.path)
                            },
                            onBatchMenu = { showBatchMenu = true },
                        )
                    }
                }
            }

            if (selecting && selected.isNotEmpty()) {
                HorizontalDivider(color = DividerC)
                Row(
                    Modifier.fillMaxWidth().padding(top = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "已选 ${selected.size} 项",
                        fontSize = 12.sp,
                        color = Muted,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { compressReq = pickedFiles() }) {
                        Text("压缩", color = Accent)
                    }
                    TextButton(
                        onClick = { extractReq = pickedFiles() },
                        enabled = allPickedArchives(),
                    ) {
                        Text(
                            "解压",
                            color = if (allPickedArchives()) Accent else Faint,
                        )
                    }
                    TextButton(onClick = { if (selected.isNotEmpty()) confirmBatchDelete = true }) {
                        Text("删除", color = Crashed)
                    }
                }
            }

            if (showBatchMenu) {
                val list = pickedFiles()
                DropdownMenu(expanded = showBatchMenu, onDismissRequest = { showBatchMenu = false }) {
                    DropdownMenuItem(
                        text = { Text("压缩所选（${list.size} 项）") },
                        leadingIcon = { Icon(Icons.Default.Archive, null) },
                        enabled = list.isNotEmpty(),
                        onClick = {
                            showBatchMenu = false
                            compressReq = list
                        },
                    )
                    DropdownMenuItem(
                        text = {
                            Text(
                                if (allPickedArchives()) "解压所选（${list.size} 个）"
                                else "解压所选（含非压缩文件，不可用）",
                            )
                        },
                        leadingIcon = { Icon(Icons.Default.Unarchive, null) },
                        enabled = allPickedArchives(),
                        onClick = {
                            showBatchMenu = false
                            extractReq = list
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("复制路径") },
                        leadingIcon = { Icon(Icons.Default.ContentCopy, null) },
                        enabled = list.isNotEmpty(),
                        onClick = {
                            showBatchMenu = false
                            vm.copyText(list.joinToString("\n") { it.absolutePath }, "文件路径")
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("删除所选") },
                        leadingIcon = { Icon(Icons.Default.Delete, null, tint = Crashed) },
                        enabled = list.isNotEmpty(),
                        onClick = {
                            showBatchMenu = false
                            confirmBatchDelete = true
                        },
                    )
                    DropdownMenuItem(
                        text = { Text("取消选择") },
                        onClick = {
                            showBatchMenu = false
                            selecting = false
                            selected.clear()
                        },
                    )
                }
            }
        }
        Spacer(Modifier.height(8.dp))
    }

    viewing?.let { e ->
        LocalViewerDialog(
            vm = vm,
            e = e,
            onExtract = { extractReq = listOf(e.file) },
            onClose = { viewing = null },
        )
    }

    extractReq?.let { files ->
        LocalExtractDialog(vm, files) { extractReq = null }
    }
    compressReq?.let { files ->
        LocalCompressDialog(vm, files) { compressReq = null }
    }

    renameTarget?.let { target ->
        var name by remember(target.path) { mutableStateOf(target.name) }
        AlertDialog(
            onDismissRequest = { renameTarget = null },
            title = { Text("重命名", color = Info) },
            text = { OutlinedTextField(name, { name = it }, singleLine = true, label = { Text("新名称") }) },
            confirmButton = {
                TextButton(onClick = {
                    val n = name.trim()
                    renameTarget = null
                    if (n.isEmpty() || n == target.name) return@TextButton
                    scope.launch {
                        val ok = withContext(Dispatchers.IO) {
                            runCatching { target.file.renameTo(File(target.file.parentFile, n)) }
                                .getOrDefault(false)
                        }
                        if (ok) {
                            vm.notice = "已重命名"
                            selecting = false
                            selected.clear()
                            vm.refreshLocal()
                        } else {
                            vm.error = "重命名失败（可能重名或没有权限）"
                        }
                    }
                }) { Text("确定", color = Accent) }
            },
            dismissButton = { TextButton(onClick = { renameTarget = null }) { Text("取消", color = Muted) } },
        )
    }

    deleteTarget?.let { target ->
        ConfirmDialog(
            title = "删除文件",
            message = "将永久删除「${target.name}」及里面的内容（本地文件不进电脑回收站），无法恢复。",
            onConfirm = {
                deleteTarget = null
                selected.remove(target.path)
                vm.deleteLocalFiles(listOf(target.file))
            },
            onDismiss = { deleteTarget = null },
        )
    }

    if (confirmBatchDelete) {
        val list = pickedFiles()
        ConfirmDialog(
            title = "删除所选文件？",
            message = "将永久删除 ${list.size} 项（本地文件不进电脑回收站），无法恢复。",
            onConfirm = {
                confirmBatchDelete = false
                selected.clear()
                selecting = false
                // 删除走统一「本地任务」进度卡：逐项/逐文件报数，可取消。
                vm.deleteLocalFiles(list)
            },
            onDismiss = { confirmBatchDelete = false },
        )
    }
}

@Composable
private fun PermissionCard(onRequest: () -> Unit, onRecheck: () -> Unit) {
    HcCard(Modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Default.Folder, null, tint = Accent, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
            Text("查看本地文件", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Info)
        }
        Spacer(Modifier.height(8.dp))
        Text(
            if (Build.VERSION.SDK_INT >= 30) {
                "Android 11 起，浏览「下载」和其他目录需要「所有文件访问」权限。应用只在本机读写你点开的文件，不上传、不扫描无关内容。"
            } else {
                "需要存储读取权限才能浏览手机里的文件。"
            },
            fontSize = 12.sp,
            color = Muted,
        )
        Spacer(Modifier.height(12.dp))
        Row {
            Button(
                onClick = onRequest,
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text(if (Build.VERSION.SDK_INT >= 30) "去授予权限" else "授予存储权限") }
            Spacer(Modifier.width(8.dp))
            TextButton(onClick = onRecheck) { Text("已授权，重新检查", color = Accent) }
        }
    }
}

private fun loadLocalEntries(cwd: File, query: String, category: String): List<LocalEntry> {
    if (!cwd.isDirectory) throw java.io.FileNotFoundException("目录不存在：${cwd.absolutePath}")
    if (query.isEmpty() && category.isEmpty()) {
        val list = cwd.listFiles() ?: throw SecurityException("没有读取权限")
        return list
            .filter { !isLocalTempName(it.name) }
            .map { it.toLocalEntry() }
            .sortedWith(
                compareByDescending<LocalEntry> { it.isDir }
                    .thenComparator { a, b -> naturalLocalCompare(a.name, b.name) },
            )
    }
    val out = ArrayList<LocalEntry>()
    var budget = 6000
    val wantRecent = category == "recent"
    fun walk(dir: File, depth: Int) {
        if (depth > 7 || budget <= 0) return
        val list = runCatching { dir.listFiles() }.getOrNull() ?: return
        for (f in list) {
            if (budget <= 0) return
            if (isLocalTempName(f.name)) continue
            budget--
            val e = f.toLocalEntry()
            val hit = when {
                query.isNotEmpty() -> e.name.contains(query, ignoreCase = true) ||
                    e.path.contains(query, ignoreCase = true)
                wantRecent -> !e.isDir
                else -> e.kind == category
            }
            if (hit) out.add(e)
            if (f.isDirectory) walk(f, depth + 1)
        }
    }
    walk(cwd, 0)
    if (wantRecent) {
        out.sortByDescending { it.mtime }
        return out.take(500)
    }
    return out.sortedWith(
        compareByDescending<LocalEntry> { it.isDir }
            .thenComparator { a, b -> naturalLocalCompare(a.name, b.name) },
    )
}

private fun isLocalTempName(name: String): Boolean =
    name.startsWith(".hcextract-") || name.endsWith(".hctmp") || name.endsWith(".hcupload") ||
        name.contains(".hcparts-") ||
        name.endsWith(".hcpart") || name == ".hc_write_test"

// ===================================================================== 本地文件行 / 卡片 / 菜单

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun LocalEntryRow(
    e: LocalEntry,
    selecting: Boolean,
    checked: Boolean,
    onClick: () -> Unit,
    onCheck: () -> Unit,
    onCompress: () -> Unit,
    onExtract: () -> Unit,
    onCopyPath: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
    onEnterSelect: () -> Unit,
    onBatchMenu: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier
                .fillMaxWidth()
                .combinedClickable(
                    onClick = onClick,
                    onLongClick = {
                        if (selecting) {
                            if (!checked) onCheck()
                            onBatchMenu()
                        } else {
                            menu = true
                        }
                    },
                )
                .padding(horizontal = 4.dp, vertical = LocalHcWindow.current.rowVertical),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (selecting) {
                Checkbox(checked = checked, onCheckedChange = { onCheck() })
            } else {
                Box(
                    Modifier.size(30.dp).background(if (e.isDir) Mint else RowBg, RoundedCornerShape(9.dp)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        localKindIcon(e.kind),
                        null,
                        tint = if (e.isDir) AccentDeep else Muted,
                        modifier = Modifier.size(16.dp),
                    )
                }
                Spacer(Modifier.width(10.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(
                    e.name,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    fontSize = 14.sp,
                    color = if (e.isDir) AccentDeep else Info,
                )
                Text(
                    if (e.isDir) "文件夹 · 可压缩" else humanSize(e.size),
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }
        Box(Modifier.align(Alignment.CenterEnd).size(1.dp)) {
            LocalEntryMenu(
                expanded = menu,
                onDismiss = { menu = false },
                e = e,
                onOpen = onClick,
                onCompress = onCompress,
                onExtract = onExtract,
                onCopyPath = onCopyPath,
                onRename = onRename,
                onDelete = onDelete,
                onEnterSelect = onEnterSelect,
            )
        }
    }
    HorizontalDivider(color = DividerC)
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun LocalEntryCard(
    e: LocalEntry,
    selecting: Boolean,
    checked: Boolean,
    onClick: () -> Unit,
    onCheck: () -> Unit,
    onOpen: () -> Unit,
    onCompress: () -> Unit,
    onExtract: () -> Unit,
    onCopyPath: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
    onEnterSelect: () -> Unit,
    onBatchMenu: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Column(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(if (checked) Mint else RowBg)
                .combinedClickable(
                    onClick = onClick,
                    onLongClick = {
                        if (selecting) {
                            if (!checked) onCheck()
                            onBatchMenu()
                        } else {
                            menu = true
                        }
                    },
                )
                .padding(horizontal = 8.dp, vertical = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(Modifier.fillMaxWidth().height(38.dp), contentAlignment = Alignment.Center) {
                Box(
                    Modifier.size(38.dp).background(if (e.isDir) Mint else CardWhite, RoundedCornerShape(10.dp)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        localKindIcon(e.kind),
                        null,
                        tint = if (e.isDir) AccentDeep else Muted,
                        modifier = Modifier.size(20.dp),
                    )
                }
                if (selecting) {
                    Box(
                        Modifier
                            .align(Alignment.TopEnd)
                            .size(17.dp)
                            .background(if (checked) Accent else CardWhite, CircleShape)
                            .border(1.dp, if (checked) Accent else CardStroke, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (checked) {
                            Icon(Icons.Default.Check, null, tint = Color.White, modifier = Modifier.size(11.dp))
                        }
                    }
                }
            }
            Spacer(Modifier.height(6.dp))
            Text(
                e.name,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                fontSize = 12.sp,
                color = if (e.isDir) AccentDeep else Info,
            )
            Text(
                if (e.isDir) "文件夹" else humanSize(e.size),
                fontSize = 10.sp,
                color = Faint,
            )
        }
        Box(Modifier.align(Alignment.TopEnd).size(1.dp)) {
            LocalEntryMenu(
                expanded = menu,
                onDismiss = { menu = false },
                e = e,
                onOpen = onOpen,
                onCompress = onCompress,
                onExtract = onExtract,
                onCopyPath = onCopyPath,
                onRename = onRename,
                onDelete = onDelete,
                onEnterSelect = onEnterSelect,
            )
        }
    }
}

@Composable
private fun LocalEntryMenu(
    expanded: Boolean,
    onDismiss: () -> Unit,
    e: LocalEntry,
    onOpen: () -> Unit,
    onCompress: () -> Unit,
    onExtract: () -> Unit,
    onCopyPath: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
    onEnterSelect: () -> Unit,
) {
    val isArchive = !e.isDir && isArchiveFileName(e.name)
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        DropdownMenuItem(
            text = { Text(if (e.isDir) "打开文件夹" else "打开 / 查看") },
            leadingIcon = { Icon(if (e.isDir) Icons.Default.Folder else Icons.Default.OpenInNew, null) },
            onClick = { onDismiss(); onOpen() },
        )
        DropdownMenuItem(
            text = { Text("压缩…") },
            leadingIcon = { Icon(Icons.Default.Archive, null) },
            onClick = { onDismiss(); onCompress() },
        )
        DropdownMenuItem(
            text = { Text(if (isArchive) "解压…" else "解压…（仅压缩包可用）") },
            leadingIcon = { Icon(Icons.Default.Unarchive, null) },
            enabled = isArchive,
            onClick = {
                if (isArchive) {
                    onDismiss(); onExtract()
                }
            },
        )
        DropdownMenuItem(
            text = { Text("复制路径") },
            leadingIcon = { Icon(Icons.Default.ContentCopy, null) },
            onClick = { onDismiss(); onCopyPath() },
        )
        DropdownMenuItem(
            text = { Text("重命名") },
            leadingIcon = { Icon(Icons.Default.Edit, null) },
            onClick = { onDismiss(); onRename() },
        )
        DropdownMenuItem(
            text = { Text("多选") },
            leadingIcon = { Icon(Icons.Default.Checklist, null) },
            onClick = { onDismiss(); onEnterSelect() },
        )
        DropdownMenuItem(
            text = { Text("删除") },
            leadingIcon = { Icon(Icons.Default.Delete, null, tint = Crashed) },
            onClick = { onDismiss(); onDelete() },
        )
    }
}

// ===================================================================== 保存目录选择 / 解压 / 压缩弹窗

@Composable
private fun DirPickerDialog(start: File, onPick: (File) -> Unit, onDismiss: () -> Unit) {
    var dir by remember(start) { mutableStateOf(if (start.isDirectory) start else start.parentFile ?: start) }
    var dirs by remember { mutableStateOf<List<File>>(emptyList()) }
    var err by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(dir) {
        val res = runCatching {
            withContext(Dispatchers.IO) {
                (dir.listFiles() ?: emptyArray())
                    .filter { it.isDirectory && !isLocalTempName(it.name) }
                    .sortedWith { a, b -> naturalLocalCompare(a.name, b.name) }
            }
        }
        dirs = res.getOrDefault(emptyList())
        err = res.exceptionOrNull()?.let { localReadError(it) }
    }
    Dialog(onDismissRequest = onDismiss) {
        Surface(
            shape = RoundedCornerShape(18.dp),
            color = CardWhite,
            border = BorderStroke(1.dp, CardStroke),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp)) {
                Text("选择保存目录", fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Info)
                Spacer(Modifier.height(6.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(
                        onClick = { localParentDir(dir)?.let { dir = it } },
                        enabled = localParentDir(dir) != null,
                    ) {
                        Icon(Icons.Default.ArrowBack, "上一级", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                    Text(
                        dir.absolutePath,
                        fontSize = 11.sp,
                        color = Muted,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
                if (err != null) {
                    Text(err!!, fontSize = 11.sp, color = Crashed, modifier = Modifier.padding(vertical = 6.dp))
                }
                LazyColumn(Modifier.fillMaxWidth().heightIn(min = 80.dp, max = 330.dp)) {
                    items(dirs, key = { it.absolutePath }) { d ->
                        Row(
                            Modifier.fillMaxWidth()
                                .clickable { dir = d }
                                .padding(vertical = 8.dp, horizontal = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(Icons.Default.Folder, null, tint = AccentDeep, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(8.dp))
                            Text(
                                d.name,
                                fontSize = 13.sp,
                                color = Info,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                    if (dirs.isEmpty() && err == null) {
                        item {
                            Text(
                                "这里没有子文件夹",
                                fontSize = 11.sp,
                                color = Faint,
                                modifier = Modifier.padding(vertical = 10.dp),
                            )
                        }
                    }
                }
                Spacer(Modifier.height(10.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Button(
                        onClick = onDismiss,
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
                        modifier = Modifier.weight(1f),
                    ) { Text("取消") }
                    Button(
                        onClick = { onPick(dir) },
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Accent),
                        modifier = Modifier.weight(1f),
                    ) { Text("选择此目录") }
                }
            }
        }
    }
}

@Composable
private fun LocalExtractDialog(vm: AppVm, archives: List<File>, onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    var destText by remember {
        mutableStateOf((archives.firstOrNull()?.parentFile ?: defaultLocalDir(ctx, vm.store.downloadSubdir)).absolutePath)
    }
    var makeFolder by remember { mutableStateOf(true) }
    var picker by remember { mutableStateOf(false) }
    var err by remember { mutableStateOf<String?>(null) }
    val allArchive = archives.isNotEmpty() && archives.all { isArchiveFileName(it.name) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("解压到…", color = Info) },
        text = {
            Column(Modifier.fillMaxWidth().imePadding().heightIn(max = 430.dp).verticalScroll(rememberScrollState())) {
                Text(
                    if (archives.size == 1) "压缩包：${archives[0].name}" else "已选 ${archives.size} 个压缩包",
                    fontSize = 12.sp,
                    color = Info,
                )
                if (archives.size > 1) {
                    Text(
                        archives.joinToString("、") { it.name }.take(180),
                        fontSize = 10.sp,
                        color = Faint,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Spacer(Modifier.height(10.dp))
                OutlinedTextField(
                    value = destText,
                    onValueChange = { destText = it; err = null },
                    label = { Text("保存目录", fontSize = 12.sp) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(10.dp),
                )
                Spacer(Modifier.height(6.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { picker = true }) { Text("浏览…", color = Accent) }
                    Spacer(Modifier.weight(1f))
                    Text("默认：压缩包所在目录", fontSize = 10.sp, color = Faint)
                }
                if (archives.size > 1) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = makeFolder, onCheckedChange = { makeFolder = it })
                        Text("每个压缩包解到同名子文件夹（避免同名覆盖）", fontSize = 11.sp, color = Muted)
                    }
                } else {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = makeFolder, onCheckedChange = { makeFolder = it })
                        Text("解到「包名」同名子文件夹（取消则直接解到保存目录）", fontSize = 11.sp, color = Muted)
                    }
                }
                if (!allArchive) {
                    Text("选中的项目里包含非压缩文件，不能解压。", fontSize = 11.sp, color = Crashed)
                }
                err?.let { Text(it, fontSize = 11.sp, color = Crashed) }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                val dir = File(destText.trim())
                if (destText.isBlank()) {
                    err = "请填写保存目录"
                    return@TextButton
                }
                if (!dir.exists() && !runCatching { dir.mkdirs() }.getOrDefault(false)) {
                    err = "目录不存在且创建失败：${dir.absolutePath}"
                    return@TextButton
                }
                if (!dir.isDirectory) {
                    err = "保存位置不是目录"
                    return@TextButton
                }
                vm.extractLocalArchives(archives, dir, makeFolder)
                onDismiss()
            }, enabled = allArchive) { Text("开始解压", color = Accent) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消", color = Muted) } },
    )

    if (picker) {
        DirPickerDialog(
            start = File(destText.trim()).takeIf { it.isDirectory }
                ?: archives.firstOrNull()?.parentFile
                ?: defaultLocalDir(ctx, vm.store.downloadSubdir),
            onPick = { destText = it.absolutePath; picker = false; err = null },
            onDismiss = { picker = false },
        )
    }
}

@Composable
private fun LocalCompressDialog(vm: AppVm, sources: List<File>, onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val stamp = remember { SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date()) }
    var dirText by remember {
        mutableStateOf((sources.firstOrNull()?.parentFile ?: defaultLocalDir(ctx, vm.store.downloadSubdir)).absolutePath)
    }
    var nameText by remember {
        mutableStateOf(defaultZipName(sources, stamp))
    }
    var picker by remember { mutableStateOf(false) }
    var err by remember { mutableStateOf<String?>(null) }
    val target = File(dirText.trim(), nameText.trim().let { if (it.endsWith(".zip", true)) it else "$it.zip" })
    val exists = dirText.isNotBlank() && nameText.isNotBlank() && target.exists()

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("压缩为 zip", color = Info) },
        text = {
            Column(Modifier.fillMaxWidth().imePadding().heightIn(max = 430.dp).verticalScroll(rememberScrollState())) {
                Text(
                    if (sources.size == 1) "压缩：${sources[0].name}" else "已选 ${sources.size} 项",
                    fontSize = 12.sp,
                    color = Info,
                )
                if (sources.size > 1) {
                    Text(
                        sources.joinToString("、") { it.name }.take(180),
                        fontSize = 10.sp,
                        color = Faint,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Text("文件夹会保留目录结构一起打包", fontSize = 10.sp, color = Faint)
                if (sources.isNotEmpty() && sources.all { it.isFile && isAlreadyCompressed(it.name) }) {
                    // 用户常见疑问：「压完大小怎么没变？」——视频/图片/zip 本来就是压缩格式。
                    Text(
                        "这些文件已经是压缩格式（视频 / 图片 / 压缩包等），再压体积也几乎不变；已自动跳过压缩以节省时间。",
                        fontSize = 10.sp,
                        color = WarnColor,
                    )
                }
                Spacer(Modifier.height(10.dp))
                OutlinedTextField(
                    value = dirText,
                    onValueChange = { dirText = it; err = null },
                    label = { Text("保存目录", fontSize = 12.sp) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(10.dp),
                )
                Spacer(Modifier.height(6.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    OutlinedTextField(
                        value = nameText,
                        onValueChange = { nameText = it; err = null },
                        label = { Text("文件名", fontSize = 12.sp) },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                        shape = RoundedCornerShape(10.dp),
                    )
                    Spacer(Modifier.width(6.dp))
                    TextButton(onClick = { picker = true }) { Text("浏览…", color = Accent) }
                }
                Spacer(Modifier.height(4.dp))
                Text(
                    "保存为：${target.absolutePath}",
                    fontSize = 10.sp,
                    color = Faint,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (exists) {
                    Text("同名文件已存在，请换个文件名或目录。", fontSize = 11.sp, color = Crashed)
                }
                err?.let { Text(it, fontSize = 11.sp, color = Crashed) }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    if (dirText.isBlank() || nameText.isBlank()) {
                        err = "目录和文件名都不能为空"
                        return@TextButton
                    }
                    if (nameText.contains('/') || nameText.contains('\\') || nameText.trim() == "..") {
                        err = "文件名不能包含斜杠"
                        return@TextButton
                    }
                    if (target.exists()) {
                        err = "同名文件已存在，请改名"
                        return@TextButton
                    }
                    val dir = File(dirText.trim())
                    if (!dir.exists() && !runCatching { dir.mkdirs() }.getOrDefault(false)) {
                        err = "目录创建失败"
                        return@TextButton
                    }
                    vm.compressLocal(sources, target)
                    onDismiss()
                },
                enabled = !exists && dirText.isNotBlank() && nameText.isNotBlank(),
            ) { Text("开始压缩", color = Accent) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消", color = Muted) } },
    )

    if (picker) {
        DirPickerDialog(
            start = File(dirText.trim()).takeIf { it.isDirectory }
                ?: sources.firstOrNull()?.parentFile
                ?: defaultLocalDir(ctx, vm.store.downloadSubdir),
            onPick = { dirText = it.absolutePath; picker = false; err = null },
            onDismiss = { picker = false },
        )
    }
}

private fun defaultZipName(sources: List<File>, stamp: String): String {
    if (sources.size == 1) {
        val f = sources[0]
        if (f.isDirectory) return "${f.name}_$stamp.zip"
        val stem = f.name.substringBeforeLast('.', f.name)
        return if (f.extension.equals("zip", true)) "${stem}_重打包.zip" else "$stem.zip"
    }
    return "压缩包_$stamp.zip"
}

// ===================================================================== 本地文件查看

@Composable
fun LocalViewerDialog(vm: AppVm, e: LocalEntry, onExtract: () -> Unit = {}, onClose: () -> Unit) {
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    var textDirty by remember(e.path) { mutableStateOf(false) }
    var confirmClose by remember { mutableStateOf(false) }
    val requestClose = {
        if (textDirty) confirmClose = true else onClose()
    }
    Dialog(
        onDismissRequest = requestClose,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Surface(
            Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing),
            color = BgTop,
        ) {
            Column(Modifier.fillMaxSize()) {
                Row(
                    Modifier.fillMaxWidth().background(CardWhite).padding(horizontal = 4.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = requestClose) { Icon(Icons.Default.Close, "关闭", tint = Info) }
                    Box(
                        Modifier.size(32.dp).background(Mint, RoundedCornerShape(10.dp)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(localKindIcon(e.kind), null, tint = AccentDeep, modifier = Modifier.size(17.dp))
                    }
                    Spacer(Modifier.width(10.dp))
                    Column(Modifier.weight(1f)) {
                        Text(e.name, fontSize = 14.sp, color = Info, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            "${localKindLabel(e.kind)} · ${if (e.isDir) "文件夹" else humanSize(e.size)}",
                            fontSize = 10.sp,
                            color = Faint,
                        )
                    }
                    Box {
                        IconButton(onClick = { menu = true }) {
                            Icon(Icons.Default.MoreVert, "更多", tint = Muted)
                        }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text("用其他应用打开") },
                                leadingIcon = { Icon(Icons.Default.OpenInNew, null) },
                                onClick = {
                                    menu = false
                                    if (!openLocalFile(ctx, e.file)) vm.error = "没有应用能打开这个文件"
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("复制路径") },
                                leadingIcon = { Icon(Icons.Default.ContentCopy, null) },
                                onClick = { menu = false; vm.copyText(e.path, "文件路径") },
                            )
                            if (e.kind == "archive") {
                                DropdownMenuItem(
                                    text = { Text("解压到…") },
                                    leadingIcon = { Icon(Icons.Default.Unarchive, null) },
                                    onClick = { menu = false; onExtract(); onClose() },
                                )
                            }
                        }
                    }
                }
                HorizontalDivider(color = DividerC)
                Box(Modifier.fillMaxSize()) {
                    when {
                        e.isDir -> SimpleMessage("文件夹请返回列表打开")
                        e.kind == "image" -> LocalImageViewer(e.file)
                        e.kind == "video" || e.kind == "audio" -> LocalMediaViewer(e)
                        e.kind == "archive" -> LocalSystemOpenCard(e) {
                            "压缩包可以直接用系统应用打开；解压请回到文件列表长按这个文件。"
                        }
                        localLooksLikeText(e.file) -> {
                            val doc = localTextDoc(ctx, vm, e.file)
                            TextEditor(vm, doc) { textDirty = it }
                        }
                        else -> LocalSystemOpenCard(e) {
                            "这个格式不能内置预览，可以交给系统应用打开。"
                        }
                    }
                }
            }
        }
    }

    if (confirmClose) {
        AlertDialog(
            onDismissRequest = { confirmClose = false },
            title = { Text("还没保存", color = Info) },
            text = { Text("编辑器里还有未保存的修改，直接关闭会丢失。") },
            confirmButton = {
                TextButton(onClick = {
                    confirmClose = false
                    textDirty = false
                    onClose()
                }) { Text("放弃修改", color = Crashed) }
            },
            dismissButton = {
                TextButton(onClick = { confirmClose = false }) { Text("继续编辑", color = Accent) }
            },
        )
    }
}

@Composable
private fun LocalSystemOpenCard(e: LocalEntry, hint: () -> String) {
    val ctx = LocalContext.current
    var failed by remember(e.path) { mutableStateOf(false) }
    BookPage {
        Icon(
            localKindIcon(e.kind),
            null,
            tint = AccentDeep,
            modifier = Modifier.size(38.dp),
        )
        Spacer(Modifier.height(10.dp))
        Text(e.name, fontSize = 14.sp, color = Info, textAlign = TextAlign.Center)
        Spacer(Modifier.height(4.dp))
        Text(hint(), fontSize = 11.sp, color = Muted, textAlign = TextAlign.Center)
        Spacer(Modifier.height(12.dp))
        Button(
            onClick = { failed = !openLocalFile(ctx, e.file) },
            shape = RoundedCornerShape(10.dp),
            colors = ButtonDefaults.buttonColors(containerColor = Accent),
        ) { Text("用其他应用打开") }
        if (failed) {
            Spacer(Modifier.height(8.dp))
            Text("没有应用能打开这个文件，或文件没有权限。", fontSize = 11.sp, color = Crashed)
        }
    }
}

@Composable
private fun BookPage(content: @Composable () -> Unit) {
    Box(Modifier.fillMaxSize().padding(20.dp), contentAlignment = Alignment.Center) {
        HcCard(Modifier.fillMaxWidth()) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) {
                content()
            }
        }
    }
}

@Composable
fun LocalImageViewer(file: File) {
    var bmp by remember { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var err by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(true) }
    var scale by remember { mutableStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var box by remember { mutableStateOf(IntSize.Zero) }
    var dims by remember { mutableStateOf(0 to 0) }

    LaunchedEffect(file) {
        val b = withContext(Dispatchers.IO) { decodeImage(file) }
        if (b != null) {
            dims = b.width to b.height
            bmp = b.asImageBitmap()
        } else {
            err = "图片解码失败（可能是不支持的格式）"
        }
        loading = false
    }

    val transform = rememberTransformableState { zoom, pan, _ ->
        val next = (scale * zoom).coerceIn(1f, 8f)
        val maxX = box.width * (next - 1f) / 2f
        val maxY = box.height * (next - 1f) / 2f
        scale = next
        offset = if (next <= 1.01f) {
            Offset.Zero
        } else {
            Offset(
                (offset.x + pan.x).coerceIn(-maxX, maxX),
                (offset.y + pan.y).coerceIn(-maxY, maxY),
            )
        }
    }

    Box(Modifier.fillMaxSize().onSizeChanged { box = it }.clipToBounds()) {
        bmp?.let { img ->
            Box(
                Modifier.fillMaxSize()
                    .pointerInput(Unit) {
                        detectTapGestures(
                            onDoubleTap = {
                                if (scale > 1.05f) {
                                    scale = 1f
                                    offset = Offset.Zero
                                } else {
                                    scale = 2.5f
                                }
                            },
                        )
                    }
                    .transformable(transform)
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        translationX = offset.x
                        translationY = offset.y
                    },
                contentAlignment = Alignment.Center,
            ) {
                Image(img, contentDescription = file.name, modifier = Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
            }
        }
        if (loading) {
            Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally) {
                CircularProgressIndicator(color = Accent)
                Spacer(Modifier.height(8.dp))
                Text("正在加载…", fontSize = 12.sp, color = Muted)
            }
        }
        err?.let {
            Text(it, color = Crashed, fontSize = 12.sp, modifier = Modifier.align(Alignment.Center).padding(20.dp))
        }
        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 8.dp)
                .background(Color(0xE6FFFFFF), RoundedCornerShape(14.dp))
                .padding(horizontal = 12.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                if (dims.first > 0) "${dims.first} × ${dims.second} · ${humanSize(file.length())}"
                else humanSize(file.length()),
                fontSize = 10.sp,
                color = Muted,
            )
            Spacer(Modifier.weight(1f))
            if (scale > 1.01f) {
                TextButton(onClick = { scale = 1f; offset = Offset.Zero }) {
                    Text("复位", fontSize = 10.sp, color = Accent)
                }
            } else {
                Text("双指缩放 · 双击放大", fontSize = 10.sp, color = Faint)
            }
        }
    }
}

@androidx.annotation.OptIn(markerClass = [UnstableApi::class])
@Composable
fun LocalMediaViewer(e: LocalEntry) {
    val app = LocalContext.current.applicationContext
    val isVideo = e.kind == "video"
    var playing by remember { mutableStateOf(false) }
    var posMs by remember { mutableStateOf(0L) }
    var durMs by remember { mutableStateOf(0L) }
    var muted by remember { mutableStateOf(false) }
    var err by remember { mutableStateOf<String?>(null) }

    val player = remember(e.path) {
        ExoPlayer.Builder(app).build().apply {
            setMediaItem(MediaItem.fromUri(Uri.fromFile(e.file)))
            prepare()
            playWhenReady = true
        }
    }
    DisposableEffect(e.path) { onDispose { player.release() } }
    DisposableEffect(player) {
        val listener = object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                playing = isPlaying
            }

            override fun onPlaybackStateChanged(playbackState: Int) {
                if (playbackState == Player.STATE_READY) {
                    val d = player.duration
                    if (d > 0) durMs = d
                }
            }

            override fun onPlayerError(error: PlaybackException) {
                err = error.message ?: "无法播放这个文件"
            }
        }
        player.addListener(listener)
        onDispose { player.removeListener(listener) }
    }
    LaunchedEffect(player) {
        while (true) {
            posMs = player.currentPosition.coerceAtLeast(0L)
            if (durMs <= 0) {
                val d = player.duration
                if (d > 0) durMs = d
            }
            delay(250)
        }
    }

    val seekTo: (Long) -> Unit = { target ->
        player.seekTo(target.coerceIn(0L, if (durMs > 0) durMs else Long.MAX_VALUE))
    }
    val toggle: () -> Unit = {
        if (playing) player.pause() else {
            if (player.playbackState == Player.STATE_ENDED) player.seekTo(0)
            player.play()
        }
    }

    if (isVideo) {
        Box(Modifier.fillMaxSize().background(Color(0xFF0D1410))) {
            AndroidView(
                factory = { c ->
                    PlayerView(c).apply {
                        this.player = player
                        useController = false
                        setShowNextButton(false)
                        setShowPreviousButton(false)
                        resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
                        setShutterBackgroundColor(0)
                        keepScreenOn = true
                    }
                },
                modifier = Modifier.fillMaxSize(),
            )
            if (err != null) {
                Text(err!!, color = Color.White, fontSize = 12.sp, modifier = Modifier.align(Alignment.Center).padding(20.dp))
            }
            Box(
                Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                    .background(Color(0xB3000000))
                    .padding(horizontal = 14.dp, vertical = 10.dp),
            ) {
                PlayerControls(
                    playing = playing,
                    posMs = posMs,
                    durMs = durMs,
                    muted = muted,
                    dark = true,
                    enabled = err == null,
                    onToggle = toggle,
                    onSeek = seekTo,
                    onSkip = { delta -> seekTo(player.currentPosition + delta) },
                    onMute = { muted = !muted; player.volume = if (muted) 0f else 1f },
                )
            }
        }
    } else {
        Box(Modifier.fillMaxSize().padding(16.dp), contentAlignment = Alignment.Center) {
            HcCard(Modifier.fillMaxWidth()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        Modifier.size(58.dp).background(Mint, RoundedCornerShape(18.dp)),
                        contentAlignment = Alignment.Center,
                    ) { Icon(Icons.Default.Audiotrack, null, tint = AccentDeep, modifier = Modifier.size(30.dp)) }
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) {
                        Text(e.name, fontSize = 15.sp, color = Info, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text("音频 · ${humanSize(e.size)}", fontSize = 11.sp, color = Muted)
                    }
                }
                Spacer(Modifier.height(16.dp))
                PlayerControls(
                    playing = playing,
                    posMs = posMs,
                    durMs = durMs,
                    muted = muted,
                    dark = false,
                    enabled = err == null,
                    onToggle = toggle,
                    onSeek = seekTo,
                    onSkip = { delta -> seekTo(player.currentPosition + delta) },
                    onMute = { muted = !muted; player.volume = if (muted) 0f else 1f },
                )
                if (err != null) {
                    Spacer(Modifier.height(8.dp))
                    Text("播放失败：$err", fontSize = 11.sp, color = Crashed)
                }
            }
        }
    }
}

// ===================================================================== 文本编辑器（共享 / 本地共用）

internal data class TextPayload(
    val content: String,
    val etag: String? = null,
    val truncated: Boolean = false,
    val encoding: String = "utf-8",
)

internal class EditConflictException : Exception("文件已被修改")

internal class TextDoc(
    val title: String,
    val subtitle: String,
    val markdown: Boolean,
    val json: Boolean,
    val load: suspend () -> TextPayload,
    val save: suspend (String, String?) -> TextPayload,
    val openExternal: (() -> Unit)? = null,
)

@Composable
internal fun serverTextDoc(vm: AppVm, e: Entry): TextDoc = remember(e.path) {
    TextDoc(
        title = e.name,
        subtitle = "共享文件夹 · ${e.path}",
        markdown = e.name.endsWith(".md", true) || e.name.endsWith(".markdown", true),
        json = e.name.endsWith(".json", true) || e.name.endsWith(".jsonc", true) ||
            e.name.endsWith(".json5", true),
        load = {
            val t = vm.api.readText(e.path)
            TextPayload(t.content, t.etag, t.truncated, t.encoding)
        },
        save = { text, etag ->
            val st = vm.api.writeText(e.path, text, etag)
            TextPayload(text, st.etag)
        },
    )
}

@Composable
internal fun localTextDoc(ctx: Context, vm: AppVm, file: File): TextDoc = remember(file) {
    TextDoc(
        title = file.name,
        subtitle = "本地文件 · ${file.absolutePath}",
        markdown = file.name.endsWith(".md", true) || file.name.endsWith(".markdown", true),
        json = file.name.endsWith(".json", true) || file.name.endsWith(".jsonc", true) ||
            file.name.endsWith(".json5", true),
        load = { withContext(Dispatchers.IO) { readLocalText(file) } },
        save = { text, etag ->
            val payload = withContext(Dispatchers.IO) { writeLocalText(file, text, etag) }
            vm.refreshLocal()
            payload
        },
        openExternal = { if (!openLocalFile(ctx, file)) vm.error = "没有应用能打开这个文件" },
    )
}

private const val LOCAL_TEXT_MAX = 1L * 1024 * 1024
private val WarnColor = Color(0xFFE2B038)

internal fun readLocalText(file: File): TextPayload {
    if (!file.isFile) throw java.io.FileNotFoundException("文件不存在：${file.absolutePath}")
    if (!file.canRead()) throw SecurityException("没有读取权限")
    val size = file.length()
    val truncated = size > LOCAL_TEXT_MAX
    val len = minOf(size, LOCAL_TEXT_MAX).toInt()
    val bytes = ByteArray(len)
    file.inputStream().use { ins -> readFully(ins, bytes) }
    var offset = 0
    var charsetName = "utf-8"
    if (len >= 3 && bytes[0] == 0xEF.toByte() && bytes[1] == 0xBB.toByte() && bytes[2] == 0xBF.toByte()) {
        offset = 3
    } else if (len >= 2 && bytes[0] == 0xFF.toByte() && bytes[1] == 0xFE.toByte()) {
        offset = 2
        charsetName = "utf-16le"
    } else if (len >= 2 && bytes[0] == 0xFE.toByte() && bytes[1] == 0xFF.toByte()) {
        offset = 2
        charsetName = "utf-16be"
    }
    val body = bytes.copyOfRange(offset, len)
    val text = if (charsetName == "utf-8") {
        if (truncated) {
            String(body, Charsets.UTF_8)
        } else {
            runCatching { decodeStrict(body, Charsets.UTF_8) }.getOrElse {
                charsetName = "gb18030"
                runCatching { String(body, Charset.forName("GB18030")) }
                    .getOrElse { String(body, Charsets.UTF_8) }
            }
        }
    } else {
        runCatching { String(body, Charset.forName(charsetName)) }.getOrElse { String(body, Charsets.UTF_8) }
    }
    return TextPayload(text, localEtag(file), truncated, charsetName)
}

private fun readFully(ins: InputStream, out: ByteArray) {
    var off = 0
    while (off < out.size) {
        val n = ins.read(out, off, out.size - off)
        if (n <= 0) break
        off += n
    }
}

private fun decodeStrict(bytes: ByteArray, charset: Charset): String {
    val decoder = charset.newDecoder()
        .onMalformedInput(CodingErrorAction.REPORT)
        .onUnmappableCharacter(CodingErrorAction.REPORT)
    return decoder.decode(ByteBuffer.wrap(bytes)).toString()
}

private fun localEtag(file: File): String = "${file.length()}-${file.lastModified()}"

internal fun writeLocalText(file: File, text: String, etag: String?): TextPayload {
    if (!file.exists()) {
        if (etag != null) throw EditConflictException()
        throw java.io.FileNotFoundException("文件不存在：${file.absolutePath}")
    }
    if (!file.canWrite()) throw java.io.IOException("文件是只读的")
    if (etag != null && localEtag(file) != etag) {
        throw EditConflictException()
    }
    val dir = file.parentFile ?: throw java.io.IOException("没有上级目录")
    if (!dir.exists() && !dir.mkdirs()) throw java.io.IOException("目录创建失败")
    val tmp = File(dir, ".${file.name}.hctmp")
    try {
        FileOutputStream(tmp).use { out -> out.write(text.toByteArray(Charsets.UTF_8)) }
        if (file.exists() && !file.delete()) throw java.io.IOException("旧文件无法替换")
        if (!tmp.renameTo(file)) {
            // 某些文件系统不允许直接 rename 覆盖时，退回复制
            tmp.copyTo(file, overwrite = true)
            tmp.delete()
        }
    } finally {
        runCatching { if (tmp.exists()) tmp.delete() }
    }
    return TextPayload(text, localEtag(file), false, "utf-8")
}

@Composable
internal fun TextEditor(vm: AppVm, doc: TextDoc, onDirtyChange: (Boolean) -> Unit = {}) {
    var text by remember(doc) { mutableStateOf("") }
    var etag by remember(doc) { mutableStateOf<String?>(null) }
    var encoding by remember(doc) { mutableStateOf("utf-8") }
    var loading by remember(doc) { mutableStateOf(true) }
    var dirty by remember(doc) { mutableStateOf(false) }
    var truncated by remember(doc) { mutableStateOf(false) }
    var conflict by remember(doc) { mutableStateOf(false) }
    var preview by remember(doc) { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var loadError by remember(doc) { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    fun reload() {
        scope.launch {
            loading = true
            loadError = null
            runCatching { doc.load() }
                .onSuccess {
                    text = it.content
                    etag = it.etag
                    encoding = it.encoding
                    truncated = it.truncated
                    dirty = false
                }
                .onFailure { loadError = it.message ?: "读取失败" }
            loading = false
        }
    }

    LaunchedEffect(doc) { reload() }
    LaunchedEffect(dirty) { onDirtyChange(dirty) }

    fun save(force: Boolean) {
        scope.launch {
            try {
                val p = doc.save(text, if (force) null else etag)
                etag = p.etag
                encoding = p.encoding
                dirty = false
                truncated = p.truncated
                vm.notice = "已保存：${doc.title}"
            } catch (e: ApiException) {
                if (e.code == 409) conflict = true else vm.error = "保存失败：${e.message}"
            } catch (e: EditConflictException) {
                conflict = true
            } catch (e: Exception) {
                vm.error = "保存失败：${e.message ?: e.javaClass.simpleName}"
            }
        }
    }

    Column(Modifier.fillMaxSize().imePadding()) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                when {
                    loadError != null -> "读取失败"
                    truncated -> "文件过大，只读预览"
                    dirty -> "已修改"
                    else -> "未修改"
                },
                fontSize = 11.sp,
                color = if (dirty && !truncated) Accent else Muted,
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (encoding != "utf-8") {
                Text(encoding.uppercase(Locale.US), fontSize = 9.sp, color = Faint)
                Spacer(Modifier.width(6.dp))
            }
            if (doc.json && !preview) {
                TextButton(onClick = {
                    val pretty = prettyJson(text)
                    if (pretty == null) vm.error = "JSON 格式不合法，无法格式化"
                    else {
                        text = pretty
                        dirty = true
                    }
                }) { Text("格式化", fontSize = 11.sp, color = Accent) }
            }
            if (doc.markdown) {
                TextButton(onClick = { preview = !preview }) {
                    Text(if (preview) "编辑" else "预览", fontSize = 11.sp, color = Accent)
                }
            }
            Box {
                IconButton(onClick = { menu = true }) {
                    Icon(Icons.Default.MoreVert, "更多", tint = Muted, modifier = Modifier.size(18.dp))
                }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text("复制全文") },
                        leadingIcon = { Icon(Icons.Default.ContentCopy, null) },
                        onClick = { menu = false; vm.copyText(text, "全文") },
                    )
                    DropdownMenuItem(
                        text = { Text("重新加载") },
                        leadingIcon = { Icon(Icons.Default.Refresh, null) },
                        onClick = { menu = false; reload() },
                    )
                    doc.openExternal?.let { open ->
                        DropdownMenuItem(
                            text = { Text("用其他应用打开") },
                            leadingIcon = { Icon(Icons.Default.OpenInNew, null) },
                            onClick = { menu = false; open() },
                        )
                    }
                }
            }
            Button(
                onClick = { save(false) },
                enabled = dirty && !loading && !truncated && loadError == null,
                shape = RoundedCornerShape(9.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("保存") }
        }
        HorizontalDivider(color = DividerC)
        if (loading) LinearProgressIndicator(Modifier.fillMaxWidth(), color = Accent, trackColor = Mint)
        if (truncated) {
            Text(
                "超过 1 MB 的部分没有加载，只读预览；请用其他应用编辑。",
                fontSize = 10.sp,
                color = WarnColor,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
            )
        }
        if (loadError != null) {
            Column(Modifier.fillMaxSize().padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text("读取失败", fontSize = 14.sp, color = Crashed)
                Text(loadError!!, fontSize = 11.sp, color = Muted, textAlign = TextAlign.Center)
                Spacer(Modifier.height(10.dp))
                Button(onClick = { reload() }, colors = ButtonDefaults.buttonColors(containerColor = Accent)) {
                    Text("重试")
                }
            }
            return@Column
        }
        if (preview) {
            MarkdownPreview(text, Modifier.weight(1f).fillMaxWidth())
        } else {
            OutlinedTextField(
                value = text,
                onValueChange = { if (!truncated) { text = it; dirty = true } },
                readOnly = truncated,
                modifier = Modifier.fillMaxWidth().weight(1f).padding(8.dp),
                textStyle = MaterialTheme.typography.bodySmall.copy(
                    fontFamily = FontFamily.Monospace,
                    fontSize = 13.sp,
                ),
                shape = RoundedCornerShape(10.dp),
            )
        }
    }

    if (conflict) {
        AlertDialog(
            onDismissRequest = { conflict = false },
            title = { Text("文件已被修改", color = Info) },
            text = { Text("这份文件在编辑期间被别处改过了。覆盖它，还是重新加载？") },
            confirmButton = {
                TextButton(onClick = { conflict = false; save(true) }) {
                    Text("覆盖", color = Crashed)
                }
            },
            dismissButton = {
                TextButton(onClick = { conflict = false; reload() }) {
                    Text("重新加载", color = Accent)
                }
            },
        )
    }
}

private fun prettyJson(raw: String): String? = runCatching {
    val t = raw.trim()
    when {
        t.startsWith("[") -> org.json.JSONArray(t).toString(2)
        t.startsWith("{") -> org.json.JSONObject(t).toString(2)
        else -> null
    }
}.getOrNull()

private data class MdBlock(val level: Int, val bullet: Boolean, val code: Boolean, val text: String)

private fun parseMarkdown(raw: String): List<MdBlock> {
    val out = ArrayList<MdBlock>()
    var inCode = false
    val code = StringBuilder()
    for (line in raw.lineSequence()) {
        if (out.size > 3000) break
        val trimmed = line.trimStart()
        if (trimmed.startsWith("```")) {
            if (inCode) {
                out.add(MdBlock(0, false, true, code.toString().trimEnd('\n')))
                code.clear()
            }
            inCode = !inCode
            continue
        }
        if (inCode) {
            code.append(line).append('\n')
            continue
        }
        when {
            line.isBlank() -> out.add(MdBlock(0, false, false, ""))
            trimmed.startsWith("######") -> out.add(MdBlock(6, false, false, trimmed.removePrefix("######").trim()))
            trimmed.startsWith("#####") -> out.add(MdBlock(5, false, false, trimmed.removePrefix("#####").trim()))
            trimmed.startsWith("####") -> out.add(MdBlock(4, false, false, trimmed.removePrefix("####").trim()))
            trimmed.startsWith("###") -> out.add(MdBlock(3, false, false, trimmed.removePrefix("###").trim()))
            trimmed.startsWith("##") -> out.add(MdBlock(2, false, false, trimmed.removePrefix("##").trim()))
            trimmed.startsWith("#") -> out.add(MdBlock(1, false, false, trimmed.removePrefix("#").trim()))
            trimmed.startsWith("- ") || trimmed.startsWith("* ") || trimmed.startsWith("+ ") ->
                out.add(MdBlock(0, true, false, trimmed.substring(2).trim()))
            trimmed.matches(Regex("^\\d+\\.\\s+.*")) ->
                out.add(MdBlock(0, true, false, trimmed.substringAfter(' ').trim()))
            else -> out.add(MdBlock(0, false, false, line))
        }
    }
    if (inCode && code.isNotEmpty()) out.add(MdBlock(0, false, true, code.toString()))
    return out
}

@Composable
private fun MarkdownPreview(text: String, modifier: Modifier = Modifier) {
    val blocks = remember(text) { parseMarkdown(text) }
    LazyColumn(modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
        items(blocks.size) { idx ->
            val b = blocks[idx]
            when {
                b.text.isEmpty() -> Spacer(Modifier.height(7.dp))
                b.code -> Box(
                    Modifier.fillMaxWidth().padding(vertical = 4.dp)
                        .background(RowBg, RoundedCornerShape(8.dp))
                        .padding(10.dp),
                ) {
                    Text(
                        b.text,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        color = Info,
                    )
                }
                b.level > 0 -> Text(
                    inlineMarkdown(b.text),
                    fontSize = when (b.level) {
                        1 -> 22.sp
                        2 -> 19.sp
                        3 -> 17.sp
                        else -> 15.sp
                    },
                    fontWeight = FontWeight.Bold,
                    color = AccentDeep,
                    modifier = Modifier.padding(top = if (b.level <= 2) 8.dp else 4.dp, bottom = 2.dp),
                )
                b.bullet -> Row(Modifier.padding(vertical = 2.dp)) {
                    Text("•", color = Accent, fontSize = 13.sp)
                    Spacer(Modifier.width(6.dp))
                    Text(inlineMarkdown(b.text), fontSize = 13.sp, color = Info)
                }
                else -> Text(
                    inlineMarkdown(b.text),
                    fontSize = 13.sp,
                    color = Info,
                    modifier = Modifier.padding(vertical = 1.dp),
                )
            }
        }
    }
}

private fun inlineMarkdown(raw: String): AnnotatedString {
    val pattern = Regex("(\\*\\*[^*]+\\*\\*|`[^`]+`|\\*[^*]+\\*)")
    return buildAnnotatedString {
        var last = 0
        for (m in pattern.findAll(raw)) {
            if (m.range.first > last) append(raw.substring(last, m.range.first))
            val token = m.value
            when {
                token.startsWith("**") -> withStyle(SpanStyle(fontWeight = FontWeight.Bold)) {
                    append(token.substring(2, token.length - 2))
                }
                token.startsWith("`") -> withStyle(
                    SpanStyle(fontFamily = FontFamily.Monospace, color = AccentDeep),
                ) { append(token.substring(1, token.length - 1)) }
                else -> withStyle(SpanStyle(fontStyle = androidx.compose.ui.text.font.FontStyle.Italic)) {
                    append(token.substring(1, token.length - 1))
                }
            }
            last = m.range.last + 1
        }
        if (last < raw.length) append(raw.substring(last))
    }
}