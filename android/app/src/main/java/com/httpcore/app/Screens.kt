package com.httpcore.app
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.RectF
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.graphics.SurfaceTexture
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.WindowManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items as gridItems
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowBack
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Audiotrack
import androidx.compose.material.icons.filled.Chat
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Dialpad
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Forward10
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.InsertDriveFile
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.List
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material.icons.filled.PhotoCamera
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Replay10
import androidx.compose.material.icons.filled.Send
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Sort
import androidx.compose.material.icons.filled.Upload
import androidx.compose.material.icons.filled.VolumeOff
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material.icons.filled.VpnKey
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Wifi
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Shapes
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import android.app.Activity
import android.Manifest
import android.content.pm.PackageManager
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.ActivityInfo
import androidx.activity.compose.BackHandler
import androidx.compose.material.icons.filled.Fullscreen
import androidx.compose.material.icons.filled.FullscreenExit
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.media3.exoplayer.DefaultLoadControl

// ---------------- 主题：与 Windows 端一致（米白淡绿 + 白卡片 + 草绿） ----------------
internal val BgTop = Color(0xFFF3FAF0)
internal val BgBottom = Color(0xFFE9F4E2)
internal val CardWhite = Color(0xFFFFFFFF)
internal val CardStroke = Color(0xFFDDEBD8)
internal val Accent = Color(0xFF4F8A5B)
internal val AccentDeep = Color(0xFF3D6B49)
internal val Mint = Color(0xFFEAF4E4)
internal val Running = Color(0xFF4CAF6A)
internal val Crashed = Color(0xFFE86969)
internal val Info = Color(0xFF2F4A38)
internal val Muted = Color(0xFF5B7163)
internal val Faint = Color(0xFF7A9082)
internal val DividerC = Color(0xFFECF4E8)
internal val RowBg = Color(0xFFF7FBF4)

@Composable
fun HcTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = lightColorScheme(
            primary = Accent,
            background = BgTop,
            surface = CardWhite,
            onPrimary = Color.White,
            onBackground = Info,
            onSurface = Info,
        ),
        // 输入框 / 小按钮默认 4dp 太方，统一成和卡片一致的圆角
        shapes = Shapes(
            small = RoundedCornerShape(10.dp),
            medium = RoundedCornerShape(14.dp),
            large = RoundedCornerShape(18.dp),
        ),
    ) {
        Box(Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(BgTop, BgBottom)))) {
            content()
        }
    }
}

@Composable
fun HcCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(18.dp),
        color = CardWhite,
        border = BorderStroke(1.dp, CardStroke),
        shadowElevation = 4.dp,
    ) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), content = content)
    }
}

/**
 * 自绘弹窗的统一底座：平板上把宽度封在 [HcWindow.dialogMax]，
 * 手机上也基本铺满（比系统默认略宽一点），两种尺寸都不会把文字挤在一条细缝里。
 */
@Composable
fun HcDialogCard(onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Box(
            Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 16.dp),
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                modifier = Modifier.fillMaxWidth().widthIn(max = LocalHcWindow.current.dialogMax),
                shape = RoundedCornerShape(18.dp),
                color = CardWhite,
                border = BorderStroke(1.dp, CardStroke),
                shadowElevation = 8.dp,
            ) {
                Column(
                    Modifier.padding(horizontal = 20.dp, vertical = 18.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    content = content,
                )
            }
        }
    }
}

/** 统一风格的确认弹窗：标题/正文居中，按钮也居中并等宽。 */
@Composable
fun ConfirmDialog(
    title: String,
    message: String,
    confirmText: String = "删除",
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    HcDialogCard(onDismiss = onDismiss) {
        Text(title, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Info)
        Spacer(Modifier.height(8.dp))
        Text(message, fontSize = 12.sp, color = Muted, textAlign = TextAlign.Center)
        Spacer(Modifier.height(18.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button(
                onClick = onDismiss,
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
                modifier = Modifier.width(120.dp),
            ) { Text("取消", fontSize = 14.sp) }
            Button(
                onClick = { onDismiss(); onConfirm() },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Crashed),
                modifier = Modifier.width(120.dp),
            ) { Text(confirmText, fontSize = 14.sp, color = Color.White) }
        }
    }
}

/** 压缩包密码输入框：批量上传 / 下载后自动解压共用，风格与 ConfirmDialog 一致。 */
@Composable
fun ArchivePasswordDialog(
    title: String,
    message: String,
    confirmText: String,
    cancelText: String,
    onConfirm: (String) -> Unit,
    onCancel: () -> Unit,
) {
    var pw by remember { mutableStateOf("") }
    HcDialogCard(onDismiss = onCancel) {
        Text(title, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Info)
        Spacer(Modifier.height(8.dp))
        Text(message, fontSize = 12.sp, color = Muted, textAlign = TextAlign.Center)
        Spacer(Modifier.height(12.dp))
        OutlinedTextField(
            value = pw,
            onValueChange = { pw = it },
            label = { Text("压缩包密码", fontSize = 12.sp) },
            placeholder = { Text("没有密码就点取消", fontSize = 12.sp) },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(18.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button(
                onClick = onCancel,
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
                modifier = Modifier.width(120.dp),
            ) { Text(cancelText, fontSize = 13.sp) }
            Button(
                onClick = { onConfirm(pw) },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
                modifier = Modifier.width(120.dp),
                enabled = pw.isNotEmpty(),
            ) { Text(confirmText, fontSize = 13.sp, color = Color.White) }
        }
    }
}

/** 全局挂自动解压密码框。 */
@Composable
fun ArchivePasswordDialogs(vm: AppVm) {
    vm.pendingLocalPassword?.let { p ->
        ArchivePasswordDialog(
            title = "解压需要密码",
            message = "「${p.folderName}」有密码，原 zip 已保存在「下载」里，输入密码后自动解压。",
            confirmText = "解压",
            cancelText = "保留 zip",
            onConfirm = { vm.submitLocalPassword(it) },
            onCancel = { vm.cancelLocalPassword() },
        )
    }
    vm.pendingLocalArchive?.let { p ->
        val name = p.archives.getOrNull(p.index)?.name ?: "压缩包"
        ArchivePasswordDialog(
            title = "解压需要密码",
            message = "「$name」有密码，输入后继续解压到本地目录。",
            confirmText = "解压",
            cancelText = "取消解压",
            onConfirm = { vm.submitLocalArchivePassword(it) },
            onCancel = { vm.cancelLocalArchivePassword() },
        )
    }
}

@Composable
fun Pill(text: String, dot: Color? = null) {
    Row(
        Modifier.background(Mint, RoundedCornerShape(20.dp)).padding(horizontal = 11.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (dot != null) {
            Box(Modifier.size(7.dp).background(dot, CircleShape))
            Spacer(Modifier.width(5.dp))
        }
        Text(text, fontSize = 12.sp, color = AccentDeep)
    }
}

@Composable
fun HcApp(vm: AppVm) {
    val snackbar = remember { SnackbarHostState() }
    // 窗口尺寸（平板 / 折叠屏 / 横屏）只在这里算一次，往下用 LocalHcWindow 取。
    // Activity 配了 configChanges，旋转/分屏时不会重建，但 Configuration 变化会触发重组，这里跟着更新。
    val window = rememberHcWindow()
    LaunchedEffect(vm.notice) {
        vm.notice?.let { snackbar.showSnackbar(it); vm.notice = null }
    }
    LaunchedEffect(vm.error) {
        vm.error?.let { snackbar.showSnackbar(it); vm.error = null }
    }
    CompositionLocalProvider(LocalHcWindow provides window) {
        HcTheme {
            Box(Modifier.fillMaxSize()) {
                if (!vm.termsAccepted) {
                    // v1.37：不同意条款就不进入任何业务界面（AppVm 也还没启动连接）
                    TermsGateScreen(vm)
                } else if (vm.permGuideOpen || !vm.permGuideDone) {
                    // v1.41：同意条款后先进权限引导（每步可跳过）；完成或全部跳过后才进配对/主界面。
                    PermissionGuideScreen(vm)
                } else {
                    if (!vm.paired && !vm.skipPairing) ConnectScreen(vm, snackbar) else MainScreen(vm, snackbar)
                    // 压缩包密码框常驻在顶层，切页/刷新都不影响
                    ArchivePasswordDialogs(vm)
                    // 统一下载/上传/打包/解压进度浮层（含取消）
                    TransferProgressOverlay(vm)
                    // 电脑请求下发、但手机设了「先问我」时的确认框
                    PushConsentDialog(vm)
                    // 远程桌面会话语义上是一层全屏覆盖：铺在 Activity 自己的窗口里，
                    // 不另开 Dialog 窗口（独立窗口会被安全区挤小，出现「左空下空 + 半截界面」）。
                    if (vm.remote.sessionActive) RemoteFullscreen(vm)
                }
            }
        }
    }
}

/**
 * 使用条款页（v1.37）：未同意时唯一可见的界面。
 *
 * 同意/不同意都必须明确点按钮；系统返回键在这里只弹「不同意并退出」确认框。
 * 不同意 → finishAffinity() 退出整个 App；此时 AppVm 的 bootstrap() 从未运行，
 * 不会有发现广播/轮询/后台服务（条款里承诺的「不建立任何连接」）。
 */
@Composable
private fun TermsGateScreen(vm: AppVm) {
    val ctx = LocalContext.current
    val activity = remember(ctx) { ctx.findActivity() }
    val text = remember { Terms.read(ctx) }
    val (title, version) = remember(text) { Terms.heading(text) }
    val sections = remember(text) { Terms.sections(text) }
    var denyAsked by remember { mutableStateOf(false) }
    BackHandler(enabled = true) { denyAsked = true }

    // 首启阅读条款用居中的窗口，不铺满整屏；背景四周仍可见。
    Box(
        Modifier
            .fillMaxSize()
            .background(Brush.verticalGradient(listOf(BgTop, BgBottom)))
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 18.dp, vertical = 22.dp),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            shape = RoundedCornerShape(20.dp),
            color = CardWhite,
            border = BorderStroke(1.dp, CardStroke),
            shadowElevation = 8.dp,
            modifier = Modifier
                .fillMaxWidth()
                .widthIn(max = LocalHcWindow.current.dialogMax)
                .fillMaxHeight(0.82f),
        ) {
            Column(Modifier.padding(horizontal = 18.dp, vertical = 16.dp)) {
                Text(title, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = Info)
                Text(version, fontSize = 11.sp, color = Muted)
                vm.termsError?.let { err ->
                    Spacer(Modifier.height(4.dp))
                    Text(err, fontSize = 11.sp, color = Crashed)
                }
                Spacer(Modifier.height(8.dp))
                TermsTextBody(sections, Modifier.weight(1f).fillMaxWidth())
                Spacer(Modifier.height(10.dp))
                Text(
                    "同意后才会连接电脑；不同意将直接退出，不建立任何连接。",
                    fontSize = 11.sp,
                    color = Muted,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(6.dp))
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextButton(onClick = { denyAsked = true }) {
                        Text("不同意并退出", color = Crashed)
                    }
                    Spacer(Modifier.width(8.dp))
                    Button(
                        onClick = {
                            // 通知权限等统一由同意条款后的启动权限引导逐项请求（可跳过）。
                            vm.acceptTerms()
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = Accent),
                        shape = RoundedCornerShape(10.dp),
                    ) {
                        Text("我已阅读并同意")
                    }
                }
            }
        }
    }

    if (denyAsked) {
        AlertDialog(
            onDismissRequest = { denyAsked = false },
            title = { Text("不同意使用条款", color = Info) },
            text = { Text("不同意将立即退出 App，且不会建立任何连接。确定退出吗？") },
            confirmButton = {
                TextButton(onClick = {
                    vm.declineTerms()
                    denyAsked = false
                    activity?.finishAffinity()
                }) { Text("退出", color = Crashed) }
            },
            dismissButton = {
                TextButton(onClick = { denyAsked = false }) { Text("再看看") }
            },
        )
    }
}

/** 条款正文滚动区：首启窗口与设置页「查看完整条款」窗口共用。 */
@Composable
private fun TermsTextBody(
    sections: List<Pair<String, List<String>>>,
    modifier: Modifier = Modifier,
) {
    Column(modifier.verticalScroll(rememberScrollState())) {
        sections.forEachIndexed { i, pair ->
            Text(
                pair.first,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                color = if (i == 0) Crashed else AccentDeep,
            )
            Spacer(Modifier.height(3.dp))
            pair.second.forEach { line ->
                Text(line, fontSize = 12.sp, color = Info, lineHeight = 18.sp)
                Spacer(Modifier.height(2.dp))
            }
            Spacer(Modifier.height(8.dp))
        }
    }
}

/**
 * 电脑想把文件发到这台手机，而设置里取消了「允许电脑直接发送文件」：
 * 先在这里明确问一次。点「接受」服务端才真正开始传，点「拒绝」任务作废。
 */
@Composable
private fun PushConsentDialog(vm: AppVm) {
    val req = vm.pushRequest ?: return
    HcDialogCard(onDismiss = { vm.rejectPushRequest("用户关闭了确认框") }) {
        Box(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(Color(0xFFE2B038))
                .padding(vertical = 10.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "需要你同意",
                color = Color.White,
                fontSize = 15.sp,
                fontWeight = FontWeight.Bold,
            )
        }
        Spacer(Modifier.height(12.dp))
        Text(
            "电脑想发送文件到这台手机",
            fontSize = 18.sp,
            fontWeight = FontWeight.Bold,
            color = Info,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(8.dp))
        Text(
            req.title.ifBlank { "文件" },
            fontSize = 15.sp,
            fontWeight = FontWeight.SemiBold,
            color = AccentDeep,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            "${req.files} 个文件 · ${formatBytes(req.bytes)}",
            fontSize = 12.sp,
            color = Muted,
        )
        Spacer(Modifier.height(10.dp))
        Text(
            "你关掉了「允许电脑直接发送文件」，所以这次先问你。\n" +
                "点「允许并接收」后才会开始下载，保存到「下载/${vm.store.downloadSubdir}」。",
            fontSize = 12.sp,
            color = Muted,
            textAlign = TextAlign.Center,
            lineHeight = 18.sp,
        )
        Spacer(Modifier.height(16.dp))
        Button(
            onClick = { vm.acceptPushRequest() },
            shape = RoundedCornerShape(12.dp),
            colors = ButtonDefaults.buttonColors(containerColor = Accent),
            modifier = Modifier.fillMaxWidth().height(46.dp),
        ) {
            Text("允许并接收", fontSize = 15.sp, fontWeight = FontWeight.Bold, color = Color.White)
        }
        Spacer(Modifier.height(8.dp))
        Button(
            onClick = { vm.rejectPushRequest("用户拒绝") },
            shape = RoundedCornerShape(12.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = Color(0xFFFDF2F2),
                contentColor = Crashed,
            ),
            modifier = Modifier.fillMaxWidth().height(42.dp),
        ) {
            Text("拒绝，不下载", fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

// ===================================================================== 连接

/** 手动连接里的「连接方式」选项卡片：选中态薄荷底 + 草绿描边，未选中白底 + 卡片描边。 */
@Composable
private fun MethodCard(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Surface(
        modifier = modifier
            .height(46.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick),
        shape = RoundedCornerShape(12.dp),
        color = if (selected) Mint else CardWhite,
        border = BorderStroke(
            if (selected) 1.5.dp else 1.dp,
            // 未选中的描边也用草绿（半透明），比纯卡片描边更显眼，一眼看出这是可选项
            if (selected) Accent else Accent.copy(alpha = 0.40f),
        ),
        shadowElevation = if (selected) 1.dp else 0.dp,
    ) {
        Row(
            Modifier.fillMaxSize().padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                icon,
                null,
                tint = if (selected) AccentDeep else Muted,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(6.dp))
            Text(
                title,
                fontSize = 12.sp,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                color = if (selected) AccentDeep else Muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectScreen(vm: AppVm, snackbar: SnackbarHostState) {
    var selected by remember { mutableStateOf<Found?>(null) }
    var code by remember { mutableStateOf("") }
    var manual by remember { mutableStateOf(false) }
    var manualRemote by remember { mutableStateOf(false) }
    var manualKey by remember { mutableStateOf("") }
    var showManualKey by remember { mutableStateOf(false) }
    // 手动连接只填一个「完整地址」：用户直接粘贴电脑「穿透」页里显示的地址即可，
    // 端口已经写在地址里（https://host:48620 或 https://frp.example.com），不再单独问。
    var mAddr by remember {
        mutableStateOf(
            vm.store.manualAddress.ifBlank {
                if (vm.store.host.isBlank()) "" else baseOf(vm.store.host, vm.store.port)
            },
        )
    }
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    val scanLauncher = rememberLauncherForActivityResult(ScanContract()) { result ->
        val text = result.contents
        if (!text.isNullOrBlank()) {
            val info = parsePairQr(text)
            if (info == null) {
                vm.error = "二维码不是 HTTPcore 配对码"
            } else {
                vm.pair(
                    Found("qr", info.host, info.host, info.port, fp = info.fp),
                    info.code,
                )
            }
        }
    }

    Scaffold(
        containerColor = Color.Transparent,
        snackbarHost = { SnackbarHost(snackbar) },
        topBar = {
            // 平板/横屏时配对卡片收在屏幕中间（最宽 600dp），标题也跟内容对齐
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
                Column(
                    Modifier
                        .widthIn(max = 600.dp)
                        .fillMaxWidth()
                        .windowInsetsPadding(
                            WindowInsets.safeDrawing.only(
                                WindowInsetsSides.Top + WindowInsetsSides.Horizontal,
                            )
                        )
                        .padding(start = 20.dp, end = 20.dp, top = 18.dp, bottom = 10.dp),
                ) {
                    Text(
                        "HTTPcore",
                        fontFamily = FontFamily.Serif,
                        fontSize = 30.sp,
                        fontWeight = FontWeight.Bold,
                        color = AccentDeep,
                    )
                    Text("局域网文件与消息中枢", fontSize = 12.sp, color = Muted)
                }
            }
        },
    ) { pad ->
        // 平板/横屏：内容收在屏幕中间一列（最宽 600dp），不铺成一条长卡片
        Box(Modifier.padding(pad).fillMaxSize(), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier
                    .widthIn(max = 600.dp)
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp)
                    .navigationBarsPadding()
                    .imePadding(),
            ) {
            HcCard(Modifier.fillMaxWidth()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("选择要连接的电脑", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
                    Spacer(Modifier.weight(1f))
                    TextButton(onClick = {
                        scanLauncher.launch(
                            ScanOptions().apply {
                                setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                                setPrompt("对准电脑「概览」页上的二维码")
                                setBeepEnabled(false)
                                // 扫码页强制竖屏：相机预览不能因为传感器把配对界面转成横屏
                                setOrientationLocked(true)
                            }
                        )
                    }) { Text("扫码配对", fontSize = 12.sp, color = Accent) }
                    IconButton(onClick = { vm.rescan() }) {
                        Icon(Icons.Default.Refresh, "重新扫描", tint = Muted)
                    }
                }
                Text("同一 WiFi 下自动发现；不在同一网络时点「手动输入地址」，粘贴电脑「穿透」页的完整地址，用访问密钥直连。", fontSize = 11.sp, color = Muted)
                Spacer(Modifier.height(8.dp))

                if (vm.discovered.isEmpty()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        androidx.compose.material3.CircularProgressIndicator(
                            Modifier.size(14.dp), color = Accent, strokeWidth = 2.dp
                        )
                        Spacer(Modifier.width(8.dp))
                        Text("正在搜索局域网内的服务端…", color = Muted, fontSize = 12.sp)
                    }
                }
                vm.discovered.forEach { f ->
                    val sel = selected?.id == f.id
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(vertical = 3.dp)
                            .background(if (sel) Mint else RowBg, RoundedCornerShape(12.dp))
                            .clickable { selected = f; code = "" }
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Default.Wifi, null, tint = if (sel) Accent else Faint, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(10.dp))
                        Column(Modifier.weight(1f)) {
                            Text(f.name, fontSize = 14.sp, color = Info)
                            Text("${f.host}:${f.port}", fontSize = 11.sp, color = Muted)
                        }
                        if (sel) Text("已选择", color = Accent, fontSize = 11.sp)
                    }
                }
            }

            Spacer(Modifier.height(12.dp))

            if (selected == null) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    TextButton(onClick = { manual = true }) { Text("找不到？手动输入地址或访问密钥连接", color = Accent) }
                    TextButton(onClick = { vm.skipPairingNow() }) {
                        Text("跳过配对，先看看本机文件", color = Muted, fontSize = 12.sp)
                    }
                }
            } else {
                HcCard(Modifier.fillMaxWidth()) {
                    Text("输入电脑上显示的 6 位配对码（字母+数字）", fontSize = 12.sp, color = Muted)
                    Spacer(Modifier.height(6.dp))
                    OutlinedTextField(
                        value = code,
                        onValueChange = { v ->
                            code = v.filter { it.code < 128 && it.isLetterOrDigit() }.uppercase().take(6)
                        },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Text,
                            imeAction = ImeAction.Done,
                        ),
                        // 键盘「完成」= 直接连接：输入法弹着的时候不会再挡住下面的按钮
                        keyboardActions = KeyboardActions(onDone = {
                            focus.clearFocus(force = true)
                            keyboard?.hide()
                            if (code.length == 6 && !vm.busy) selected?.let { vm.pair(it, code) }
                        }),
                        label = { Text("配对码") },
                        enabled = !vm.busy,
                        shape = RoundedCornerShape(10.dp),
                    )
                    if (vm.pairingMsg.isNotEmpty()) {
                        Spacer(Modifier.height(8.dp))
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            androidx.compose.material3.CircularProgressIndicator(
                                Modifier.size(13.dp), color = Accent, strokeWidth = 2.dp
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(vm.pairingMsg, fontSize = 12.sp, color = Accent)
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    Button(
                        onClick = {
                            focus.clearFocus(force = true)
                            keyboard?.hide()
                            selected?.let { vm.pair(it, code) }
                        },
                        enabled = code.length == 6 && !vm.busy,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Accent),
                    ) { Text(if (vm.busy) "配对中…" else "连接") }
                }
            }
            }
        }
    }

    if (manual) {
        AlertDialog(
            onDismissRequest = { manual = false },
            title = { Text(if (manualRemote) "异地连接（访问密钥）" else "手动连接", color = Info) },
            text = {
                Column {
                    // 两种连接方式用带边框的选项卡片区分：访问密钥在前（异地直连最常见），
                    // 6 位配对码在后。选中的卡片用薄荷底 + 草绿描边，一眼能看出当前在哪种方式。
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        MethodCard(
                            "访问密钥",
                            Icons.Default.VpnKey,
                            manualRemote,
                            Modifier.weight(1f),
                        ) { manualRemote = true }
                        MethodCard(
                            "配对码",
                            Icons.Default.Dialpad,
                            !manualRemote,
                            Modifier.weight(1f),
                        ) { manualRemote = false }
                    }
                    Spacer(Modifier.height(10.dp))
                    OutlinedTextField(
                        mAddr,
                        { mAddr = it.trim() },
                        label = { Text("电脑远程地址（粘贴完整地址）") },
                        placeholder = { Text("https://home.example.com:48620") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(
                            keyboardType = KeyboardType.Uri,
                            imeAction = ImeAction.Next,
                        ),
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        "直接把电脑「穿透」页显示的完整地址复制过来（DDNS / frp 入口，带 https:// 和端口）。" +
                            "局域网也可以直接填电脑 IP（如 192.168.2.61），不用写端口。",
                        fontSize = 10.sp,
                        color = Faint,
                    )
                    Spacer(Modifier.height(8.dp))
                    if (manualRemote) {
                        OutlinedTextField(
                            manualKey,
                            { manualKey = it },
                            label = { Text("访问密钥（32 位，可带空格/短横线）") },
                            singleLine = true,
                            visualTransformation = if (showManualKey) VisualTransformation.None else PasswordVisualTransformation(),
                            trailingIcon = {
                                IconButton(onClick = { showManualKey = !showManualKey }) {
                                    Icon(
                                        if (showManualKey) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                                        if (showManualKey) "隐藏密钥" else "显示密钥",
                                        tint = Faint,
                                    )
                                }
                            },
                        )
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "密钥在电脑「安全 → 访问密钥」页，或者本机设置里看；局域网配对成功后会自动下发，" +
                                "电脑需先开启「允许异地设备用访问密钥直接配对」。连接时电脑端会弹出确认，需要点「允许连接」才能连上。",
                            fontSize = 10.sp,
                            color = Faint,
                        )
                    } else {
                        OutlinedTextField(code, { v ->
                            code = v.filter { it.code < 128 && it.isLetterOrDigit() }.uppercase().take(6)
                        }, label = { Text("6 位配对码（字母+数字）") }, singleLine = true)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "填完整地址即可：https://home.example.com:48620；不带 https:// 的地址按默认端口 48620 连接。",
                            fontSize = 10.sp,
                            color = Faint,
                        )
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    manual = false
                    if (manualRemote) vm.pairRemote(mAddr, manualKey) else vm.pairManual(mAddr, code)
                }) { Text("连接", color = Accent) }
            },
            dismissButton = { TextButton(onClick = { manual = false }) { Text("取消", color = Muted) } },
        )
    }

    // 正在等待电脑端同意 / 正在连接：无论选中了哪个设备，都给出醒目的全局提示
    if (vm.busy && vm.pairingMsg.isNotEmpty()) {
        Dialog(
            onDismissRequest = {},
            properties = DialogProperties(
                dismissOnBackPress = false,
                dismissOnClickOutside = false,
            ),
        ) {
            Surface(
                shape = RoundedCornerShape(20.dp),
                color = if (vm.pairingPending) Color(0xFFFFF7E6) else CardWhite,
                border = BorderStroke(
                    if (vm.pairingPending) 2.dp else 1.dp,
                    if (vm.pairingPending) Color(0xFFE2B038) else CardStroke,
                ),
                shadowElevation = 10.dp,
            ) {
                Column(
                    Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 20.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    if (vm.pairingPending) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(12.dp))
                                .background(Color(0xFFE2B038))
                                .padding(vertical = 10.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                "需要电脑端同意",
                                color = Color.White,
                                fontSize = 15.sp,
                                fontWeight = FontWeight.Bold,
                            )
                        }
                        Spacer(Modifier.height(14.dp))
                        Text(
                            "请在电脑上点「允许连接」",
                            fontSize = 20.sp,
                            fontWeight = FontWeight.Bold,
                            color = Info,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(Modifier.height(6.dp))
                        Text(
                            "电脑端会弹出「需要你同意 · 设备配对请求」\n不点允许，这台手机就连不上电脑",
                            fontSize = 12.sp,
                            color = Muted,
                            textAlign = TextAlign.Center,
                            lineHeight = 18.sp,
                        )
                        Spacer(Modifier.height(14.dp))
                        Text(
                            "${vm.pairingLeft}",
                            fontSize = 46.sp,
                            fontWeight = FontWeight.Bold,
                            color = Color(0xFFB06F16),
                        )
                        Text(
                            "秒后自动拒绝",
                            fontSize = 12.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = Color(0xFFB06F16),
                        )
                        Spacer(Modifier.height(10.dp))
                        Text(
                            "倒计时结束还没点允许，就需要重新发起配对",
                            fontSize = 11.sp,
                            color = Muted,
                            textAlign = TextAlign.Center,
                        )
                    } else {
                        CircularProgressIndicator(
                            Modifier.size(30.dp),
                            color = Accent,
                            strokeWidth = 3.dp,
                        )
                        Spacer(Modifier.height(14.dp))
                        Text("正在连接", fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Info)
                        Spacer(Modifier.height(6.dp))
                        Text(vm.pairingMsg, fontSize = 12.sp, color = Muted, textAlign = TextAlign.Center)
                        Spacer(Modifier.height(4.dp))
                        Text("配对完成后自动连接", fontSize = 10.sp, color = Faint)
                    }
                }
            }
        }
    }
}

// ===================================================================== 主界面

@Composable
fun MainScreen(vm: AppVm, snackbar: SnackbarHostState) {
    var tab by remember { mutableStateOf(1) }
    val imeOpen = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    // 输入框会把焦点「粘」在自己身上：只要没被显式清掉，换页后输入法和焦点会被带进新页面。
    // 所以每次换页都先清焦点 + 收键盘，再切 tab。
    val goTab: (Int) -> Unit = { t ->
        focus.clearFocus(force = true)
        keyboard?.hide()
        tab = t
    }
    // 兜底：换页后（下一帧）再清一次焦点 + 收键盘。
    // 冷启动的「焦点恢复」由内容区顶部的不可见可聚焦块接住，别再落到输入框上。
    LaunchedEffect(tab) {
        withFrameNanos { }
        focus.clearFocus(force = true)
        keyboard?.hide()
    }
    val window = LocalHcWindow.current
    // 平板 / 横屏手机：左边加一条导航栏，底部整条让给内容；手机竖屏保持原来的底栏
    Row(Modifier.fillMaxSize()) {
        if (window.useRail) HcNavRail(vm, tab, goTab, vm.unread)
        Scaffold(
            modifier = Modifier.weight(1f).fillMaxHeight(),
            containerColor = Color.Transparent,
            snackbarHost = { SnackbarHost(snackbar) },
            // 顶栏/底栏各自处理系统栏避让；内容区只负责 IME，避免 Scaffold 默认 inset 与 imePadding 叠加
            contentWindowInsets = WindowInsets(0, 0, 0, 0),
            topBar = {
            MainTopBar(
                    vm = vm,
                    // 侧栏已经吃掉左边的系统栏避让，这里只补右边
                    insetSides = if (window.useRail) {
                        WindowInsetsSides.Top + WindowInsetsSides.End
                    } else {
                        WindowInsetsSides.Top + WindowInsetsSides.Horizontal
                    },
                    maxWidth = window.contentMax,
                )
            },
        bottomBar = {
            // 有侧栏时不需要底栏；输入法弹出时也收起底栏，把高度留给聊天输入框
            if (!window.useRail && !imeOpen) HcBottomNav(tab, goTab, vm.unread)
        },
    ) { pad ->
        Box(
            Modifier.padding(pad).fillMaxSize().imePadding(),
            contentAlignment = Alignment.TopCenter,
        ) {
            Box(
                Modifier
                    .fillMaxHeight()
                    .then(window.contentMax?.let { Modifier.widthIn(max = it) } ?: Modifier)
                    .fillMaxWidth()
                    // 侧栏布局没有底栏，底部手势条要自己避让
                    .then(if (window.useRail) Modifier.navigationBarsPadding() else Modifier)
                    .padding(horizontal = 14.dp)
                    // 点空白处收键盘：输入框本身和按钮会先吃掉点击，这里只兜住「点到没控件的地方」
                    .pointerInput(Unit) {
                        detectTapGestures(onTap = {
                            focus.clearFocus(force = true)
                            keyboard?.hide()
                        })
                    }
            ) {
            // 用 Column 而不是 Box：未配对提示条、焦点兜底块和页面内容是上下排列。
            // 以前全塞在 Box 里，后面的页面会盖住「未配对」提示（设置页最明显）。
            Column(Modifier.fillMaxSize()) {
            // 焦点兜底：Compose 在切页/重建时会把「原焦点」恢复给新页面的第一个可聚焦节点，
            // 以前正好落在输入框上（键盘自己弹出来）。这里放一个不可见的可聚焦块先接住它。
            Box(Modifier.fillMaxWidth().height(1.dp).focusable())
            // 跳过配对时：内容区顶部一条窄提示，点一下去配对（电脑上的文件要配对后才能读写）
            if (!vm.paired) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 2.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(Color(0xFFFFF6E0))
                        .clickable { vm.backToPairing() }
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("未配对", fontSize = 11.sp, fontWeight = FontWeight.SemiBold, color = Color(0xFF8A6A12))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "浏览电脑文件需要先配对，点这里去配对",
                        fontSize = 11.sp,
                        color = Color(0xFF8A6A12),
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Box(Modifier.fillMaxWidth().weight(1f)) {
                when (tab) {
                    0 -> ChatScreen(vm)
                    1 -> FilesScreen(vm)
                    2 -> LocalFilesScreen(vm)
                    3 -> RemoteScreen(vm)
                    else -> SettingsScreen(vm)
                }
            }
            }  // Column
        }      // 内层 Box
    }          // 外层 Box
    }          // Scaffold 内容
    }          // Row
}              // MainScreen

/** 导航图标（纳西妲风格手绘线条）：线条几何与电脑端同一套，颜色跟随导航项。 */
private enum class HcGlyph { Chat, Folder, Phone, Monitor, Gear }

@Composable
private fun HcGlyphIcon(glyph: HcGlyph, size: Dp = 22.dp) {
    val tint = LocalContentColor.current
    Canvas(Modifier.size(size)) {
        val s = this.size.minDimension
        val c = Offset(this.size.width / 2f, this.size.height / 2f)
        val w = (s * 0.085f).coerceIn(1.3f, 2.1f)
        val stroke = Stroke(width = w, cap = StrokeCap.Round)
        fun p(dx: Float, dy: Float) = Offset(c.x + dx * s, c.y + dy * s)
        when (glyph) {
            HcGlyph.Chat -> {
                drawRoundRect(
                    color = tint,
                    topLeft = p(-0.40f, -0.34f),
                    size = Size(0.80f * s, 0.52f * s),
                    cornerRadius = CornerRadius(0.14f * s, 0.14f * s),
                    style = stroke,
                )
                drawLine(tint, p(-0.18f, 0.18f), p(-0.18f, 0.34f), w, StrokeCap.Round)
                drawLine(tint, p(-0.18f, 0.34f), p(-0.02f, 0.18f), w, StrokeCap.Round)
                for (dx in listOf(-0.16f, 0f, 0.16f)) drawCircle(tint, 0.045f * s, p(dx, -0.08f))
            }
            HcGlyph.Folder -> {
                val path = Path().apply {
                    moveTo(p(-0.40f, -0.20f).x, p(-0.40f, -0.20f).y)
                    lineTo(p(-0.12f, -0.20f).x, p(-0.12f, -0.20f).y)
                    lineTo(p(-0.04f, -0.34f).x, p(-0.04f, -0.34f).y)
                    lineTo(p(0.40f, -0.34f).x, p(0.40f, -0.34f).y)
                    lineTo(p(0.40f, 0.26f).x, p(0.40f, 0.26f).y)
                    lineTo(p(-0.40f, 0.26f).x, p(-0.40f, 0.26f).y)
                    close()
                }
                drawPath(path, tint, style = stroke)
            }
            HcGlyph.Phone -> {
                drawRoundRect(
                    color = tint,
                    topLeft = p(-0.18f, -0.36f),
                    size = Size(0.36f * s, 0.72f * s),
                    cornerRadius = CornerRadius(0.10f * s, 0.10f * s),
                    style = stroke,
                )
                drawLine(tint, p(-0.07f, 0.27f), p(0.07f, 0.27f), w, StrokeCap.Round)
                drawLine(tint, p(0f, -0.29f), p(0f, -0.25f), w, StrokeCap.Round)
            }
            HcGlyph.Monitor -> {
                drawRoundRect(
                    color = tint,
                    topLeft = p(-0.40f, -0.34f),
                    size = Size(0.80f * s, 0.52f * s),
                    cornerRadius = CornerRadius(0.09f * s, 0.09f * s),
                    style = stroke,
                )
                drawLine(tint, p(0f, 0.18f), p(0f, 0.30f), w, StrokeCap.Round)
                drawLine(tint, p(-0.22f, 0.34f), p(0.22f, 0.34f), w, StrokeCap.Round)
            }
            HcGlyph.Gear -> {
                drawCircle(tint, 0.19f * s, c, style = stroke)
                drawCircle(tint, 0.07f * s, c, style = stroke)
                for (i in 0 until 8) {
                    val a = i * (Math.PI * 2 / 8) + 0.2
                    drawLine(
                        tint,
                        Offset(c.x + (Math.cos(a) * 0.26f * s).toFloat(), c.y + (Math.sin(a) * 0.26f * s).toFloat()),
                        Offset(c.x + (Math.cos(a) * 0.38f * s).toFloat(), c.y + (Math.sin(a) * 0.38f * s).toFloat()),
                        w,
                        StrokeCap.Round,
                    )
                }
            }
        }
    }
}

/** 侧栏 / 顶栏上的纳西妲圆头像。 */
@Composable
private fun HcAvatar(size: Dp) {
    Image(
        painter = painterResource(R.drawable.nahida_log),
        contentDescription = "纳西妲头像",
        contentScale = ContentScale.Crop,
        modifier = Modifier.size(size).clip(CircleShape),
    )
}

/** 导航图标 + 未读数字气泡：来消息不切页面也能看到几条；点开消息页后 vm.unread 归零。 */
@Composable
private fun NavIcon(glyph: HcGlyph, unread: Int) {
    if (unread <= 0) {
        HcGlyphIcon(glyph)
    } else {
        BadgedBox(
            // 红点只有 9sp，屏幕朗读读不出来；icon 的 contentDescription 会跟着可点击项合并，
            // 无障碍和自动化（uiautomator）都能读到条数
            modifier = Modifier.semantics { contentDescription = "未读 $unread 条" },
            badge = {
                Badge(containerColor = Crashed, contentColor = Color.White) {
                    Text(if (unread > 99) "99+" else "$unread", fontSize = 9.sp)
                }
            }
        ) { HcGlyphIcon(glyph) }
    }
}

@Composable
private fun navColors() = NavigationBarItemDefaults.colors(
    selectedIconColor = AccentDeep,
    selectedTextColor = AccentDeep,
    indicatorColor = Mint,
    unselectedIconColor = Faint,
    unselectedTextColor = Muted,
)

/** 状态胶囊文案 + 圆点颜色：顶栏和平板侧栏共用，别维护两套。 */
private fun hcStatus(vm: AppVm): Pair<String, Color> = when {
    !vm.paired -> "未配对" to Color(0xFFE2B038)
    // 手动断开单独一个状态：不是掉线，配对还在，点「连接」才恢复。
    vm.manualDisconnected -> "已手动断开" to Color(0xFFE2B038)
    vm.wsOnline -> "实时连接" to Running
    vm.online -> "HTTP 在线" to Color(0xFFE2B038)
    else -> "离线" to Crashed
}

/**
 * 顶栏：宽屏时和内容区同宽居中（[maxWidth]），不然 1280dp 平板上标题贴着最左边、
 * 内容却在中间，看着像两套排版。
 */
@Composable
private fun MainTopBar(vm: AppVm, insetSides: WindowInsetsSides, maxWidth: Dp?) {
    // 连接状态胶囊上的小下拉：把「清除配对信息」这种平时藏得很深的功能放到手边。
    var pillMenu by remember { mutableStateOf(false) }
    var confirmUnpair by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        Column(
            Modifier
                .then(maxWidth?.let { Modifier.widthIn(max = it) } ?: Modifier)
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.safeDrawing.only(insetSides))
                .padding(start = 20.dp, end = 20.dp, top = 14.dp, bottom = 8.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                HcAvatar(42.dp)
                Spacer(Modifier.width(10.dp))
                Column(Modifier.weight(1f)) {
                    Text(
                        "HTTPcore",
                        fontFamily = FontFamily.Serif,
                        fontSize = 28.sp,
                        fontWeight = FontWeight.Bold,
                        color = AccentDeep,
                    )
                    Text(
                        vm.server?.serverName ?: vm.store.serverName,
                        fontSize = 11.sp,
                        color = Muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        if (vm.connectionKind.isBlank()) "正在选择连接方式…" else endpointKindLabel(vm.connectionKind),
                        fontSize = 10.sp,
                        color = Faint,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                val (statusText, statusDot) = hcStatus(vm)
                if (!vm.paired) {
                    // 跳过配对时：状态胶囊直接写「未配对」，点一下回配对页
                    Box(Modifier.clip(CircleShape).clickable { vm.backToPairing() }) {
                        Pill(statusText, statusDot)
                    }
                } else {
                    // 断开/连接入口收在连接状态胶囊的下拉菜单里，主界面不再单独摆一个按钮。
                    // 胶囊可点：展开下拉，里面有当前地址和「清除配对信息」。
                    Box {
                        Box(Modifier.clip(CircleShape).clickable { pillMenu = true }) {
                            Pill(statusText, statusDot)
                        }
                        DropdownMenu(
                            expanded = pillMenu,
                            onDismissRequest = { pillMenu = false },
                        ) {
                            val addr = vm.api.base.ifBlank { vm.store.activeBase }
                            if (addr.isNotEmpty()) {
                                Text(
                                    addr,
                                    fontSize = 10.sp,
                                    color = Faint,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                                )
                            }
                            DropdownMenuItem(
                                text = {
                                    Text(
                                        if (vm.manualDisconnected) "连接（手动重连）" else "断开连接（保留配对）",
                                        fontSize = 12.sp,
                                        color = if (vm.manualDisconnected) AccentDeep else Crashed,
                                    )
                                },
                                onClick = {
                                    pillMenu = false
                                    if (vm.manualDisconnected) vm.manualConnect() else vm.manualDisconnect()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("清除配对信息", fontSize = 12.sp, color = Crashed) },
                                onClick = {
                                    pillMenu = false
                                    confirmUnpair = true
                                },
                            )
                        }
                        if (confirmUnpair) {
                            AlertDialog(
                                onDismissRequest = { confirmUnpair = false },
                                title = { Text("清除配对信息？", color = Info) },
                                text = {
                                    Text(
                                        "清除后要重新配对才能看电脑上的文件/消息；手机本地文件不受影响。",
                                        fontSize = 12.sp,
                                        color = Muted,
                                    )
                                },
                                confirmButton = {
                                    TextButton(onClick = {
                                        confirmUnpair = false
                                        vm.unpair()
                                    }) { Text("清除", color = Crashed) }
                                },
                                dismissButton = {
                                    TextButton(onClick = { confirmUnpair = false }) {
                                        Text("取消", color = AccentDeep)
                                    }
                                },
                            )
                        }
                    }
                }
                Spacer(Modifier.width(8.dp))
                IconButton(onClick = { vm.refreshMessages() }) {
                    Icon(Icons.Default.Refresh, "刷新", tint = Muted, modifier = Modifier.size(20.dp))
                }
            }
        }
    }
}

/**
 * 平板 / 横屏手机的侧边导航栏：底部整条让给内容（聊天输入框、文件列表都能多显示几行），
 * 品牌块 + 状态点放在 header，和顶栏的胶囊呼应。
 */
@Composable
private fun HcNavRail(vm: AppVm, tab: Int, goTab: (Int) -> Unit, unread: Int) {
    val (_, statusDot) = hcStatus(vm)
    Box(Modifier.fillMaxHeight().background(CardWhite)) {
        NavigationRail(
            containerColor = CardWhite,
            modifier = Modifier
                .fillMaxHeight()
                .windowInsetsPadding(
                    WindowInsets.safeDrawing.only(
                        WindowInsetsSides.Top + WindowInsetsSides.Bottom + WindowInsetsSides.Start,
                    )
                ),
            header = {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    // 品牌位改成纳西妲圆头像（和电脑端侧栏同一个素材）
                    Box(
                        Modifier
                            .size(50.dp)
                            .border(1.5.dp, CardStroke, CircleShape)
                            .padding(3.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        HcAvatar(44.dp)
                    }
                    Spacer(Modifier.height(7.dp))
                    Box(Modifier.size(6.dp).background(statusDot, CircleShape))
                }
            },
            windowInsets = WindowInsets(0, 0, 0, 0),
        ) {
            NavigationRailItem(
                selected = tab == 0,
                onClick = { goTab(0) },
                icon = { NavIcon(HcGlyph.Chat, unread) },
                label = { Text("消息", fontSize = 11.sp) },
                modifier = if (unread > 0) {
                    Modifier.semantics { contentDescription = "消息，未读 $unread 条" }
                } else {
                    Modifier
                },
                colors = railColors(),
            )
            NavigationRailItem(
                selected = tab == 1,
                onClick = { goTab(1) },
                icon = { HcGlyphIcon(HcGlyph.Folder) },
                label = { Text("文件", fontSize = 11.sp) },
                colors = railColors(),
            )
            NavigationRailItem(
                selected = tab == 2,
                onClick = { goTab(2) },
                icon = { HcGlyphIcon(HcGlyph.Phone) },
                label = { Text("本地", fontSize = 11.sp) },
                colors = railColors(),
            )
            NavigationRailItem(
                selected = tab == 3,
                onClick = { goTab(3) },
                icon = { HcGlyphIcon(HcGlyph.Monitor) },
                label = { Text("远程", fontSize = 11.sp) },
                colors = railColors(),
            )
            NavigationRailItem(
                selected = tab == 4,
                onClick = { goTab(4) },
                icon = { HcGlyphIcon(HcGlyph.Gear) },
                label = { Text("设置", fontSize = 11.sp) },
                colors = railColors(),
            )
        }
        // 侧栏和内容区之间的 1dp 分隔线
        Box(Modifier.align(Alignment.CenterEnd).fillMaxHeight().width(1.dp).background(DividerC))
    }
}

@Composable
private fun railColors() = NavigationRailItemDefaults.colors(
    selectedIconColor = AccentDeep,
    selectedTextColor = AccentDeep,
    indicatorColor = Mint,
    unselectedIconColor = Faint,
    unselectedTextColor = Muted,
)

/** 手机竖屏的底部导航。 */
@Composable
private fun HcBottomNav(tab: Int, goTab: (Int) -> Unit, unread: Int) {
    Box(
        Modifier.windowInsetsPadding(
            WindowInsets.safeDrawing.only(
                WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal,
            )
        )
    ) {
        NavigationBar(
            containerColor = CardWhite,
            tonalElevation = 0.dp,
            windowInsets = WindowInsets(0, 0, 0, 0),
        ) {
            NavigationBarItem(
                selected = tab == 0,
                onClick = { goTab(0) },
                icon = { NavIcon(HcGlyph.Chat, unread) },
                label = { Text("消息") },
                modifier = if (unread > 0) {
                    Modifier.semantics { contentDescription = "消息，未读 $unread 条" }
                } else {
                    Modifier
                },
                colors = navColors(),
            )
            NavigationBarItem(
                selected = tab == 1,
                onClick = { goTab(1) },
                icon = { HcGlyphIcon(HcGlyph.Folder) },
                label = { Text("文件") },
                colors = navColors(),
            )
            NavigationBarItem(
                selected = tab == 2,
                onClick = { goTab(2) },
                icon = { HcGlyphIcon(HcGlyph.Phone) },
                label = { Text("本地") },
                colors = navColors(),
            )
            NavigationBarItem(
                selected = tab == 3,
                onClick = { goTab(3) },
                icon = { HcGlyphIcon(HcGlyph.Monitor) },
                label = { Text("远程") },
                colors = navColors(),
            )
            NavigationBarItem(
                selected = tab == 4,
                onClick = { goTab(4) },
                icon = { HcGlyphIcon(HcGlyph.Gear) },
                label = { Text("设置") },
                colors = navColors(),
            )
        }
    }
}

// ===================================================================== 消息

/**
 * 消息页：
 * - 「电脑消息」保持和原来一样独立成页（不混进设备列表）；
 * - 「设备互聊」显示双方都开启通告的设备竖向列表（每台设备右上角各自的未读角标），
 *   两个互聊勾选框固定在设备互聊页最上面；点某台设备进入它自己的聊天页，返回才回列表。
 */
@Composable
fun ChatScreen(vm: AppVm) {
    if (vm.messageView == "peer") {
        BackHandler { vm.backToMessageList() }
        PeerConversationScreen(vm)
        return
    }
    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.fillMaxWidth().padding(bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // 两个页签：电脑消息 / 设备互聊（各自带未读数量角标）
            Box(
                Modifier
                    .clip(RoundedCornerShape(18.dp))
                    .background(if (vm.chatTab == 0) Accent else Color.White)
                    .clickable { vm.selectChatTab(0) }
                    .padding(horizontal = 14.dp, vertical = 7.dp),
            ) {
                Text(
                    "电脑消息" + if (vm.unread > 0) " ${if (vm.unread > 99) "99+" else vm.unread}" else "",
                    fontSize = 12.sp,
                    fontWeight = if (vm.chatTab == 0) FontWeight.SemiBold else FontWeight.Normal,
                    color = if (vm.chatTab == 0) Color.White else Info,
                )
            }
            Spacer(Modifier.width(8.dp))
            Box(
                Modifier
                    .clip(RoundedCornerShape(18.dp))
                    .background(if (vm.chatTab == 1) Accent else Color.White)
                    .clickable { vm.selectChatTab(1) }
                    .padding(horizontal = 14.dp, vertical = 7.dp),
            ) {
                Text(
                    "设备互聊" + if (vm.peerUnread > 0) " ${if (vm.peerUnread > 99) "99+" else vm.peerUnread}" else "",
                    fontSize = 12.sp,
                    fontWeight = if (vm.chatTab == 1) FontWeight.SemiBold else FontWeight.Normal,
                    color = if (vm.chatTab == 1) Color.White else Info,
                )
            }
            Spacer(Modifier.weight(1f))
            if (vm.chatTab == 1 && vm.peerAnnounce) {
                Text("已通告", fontSize = 10.sp, color = AccentDeep)
            }
        }
        Box(Modifier.fillMaxSize().weight(1f)) {
            if (vm.chatTab == 0) ComputerChatScreen(vm) else PeerListScreen(vm)
        }
    }
}

/** 设备互聊：最上面是两个勾选框，下面是竖向设备列表（每台设备行右上角有自己的未读角标）。 */
@Composable
private fun PeerListScreen(vm: AppVm) {
    Column(Modifier.fillMaxSize()) {
        HcCard(Modifier.fillMaxWidth().weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("设备互聊", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
                Spacer(Modifier.width(6.dp))
                Text("${vm.peers.size} 台已通告设备", fontSize = 11.sp, color = Faint)
                Spacer(Modifier.weight(1f))
                Text(
                    vm.peerSelfName.ifBlank { vm.deviceDisplayName },
                    fontSize = 10.sp,
                    color = Faint,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Spacer(Modifier.height(4.dp))
            // 两个勾选框固定在设备互聊页最上面（用户要求），列表在下面滚动，不会盖住任何内容。
            PeerSettingsCard(vm)
            Spacer(Modifier.height(4.dp))
            when {
                !vm.peerAnnounce -> {
                    Column(
                        Modifier.fillMaxWidth().weight(1f),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text("还没有开启通告", color = Muted, fontSize = 13.sp)
                        Text("勾选上面的「通告此设备」后，其他通告设备会出现在这里。", color = Faint, fontSize = 11.sp)
                    }
                }
                vm.peers.isEmpty() -> {
                    Column(
                        Modifier.fillMaxWidth().weight(1f),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text("暂时没有其他已通告的设备", color = Muted, fontSize = 13.sp)
                        Text(
                            "其他手机也开启「通告此设备」并连上同一台电脑后，会显示在这里。",
                            color = Faint,
                            fontSize = 11.sp,
                        )
                    }
                }
                else -> {
                    LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
                        items(vm.peers, key = { "conv_${it.id}" }) { p -> PeerConversationRow(vm, p) }
                    }
                }
            }
        }
        Spacer(Modifier.height(8.dp))
    }
}

/** 一条会话行：名称/副标题 + 在线圆点 + 右上角未读数量角标（不显示头像）。 */
@Composable
private fun ConversationRow(
    title: String,
    subtitle: String,
    badge: Int,
    online: Boolean,
    onClick: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(
                title,
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
                color = Info,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                subtitle,
                fontSize = 10.5.sp,
                color = Muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (online) {
            Box(Modifier.size(8.dp).clip(CircleShape).background(Running))
            Spacer(Modifier.width(6.dp))
        }
        // 设备各自的未读消息数量角标（>99 显示 99+）
        if (badge > 0) {
            Box(
                Modifier
                    .height(22.dp)
                    .widthIn(min = 22.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(Accent)
                    .padding(horizontal = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    if (badge > 99) "99+" else "$badge",
                    color = Color.White,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                )
            }
        }
    }
}

@Composable
private fun PeerConversationRow(vm: AppVm, p: PeerInfo) {
    val badge = vm.peerUnreadByPeer[p.id] ?: 0
    val sub = buildString {
        append(if (p.online) "在线" else "离线")
        append(" · ")
        append(if (p.acceptFiles) "可收文件" else "只收消息")
        if (p.model.isNotBlank() && p.model != p.name) {
            append(" · ").append(p.model)
        }
    }
    ConversationRow(
        title = p.name.ifBlank { "未命名设备" },
        subtitle = sub,
        badge = badge,
        online = p.online,
        onClick = { vm.openPeer(p.id) },
    )
}

/** 会话列表底部的互聊开关卡片（可随列表滚动，不遮挡任何内容）。 */
@Composable
private fun PeerSettingsCard(vm: AppVm) {
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(Color(0xFFF7FBF5))
            .padding(horizontal = 8.dp, vertical = 2.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = vm.peerAnnounce,
                onCheckedChange = { vm.updatePeerAnnounce(it) },
            )
            Column(Modifier.weight(1f)) {
                Text("通告此设备", fontSize = 12.sp, color = Info)
                Text(
                    if (vm.peerAnnounce) "其他已通告设备能看到这台设备，可以互相发消息/传文件。"
                    else "默认关闭：不参与设备互聊；开启后才能被发现和通信。",
                    fontSize = 9.5.sp,
                    color = Faint,
                )
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = vm.peerAcceptFiles,
                onCheckedChange = { vm.updatePeerAcceptFiles(it) },
            )
            Column(Modifier.weight(1f)) {
                Text("允许接受其他设备发送的文件", fontSize = 12.sp, color = Info)
                Text(
                    if (vm.peerAcceptFiles) "其他设备可以给这台设备发文件，接收后保存到「下载/${vm.store.downloadSubdir}」。"
                    else "默认关闭：只能收发消息；对方发文件时会提示「对方不允许文件」。",
                    fontSize = 9.5.sp,
                    color = Faint,
                )
            }
        }
    }
}

@Composable
private fun ComputerChatScreen(vm: AppVm) {
    var input by remember { mutableStateOf("") }
    var confirmClear by remember { mutableStateOf(false) }
    var viewing by remember { mutableStateOf<Entry?>(null) }
    val ctx = LocalContext.current
    val messageState = rememberLazyListState()
    // 发送/收到消息后自动跟到最新：末尾还有「计划任务」区块，一并算进去
    val lastMsgId = vm.messages.lastOrNull()?.id ?: 0L
    val tailCount = vm.messages.size + if (vm.outbox.isNotEmpty()) vm.outbox.size + 1 else 0
    LaunchedEffect(lastMsgId, vm.messages.size, vm.outbox.size) {
        if (tailCount > 0) {
            runCatching { messageState.animateScrollToItem(tailCount - 1) }
        }
    }

    var cameraUri by remember { mutableStateOf<Uri?>(null) }
    // 消息页可见且在前台 = 已读；切页或进后台后，新消息才累计到导航气泡
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> vm.setChatVisible(true)
                Lifecycle.Event.ON_PAUSE -> vm.setChatVisible(false)
                else -> {}
            }
        }
        owner.lifecycle.addObserver(obs)
        vm.setChatVisible(owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED))
        onDispose {
            owner.lifecycle.removeObserver(obs)
            vm.setChatVisible(false)
        }
    }
    val takePicture = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        if (ok) cameraUri?.let { vm.uploadUris(listOf(it), "") }
    }
    val pickImage = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        uri?.let { vm.uploadUris(listOf(it), "") }
    }
    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isNotEmpty()) vm.uploadUris(uris, "")
    }

    LaunchedEffect(Unit) {
        if (vm.messages.isEmpty()) vm.refreshMessages()
        vm.pendingShare?.let { t ->
            vm.pendingShare = null
            vm.sendText(t)
        }
    }

    Column(Modifier.fillMaxSize()) {
        HcCard(Modifier.fillMaxWidth().weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("消息", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
                Spacer(Modifier.width(6.dp))
                Text("共 ${vm.messages.size} 条", fontSize = 11.sp, color = Faint)
                if (vm.outbox.isNotEmpty()) {
                    Spacer(Modifier.width(6.dp))
                    Text("待发 ${vm.outbox.size}", fontSize = 11.sp, color = AccentDeep)
                }
                Spacer(Modifier.weight(1f))
                Text(
                    "清空",
                    fontSize = 12.sp,
                    color = Crashed,
                    modifier = Modifier.clickable { confirmClear = true },
                )
            }
            Spacer(Modifier.height(6.dp))
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f),
                state = messageState,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (vm.messages.isEmpty() && vm.outbox.isEmpty()) {
                    item {
                        Column(
                            Modifier.fillMaxWidth().padding(top = 50.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text("还没有消息", color = Muted)
                            Text("手机发来的链接/图片会保存在电脑上", color = Faint, fontSize = 11.sp)
                        }
                    }
                }
                items(vm.messages) { m -> MessageBubble(vm, m) { viewing = it } }
                if (vm.outbox.isNotEmpty()) {
                    item {
                        Row(
                            Modifier.fillMaxWidth().padding(top = 2.dp, bottom = 2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "计划任务（${vm.outbox.size}）",
                                fontSize = 11.sp,
                                color = AccentDeep,
                                modifier = Modifier.weight(1f),
                            )
                            if (vm.online) {
                                Text(
                                    "立即上传",
                                    fontSize = 11.sp,
                                    color = Accent,
                                    modifier = Modifier.clickable { vm.flushOutbox() },
                                )
                            } else {
                                Text("连接后自动上传", fontSize = 10.sp, color = Faint)
                            }
                        }
                    }
                    items(vm.outbox, key = { "plan_${it.id}" }) { p -> PlanBubble(vm, p) }
                }
            }
        }

        Spacer(Modifier.height(8.dp))

        HcCard(Modifier.fillMaxWidth()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = {
                    pickImage.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                }) { Icon(Icons.Default.Image, "发图片", tint = Muted, modifier = Modifier.size(20.dp)) }
                IconButton(onClick = { pickFile.launch(arrayOf("*/*")) }) {
                    Icon(Icons.Default.AttachFile, "上传文件", tint = Muted, modifier = Modifier.size(20.dp))
                }
                IconButton(onClick = {
                    val f = File(ctx.cacheDir, "cam_${System.currentTimeMillis()}.jpg")
                    val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", f)
                    cameraUri = uri
                    takePicture.launch(uri)
                }) { Icon(Icons.Default.PhotoCamera, "拍照", tint = Muted, modifier = Modifier.size(20.dp)) }
                OutlinedTextField(
                    value = input,
                    onValueChange = { input = it },
                    modifier = Modifier.weight(1f),
                    placeholder = { Text("输入文本或链接…", fontSize = 13.sp) },
                    maxLines = 3,
                    shape = RoundedCornerShape(10.dp),
                )
                Spacer(Modifier.width(6.dp))
                IconButton(
                    onClick = {
                        if (input.isNotBlank()) {
                            vm.sendText(input)
                            input = ""
                        }
                    },
                    modifier = Modifier.background(Accent, RoundedCornerShape(10.dp)),
                ) { Icon(Icons.Default.Send, "发送", tint = Color.White, modifier = Modifier.size(18.dp)) }
            }
        }
        Spacer(Modifier.height(8.dp))
    }

    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text("清空全部消息？", color = Info) },
            text = { Text("会删除服务端保存的所有聊天记录（文件不受影响），无法撤销。") },
            confirmButton = {
                TextButton(onClick = { confirmClear = false; vm.clearMessages() }) {
                    Text("确认清空", color = Crashed)
                }
            },
            dismissButton = { TextButton(onClick = { confirmClear = false }) { Text("取消", color = Muted) } },
        )
    }

    viewing?.let { e -> ViewerDialog(vm, e) { viewing = null } }
}

/** 与某台设备的独立聊天页（点会话列表进入；有返回按钮，不再在列表里展开）。 */
@Composable
private fun PeerConversationScreen(vm: AppVm) {
    val peerId = vm.peerActive
    val peer = vm.peers.firstOrNull { it.id == peerId }
    var input by remember(peerId) { mutableStateOf("") }
    var peerCameraUri by remember(peerId) { mutableStateOf<Uri?>(null) }
    var viewingImage by remember(peerId) { mutableStateOf<PeerMsg?>(null) }
    var confirmClearPeer by remember(peerId) { mutableStateOf(false) }
    val ctx = LocalContext.current
    val listState = rememberLazyListState()
    val pickFiles = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        if (uris.isNotEmpty()) vm.sendPeerFiles(uris)
    }
    // v1.41.1：设备互聊也支持发图片 / 拍照发送（走同一套互聊文件传输，图片在气泡里直接出缩略图）
    val pickImage = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) vm.sendPeerFiles(listOf(uri))
    }
    val takePicture = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok ->
        if (ok) peerCameraUri?.let { vm.sendPeerFiles(listOf(it)) }
    }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(peerId, owner) {
        val obs = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> vm.setPeerConversationVisible(peerId, true)
                Lifecycle.Event.ON_PAUSE -> vm.setPeerConversationVisible(peerId, false)
                else -> {}
            }
        }
        owner.lifecycle.addObserver(obs)
        vm.setPeerConversationVisible(
            peerId,
            owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED),
        )
        onDispose {
            owner.lifecycle.removeObserver(obs)
            vm.setPeerConversationVisible(peerId, false)
        }
    }
    val lastMsgId = vm.peerMessages.lastOrNull()?.id ?: 0L
    LaunchedEffect(lastMsgId, vm.peerMessages.size) {
        if (vm.peerMessages.isNotEmpty()) {
            runCatching { listState.animateScrollToItem(vm.peerMessages.size - 1) }
        }
    }
    Column(Modifier.fillMaxSize()) {
        HcCard(Modifier.fillMaxWidth().weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    "←",
                    fontSize = 18.sp,
                    color = AccentDeep,
                    modifier = Modifier
                        .clip(CircleShape)
                        .clickable { vm.backToMessageList() }
                        .padding(horizontal = 8.dp, vertical = 2.dp),
                )
                Column(Modifier.weight(1f)) {
                    Text(
                        peer?.name?.ifBlank { "设备" } ?: "设备",
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = Info,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        if (peer?.online == true) "在线 · 设备互聊" else "离线（消息会保存在服务端，上线后可看）",
                        fontSize = 10.sp,
                        color = if (peer?.online == true) Running else Faint,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (vm.peerMessages.isNotEmpty()) {
                    Text(
                        "清空",
                        fontSize = 12.sp,
                        color = Crashed,
                        modifier = Modifier
                            .clickable { confirmClearPeer = true }
                            .padding(horizontal = 6.dp, vertical = 4.dp),
                    )
                }
                if (peer != null) {
                    if (peer.acceptFiles) Pill("可收文件", Running) else Pill("只收消息", Faint)
                }
            }
            vm.peerNotice?.let { n ->
                Spacer(Modifier.height(2.dp))
                val bad = n.contains("不允许") || n.contains("失败") || n.contains("不能") ||
                    n.contains("无法") || n.contains("请先") || n.contains("未开启")
                Text(
                    n,
                    fontSize = 11.sp,
                    color = if (bad) Crashed else AccentDeep,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { vm.peerNotice = null }
                        .padding(vertical = 2.dp),
                )
            }
            Spacer(Modifier.height(4.dp))
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f),
                state = listState,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (vm.peerMessages.isEmpty()) {
                    item {
                        Column(
                            Modifier.fillMaxWidth().padding(top = 30.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text("还没有互聊消息", color = Muted, fontSize = 13.sp)
                            Text(
                                "和 ${peer?.name?.ifBlank { "对方" } ?: "对方"} 打个招呼吧",
                                color = Faint,
                                fontSize = 11.sp,
                            )
                        }
                    }
                }
                items(vm.peerMessages, key = { "peer_${it.id}" }) { m ->
                    PeerBubble(vm, m) { viewingImage = it }
                }
            }
            if (vm.peerBusy) {
                Text("正在发送文件 ${vm.peerSendProgress}%…", fontSize = 11.sp, color = AccentDeep)
            }
            if (vm.peerDownloadingId > 0) {
                Text("正在接收文件 ${vm.peerDownloadProgress}%…", fontSize = 11.sp, color = AccentDeep)
            }
            Spacer(Modifier.height(4.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = {
                    if (peer?.acceptFiles == true) {
                        runCatching {
                            pickImage.launch(
                                PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                            )
                        }.onFailure { vm.peerNotice = "打不开图片选择器：${it.message}" }
                    } else {
                        vm.peerNotice = "对方不允许文件"
                    }
                }) {
                    Icon(
                        Icons.Default.Image,
                        "发送图片",
                        tint = if (peer?.acceptFiles == true) Muted else Faint,
                        modifier = Modifier.size(20.dp),
                    )
                }
                IconButton(onClick = {
                    if (peer?.acceptFiles == true) {
                        val f = File(ctx.cacheDir, "peer_cam_${System.currentTimeMillis()}.jpg")
                        runCatching {
                            val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", f)
                            peerCameraUri = uri
                            takePicture.launch(uri)
                        }.onFailure { vm.peerNotice = "打不开相机：${it.message}" }
                    } else {
                        vm.peerNotice = "对方不允许文件"
                    }
                }) {
                    Icon(
                        Icons.Default.PhotoCamera,
                        "拍照发送",
                        tint = if (peer?.acceptFiles == true) Muted else Faint,
                        modifier = Modifier.size(20.dp),
                    )
                }
                IconButton(onClick = {
                    // 对方不允许文件时按需求直接提示，不再发起上传
                    val allow = peer?.acceptFiles == true
                    if (allow) {
                        pickFiles.launch(arrayOf("*/*"))
                    } else {
                        vm.peerNotice = "对方不允许文件"
                    }
                }) {
                    Icon(
                        Icons.Default.AttachFile,
                        "发送文件",
                        tint = if (peer?.acceptFiles == true) Muted else Faint,
                        modifier = Modifier.size(20.dp),
                    )
                }
                OutlinedTextField(
                    value = input,
                    onValueChange = { input = it },
                    modifier = Modifier.weight(1f),
                    placeholder = {
                        Text(
                            if (peer?.acceptFiles == true) "输入消息…" else "对方未允许文件，只能发消息…",
                            fontSize = 13.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    maxLines = 3,
                    shape = RoundedCornerShape(10.dp),
                )
                Spacer(Modifier.width(6.dp))
                IconButton(
                    onClick = {
                        if (input.isNotBlank()) {
                            vm.sendPeerText(input)
                            input = ""
                        }
                    },
                    modifier = Modifier.background(Accent, RoundedCornerShape(10.dp)),
                ) {
                    Icon(Icons.Default.Send, "发送", tint = Color.White, modifier = Modifier.size(18.dp))
                }
            }
        }
        Spacer(Modifier.height(8.dp))
    }
    viewingImage?.let { m -> PeerImageViewerDialog(vm, m) { viewingImage = null } }
    if (confirmClearPeer) {
        AlertDialog(
            onDismissRequest = { confirmClearPeer = false },
            title = { Text("清空本机聊天记录？", color = Info) },
            text = {
                Text(
                    "只删除这台设备上显示的聊天记录，不会删除服务端和其他设备上的记录；之后的新消息照常显示。无法撤销。",
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    confirmClearPeer = false
                    vm.clearPeerMessages(peerId)
                }) { Text("确认清空", color = Crashed) }
            },
            dismissButton = {
                TextButton(onClick = { confirmClearPeer = false }) { Text("取消", color = Muted) }
            },
        )
    }
}

/** 互聊文件按扩展名判断是不是图片（相机拍的临时文件固定 .jpg，相册选择保留原扩展名）。 */
private val PEER_IMAGE_EXTS = setOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "avif")

private fun isPeerImageName(name: String): Boolean {
    val ext = name.substringAfterLast('.', "").lowercase()
    return ext.isNotEmpty() && ext in PEER_IMAGE_EXTS
}

/** 互聊图片的本地预览缓存：同一 file_id + 大小复用，长度对不上（上次没下完）就重下。 */
private fun peerImageCacheFile(ctx: Context, f: PeerFileRef): File =
    File(ctx.cacheDir, "peer_img_${f.id}_${f.size}.cache")

private suspend fun loadPeerImage(vm: AppVm, ctx: Context, f: PeerFileRef, maxSide: Int): android.graphics.Bitmap {
    val file = peerImageCacheFile(ctx, f)
    if (!(file.exists() && f.size > 0 && file.length() == f.size)) {
        vm.api.downloadResume(
            urlPath = vm.api.peerFileUrl(f.id),
            dest = file,
            verifyPath = null,
        )
    }
    return withContext(Dispatchers.IO) { decodeImage(file, maxSide) }
        ?: throw IllegalStateException("图片解码失败（可能是不支持的格式）")
}

/** 互聊图片气泡缩略图：允许接收（或是我自己发的）时自动拉取到缓存并直接展示，点击看大图。 */
@Composable
private fun PeerImageThumb(vm: AppVm, f: PeerFileRef, onOpen: () -> Unit) {
    val ctx = LocalContext.current
    var bmp by remember(f.id) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var loading by remember(f.id) { mutableStateOf(true) }
    var err by remember(f.id) { mutableStateOf<String?>(null) }
    LaunchedEffect(f.id, f.size) {
        try {
            val b = loadPeerImage(vm, ctx, f, 720)
            bmp = b.asImageBitmap()
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            err = e.message ?: "加载失败"
        } finally {
            loading = false
        }
    }
    Box(
        Modifier
            .width(220.dp)
            .height(160.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(Color(0xFFF0F5EE))
            .clickable(enabled = bmp != null) { onOpen() },
        contentAlignment = Alignment.Center,
    ) {
        val img = bmp
        if (img != null) {
            Image(
                bitmap = img,
                contentDescription = f.name,
                modifier = Modifier.fillMaxSize(),
                contentScale = ContentScale.Crop,
            )
        } else if (loading) {
            CircularProgressIndicator(color = Accent, strokeWidth = 2.dp, modifier = Modifier.size(24.dp))
        } else {
            Column(Modifier.padding(8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Icon(Icons.Default.Image, null, tint = Muted, modifier = Modifier.size(24.dp))
                Spacer(Modifier.height(4.dp))
                Text(
                    "图片未加载：${err ?: "不可用"}",
                    fontSize = 10.sp,
                    color = Faint,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** 互聊图片全屏查看（双指缩放 1~6 倍；点右上角关闭）。 */
@Composable
private fun PeerImageViewerDialog(vm: AppVm, m: PeerMsg, onClose: () -> Unit) {
    val f = m.file ?: return
    val ctx = LocalContext.current
    var bmp by remember(m.id) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var loading by remember(m.id) { mutableStateOf(true) }
    var err by remember(m.id) { mutableStateOf<String?>(null) }
    var scale by remember(m.id) { mutableStateOf(1f) }
    LaunchedEffect(m.id) {
        try {
            val b = loadPeerImage(vm, ctx, f, 2400)
            bmp = b.asImageBitmap()
        } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException) throw e
            err = e.message ?: "加载失败"
        } finally {
            loading = false
        }
    }
    val transform = rememberTransformableState { zoom, _, _ ->
        scale = (scale * zoom).coerceIn(1f, 6f)
    }
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Box(Modifier.fillMaxSize().background(Color(0xF2000000)), contentAlignment = Alignment.Center) {
            val img = bmp
            if (img != null) {
                Image(
                    bitmap = img,
                    contentDescription = f.name,
                    modifier = Modifier
                        .fillMaxSize()
                        .padding(vertical = 48.dp)
                        .transformable(transform)
                        .graphicsLayer {
                            scaleX = scale
                            scaleY = scale
                        },
                    contentScale = ContentScale.Fit,
                )
            } else if (loading) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    CircularProgressIndicator(color = Accent)
                    Spacer(Modifier.height(8.dp))
                    Text("正在加载图片…", color = Color.White, fontSize = 12.sp)
                }
            } else {
                Column(Modifier.padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text("图片加载失败", color = Crashed, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.height(6.dp))
                    Text(err ?: "请稍后重试", color = Color.White, fontSize = 12.sp, textAlign = TextAlign.Center)
                }
            }
            Text(
                "关闭",
                color = Color.White,
                fontSize = 13.sp,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(16.dp)
                    .background(Color(0x66000000), RoundedCornerShape(16.dp))
                    .clickable { onClose() }
                    .padding(horizontal = 14.dp, vertical = 7.dp),
            )
            Text(
                f.name,
                color = Color.White,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.align(Alignment.BottomCenter).padding(16.dp),
            )
        }
    }
}

@Composable
private fun PeerBubble(vm: AppVm, m: PeerMsg, onOpenImage: (PeerMsg) -> Unit = {}) {
    val mine = m.from == vm.peerSelfId || (vm.peerSelfId.isBlank() && m.from.isBlank())
    val isFile = m.kind == "file"
    val f = m.file
    val isImage = isFile && f != null && isPeerImageName(f.name)
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = if (mine) Arrangement.End else Arrangement.Start,
    ) {
        Column(
            Modifier
                .widthIn(max = 330.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(if (mine) Color(0xFFE9F4E2) else Color.White)
                .padding(horizontal = 10.dp, vertical = 8.dp)
        ) {
            Text(
                if (mine) "我" else m.fromName.ifBlank { "其他设备" },
                fontSize = 10.sp,
                color = Faint,
            )
            if (isFile && f != null) {
                Spacer(Modifier.height(2.dp))
                if (isImage) {
                    if (mine || vm.peerAcceptFiles) {
                        PeerImageThumb(vm, f) { onOpenImage(m) }
                        Spacer(Modifier.height(3.dp))
                        Text(f.name, fontSize = 11.sp, color = Muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(humanSize(f.size), fontSize = 10.sp, color = Faint)
                    } else {
                        Text("图片：${f.name}", fontSize = 13.sp, color = Info, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        Text(humanSize(f.size), fontSize = 10.sp, color = Faint)
                    }
                } else {
                    Text("文件：${f.name}", fontSize = 13.sp, color = Info)
                    Text(humanSize(f.size), fontSize = 10.sp, color = Faint)
                }
                if (mine) {
                    Text("已发送", fontSize = 10.sp, color = Running)
                } else if (!vm.peerAcceptFiles) {
                    Text("本机未允许接收设备文件，无法下载", fontSize = 10.sp, color = Crashed)
                } else if (vm.peerDownloadingId == f.id) {
                    Text("正在接收 ${vm.peerDownloadProgress}%…", fontSize = 11.sp, color = AccentDeep)
                } else {
                    Text(
                        if (isImage) "保存到「下载/${vm.store.downloadSubdir}」" else "点击接收（保存到「下载/${vm.store.downloadSubdir}」）",
                        fontSize = 11.sp,
                        color = AccentDeep,
                        modifier = Modifier.clickable { vm.downloadPeerFile(m) },
                    )
                }
                m.text?.takeIf { it.isNotBlank() }?.let {
                    Spacer(Modifier.height(2.dp))
                    Text(it, fontSize = 12.sp, color = Info)
                }
            } else {
                m.text?.let { Text(it, fontSize = 13.sp, color = Info) }
            }
            Text(fmtTime(m.ts), fontSize = 9.sp, color = Faint)
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun MessageBubble(vm: AppVm, m: Message, onOpen: (Entry) -> Unit = {}) {
    val mine = m.from != "android"
    val who = when {
        m.from == "android" -> m.device.ifEmpty { "手机" }
        m.from == "pc" -> "电脑（本机）"
        else -> "系统"
    }
    val isFileMessage = m.kind == "file"
    val copyPayload = if (isFileMessage) m.file?.path.orEmpty() else m.text.orEmpty()
    val copyLabel = if (isFileMessage) "文件路径" else "消息内容"
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = if (mine) Arrangement.End else Arrangement.Start,
    ) {
        Surface(
            modifier = Modifier
                // 气泡宽度：手机 300dp，平板放宽到 460dp，长消息不用挤成一条
                .widthIn(max = LocalHcWindow.current.bubbleMax)
                // 长按整条消息也能复制，小按钮太难点；点击仍交给里面的链接
                .combinedClickable(
                    onClick = {},
                    onLongClick = { if (copyPayload.isNotBlank()) vm.copyText(copyPayload, copyLabel) },
                ),
            shape = RoundedCornerShape(14.dp),
            color = if (mine) Accent else CardWhite,
            border = if (mine) null else BorderStroke(1.dp, CardStroke),
            shadowElevation = if (mine) 0.dp else 2.dp,
        ) {
            Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(who, fontSize = 10.sp, color = if (mine) Color(0xFFDCEEDC) else Muted)
                    Spacer(Modifier.width(6.dp))
                    Text(hm(m.ts), fontSize = 9.sp, color = if (mine) Color(0xFFDCEEDC) else Faint)
                    Spacer(Modifier.weight(1f))
                    Text(
                        "📋 复制",
                        fontSize = 9.sp,
                        color = if (mine) Color.White else AccentDeep,
                        modifier = Modifier
                            .background(
                                if (mine) Color(0x22FFFFFF) else Mint,
                                RoundedCornerShape(7.dp),
                            )
                            .clickable { vm.copyText(copyPayload, copyLabel) }
                            .padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                    Spacer(Modifier.width(4.dp))
                    Text(
                        "🗑 删除",
                        fontSize = 9.sp,
                        color = if (mine) Color.White else Crashed,
                        modifier = Modifier
                            .background(
                                if (mine) Color(0x22FFFFFF) else Color(0xFFFDF2F2),
                                RoundedCornerShape(7.dp),
                            )
                            .clickable { vm.deleteMessage(m.id) }
                            .padding(horizontal = 6.dp, vertical = 2.dp),
                    )
                }
                Spacer(Modifier.height(3.dp))
                val f = m.file
                val pr = m.push
                if (m.kind == "push" && pr != null) {
                    // v1.37：电脑「下载到设备」下发文件在消息窗口里的卡片（服务端会同时
                    // 往会话里写一条 kind=push 消息，老客户端则退回显示文字摘要）。
                    val title = pr.title.ifBlank { "文件" }
                    val extra = buildString {
                        append(pr.files).append(" 个文件")
                        if (pr.dirs > 0) append(" · ").append(pr.dirs).append(" 个文件夹")
                        if (pr.bytes > 0) append(" · ").append(humanSize(pr.bytes))
                    }
                    Row(Modifier.padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            Icons.Default.Download,
                            null,
                            tint = if (mine) Color.White else Muted,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(8.dp))
                        Column(Modifier.weight(1f, fill = false)) {
                            Text(
                                "电脑下发了文件：$title",
                                fontSize = 13.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = if (mine) Color.White else Info,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Spacer(Modifier.height(2.dp))
                            Text(
                                "$extra · 保存在「下载」目录",
                                fontSize = 10.sp,
                                color = if (mine) Color(0xFFDCEEDC) else Faint,
                            )
                        }
                    }
                } else if (m.kind == "file" && f != null) {
                    val fileIcon = when (f.kind) {
                        "image" -> Icons.Default.Image
                        "audio" -> Icons.Default.Audiotrack
                        "video" -> Icons.Default.Movie
                        else -> Icons.Default.InsertDriveFile
                    }
                    Row(
                        Modifier
                            .clickable {
                                onOpen(
                                    Entry(
                                        name = f.name,
                                        path = f.path,
                                        isDir = false,
                                        size = f.size,
                                        kind = f.kind,
                                    )
                                )
                            }
                            .padding(vertical = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            fileIcon,
                            null,
                            tint = if (mine) Color.White else Muted,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            f.name,
                            fontSize = 13.sp,
                            color = if (mine) Color.White else Info,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            humanSize(f.size),
                            fontSize = 10.sp,
                            color = if (mine) Color(0xFFDCEEDC) else Faint,
                        )
                        Spacer(Modifier.width(2.dp))
                        Icon(
                            Icons.Default.KeyboardArrowRight,
                            "预览",
                            tint = if (mine) Color(0xFFDCEEDC) else Faint,
                            modifier = Modifier.size(14.dp),
                        )
                    }
                } else {
                    Text(
                        m.text ?: "",
                        fontSize = 13.5.sp,
                        color = if (mine) Color.White else Info,
                    )
                }
            }
        }
    }
}

@Composable
fun PlanBubble(vm: AppVm, p: PlanItem) {
    val statusColor = when {
        p.status == "失败" -> Crashed
        p.status == "上传中" -> Accent
        else -> Muted
    }
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Surface(
            modifier = Modifier.widthIn(max = LocalHcWindow.current.bubbleMax),
            shape = RoundedCornerShape(14.dp),
            color = Mint,
            border = BorderStroke(1.dp, CardStroke),
        ) {
            Column(Modifier.padding(horizontal = 12.dp, vertical = 9.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        when (p.kind) {
                            "file" -> "待上传文件"
                            else -> "待发送消息"
                        },
                        fontSize = 10.sp,
                        color = AccentDeep,
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(hm(p.ts), fontSize = 9.sp, color = Faint)
                    Spacer(Modifier.weight(1f))
                    Text(p.status, fontSize = 9.sp, color = statusColor)
                    Spacer(Modifier.width(4.dp))
                    Text(
                        "移除",
                        fontSize = 9.sp,
                        color = Crashed,
                        modifier = Modifier
                            .background(Color(0xFFFDF2F2), RoundedCornerShape(7.dp))
                            .clickable { vm.removePlanItem(p.id) }
                            .padding(horizontal = 5.dp, vertical = 2.dp),
                    )
                }
                Spacer(Modifier.height(3.dp))
                if (p.kind == "file") {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            Icons.Default.InsertDriveFile,
                            null,
                            tint = AccentDeep,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Column(Modifier.weight(1f)) {
                            Text(
                                p.name,
                                fontSize = 13.sp,
                                color = Info,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                if (p.dir.isEmpty()) "/" else "/${p.dir}",
                                fontSize = 9.sp,
                                color = Faint,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                } else {
                    Text(p.text, fontSize = 13.sp, color = Info)
                }
                if (p.reason.isNotEmpty()) {
                    Spacer(Modifier.height(3.dp))
                    Text(p.reason, fontSize = 10.sp, color = Crashed)
                }
                if (vm.online && p.status != "上传中" && p.status != "解压中" && p.status != "取消中") {
                    Text(
                        "重试",
                        fontSize = 10.sp,
                        color = Accent,
                        modifier = Modifier
                            .clickable { vm.flushOutbox() }
                            .padding(top = 2.dp),
                    )
                }
            }
        }
    }
}

// ===================================================================== 文件

internal val CATEGORIES = listOf(
    "" to "目录",
    "recent" to "最近7天",
    "image" to "图片",
    "video" to "视频",
    "archive" to "压缩包",
    "text" to "文本",
    "package" to "安装包",
)

@Composable
fun FilesScreen(vm: AppVm) {
    var path by remember { mutableStateOf("") }
    var query by remember { mutableStateOf("") }
    var category by remember { mutableStateOf("") }
    var entries by remember { mutableStateOf<List<Entry>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    var viewing by remember { mutableStateOf<Entry?>(null) }
    var renameTarget by remember { mutableStateOf<Entry?>(null) }
    var pendingDelete by remember { mutableStateOf<Entry?>(null) }
    var showNewDir by remember { mutableStateOf(false) }
    var newDirName by remember { mutableStateOf("") }
    var selecting by remember { mutableStateOf(false) }
    var confirmBatchDelete by remember { mutableStateOf(false) }
    // 服务端批量删除：一次删很多项时接口要跑一会儿，至少让用户看到「删到第几项」。
    var deleteProgress by remember { mutableStateOf<Pair<Int, Int>?>(null) }
    var uploadMenu by remember { mutableStateOf(false) }
    var gridMode by remember { mutableStateOf(false) }
    // 排序：new（默认，修改时间从新到旧）/ size / name；记在本地，下次进页面还是这个
    var sort by remember {
        mutableStateOf(vm.store.fileSort.takeIf { it == "size" || it == "name" } ?: "new")
    }
    val selected = remember { mutableStateListOf<String>() }
    // 本次上传选择：文件 + 文件夹可以混着加，最后一起入队（不打包）
    val stagedFiles = remember { mutableStateListOf<Uri>() }
    val stagedFolders = remember { mutableStateListOf<Uri>() }
    var showStaged by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()
    val gridState = rememberLazyGridState()
    // 换排序/换目录后等新数据到了再回第一条：LazyList 会按旧锚点（key）保持位置，
    // 提前滚会先滚旧列表，新列表一进来又把新排到最前的文件顶到可视区上方。
    var scrollTopPending by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current

    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris: List<Uri> ->
        // 先放进「本次选择」：用户可以继续追加一个文件夹，最后一起上传；
        // 不打包，文件和文件夹都逐个入队。
        if (uris.isNotEmpty()) {
            stagedFiles.addAll(uris)
            showStaged = true
        }
    }
    val folderPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri != null) {
            stagedFolders.add(uri)
            showStaged = true
        }
    }

    suspend fun reload(showLoading: Boolean = true) {
        // 服务端不在线时一个请求都不发：既不会闪「读取失败」，也不会每 6 秒刷一次空气
        if (!vm.online) {
            loading = false
            return
        }
        if (showLoading) loading = true
        val q = query.trim()
        if (q.isNotEmpty()) {
            runCatching { vm.api.search(q) }
                .onSuccess { entries = it.entries.byFresh(); vm.markOnlineForUi() }
                .onFailure {
                    if (it.isNetworkLike()) vm.markOfflineForUi()
                    else if (entries.isEmpty()) vm.error = "搜索失败：${it.message}"
                }
        } else if (category.isEmpty()) {
            // 上传/解压期间 Windows 目录可能被短暂占用：先重试一次，再保留旧列表，
            // 不把「读取目录失败」糊到用户脸上。
            var last: Throwable? = null
            for (attempt in 0..1) {
                val res = runCatching { vm.api.list(path, sort) }
                val e = res.exceptionOrNull()
                if (e == null) {
                    val list = res.getOrThrow().entries
                    // 新旧排序在客户端再按「修改/创建时间」稳一次：服务端返回顺序一致时无副作用
                    entries = if (sort == "new") list.byFresh() else list
                    vm.markOnlineForUi()
                    last = null
                    break
                }
                last = e
                if (!e.isNetworkLike()) delay(300L)
            }
            if (last != null) {
                if (last!!.isNetworkLike()) vm.markOfflineForUi()
                else if (entries.isEmpty()) vm.error = "读取目录失败：${last!!.message}"
            }
        } else {
            runCatching { vm.api.category(category) }
                .onSuccess { entries = it.entries.byFresh(); vm.markOnlineForUi() }
                .onFailure {
                    if (it.isNetworkLike()) vm.markOfflineForUi()
                    else if (entries.isEmpty()) vm.error = "读取分类失败：${it.message}"
                }
        }
        loading = false
    }

    // 在线时才自动刷新：进入页面刷一次，之后每 6 秒一次（服务端离线自动停）
    LaunchedEffect(path, category, query, sort, vm.online) {
        if (!vm.online) {
            loading = false
            return@LaunchedEffect
        }
        reload()
        while (true) {
            delay(6000)
            if (!vm.online) break
            reload(false)
        }
    }
    LaunchedEffect(vm.fsTick) {
        if (!vm.online) return@LaunchedEffect
        // 300ms 防抖：频发的 fsTick 会重启这个 effect，自动合并成一次刷新
        delay(300)
        reload(false)
    }
    // 换排序 / 换目录后等新列表就位再回到第一条
    LaunchedEffect(path, sort, category, query) {
        scrollTopPending = true
    }
    LaunchedEffect(entries) {
        if (scrollTopPending) {
            runCatching { listState.scrollToItem(0) }
            runCatching { gridState.scrollToItem(0) }
            scrollTopPending = false
        }
    }

    Column(Modifier.fillMaxSize()) {
        val queuedUploads = vm.outbox.filter {
            it.kind == "file" &&
                it.status != "上传中" && it.status != "取消中"
        }
        if (showStaged && (stagedFiles.isNotEmpty() || stagedFolders.isNotEmpty())) {
            HcCard(Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Upload, null, tint = Accent, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "本次选择：${stagedFiles.size} 个文件" +
                            if (stagedFolders.isNotEmpty()) " + ${stagedFolders.size} 个文件夹" else "",
                        fontSize = 13.sp,
                        color = Info,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = {
                        val files = stagedFiles.toList()
                        val folders = stagedFolders.toList()
                        stagedFiles.clear()
                        stagedFolders.clear()
                        showStaged = false
                        // 文件逐个入队；文件夹递归枚举后也逐个入队 —— 都不打包
                        if (files.isNotEmpty()) vm.uploadUris(files, path)
                        folders.forEach { vm.uploadFolder(it, path) }
                    }) { Text("开始上传", color = Accent) }
                    TextButton(onClick = {
                        stagedFiles.clear()
                        stagedFolders.clear()
                        showStaged = false
                    }) { Text("清空", color = Muted, fontSize = 12.sp) }
                }
                Text(
                    "文件夹会保留目录结构逐个上传、支持断点续传；网络切换只续传当前文件。",
                    fontSize = 10.sp,
                    color = Faint,
                )
                if (stagedFolders.isNotEmpty()) {
                    Text(
                        stagedFolders.joinToString("；") { it.lastPathSegment ?: "文件夹" },
                        fontSize = 10.sp,
                        color = Muted,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (queuedUploads.isNotEmpty()) {
            HcCard(Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Upload, null, tint = Muted, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "待上传 ${queuedUploads.size} 项",
                        fontSize = 13.sp,
                        color = Info,
                        modifier = Modifier.weight(1f),
                    )
                    if (vm.online) {
                        TextButton(onClick = { vm.flushOutbox() }) {
                            Text("立即上传", fontSize = 11.sp, color = Accent)
                        }
                    }
                }
                Text(
                    if (vm.online) "点「立即上传」或等待自动队列处理"
                    else "服务端不在线，已保留在计划任务，连接后自动上传",
                    fontSize = 10.sp,
                    color = if (vm.online) Faint else Crashed,
                )
            }
        }

        if (vm.pendingPush > 0) {
            HcCard(Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Download, null, tint = Accent, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "电脑下发了 ${vm.pendingPush} 个下载任务",
                        fontSize = 13.sp,
                        color = Info,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(onClick = { vm.cancelCurrentPush() }) {
                        Text("取消当前", fontSize = 11.sp, color = Crashed)
                    }
                }
                Text(
                    "正在逐文件断点续传；切换网络或退出重进都会接着下。",
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }

        if (!vm.online) {
            HcCard(Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Default.Wifi, null, tint = Crashed, modifier = Modifier.size(15.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "服务端不在线：文件页暂停自动刷新，恢复连接后自动同步",
                        fontSize = 11.sp,
                        color = Muted,
                    )
                }
            }
        }

        // 搜索框：在共享目录内递归查文件名/路径
        HcCard(Modifier.fillMaxWidth().padding(bottom = 6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Default.List, null, tint = Muted, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(8.dp))
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it; selected.clear() },
                    modifier = Modifier.weight(1f),
                    placeholder = { Text("搜索文件名或路径…", fontSize = 12.sp) },
                    singleLine = true,
                    shape = RoundedCornerShape(10.dp),
                    // 键盘上的「搜索」键 = 收起键盘看结果，不用再按返回键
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

        // 分类胶囊 + 排序（排序只对目录浏览生效；分类/搜索有自己的语义）
        Row(
            Modifier.fillMaxWidth().padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                Modifier.weight(1f).horizontalScroll(rememberScrollState()),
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
            if (category.isEmpty() && query.isEmpty()) {
                Spacer(Modifier.width(6.dp))
                FileSortMenu(sort) { picked ->
                    sort = picked
                    vm.store.fileSort = picked
                    selected.clear()
                }
            }
        }

        HcCard(Modifier.fillMaxWidth().weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (path.isNotEmpty() && category.isEmpty() && query.isEmpty() && !selecting) {
                    IconButton(onClick = { path = path.substringBeforeLast('/', "") }) {
                        Icon(Icons.Default.ArrowBack, "返回", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                }
                Text(
                    when {
                        query.isNotEmpty() -> "搜索：$query（${entries.size} 项）"
                        category.isEmpty() -> "/" + path
                        else -> "分类：" + (CATEGORIES.firstOrNull { it.first == category }?.second ?: category)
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
                    IconButton(onClick = {
                        if (vm.online) scope.launch { reload() }
                        else vm.notice = "服务端不在线，暂不刷新；恢复连接后自动刷新"
                    }) {
                        Icon(Icons.Default.Refresh, "刷新", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                    ViewModeButton(Icons.Default.List, "列表视图", !gridMode) { gridMode = false }
                    ViewModeButton(Icons.Default.GridView, "平铺视图", gridMode) { gridMode = true }
                    Box {
                        IconButton(onClick = { uploadMenu = true }) {
                            Icon(Icons.Default.Upload, "上传", tint = Accent, modifier = Modifier.size(18.dp))
                        }
                        DropdownMenu(expanded = uploadMenu, onDismissRequest = { uploadMenu = false }) {
                            DropdownMenuItem(
                                text = { Text("添加文件（可多选，可继续加文件夹）") },
                                leadingIcon = { Icon(Icons.Default.Upload, null) },
                                onClick = {
                                    uploadMenu = false
                                    picker.launch(arrayOf("*/*"))
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("可上传文件夹") },
                                leadingIcon = { Icon(Icons.Default.Folder, null) },
                                onClick = {
                                    uploadMenu = false
                                    folderPicker.launch(null)
                                },
                            )
                        }
                    }
                    IconButton(onClick = { selecting = true }) {
                        Icon(Icons.Default.Checklist, "多选", tint = Muted, modifier = Modifier.size(18.dp))
                    }
                }
            }

            if (loading) LinearProgressIndicator(Modifier.fillMaxWidth(), color = Accent, trackColor = Mint)

            deleteProgress?.let { (done, total) ->
                Text(
                    if (total > 0) "正在删除 $done/$total 项（已移入电脑回收站）…" else "正在删除…",
                    fontSize = 11.sp,
                    color = Muted,
                    modifier = Modifier.padding(horizontal = 2.dp, vertical = 4.dp),
                )
                LinearProgressIndicator(
                    progress = { if (total > 0) (done.toFloat() / total).coerceIn(0f, 1f) else 0f },
                    modifier = Modifier.fillMaxWidth().height(4.dp),
                    color = Crashed,
                    trackColor = Mint,
                )
            }

            if (!loading && entries.isEmpty()) {
                Text(
                    when {
                        !vm.online -> "服务端不在线，暂时没有可显示的列表；连接后自动刷新"
                        query.isNotEmpty() -> "没有匹配的文件或文件夹"
                        else -> "这里还没有文件"
                    },
                    color = Faint,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(vertical = 20.dp),
                )
            }

            val onClickEntry: (Entry) -> Unit = { e ->
                // 点列表项先把键盘收掉，别让输入法一直挡住半个屏幕
                focus.clearFocus(force = true)
                keyboard?.hide()
                if (selecting) {
                    if (selected.contains(e.path)) selected.remove(e.path) else selected.add(e.path)
                } else if (e.isDir && category.isEmpty()) {
                    path = e.path
                    query = ""
                } else if (e.kind == "dir") {
                    path = e.path
                    category = ""
                    query = ""
                } else {
                    viewing = e
                }
            }
            if (gridMode) {
                LazyVerticalGrid(
                    columns = GridCells.Adaptive(minSize = LocalHcWindow.current.gridMin),
                    state = gridState,
                    modifier = Modifier.weight(1f),
                    contentPadding = PaddingValues(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    gridItems(entries, key = { it.path }) { e ->
                        EntryCard(
                            e = e,
                            selecting = selecting,
                            checked = selected.contains(e.path),
                            onClick = { onClickEntry(e) },
                            onDownload = { vm.download(e.path, e.name, e.isDir) },
                            onDelete = { pendingDelete = e },
                            onRename = { renameTarget = e },
                            onEnterSelect = {
                                selecting = true
                                if (!selected.contains(e.path)) selected.add(e.path)
                            },
                        )
                    }
                }
            } else {
                LazyColumn(Modifier.weight(1f), state = listState) {
                    items(entries, key = { it.path }) { e ->
                        EntryRow(
                            e = e,
                            selecting = selecting,
                            checked = selected.contains(e.path),
                            onCheck = {
                                if (selected.contains(e.path)) selected.remove(e.path) else selected.add(e.path)
                            },
                            onClick = { onClickEntry(e) },
                            onDownload = { vm.download(e.path, e.name, e.isDir) },
                            onDelete = { pendingDelete = e },
                            onRename = { renameTarget = e },
                            onEnterSelect = {
                                selecting = true
                                if (!selected.contains(e.path)) selected.add(e.path)
                            },
                        )
                    }
                }
            }

            if (selecting && selected.isNotEmpty()) {
                HorizontalDivider(color = DividerC)
                Row(Modifier.fillMaxWidth().padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("已选 ${selected.size} 项", fontSize = 12.sp, color = Muted, modifier = Modifier.weight(1f))
                    TextButton(onClick = {
                        val picked = entries.filter { selected.contains(it.path) }
                        // 多选统一走 downloadMany：>1 项由服务端打包下载，并自动解外层
                        vm.downloadMany(picked)
                        selecting = false
                        selected.clear()
                    }) { Text("下载", color = Accent) }
                    TextButton(onClick = {
                        if (selected.isNotEmpty()) confirmBatchDelete = true
                    }) { Text("删除", color = Crashed) }
                }
            }
        }
        Spacer(Modifier.height(8.dp))
    }

    viewing?.let { e -> ViewerDialog(vm, e) { viewing = null } }

    if (showNewDir) {
        AlertDialog(
            onDismissRequest = { showNewDir = false },
            title = { Text("新建文件夹", color = Info) },
            text = { OutlinedTextField(newDirName, { newDirName = it }, label = { Text("名称") }, singleLine = true) },
            confirmButton = {
                TextButton(onClick = {
                    val name = newDirName.trim()
                    showNewDir = false
                    newDirName = ""
                    if (name.isNotEmpty()) {
                        scope.launch {
                            val p = if (path.isEmpty()) name else "$path/$name"
                            runCatching { vm.api.mkdir(p) }.onSuccess { reload() }
                                .onFailure { vm.error = "创建失败：${it.message}" }
                        }
                    }
                }) { Text("创建", color = Accent) }
            },
            dismissButton = { TextButton(onClick = { showNewDir = false }) { Text("取消", color = Muted) } },
        )
    }

    renameTarget?.let { target ->
        var name by remember(target) { mutableStateOf(target.name) }
        AlertDialog(
            onDismissRequest = { renameTarget = null },
            title = { Text("重命名", color = Info) },
            text = { OutlinedTextField(name, { name = it }, singleLine = true) },
            confirmButton = {
                TextButton(onClick = {
                    val n = name.trim()
                    renameTarget = null
                    if (n.isNotEmpty() && n != target.name) {
                        scope.launch {
                            val to = if (path.isEmpty()) n else "$path/$n"
                            runCatching { vm.api.rename(target.path, to) }.onSuccess { reload() }
                                .onFailure { vm.error = "重命名失败：${it.message}" }
                        }
                    }
                }) { Text("确定", color = Accent) }
            },
            dismissButton = { TextButton(onClick = { renameTarget = null }) { Text("取消", color = Muted) } },
        )
    }

    pendingDelete?.let { target ->
        ConfirmDialog(
            title = "删除文件",
            message = "将「${target.name}」移入电脑回收站，引用它的文件消息也会一起删除。",
            onConfirm = {
                pendingDelete = null
                scope.launch {
                    deleteProgress = 0 to 1
                    try {
                        runCatching { vm.api.delete(target.path) }
                            .onSuccess {
                                deleteProgress = 1 to 1
                                vm.notice = "已删除 ${target.name}"
                                reload()
                            }
                            .onFailure { vm.error = "删除失败：${it.message}" }
                    } finally {
                        deleteProgress = null
                    }
                }
            },
            onDismiss = { pendingDelete = null },
        )
    }

    if (confirmBatchDelete) {
        val count = selected.size
        ConfirmDialog(
            title = "删除所选文件？",
            message = "将删除 $count 项（移入电脑回收站），引用它们的文件消息也会一起删除。",
            onConfirm = {
                val paths = selected.toList()
                selected.clear()
                selecting = false
                confirmBatchDelete = false
                scope.launch {
                    deleteProgress = 0 to paths.size
                    var failed = 0
                    try {
                        // 每 8 项一批：比一次发几百个路径更快给出「删到哪了」，
                        // 又不至于每个文件都多开一次 HTTP 往返。
                        val batch = 8
                        var i = 0
                        while (i < paths.size) {
                            val part = paths.subList(i, minOf(i + batch, paths.size))
                            if (runCatching { vm.api.deleteMany(part) }.isFailure) failed += part.size
                            i += part.size
                            deleteProgress = i to paths.size
                        }
                        reload()
                        if (failed > 0) {
                            vm.error = "删除结束：$failed 项失败（可能被占用或没有权限）"
                        } else {
                            vm.notice = "已删除 ${paths.size} 项（已移入电脑回收站）"
                        }
                    } finally {
                        deleteProgress = null
                    }
                }
            },
            onDismiss = { confirmBatchDelete = false },
        )
    }
}

private fun sortLabel(sort: String) = when (sort) {
    "size" -> "大小"
    "name" -> "名称"
    else -> "新旧"
}

/** 共享文件页排序：新旧（默认，修改时间从新到旧）/ 大小 / 名称。 */
@Composable
internal fun FileSortMenu(sort: String, onPick: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier
                .clip(RoundedCornerShape(16.dp))
                .background(Mint)
                .clickable { open = true }
                .padding(horizontal = 10.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Default.Sort, "排序", tint = AccentDeep, modifier = Modifier.size(14.dp))
            Spacer(Modifier.width(4.dp))
            Text(sortLabel(sort), fontSize = 11.sp, color = AccentDeep)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            listOf(
                "new" to "新旧（从新到旧）",
                "size" to "大小（大到小）",
                "name" to "名称（自然序）",
            ).forEach { (k, label) ->
                DropdownMenuItem(
                    text = {
                        Text(
                            if (sort == k) "✓ $label" else label,
                            fontSize = 12.sp,
                            color = if (sort == k) Accent else Info,
                        )
                    },
                    onClick = { open = false; onPick(k) },
                )
            }
        }
    }
}

@Composable
internal fun ViewModeButton(
    icon: ImageVector,
    label: String,
    active: Boolean,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .size(32.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(if (active) Accent else Color.Transparent)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, label, tint = if (active) Color.White else Muted, modifier = Modifier.size(18.dp))
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun EntryRow(
    e: Entry,
    selecting: Boolean,
    checked: Boolean,
    onCheck: () -> Unit,
    onClick: () -> Unit,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
    onRename: () -> Unit,
    onEnterSelect: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Column {
        Box {
            Row(
                Modifier
                    .fillMaxWidth()
                    .combinedClickable(
                        onClick = onClick,
                        onLongClick = { if (!selecting) menu = true },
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
                            if (e.isDir) Icons.Default.Folder else Icons.Default.InsertDriveFile,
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
                        if (e.isDir) "文件夹 · 可下载" else humanSize(e.size),
                        fontSize = 10.sp,
                        color = Faint,
                    )
                }
            }
            // 长按（右键）菜单：删除只从这里进，行尾不再放按钮
            Box(Modifier.align(Alignment.CenterEnd).size(1.dp)) {
                EntryMenu(
                    expanded = menu,
                    onDismiss = { menu = false },
                    e = e,
                    onDownload = onDownload,
                    onRename = onRename,
                    onDelete = onDelete,
                    onEnterSelect = onEnterSelect,
                )
            }
        }
        HorizontalDivider(color = DividerC)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun EntryCard(
    e: Entry,
    selecting: Boolean,
    checked: Boolean,
    onClick: () -> Unit,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
    onRename: () -> Unit,
    onEnterSelect: () -> Unit,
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
                    onLongClick = { if (!selecting) menu = true },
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
                        if (e.isDir) Icons.Default.Folder else Icons.Default.InsertDriveFile,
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
            EntryMenu(
                expanded = menu,
                onDismiss = { menu = false },
                e = e,
                onDownload = onDownload,
                onRename = onRename,
                onDelete = onDelete,
                onEnterSelect = onEnterSelect,
            )
        }
    }
}

@Composable
private fun EntryMenu(
    expanded: Boolean,
    onDismiss: () -> Unit,
    e: Entry,
    onDownload: () -> Unit,
    onRename: () -> Unit,
    onDelete: () -> Unit,
    onEnterSelect: () -> Unit,
) {
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        DropdownMenuItem(
            text = { Text(if (e.isDir) "下载文件夹" else "下载") },
            leadingIcon = { Icon(Icons.Default.Download, null) },
            onClick = { onDismiss(); onDownload() },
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

// ===================================================================== 预览 / 编辑

internal fun kindIcon(kind: String) = when (kind) {
    "image" -> Icons.Default.Image
    "audio" -> Icons.Default.Audiotrack
    "video" -> Icons.Default.Movie
    "text" -> Icons.Default.Edit
    else -> Icons.Default.InsertDriveFile
}

internal fun kindLabel(kind: String) = when (kind) {
    "image" -> "图片"
    "audio" -> "音频"
    "video" -> "视频"
    "text" -> "文本"
    else -> "文件"
}

/**
 * 全屏：Activity 转横屏 + 隐藏系统栏；退出时还原，绝不留横屏锁。
 * 注意 Dialog 是独立窗口，系统栏显隐必须作用在 Dialog 的 window 上，
 * 只改 Activity 的 window 的话，状态栏/导航栏还压在画面顶上。
 */
@Composable
private fun FullscreenEffect(enabled: Boolean) {
    val view = LocalView.current
    val ctx = LocalContext.current
    val activity = remember(ctx) { ctx.findActivity() }
    val window = remember(view) {
        (view.parent as? DialogWindowProvider)?.window ?: activity?.window
    }
    DisposableEffect(enabled, window) {
        if (enabled && window != null) {
            activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            WindowInsetsControllerCompat(window, window.decorView).apply {
                systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                hide(WindowInsetsCompat.Type.systemBars())
            }
        }
        onDispose {
            if (window != null) {
                WindowInsetsControllerCompat(window, window.decorView)
                    .show(WindowInsetsCompat.Type.systemBars())
            }
            activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        }
    }
}

private fun Context.findActivity(): Activity? {
    var c: Context? = this
    while (c is ContextWrapper) {
        if (c is Activity) return c
        c = c.baseContext
    }
    return null
}

@Composable
fun ViewerDialog(vm: AppVm, e: Entry, onClose: () -> Unit) {
    var textDirty by remember(e.path) { mutableStateOf(false) }
    var confirmClose by remember { mutableStateOf(false) }
    // 图片/视频可以全屏横屏看；文本编辑器不进这个模式（横屏 + 输入法很难用）
    val canFullscreen = e.kind == "image" || e.kind == "video"
    var fullscreen by remember(e.path) { mutableStateOf(false) }
    val immersive = canFullscreen && fullscreen
    val requestClose = {
        if (textDirty) confirmClose = true else onClose()
    }
    // 全屏时返回键先退出全屏，别一按就把整个预览关了
    BackHandler(enabled = immersive) { fullscreen = false }
    Dialog(
        onDismissRequest = requestClose,
        properties = DialogProperties(
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
        ),
    ) {
        Surface(
            Modifier
                .fillMaxSize()
                .then(
                    if (immersive) Modifier else Modifier.windowInsetsPadding(WindowInsets.safeDrawing),
                ),
            color = BgTop,
        ) {
            // 全屏＝横屏 + 隐藏系统栏；退出/关窗时自动还原，不会把 App 锁在横屏
            FullscreenEffect(immersive)
            Box(Modifier.fillMaxSize()) {
                Column(Modifier.fillMaxSize()) {
                    if (!immersive) {
                        Row(
                            Modifier.fillMaxWidth().background(CardWhite)
                                .padding(horizontal = 4.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            IconButton(onClick = requestClose) {
                                Icon(Icons.Default.Close, "关闭", tint = Info)
                            }
                            Box(
                                Modifier.size(32.dp).background(Mint, RoundedCornerShape(10.dp)),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(kindIcon(e.kind), null, tint = AccentDeep, modifier = Modifier.size(17.dp))
                            }
                            Spacer(Modifier.width(10.dp))
                            Column(Modifier.weight(1f)) {
                                Text(
                                    e.name,
                                    fontSize = 14.sp,
                                    color = Info,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    "${kindLabel(e.kind)} · ${humanSize(e.size)}",
                                    fontSize = 10.sp,
                                    color = Faint,
                                )
                            }
                            if (canFullscreen) {
                                IconButton(onClick = { fullscreen = true }) {
                                    Icon(Icons.Default.Fullscreen, "全屏横屏", tint = AccentDeep)
                                }
                            }
                            IconButton(onClick = { vm.download(e.path, e.name) }) {
                                Icon(Icons.Default.Download, "下载", tint = Accent)
                            }
                        }
                        HorizontalDivider(color = DividerC)
                    }
                    Box(Modifier.fillMaxSize()) {
                        when (e.kind) {
                            "image" -> ImageViewer(vm, e)
                            "text" -> TextViewer(vm, e) { textDirty = it }
                            "video", "audio" -> MediaViewer(vm, e)
                            "pdf" -> SimpleMessage("PDF 请下载后打开")
                            else -> {
                                // 服务端把生僻扩展名归到 other；只要名字像文本，就让编辑器直接打开
                                if (localTextLikeName(e.name)) TextViewer(vm, e) { textDirty = it }
                                else SimpleMessage("不支持预览，请下载（${humanSize(e.size)}）")
                            }
                        }
                    }
                }
                // 全屏时标题栏收起来了，右上角留个半透明退出键，不挡画面
                if (immersive) {
                    Box(
                        Modifier.align(Alignment.TopEnd).displayCutoutPadding().padding(12.dp)
                            .size(38.dp)
                            .background(Color(0x66000000), CircleShape)
                            .clickable { fullscreen = false },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            Icons.Default.FullscreenExit,
                            "退出全屏",
                            tint = Color.White,
                            modifier = Modifier.size(20.dp),
                        )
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

/**
 * 手机同样有硬解/软解：MediaCodec 里既有 SoC 的硬件解码器，也有系统自带的软件解码器。
 * auto 用 ExoPlayer 默认排序；hardware/software 只把对应解码器排到前面，
 * 找不到时仍保留全部候选（交给 ExoPlayer 回退），避免某些编码直接播不了。
 */
@androidx.annotation.OptIn(markerClass = [UnstableApi::class])
private fun videoCodecSelector(mode: String): MediaCodecSelector {
    if (mode != "hardware" && mode != "software") return MediaCodecSelector.DEFAULT
    return MediaCodecSelector { mimeType, requiresSecureDecoder, requiresTunnelingDecoder ->
        val all = MediaCodecSelector.DEFAULT.getDecoderInfos(
            mimeType,
            requiresSecureDecoder,
            requiresTunnelingDecoder,
        )
        val preferHardware = mode == "hardware"
        val preferred = all.filter { info ->
            if (preferHardware) {
                info.hardwareAccelerated && !info.softwareOnly
            } else {
                info.softwareOnly || !info.hardwareAccelerated
            }
        }
        if (preferred.isEmpty()) all else preferred + all.filterNot { it in preferred }
    }
}

@androidx.annotation.OptIn(markerClass = [UnstableApi::class])
@Composable
fun MediaViewer(vm: AppVm, e: Entry) {
    val ctx = LocalContext.current
    val app = ctx.applicationContext
    val isVideo = e.kind == "video"
    var playing by remember { mutableStateOf(false) }
    var posMs by remember { mutableStateOf(0L) }
    var durMs by remember { mutableStateOf(0L) }
    var state by remember { mutableStateOf(Player.STATE_IDLE) }
    var err by remember { mutableStateOf<String?>(null) }
    var muted by remember { mutableStateOf(false) }

    val player = remember(e.path) {
        val http = OkHttpDataSource.Factory(vm.api.client)
            .setDefaultRequestProperties(mapOf("Authorization" to "Bearer ${vm.api.token}"))
        val ds = DefaultDataSource.Factory(app, http)
        // 视频解码偏好：auto 交给 ExoPlayer；hardware/software 只调整候选顺序
        val renderers = DefaultRenderersFactory(app)
            .setEnableDecoderFallback(true)
            .setMediaCodecSelector(videoCodecSelector(vm.store.videoDecoder))
        // 网络流式播放的缓冲策略：局域网带宽够，真正坑人的是「服务端硬盘偶尔
        // 卡一下 / Wi-Fi 抖一下」。默认 50 秒最小缓冲是按本地文件想的，
        // 这里放宽到「最多 2 分钟、至少 20 秒」，播的时候提前往下读，
        // 短期抖动就不会再来一次「重新缓冲 → 画面跳一秒」。
        val loadControl = DefaultLoadControl.Builder()
            .setBufferDurationsMs(
                20_000, // 最小缓冲
                120_000, // 最大缓冲
                2_500, // 起播前至少攒够
                4_000, // 卡顿后重新起播前至少攒够
            )
            .setBackBuffer(30_000, true)
            .build()
        ExoPlayer.Builder(app, renderers)
            .setMediaSourceFactory(DefaultMediaSourceFactory(ds))
            .setLoadControl(loadControl)
            .build()
            .apply {
                setMediaItem(MediaItem.fromUri(vm.api.rawUrl(e.path)))
                // 拔耳机/蓝牙断开时自动暂停，别在口袋里外放
                setHandleAudioBecomingNoisy(true)
                prepare()
                playWhenReady = true
            }
    }

    DisposableEffect(e.path) {
        onDispose { player.release() }
    }

    // 退到后台就暂停：后台继续解码既耗电又会跟别的播放器抢解码器
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(player, lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) player.pause()
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }

    DisposableEffect(player) {
        val listener = object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                playing = isPlaying
            }

            override fun onPlaybackStateChanged(playbackState: Int) {
                state = playbackState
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
            delay(200)
        }
    }

    val seekTo: (Long) -> Unit = { target ->
        val t = target.coerceIn(0L, if (durMs > 0) durMs else Long.MAX_VALUE)
        player.seekTo(t)
        posMs = t
    }
    val skip: (Long) -> Unit = { delta ->
        seekTo(player.currentPosition + delta)
    }
    val toggle: () -> Unit = {
        if (playing) {
            player.pause()
        } else {
            if (player.playbackState == Player.STATE_ENDED) player.seekTo(0)
            player.play()
        }
    }
    val toggleMute: () -> Unit = {
        muted = !muted
        player.volume = if (muted) 0f else 1f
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

            if (state == Player.STATE_BUFFERING && err == null) {
                CircularProgressIndicator(Modifier.align(Alignment.Center), color = Accent)
            }

            if (err != null) {
                PlayerErrorBox(err!!) {
                    err = null
                    player.prepare()
                    player.play()
                }
            } else if (!playing && state != Player.STATE_BUFFERING) {
                Box(
                    Modifier.align(Alignment.Center).size(70.dp)
                        .background(Color(0xE6FFFFFF), CircleShape)
                        .clickable { toggle() },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Default.PlayArrow, "播放", tint = AccentDeep, modifier = Modifier.size(38.dp))
                }
            }

            Box(
                Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                    .background(Brush.verticalGradient(listOf(Color.Transparent, Color(0xE6000000))))
                    .padding(horizontal = 14.dp, vertical = 12.dp),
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
                    onSkip = skip,
                    onMute = toggleMute,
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
                    ) {
                        Icon(Icons.Default.Audiotrack, null, tint = AccentDeep, modifier = Modifier.size(30.dp))
                    }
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
                    onSkip = skip,
                    onMute = toggleMute,
                )
                if (err != null) {
                    Spacer(Modifier.height(10.dp))
                    Text("播放失败：${err}", fontSize = 11.sp, color = Crashed)
                }
                Spacer(Modifier.height(4.dp))
                Text("网络流式播放 · 拖动进度条可跳转", fontSize = 10.sp, color = Faint)
            }
        }
    }
}

@Composable
internal fun PlayerControls(
    playing: Boolean,
    posMs: Long,
    durMs: Long,
    muted: Boolean,
    dark: Boolean,
    enabled: Boolean,
    onToggle: () -> Unit,
    onSeek: (Long) -> Unit,
    onSkip: (Long) -> Unit,
    onMute: () -> Unit,
) {
    var dragFrac by remember { mutableStateOf<Float?>(null) }
    val fg = if (dark) Color.White else Info
    val sub = if (dark) Color(0xCCFFFFFF) else Muted
    val track = if (dark) Color(0x33FFFFFF) else Mint
    val frac = if (durMs > 0) (posMs.toFloat() / durMs).coerceIn(0f, 1f) else 0f
    val shown = dragFrac ?: frac
    val showMs = if (dragFrac != null && durMs > 0) (shown * durMs).toLong() else posMs

    Slider(
        value = shown,
        onValueChange = { dragFrac = it },
        onValueChangeFinished = {
            val f = dragFrac
            dragFrac = null
            if (f != null && durMs > 0) onSeek((f * durMs).toLong())
        },
        enabled = enabled && durMs > 0,
        modifier = Modifier.fillMaxWidth(),
        colors = SliderDefaults.colors(
            thumbColor = Accent,
            activeTrackColor = Accent,
            inactiveTrackColor = track,
            disabledThumbColor = if (dark) Color(0x66FFFFFF) else Faint,
            disabledActiveTrackColor = track,
            disabledInactiveTrackColor = track,
        ),
    )
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(fmtTime(showMs), fontSize = 10.sp, color = sub)
        Spacer(Modifier.weight(1f))
        Text(fmtTime(durMs), fontSize = 10.sp, color = sub)
        Spacer(Modifier.width(4.dp))
        IconButton(onClick = onMute, enabled = enabled, modifier = Modifier.size(28.dp)) {
            Icon(
                if (muted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                if (muted) "取消静音" else "静音",
                tint = fg,
                modifier = Modifier.size(16.dp),
            )
        }
    }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = { onSkip(-10_000L) }, enabled = enabled) {
            Icon(Icons.Default.Replay10, "后退 10 秒", tint = fg, modifier = Modifier.size(24.dp))
        }
        Spacer(Modifier.weight(1f))
        Box(
            Modifier.size(54.dp).background(if (enabled) Accent else Faint, CircleShape)
                .clickable(enabled = enabled) { onToggle() },
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                if (playing) Icons.Default.Pause else Icons.Default.PlayArrow,
                if (playing) "暂停" else "播放",
                tint = Color.White,
                modifier = Modifier.size(30.dp),
            )
        }
        Spacer(Modifier.weight(1f))
        IconButton(onClick = { onSkip(10_000L) }, enabled = enabled) {
            Icon(Icons.Default.Forward10, "前进 10 秒", tint = fg, modifier = Modifier.size(24.dp))
        }
    }
}

@Composable
private fun PlayerErrorBox(message: String, onRetry: () -> Unit) {
    Column(
        Modifier.fillMaxSize().background(Color(0xCC0D1410)).padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("播放失败", color = Color.White, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(6.dp))
        Text(
            message,
            color = Color(0xCCFFFFFF),
            fontSize = 11.sp,
            textAlign = TextAlign.Center,
            maxLines = 4,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(14.dp))
        Button(
            onClick = onRetry,
            shape = RoundedCornerShape(10.dp),
            colors = ButtonDefaults.buttonColors(containerColor = Accent),
        ) { Text("重试") }
    }
}

private fun fmtTime(ms: Long): String {
    if (ms <= 0) return "00:00"
    val total = ms / 1000
    val h = total / 3600
    val m = (total % 3600) / 60
    val s = total % 60
    return if (h > 0) {
        String.format(Locale.US, "%d:%02d:%02d", h, m, s)
    } else {
        String.format(Locale.US, "%02d:%02d", m, s)
    }
}

@Composable
fun SimpleMessage(text: String) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Text(text, color = Muted, modifier = Modifier.padding(24.dp))
    }
}

@Composable
fun ImageViewer(vm: AppVm, e: Entry) {
    val ctx = LocalContext.current
    val handler = remember { Handler(Looper.getMainLooper()) }
    var bmp by remember { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var dims by remember { mutableStateOf(0 to 0) }
    var err by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(true) }
    var progress by remember { mutableStateOf(0f) }
    var scale by remember { mutableStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var box by remember { mutableStateOf(IntSize.Zero) }

    LaunchedEffect(e.path) {
        var tmp: File? = null
        try {
            // 走流式下载（支持 Range / 进度），避免整张图先塞进一个 ByteArray
            val f = File(ctx.cacheDir, "img_${Integer.toHexString(e.path.hashCode())}.cache")
            tmp = f
            vm.api.downloadResume(
                "/api/fs/raw?path=${enc(e.path)}",
                f,
                onProgress = { done, total ->
                    if (total > 0) {
                        handler.post { progress = (done.toFloat() / total).coerceIn(0f, 1f) }
                    }
                },
                verifyPath = e.path,
            )
            val b = withContext(Dispatchers.IO) { decodeImage(f) }
                ?: throw IllegalStateException("图片解码失败（可能是不支持的格式）")
            dims = b.width to b.height
            bmp = b.asImageBitmap()
        } catch (ex: Exception) {
            err = ex.message ?: "加载失败"
        } finally {
            loading = false
            runCatching { tmp?.delete() }
        }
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
        val img = bmp
        if (img != null) {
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
                            }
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
                Image(
                    bitmap = img,
                    contentDescription = e.name,
                    modifier = Modifier.fillMaxSize(),
                    contentScale = ContentScale.Fit,
                )
            }
        }

        if (loading) {
            Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally) {
                CircularProgressIndicator(color = Accent)
                Spacer(Modifier.height(10.dp))
                Text(
                    if (progress > 0f) "加载中 ${(progress * 100).toInt()}%" else "正在加载…",
                    fontSize = 12.sp,
                    color = Muted,
                )
            }
        }

        err?.let { m ->
            Column(
                Modifier.align(Alignment.Center).padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("图片加载失败", color = Crashed, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(6.dp))
                Text(m, color = Muted, fontSize = 12.sp, textAlign = TextAlign.Center)
            }
        }

        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 8.dp)
                .background(Color(0xE6FFFFFF), RoundedCornerShape(14.dp))
                .padding(horizontal = 12.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                if (dims.first > 0) "${dims.first} × ${dims.second} · ${humanSize(e.size)}" else humanSize(e.size),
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

internal fun decodeImage(f: File, maxSide: Int = 2400): Bitmap? {
    if (Build.VERSION.SDK_INT >= 28) {
        return runCatching {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(f)) { decoder, info, _ ->
                var sample = 1
                while (info.size.width / sample > maxSide || info.size.height / sample > maxSide) sample *= 2
                decoder.setTargetSampleSize(sample)
                decoder.isMutableRequired = false
            }
        }.getOrNull()
    }
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(f.absolutePath, bounds)
    var sample = 1
    while (bounds.outWidth / sample > maxSide || bounds.outHeight / sample > maxSide) sample *= 2
    return BitmapFactory.decodeFile(
        f.absolutePath,
        BitmapFactory.Options().apply { inSampleSize = sample },
    )
}

@Composable
fun TextViewer(vm: AppVm, e: Entry, onDirtyChange: (Boolean) -> Unit = {}) {
    TextEditor(vm, serverTextDoc(vm, e), onDirtyChange)
}

// ===================================================================== 设置

// ===================================================================== 远程桌面

/** 远程页：未连接时是状态/画质设置，连接后整页让给画面。 */
@Composable
fun RemoteScreen(vm: AppVm) {
    val r = vm.remote
    val view = LocalView.current
    val owner = LocalLifecycleOwner.current
    // 远程操作时别让屏幕自动熄灭。
    DisposableEffect(Unit) {
        view.keepScreenOn = true
        onDispose { view.keepScreenOn = false }
    }
    // 进入页面时拉一次电脑端状态（是否开启、本设备是否被勾选、屏幕尺寸）。
    LaunchedEffect(vm.paired, vm.online, vm.connectionKind) {
        if (vm.paired && vm.online && vm.api.base.isNotEmpty()) vm.refreshRemoteInfo()
    }
    // 离开页面 / 退到后台都断开：远程桌面不留在后台偷偷收画面。
    DisposableEffect(Unit) {
        onDispose { r.stop() }
    }
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) r.disconnect()
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }

    Column(Modifier.fillMaxSize()) {
        if (!vm.paired) {
            Column(
                Modifier.fillMaxSize().padding(horizontal = 14.dp)
                    .verticalScroll(rememberScrollState()),
            ) {
                Spacer(Modifier.height(8.dp))
                HcCard(Modifier.fillMaxWidth()) {
                    Text("远程桌面", fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = Info)
                    Spacer(Modifier.height(6.dp))
                    Text(
                        "远程控制只在已配对设备上用。先完成配对，再回电脑「设备 → 已配对」勾选「允许远程控制」。",
                        fontSize = 12.sp,
                        color = Muted,
                    )
                    Spacer(Modifier.height(12.dp))
                    Button(
                        onClick = { vm.backToPairing() },
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Accent),
                    ) { Text("去配对", color = Color.White) }
                }
            }
        } else if (!r.sessionActive) {
            RemoteLobby(vm)
        } else {
            // 会话画面由 HcApp 顶层那层 RemoteFullscreen 负责全屏显示，这里只是占位。
            Box(Modifier.fillMaxSize().background(Color.Black))
        }
    }
}

@Composable
private fun RemoteLobby(vm: AppVm) {
    val r = vm.remote
    val info = r.info
    val limits = info?.limits
    var showAdvanced by remember { mutableStateOf(false) }
    Column(
        Modifier.fillMaxSize().padding(horizontal = 14.dp)
            .verticalScroll(rememberScrollState()),
    ) {
        Spacer(Modifier.height(8.dp))
        HcCard(Modifier.fillMaxWidth()) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("远程桌面", fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = Info)
                Spacer(Modifier.width(8.dp))
                when {
                    r.loadingInfo -> Pill("读取中", Color(0xFFE2B038))
                    info == null -> Pill("未就绪", Faint)
                    !info.enabled -> Pill("电脑已关闭", Crashed)
                    !info.allowed -> Pill("本设备未授权", Color(0xFFE2B038))
                    !info.available -> Pill("电脑无桌面", Crashed)
                    else -> Pill("可连接", Running)
                }
            }
            Spacer(Modifier.height(6.dp))
            Text(
                "连接的就是电脑上那个 HTTPS 端口（局域网 / DDNS / frp 地址都行），不需要额外映射端口。",
                fontSize = 11.sp,
                color = Muted,
            )
            if (info != null) {
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    info.screen?.let { s ->
                        Pill("${s.w}×${s.h}", Faint)
                    }
                    if (info.monitors.size > 1) Pill("${info.monitors.size} 台显示器", Faint)
                    if (info.sessions.isNotEmpty()) Pill("本设备已在远程", Color(0xFFE2B038))
                    else if (info.busy) Pill("电脑会话已满", Crashed)
                    if (!info.inputEnabled) Pill("仅查看", Color(0xFFE2B038))
                }
            }
            if (r.error != null) {
                Spacer(Modifier.height(8.dp))
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp))
                        .background(Color(0xFFFFF6E0))
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                ) {
                    Text(r.error ?: "", fontSize = 11.sp, color = Color(0xFF8A6A12))
                }
            }
            Spacer(Modifier.height(12.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Button(
                    onClick = {
                        if (info == null || !info.enabled || !info.allowed || !info.available) {
                            vm.refreshRemoteInfo()
                        } else {
                            vm.connectRemote()
                        }
                    },
                    enabled = !r.loadingInfo && !r.connecting && info?.busy != true,
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Accent),
                ) {
                    if (r.connecting) {
                        CircularProgressIndicator(
                            Modifier.size(16.dp),
                            color = Color.White,
                            strokeWidth = 2.dp,
                        )
                        Spacer(Modifier.width(8.dp))
                        Text("连接中…", color = Color.White)
                    } else {
                        Text(
                            when {
                                info?.busy == true -> "电脑端会话已满"
                                info?.enabled == true && info.allowed && info.available -> "连接电脑桌面"
                                else -> "重新检查"
                            },
                            color = Color.White,
                        )
                    }
                }
                Spacer(Modifier.width(8.dp))
                TextButton(onClick = { vm.refreshRemoteInfo() }, enabled = !r.loadingInfo) {
                    Text("刷新状态", fontSize = 12.sp, color = AccentDeep)
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        HcCard(Modifier.fillMaxWidth()) {
            Text("画面设置", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Info)
            Spacer(Modifier.height(8.dp))
            Row(
                Modifier.horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val cur = r.currentPreset()
                listOf("smooth" to "流畅", "balanced" to "均衡", "hd" to "高清").forEach { (id, label) ->
                    RemoteChip(label, active = cur == id) { r.applyPreset(id) }
                }
            }
            Spacer(Modifier.height(8.dp))
            Text(
                "帧率 ${r.fps}fps · 码率 ${String.format(Locale.US, "%.1f", r.bitrate / 1000.0)} Mbps · " +
                    (if (r.viewWidth <= 0) "画面自适应" else "宽度 ${r.viewWidth}px"),
                fontSize = 11.sp,
                color = Muted,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                "默认 60fps / 自适应窗口 / 16Mbps；码率最高 40Mbps，帧率跟随电脑显示器刷新率（${r.maxFps}Hz）。",
                fontSize = 10.sp,
                color = Faint,
            )
            Spacer(Modifier.height(6.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("网络差就选「流畅」；需要手动改帧率 / 画面大小 / 码率，点右边的按钮。", fontSize = 10.sp, color = Faint)
                Spacer(Modifier.weight(1f))
                TextButton(onClick = { showAdvanced = true }) {
                    Text("高级设置", fontSize = 12.sp, color = AccentDeep)
                }
            }
            if (r.monitors.size > 1) {
                Spacer(Modifier.height(4.dp))
                Text("显示器（一次只显示一台）", fontSize = 11.sp, color = Muted)
                Spacer(Modifier.height(4.dp))
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    r.monitors.forEachIndexed { i, m ->
                        RemoteChip(
                            (if (m.primary) "主屏" else "屏 ${i + 1}") + " ${m.w}×${m.h}",
                            active = r.monitorIndex == (m.index),
                        ) { r.selectMonitor(m.index) }
                    }
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        HcCard(Modifier.fillMaxWidth()) {
            Text("安全说明", fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = Info)
            Spacer(Modifier.height(6.dp))
            Text(
                "· 只有配对令牌 + 电脑端勾选「允许远程控制」的设备能连；电脑设置界面密码后，勾选/取消" +
                    "都要先输密码。\n" +
                    "· 连接期间电脑「服务 → 远程桌面」会显示当前设备，可随时一键断开。\n" +
                    "· 离开本页或把 App 切到后台会立即断开，不会在后台继续收画面。\n" +
                    "· 远程操作会真实移动鼠标、敲键盘；不需要时请让电脑端取消授权。",
                fontSize = 11.sp,
                color = Muted,
            )
        }
        Spacer(Modifier.height(24.dp))
    }
    if (showAdvanced) {
        RemoteSettingsDialog(r, onDismiss = { showAdvanced = false })
    }
}

/**
 * 远程会话全屏：直接铺在 Activity 自己的窗口里，**不再另开 Dialog 窗口**。
 *
 * 之前的独立窗口在真机上会被系统按安全区（状态栏 / 导航栏 / 刘海）挤小一圈：
 * 用户截图里左边 112px、上边 48px、右边 102px 是空的，剩下那圈还露出半透明的
 * App 界面（Dialog 把 Activity 调暗了）。同一个窗口里画就没有「窗口边界」可言，
 * 手势条 / 挖孔 / 分屏都由 Activity 自己承担，铺满就是真铺满。
 */
@Composable
private fun RemoteFullscreen(vm: AppVm) {
    val r = vm.remote
    var orientationMode by remember { mutableStateOf(0) }
    RemoteWindowEffect(orientationMode)
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        RemoteSession(vm, orientationMode) { orientationMode = it }
    }
}

/**
 * 方向 + 沉浸式全屏，作用对象是 **Activity 窗口本身**（不是 Dialog）：
 * - 方向锁单独一个 effect（只在用户切「旋转」时重建一次），转屏时不会先解锁再上锁，
 *   避免「转到横屏 → 被解锁回竖屏 → 又转回横屏」的来回抽；
 * - 窗口标志 / 隐藏系统栏 / 刘海策略在每次 Configuration 变化后重新应用一遍
 *   （系统转屏后会重新下发安全区），这些操作都是幂等的；
 * - 退出时把系统栏、方向锁、刘海策略全部还原。
 */
@Composable
private fun RemoteWindowEffect(mode: Int) {
    val ctx = LocalContext.current
    val activity = remember(ctx) { ctx.findActivity() }
    val window = activity?.window
    val cfg = LocalConfiguration.current

    // ① 方向锁：只有用户切换旋转模式才重建，转屏本身不会解锁。
    DisposableEffect(activity, mode) {
        // 个别机型在窗口刚建好时立刻改 requestedOrientation 会抛平台异常；
        // 转屏失败最多只是方向不对，不能让连接直接闪退。
        runCatching {
            activity?.requestedOrientation = when (mode) {
                0 -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                1 -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
                2 -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
                3 -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                else -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
            }
        }
        onDispose {
            runCatching { activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
        }
    }

    // ② 铺满：转屏/分屏后重新应用（幂等，不需要 in-place 还原）。
    LaunchedEffect(window, mode, cfg.screenWidthDp, cfg.screenHeightDp) {
        runCatching {
            if (window != null) {
                window.addFlags(
                    WindowManager.LayoutParams.FLAG_FULLSCREEN or
                        WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                )
                WindowCompat.setDecorFitsSystemWindows(window, false)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    window.attributes = window.attributes.apply {
                        layoutInDisplayCutoutMode =
                            WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                    }
                }
                val decor = window.decorView
                // 显示过系统栏之后，窗口根节点会带着安全区 padding；远程画面必须是 0。
                decor.setPadding(0, 0, 0, 0)
                WindowInsetsControllerCompat(window, decor).apply {
                    systemBarsBehavior =
                        WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                    hide(WindowInsetsCompat.Type.systemBars())
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        // 和上面的 ALWAYS 配套：挖孔区域也算画面。
                        hide(WindowInsetsCompat.Type.displayCutout())
                    }
                }
                decor.requestLayout()
            }
        }
    }

    // ③ 离开远程页时还原：系统栏、窗口标志、刘海策略。
    DisposableEffect(window) {
        onDispose {
            runCatching {
                if (window != null) {
                    window.clearFlags(
                        WindowManager.LayoutParams.FLAG_FULLSCREEN or
                            WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                    )
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                        window.attributes = window.attributes.apply {
                            layoutInDisplayCutoutMode =
                                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                        }
                    }
                    WindowInsetsControllerCompat(window, window.decorView)
                        .show(WindowInsetsCompat.Type.systemBars())
                }
            }
        }
    }
}

@Composable
private fun RemoteSession(vm: AppVm, orientationMode: Int, onOrientationChange: (Int) -> Unit) {
    val r = vm.remote
    var controlsOpen by remember { mutableStateOf(false) }
    // 自制软键盘：手动开关，由屏幕上的悬浮按钮控制，不再用系统输入法。
    var keyboardOn by remember { mutableStateOf(false) }
    var mods by remember { mutableStateOf(setOf<String>()) }
    var showSettings by remember { mutableStateOf(false) }
    var boxSize by remember { mutableStateOf(IntSize.Zero) }
    val focusRequester = remember { FocusRequester() }
    val density = LocalDensity.current
    // 键盘面板高度：横屏手机取不到半屏，平板封顶 340dp，按键才不会变成一块块砖。
    val kbHeight = (boxSize.height / density.density * 0.52f).coerceIn(190f, 340f).dp
    val orientationLabels = listOf("自动横屏", "横屏", "反向横屏", "竖屏", "反向竖屏")

    // 连接后有焦点：外接键盘 / 蓝牙键盘直接可用。
    LaunchedEffect(r.connected, keyboardOn) {
        if (r.connected) runCatching { focusRequester.requestFocus() }
    }
    BackHandler {
        when {
            showSettings -> showSettings = false
            keyboardOn -> keyboardOn = false
            controlsOpen -> controlsOpen = false
            else -> {
                r.clearError()
                vm.disconnectRemote()
            }
        }
    }

    Box(
        Modifier.fillMaxSize()
            .background(Color.Black)
            .onPreviewKeyEvent { ev -> handleRemoteKeyEvent(ev.nativeKeyEvent, r) }
            .onSizeChanged { boxSize = it }
            .focusRequester(focusRequester)
            .focusable(),
    ) {
        // 画面铺满整个独立窗口；铺满/适应由工具栏切换（默认铺满，不留边）。
        if (r.videoCodec == "h264" || r.bitmap != null) {
            RemoteViewer(r, Modifier.fillMaxSize(), fill = r.displayFill)
        } else if (!r.videoReady && !r.reconnecting) {
            Column(
                Modifier.fillMaxSize(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                CircularProgressIndicator(color = Accent, strokeWidth = 2.dp, modifier = Modifier.size(28.dp))
                Spacer(Modifier.height(10.dp))
                Text("正在等待电脑画面…", fontSize = 12.sp, color = Color(0xFFB7C6BA))
            }
        }
        if (r.reconnecting) {
            Column(
                Modifier.fillMaxSize(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                CircularProgressIndicator(color = Accent, strokeWidth = 2.dp, modifier = Modifier.size(28.dp))
                Spacer(Modifier.height(10.dp))
                Text("画面连接已断开，正在自动重连…", fontSize = 12.sp, color = Color(0xFFB7C6BA))
                Spacer(Modifier.height(4.dp))
                Text(
                    "切换 Wi-Fi / 蜂窝或线路后会自动换成新地址重连，不用退出重进。",
                    fontSize = 10.sp,
                    color = Color(0xFF8FA394),
                )
            }
        }
        if (!r.videoReady && !r.reconnecting && (r.videoCodec == "h264" || r.bitmap != null)) {
            Column(
                Modifier.align(Alignment.Center),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                CircularProgressIndicator(color = Accent, strokeWidth = 2.dp, modifier = Modifier.size(26.dp))
                Spacer(Modifier.height(8.dp))
                Text("正在加载画面…", fontSize = 12.sp, color = Color(0xFFB7C6BA))
                Spacer(Modifier.height(3.dp))
                Text("正在解码首帧，黑屏是暂时的", fontSize = 9.sp, color = Color(0xFF8FA394))
            }
        }
        if (!r.inputEnabled) {
            Box(
                Modifier.align(Alignment.TopCenter).padding(top = 12.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Color(0xCC2F4A38))
                    .padding(horizontal = 10.dp, vertical = 5.dp),
            ) {
                Text("仅查看：电脑端已关闭远程输入", fontSize = 10.sp, color = Color.White)
            }
        }
        if (r.frames == 0L && r.videoReady) {
            Box(
                Modifier.align(Alignment.BottomStart).padding(10.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(Color(0x99000000))
                    .padding(horizontal = 8.dp, vertical = 4.dp),
            ) {
                Text("画面还没来：检查电脑端是否锁屏/无显示器", fontSize = 9.sp, color = Color(0xFFDCEEDC))
            }
        }

        // 左上角：返回/退出箭头始终保留；默认收起所有按钮，仅显示一个展开小把手。
        // 左上角：只有退出箭头 + 一个「菜单」按钮；其余操作都收进下拉菜单，
                    // 顶部留出 56dp 空白给系统状态栏下拉，不会和手势抢。
                    Row(
                        Modifier.align(Alignment.TopStart).padding(start = 8.dp, top = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        RemoteOverlayButton(onClick = {
                            r.clearError()
                            vm.disconnectRemote()
                        }) {
                            Icon(Icons.Default.ArrowBack, "退出远程桌面", tint = Color.White, modifier = Modifier.size(20.dp))
                        }
                        Surface(
                            modifier = Modifier.height(34.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .clickable { controlsOpen = !controlsOpen },
                            shape = RoundedCornerShape(10.dp),
                            color = Color(0xA6000000),
                        ) {
                            Text(
                                if (controlsOpen) "收起" else "菜单 ▾",
                                fontSize = 12.sp,
                                color = Color.White,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                            )
                        }
                    }

        if (controlsOpen) {
            val stat = buildString {
                // 「实际」= 真正渲染出来的帧（不是收包数），和下面「帧率 60fps」的设置值区分开。
                append(if (r.idle) "静止 · 按需刷新" else "实际 ${r.liveFps}fps")
                append(" · ")
                append(if (r.latencyMs >= 0) "${r.latencyMs}ms" else "—")
                if (r.frameW > 0) append(" · ${r.frameW}×${r.frameH}")
                if (r.videoCodec.isNotBlank()) append(" · ${r.videoCodec.uppercase()}")
            }
            // 菜单最大高度 = 屏幕高度 - 顶部留白：超出就滚动。
            // 横屏手机只有 400dp 高，以前菜单直接超出屏幕，「高级设置 / 收起」这些
            // 最下面的项被裁掉，看着像功能没做。
            val maxMenuH = (boxSize.height / density.density - 68f).coerceAtLeast(200f).dp
            Surface(
                modifier = Modifier.align(Alignment.TopStart)
                    .padding(start = 8.dp, top = 56.dp)
                    .widthIn(min = 280.dp, max = 360.dp)
                    .heightIn(max = maxMenuH)
                    .clip(RoundedCornerShape(14.dp)),
                shape = RoundedCornerShape(14.dp),
                color = Color(0xF20D1410),
                border = BorderStroke(1.dp, Color(0x2BFFFFFF)),
                shadowElevation = 10.dp,
            ) {
                Column(
                    Modifier.padding(vertical = 6.dp)
                        .verticalScroll(rememberScrollState()),
                ) {
                    Column(Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                        Text("远程桌面", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = Color(0xFFEAF4EC))
                        Spacer(Modifier.height(2.dp))
                        Text(stat, fontSize = 10.sp, color = Color(0xFFA9C0B0))
                    }
                    RemoteMenuDivider()
                    RemoteMenuRow("画面模式", if (r.displayFill) "铺满" else "适应") {
                        r.displayFill = !r.displayFill
                    }
                    RemoteMenuRow("缩放（读桌面小字）", r.zoomLabel()) { r.cycleZoom() }
                    // 码率直接放在菜单里（±2Mbps），不用再钻「高级设置」才知道在哪调。
                    Column(Modifier.padding(horizontal = 14.dp, vertical = 4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("码率", fontSize = 12.sp, color = Color(0xFFE7F1E9))
                            Spacer(Modifier.width(8.dp))
                            RemoteDarkChip("−2M") { r.adjustBitrate(-2000) }
                            Spacer(Modifier.width(5.dp))
                            Text(
                                String.format(Locale.US, "%.0f", r.bitrate / 1000.0),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = Accent,
                            )
                            Text("Mbps", fontSize = 9.sp, color = Color(0xFFA9C0B0))
                            Spacer(Modifier.width(5.dp))
                            RemoteDarkChip("+2M") { r.adjustBitrate(2000) }
                        }
                        Spacer(Modifier.height(2.dp))
                        Text(
                            "上限 ${r.maxBitrate / 1000}Mbps；网络差就降，文字要清楚就升（16~30 最常用）",
                            fontSize = 9.sp,
                            color = Color(0x66FFFFFF),
                        )
                    }
                    // 帧率：电脑端软件编码时，降到 30fps 能把 CPU 占用砍掉一半。
                    Column(Modifier.padding(horizontal = 14.dp, vertical = 4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("帧率", fontSize = 12.sp, color = Color(0xFFE7F1E9))
                            Spacer(Modifier.width(8.dp))
                            RemoteDarkChip("−10") { r.adjustFps(-10) }
                            Spacer(Modifier.width(5.dp))
                            Text(
                                "${r.fps}",
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = Accent,
                            )
                            Text("fps", fontSize = 9.sp, color = Color(0xFFA9C0B0))
                            Spacer(Modifier.width(5.dp))
                            RemoteDarkChip("+10") { r.adjustFps(10) }
                        }
                    }
                    // 声音：默认关闭，电脑端「设备 → 已配对」没勾选音频时直接显示未允许。
                    RemoteMenuRow(
                        "声音",
                        when {
                            !r.audioAllowed -> "电脑未允许"
                            r.audioOn && r.audioLive() -> "已开启 · ${r.audioQualityLabel()}"
                            r.audioOn -> "已开启 · 等待数据"
                            else -> "关闭"
                        },
                    ) { r.toggleAudio() }
                    RemoteMenuRow("音质", r.audioQualityLabel()) { r.toggleAudioQuality() }
                    RemoteMenuRow("旋转", orientationLabels[orientationMode]) {
                        onOrientationChange((orientationMode + 1) % orientationLabels.size)
                    }
                    RemoteMenuRow("软键盘", if (keyboardOn) "已打开" else "关闭") {
                        keyboardOn = !keyboardOn
                    }
                    if (r.inputEnabled) {
                        RemoteMenuDivider()
                        Column(Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                            Text("修饰键", fontSize = 10.sp, color = Color(0xFF8FA394))
                            Spacer(Modifier.height(5.dp))
                            Row(
                                Modifier.horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                listOf("ctrl" to "Ctrl", "alt" to "Alt", "shift" to "Shift", "win" to "Win")
                                    .forEach { (key, label) ->
                                        RemoteDarkChip(label, active = mods.contains(key)) {
                                            mods = if (mods.contains(key)) mods - key else mods + key
                                        }
                                    }
                            }
                        }
                        Column(Modifier.padding(horizontal = 14.dp, vertical = 4.dp)) {
                            Text("快捷按键", fontSize = 10.sp, color = Color(0xFF8FA394))
                            Spacer(Modifier.height(5.dp))
                            Row(
                                Modifier.horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                val modList = mods.toList()
                                RemoteDarkKey("Esc", 0x1B, modList, r)
                                RemoteDarkKey("Tab", 0x09, modList, r)
                                RemoteDarkKey("回车", 0x0D, modList, r)
                                RemoteDarkKey("⌫", 0x08, modList, r)
                                RemoteDarkKey("Del", 0x2E, modList, r)
                                RemoteDarkKey("←", 0x25, modList, r)
                                RemoteDarkKey("↑", 0x26, modList, r)
                                RemoteDarkKey("↓", 0x28, modList, r)
                                RemoteDarkKey("→", 0x27, modList, r)
                                RemoteDarkChip("Ctrl+C") { r.sendKey(0x43, listOf("ctrl")) }
                                RemoteDarkChip("Ctrl+V") { r.sendKey(0x56, listOf("ctrl")) }
                                RemoteDarkChip("Alt+Tab") { r.sendKey(0x09, listOf("alt")) }
                            }
                        }
                    }
                    if (r.monitors.size > 1) {
                        RemoteMenuDivider()
                        Column(Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                            Text("显示器", fontSize = 10.sp, color = Color(0xFF8FA394))
                            Spacer(Modifier.height(5.dp))
                            Row(
                                Modifier.horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                r.monitors.forEachIndexed { i, m ->
                                    RemoteDarkChip(
                                        (if (m.primary) "主屏" else "屏 ${i + 1}") + " ${m.w}×${m.h}",
                                        active = r.monitorIndex == m.index,
                                    ) { r.selectMonitor(m.index) }
                                }
                            }
                        }
                    }
                    RemoteMenuDivider()
                    RemoteMenuRow("高级设置", "帧率 / 码率 / 分辨率") { showSettings = true }
                    RemoteMenuRow("收起菜单", "") { controlsOpen = false }
                    Text(
                        "桌面图标需要双击（快速点两下）；第二下会自动对齐第一下的位置。",
                        fontSize = 9.sp,
                        color = Color(0x66FFFFFF),
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                    )
                }
            }
        }

        if (r.inputEnabled) {
            r.notice?.let { msg ->
                Row(
                    Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 6.dp)
                        .clip(RoundedCornerShape(9.dp))
                        .background(Color(0xFFFFF6E0))
                        .padding(horizontal = 10.dp, vertical = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(msg, fontSize = 10.sp, color = Color(0xFF8A6A12), modifier = Modifier.weight(1f))
                    TextButton(onClick = { r.clearNotice() }) {
                        Text("知道了", fontSize = 10.sp, color = Color(0xFF8A6A12))
                    }
                }
            }
            // 自制软键盘：手动弹出，手机只发 Windows 虚拟键码（VK），
            // 中文/符号全部交给电脑上自己的输入法组词 —— 不再直接注入最终文本。
            if (keyboardOn) {
                RemoteSoftKeyboard(
                    r = r,
                    mods = mods,
                    onToggleMod = { m -> mods = if (mods.contains(m)) mods - m else mods + m },
                    onClose = { keyboardOn = false },
                    height = kbHeight,
                    modifier = Modifier.align(Alignment.BottomCenter),
                )
            }
        }
        // 悬浮键：可拖动、点一下开关键盘；键盘打开时自动抬到面板上方，不压按键。
        if (r.inputEnabled) {
            RemoteKeyboardFab(
                r = r,
                open = keyboardOn,
                area = boxSize,
                reservedBottom = if (keyboardOn) kbHeight else 0.dp,
                onToggle = { keyboardOn = !keyboardOn },
            )
        }

        if (showSettings) {
            RemoteSettingsDialog(r) { showSettings = false }
        }
    }
}

@Composable
private fun RemoteOverlayButton(onClick: () -> Unit, content: @Composable () -> Unit) {
    Surface(
        modifier = Modifier.size(38.dp).clip(CircleShape).clickable(onClick = onClick),
        shape = CircleShape,
        color = Color(0x99000000),
    ) {
        Box(contentAlignment = Alignment.Center) { content() }
    }
}

@Composable
private fun RemoteDarkChip(label: String, active: Boolean = false, onClick: () -> Unit) {
    Surface(
        modifier = Modifier.clip(RoundedCornerShape(9.dp)).clickable(onClick = onClick),
        shape = RoundedCornerShape(9.dp),
        color = if (active) Accent else Color(0x66FFFFFF),
    ) {
        Text(
            label,
            fontSize = 11.sp,
            color = Color.White,
            modifier = Modifier.padding(horizontal = 9.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun RemoteDarkKey(label: String, vk: Int, mods: List<String>, r: RemoteController) {
    RemoteDarkChip(label) { r.sendKey(vk, mods) }
}

/** 画面 + 触摸/外接鼠标映射 + 电脑光标。窗口默认 Fit 自适应；H.264 用 SurfaceView 硬解渲染。 */
@OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
@Composable
private fun RemoteViewer(r: RemoteController, modifier: Modifier = Modifier, fill: Boolean = true) {
    var boxSize by remember { mutableStateOf(IntSize.Zero) }
    val isH264 = r.videoCodec == "h264"
    val bmp = r.bitmap
    if (!isH264 && bmp == null) return
    // 画面比例：H.264 用服务端抓取的显示器比例；JPEG 用实际位图比例。
    val aspW = when {
        isH264 && r.screenW > 0 -> r.screenW
        isH264 && r.frameW > 0 -> r.frameW
        else -> bmp?.width ?: 16
    }
    val aspH = when {
        isH264 && r.screenH > 0 -> r.screenH
        isH264 && r.frameH > 0 -> r.frameH
        else -> bmp?.height ?: 9
    }
    val density = LocalDensity.current
    val slop = with(density) { 10.dp.toPx() }
    val touch = remember { RemoteTouchState() }
    val zoom = r.zoom
    val touchRect = remember(boxSize, fill, aspW, aspH, zoom) {
        zoomRect(
            viewRect(boxSize.width.toFloat(), boxSize.height.toFloat(), aspW, aspH, fill),
            boxSize.width.toFloat(),
            boxSize.height.toFloat(),
            zoom,
        )
    }

    // 把「实际显示了多少像素」告诉服务端：自适应编码按这个宽度来，1920 放大成糊的问题就没了。
    LaunchedEffect(boxSize, fill, aspW, aspH) {
        if (boxSize.width > 2 && boxSize.height > 2) {
            val rect = viewRect(boxSize.width.toFloat(), boxSize.height.toFloat(), aspW, aspH, fill)
            r.setVideoViewport(rect.width().toInt(), rect.height().toInt())
        }
    }

    Box(
        modifier
            .onSizeChanged { boxSize = it }
            .clipToBounds()
            .background(Color.Black),
    ) {
        if (isH264) {
            BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                // 铺满 = 等比放大到盖住整块屏幕（超出部分裁掉）；适应 = 完整放进屏幕（保留黑边）。
                val rect = viewRect(maxWidth.value, maxHeight.value, aspW, aspH, fill)
                AndroidView(
                    factory = { ctx ->
                        TextureView(ctx).apply {
                            // TextureView 不支持背景 drawable：setBackgroundColor 会抛
                            // UnsupportedOperationException 直接把 App 崩掉（黑底由外层 Box 负责）。
                            surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                                override fun onSurfaceTextureAvailable(st: SurfaceTexture, width: Int, height: Int) {
                                    try {
                                        // Surface 重建（转屏/切回前台）时先同步解绑旧 Surface 再释放，
                                        // 防止 MediaCodec 原生层继续渲染到已销毁的 Surface 造成闪退。
                                        val old = tag as? Surface
                                        if (old != null) {
                                            runCatching { r.setVideoSurface(null) }
                                            runCatching { old.release() }
                                            tag = null
                                        }
                                        val s = Surface(st)
                                        tag = s
                                        r.setVideoSurface(s)
                                    } catch (t: Throwable) {
                                        HLog.w("远程", "创建解码 Surface 失败", t)
                                    }
                                }
                                override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, width: Int, height: Int) {}
                                override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
                                    runCatching { r.setVideoSurface(null) }
                                    val old = tag as? Surface
                                    tag = null
                                    runCatching { old?.release() }
                                    return true
                                }
                                override fun onSurfaceTextureUpdated(st: SurfaceTexture) {
                                    // 真正画出一帧才关「正在加载画面」，否则黑屏那几秒会被当成卡死。
                                    r.onFrameRendered()
                                }
                            }
                        }
                    },
                    modifier = Modifier.requiredSize(rect.width().dp, rect.height().dp)
                        // 1x 时不要挂 graphicsLayer：多了这一层，TextureView 会被再采样一次，
                        // 已经 1:1 的画面又被插值糊一遍（就是那种「边缘发光」的观感）。
                        .then(
                            if (zoom != 1f) Modifier.graphicsLayer(scaleX = zoom, scaleY = zoom)
                            else Modifier
                        ),
                )
            }
        } else if (bmp != null) {
            Image(
                bitmap = bmp.asImageBitmap(),
                contentDescription = "电脑桌面",
                modifier = Modifier.fillMaxSize().then(
                    if (zoom != 1f) Modifier.graphicsLayer(scaleX = zoom, scaleY = zoom) else Modifier
                ),
                contentScale = if (fill) ContentScale.Crop else ContentScale.Fit,
                // 位图比屏幕小时必须线性放大（最近邻会让文字变成锯齿块）；
                // 1:1 时这个参数不参与重采样，没有副作用。
                filterQuality = FilterQuality.Low,
            )
        }
        Canvas(Modifier.fillMaxSize()) {
            if (r.cursorX in 0f..1f && r.cursorY in 0f..1f) {
                val rect = zoomRect(viewRect(size.width, size.height, aspW, aspH, fill), size.width, size.height, zoom)
                val cx = rect.left + r.cursorX * rect.width()
                val cy = rect.top + r.cursorY * rect.height()
                drawCircle(Color(0x66000000), 7.dp.toPx(), Offset(cx + 1f, cy + 1f))
                drawCircle(Color.White, 5.dp.toPx(), Offset(cx, cy), style = Stroke(1.6.dp.toPx()))
            }
        }
        if (r.inputEnabled) {
            Box(
                Modifier.fillMaxSize().pointerInteropFilter { ev ->
                    handleRemoteTouch(ev, touchRect, slop, touch, r)
                    true
                },
            )
        }
    }
}

private class RemoteTouchState {
    var downX = 0f
    var downY = 0f
    var downAt = 0L
    var moved = false
    var dragging = false
    var wasMulti = false
    var multiMoved = false
    var lastWheelY = 0f
    var mouseButton: String? = null

    /** 上一次有效单击（跨手势保留），用来识别双击。 */
    var lastTapAt = 0L
    var lastTapX = 0f
    var lastTapY = 0f

    fun reset() {
        moved = false
        dragging = false
        wasMulti = false
        multiMoved = false
    }
}

/** 画面在屏幕上的矩形：fill=true 等比放大盖满（可能超出屏幕被裁），false 等比放进（保留黑边）。 */
private fun viewRect(viewW: Float, viewH: Float, imgW: Int, imgH: Int, fill: Boolean): RectF {
    if (viewW <= 0f || viewH <= 0f || imgW <= 0 || imgH <= 0) return RectF(0f, 0f, 0f, 0f)
    val sx = viewW / imgW
    val sy = viewH / imgH
    val scale = if (fill) maxOf(sx, sy) else minOf(sx, sy)
    val w = imgW * scale
    val h = imgH * scale
    val left = (viewW - w) / 2f
    val top = (viewH - h) / 2f
    return RectF(left, top, left + w, top + h)
}

/** 以屏幕中心为原点，把显示矩形按 zoom 放大（1x 原样返回）。 */
private fun zoomRect(base: RectF, viewW: Float, viewH: Float, zoom: Float): RectF {
    if (zoom <= 1.001f) return base
    val cx = viewW / 2f
    val cy = viewH / 2f
    val w = base.width() * zoom
    val h = base.height() * zoom
    val l = cx + (base.left - cx) * zoom
    val t = cy + (base.top - cy) * zoom
    return RectF(l, t, l + w, t + h)
}

private fun normAt(x: Float, y: Float, rect: RectF): Pair<Float, Float> {
    if (rect.width() <= 0f || rect.height() <= 0f) return 0.5f to 0.5f
    return ((x - rect.left) / rect.width()).coerceIn(0f, 1f) to
        ((y - rect.top) / rect.height()).coerceIn(0f, 1f)
}

private fun touchNorm(e: MotionEvent, rect: RectF): Pair<Float, Float> = normAt(e.x, e.y, rect)

private fun isMouseEvent(e: MotionEvent): Boolean =
    e.getToolType(0) == MotionEvent.TOOL_TYPE_MOUSE ||
        (e.source and InputDevice.SOURCE_MOUSE) == InputDevice.SOURCE_MOUSE

private fun mouseButtonName(e: MotionEvent): String {
    val b = e.actionButton
    if (b == MotionEvent.BUTTON_SECONDARY) return "right"
    if (b == MotionEvent.BUTTON_TERTIARY) return "middle"
    if (b == MotionEvent.BUTTON_PRIMARY) return "left"
    val state = e.buttonState
    return when {
        state and MotionEvent.BUTTON_SECONDARY != 0 -> "right"
        state and MotionEvent.BUTTON_TERTIARY != 0 -> "middle"
        else -> "left"
    }
}

/** 外接鼠标：悬停移动、左右中键、滚轮（含横向），操作位置与触摸共用 Fit 映射。 */
private fun handleRemoteMouse(
    e: MotionEvent,
    rect: RectF,
    ts: RemoteTouchState,
    r: RemoteController,
): Boolean {
    val (nx, ny) = touchNorm(e, rect)
    when (e.actionMasked) {
        MotionEvent.ACTION_HOVER_MOVE, MotionEvent.ACTION_MOVE -> r.sendMouseMove(nx, ny)
        MotionEvent.ACTION_DOWN, MotionEvent.ACTION_BUTTON_PRESS -> {
            val b = mouseButtonName(e)
            ts.mouseButton = b
            r.sendMouseButton(nx, ny, b, true)
        }
        MotionEvent.ACTION_UP, MotionEvent.ACTION_BUTTON_RELEASE -> {
            val b = ts.mouseButton ?: mouseButtonName(e)
            r.sendMouseButton(nx, ny, b, false)
            ts.mouseButton = null
        }
        MotionEvent.ACTION_SCROLL -> {
            val v = e.getAxisValue(MotionEvent.AXIS_VSCROLL)
            if (v != 0f) r.sendWheel(nx, ny, (-v * 120f).toInt())
            val h = e.getAxisValue(MotionEvent.AXIS_HSCROLL)
            if (h != 0f) r.sendWheel(nx, ny, (h * 120f).toInt(), horizontal = true)
        }
    }
    return true
}

/**
 * 触摸约定（和常见远程桌面 App 一致）：
 *  - 单指轻点 = 左键；长按 0.55s 后松开 = 右键；
 *  - 单指按住拖动 = 按住左键拖拽（选文字/拖窗口）；
 *  - 双指上下滑 = 滚轮；双指轻点 = 右键；
 *  - 手指落在画面哪里，电脑鼠标就到哪里（Fit 缩放后的黑边不算）。
 * 外接鼠标/触控板走 [handleRemoteMouse]。
 */
private fun handleRemoteTouch(
    e: MotionEvent,
    rect: RectF,
    slop: Float,
    ts: RemoteTouchState,
    r: RemoteController,
): Boolean {
    if (isMouseEvent(e)) return handleRemoteMouse(e, rect, ts, r)
    val (nx, ny) = touchNorm(e, rect)
    when (e.actionMasked) {
        MotionEvent.ACTION_DOWN -> {
            ts.reset()
            ts.downX = e.x
            ts.downY = e.y
            ts.downAt = System.currentTimeMillis()
            r.sendMouseMove(nx, ny)
        }
        MotionEvent.ACTION_POINTER_DOWN -> {
            ts.wasMulti = true
            ts.multiMoved = false
            ts.lastTapAt = 0
            ts.lastWheelY = (e.getY(0) + e.getY(1)) / 2f
        }
        MotionEvent.ACTION_MOVE -> {
            if (e.pointerCount >= 2) {
                val y = (e.getY(0) + e.getY(1)) / 2f
                val dy = y - ts.lastWheelY
                if (kotlin.math.abs(dy) > 34f) {
                    r.sendWheel(nx, ny, if (dy > 0) -120 else 120)
                    ts.lastWheelY = y
                    ts.multiMoved = true
                }
            } else {
                if (kotlin.math.abs(e.x - ts.downX) > slop || kotlin.math.abs(e.y - ts.downY) > slop) {
                    if (!ts.dragging) {
                        ts.dragging = true
                        ts.lastTapAt = 0
                        val (dx, dy) = normAt(ts.downX, ts.downY, rect)
                        r.sendMouseButton(dx, dy, "left", true)
                    }
                    r.sendMouseMove(nx, ny)
                    ts.moved = true
                }
            }
        }
        MotionEvent.ACTION_POINTER_UP -> {
            // 双指轻点/滚动的判定留到最后一根手指抬起时做，这里不清 wasMulti。
        }
        MotionEvent.ACTION_UP -> {
            if (ts.dragging) {
                r.sendMouseButton(nx, ny, "left", false)
            } else if (ts.wasMulti && !ts.multiMoved) {
                r.sendClick(nx, ny, "right")
            } else if (!ts.moved && !ts.wasMulti) {
                val held = System.currentTimeMillis() - ts.downAt
                if (held >= 550) {
                    r.sendClick(nx, ny, "right")
                    ts.lastTapAt = 0
                } else {
                    val now = System.currentTimeMillis()
                    if (RemoteTap.isDouble(now, ts.lastTapAt, nx, ny, ts.lastTapX, ts.lastTapY)) {
                        // 第二次点击复用第一次的坐标：Windows 双击判定对位置很苛刻，
                        // 手指第二次很难落回同一像素，直接在原坐标补第二击才可靠打开图标。
                        r.sendClick(ts.lastTapX, ts.lastTapY, "left")
                        ts.lastTapAt = 0
                    } else {
                        r.sendClick(nx, ny, "left")
                        ts.lastTapAt = now
                        ts.lastTapX = nx
                        ts.lastTapY = ny
                    }
                }
            }
            ts.reset()
        }
        MotionEvent.ACTION_CANCEL -> {
            if (ts.dragging) r.sendMouseButton(nx, ny, "left", false)
            ts.lastTapAt = 0
            ts.reset()
        }
    }
    return true
}

// Android KeyEvent.keyCode → Windows 虚拟键码（外接键盘/蓝牙键盘直接操作电脑）。
private val REMOTE_VK_MAP: Map<Int, Int> = buildMap {
    put(KeyEvent.KEYCODE_ENTER, 0x0D)
    put(KeyEvent.KEYCODE_NUMPAD_ENTER, 0x0D)
    put(KeyEvent.KEYCODE_DEL, 0x08)
    put(KeyEvent.KEYCODE_FORWARD_DEL, 0x2E)
    put(KeyEvent.KEYCODE_ESCAPE, 0x1B)
    put(KeyEvent.KEYCODE_TAB, 0x09)
    put(KeyEvent.KEYCODE_SPACE, 0x20)
    put(KeyEvent.KEYCODE_DPAD_LEFT, 0x25)
    put(KeyEvent.KEYCODE_DPAD_UP, 0x26)
    put(KeyEvent.KEYCODE_DPAD_RIGHT, 0x27)
    put(KeyEvent.KEYCODE_DPAD_DOWN, 0x28)
    put(KeyEvent.KEYCODE_MOVE_HOME, 0x24)
    put(KeyEvent.KEYCODE_MOVE_END, 0x23)
    put(KeyEvent.KEYCODE_PAGE_UP, 0x21)
    put(KeyEvent.KEYCODE_PAGE_DOWN, 0x22)
    put(KeyEvent.KEYCODE_INSERT, 0x2D)
    put(KeyEvent.KEYCODE_SHIFT_LEFT, 0x10)
    put(KeyEvent.KEYCODE_SHIFT_RIGHT, 0x10)
    put(KeyEvent.KEYCODE_CTRL_LEFT, 0x11)
    put(KeyEvent.KEYCODE_CTRL_RIGHT, 0x11)
    put(KeyEvent.KEYCODE_ALT_LEFT, 0x12)
    put(KeyEvent.KEYCODE_ALT_RIGHT, 0x12)
    put(KeyEvent.KEYCODE_META_LEFT, 0x5B)
    put(KeyEvent.KEYCODE_META_RIGHT, 0x5B)
    put(KeyEvent.KEYCODE_CAPS_LOCK, 0x14)
    put(KeyEvent.KEYCODE_NUM_LOCK, 0x90)
    put(KeyEvent.KEYCODE_SCROLL_LOCK, 0x91)
    put(KeyEvent.KEYCODE_SYSRQ, 0x2C)
    put(KeyEvent.KEYCODE_BREAK, 0x13)
    put(KeyEvent.KEYCODE_MENU, 0x5D)
    put(KeyEvent.KEYCODE_VOLUME_UP, 0xAF)
    put(KeyEvent.KEYCODE_VOLUME_DOWN, 0xAE)
    put(KeyEvent.KEYCODE_VOLUME_MUTE, 0xAD)
    put(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, 0xB3)
    put(KeyEvent.KEYCODE_MEDIA_NEXT, 0xB0)
    put(KeyEvent.KEYCODE_MEDIA_PREVIOUS, 0xB1)
    put(KeyEvent.KEYCODE_MINUS, 0xBD)
    put(KeyEvent.KEYCODE_EQUALS, 0xBB)
    put(KeyEvent.KEYCODE_LEFT_BRACKET, 0xDB)
    put(KeyEvent.KEYCODE_RIGHT_BRACKET, 0xDD)
    put(KeyEvent.KEYCODE_BACKSLASH, 0xDC)
    put(KeyEvent.KEYCODE_SEMICOLON, 0xBA)
    put(KeyEvent.KEYCODE_APOSTROPHE, 0xDE)
    put(KeyEvent.KEYCODE_GRAVE, 0xC0)
    put(KeyEvent.KEYCODE_COMMA, 0xBC)
    put(KeyEvent.KEYCODE_PERIOD, 0xBE)
    put(KeyEvent.KEYCODE_SLASH, 0xBF)
    put(KeyEvent.KEYCODE_NUMPAD_ADD, 0x6B)
    put(KeyEvent.KEYCODE_NUMPAD_SUBTRACT, 0x6D)
    put(KeyEvent.KEYCODE_NUMPAD_MULTIPLY, 0x6A)
    put(KeyEvent.KEYCODE_NUMPAD_DIVIDE, 0x6F)
    put(KeyEvent.KEYCODE_NUMPAD_DOT, 0x6E)
    for (i in 0..9) {
        put(KeyEvent.KEYCODE_0 + i, 0x30 + i)
        put(KeyEvent.KEYCODE_NUMPAD_0 + i, 0x60 + i)
    }
    for (i in 0..25) put(KeyEvent.KEYCODE_A + i, 0x41 + i)
    for (i in 0..11) put(KeyEvent.KEYCODE_F1 + i, 0x70 + i)
}

/** 外接键盘按键：支持按下/抬起（修饰键、长按连发）与未知键的 Unicode 回退。 */
private fun handleRemoteKeyEvent(ne: KeyEvent, r: RemoteController): Boolean {
    val action = ne.action
    if (action != KeyEvent.ACTION_DOWN && action != KeyEvent.ACTION_UP) {
        return false
    }
    val vk = REMOTE_VK_MAP[ne.keyCode]
    if (vk != null) {
        r.sendKey(vk, action = if (action == KeyEvent.ACTION_DOWN) "down" else "up")
        return true
    }
    if (action == KeyEvent.ACTION_DOWN) {
        val ch = ne.unicodeChar
        if (ch != 0) {
            val s = String(Character.toChars(ch))
            if (s.isNotEmpty()) {
                r.sendText(s)
                return true
            }
        }
    }
    return false
}

@Composable
private fun RemoteChip(label: String, active: Boolean = false, onClick: () -> Unit) {
    Surface(
        modifier = Modifier.clip(RoundedCornerShape(9.dp)).clickable(onClick = onClick),
        shape = RoundedCornerShape(9.dp),
        color = if (active) Mint else CardWhite,
        border = BorderStroke(1.dp, if (active) Accent else CardStroke),
    ) {
        Text(
            label,
            fontSize = 11.sp,
            color = if (active) AccentDeep else Info,
            modifier = Modifier.padding(horizontal = 9.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun RemoteKey(label: String, vk: Int, mods: List<String>, r: RemoteController) {
    RemoteChip(label) { r.sendKey(vk, mods) }
}

@Composable
private fun RemoteMenuDivider() {
    Box(Modifier.fillMaxWidth().height(1.dp).background(Color(0x1FFFFFFF)))
}

/** 下拉菜单的一行：左边动作名，右边当前值，整行可点。 */
@Composable
private fun RemoteMenuRow(title: String, value: String = "", onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, fontSize = 12.sp, color = Color(0xFFE7F1E9))
        Spacer(Modifier.weight(1f))
        if (value.isNotEmpty()) {
            Text(value, fontSize = 11.sp, color = Accent)
        }
        Text(
            "›",
            fontSize = 15.sp,
            color = Color(0x59FFFFFF),
            modifier = Modifier.padding(start = 8.dp),
        )
    }
}

@Composable
private fun RemoteSettingsDialog(r: RemoteController, onDismiss: () -> Unit) {
    val maxFps = r.maxFps
    val maxWidth = r.maxWidth
    val maxBitrate = r.maxBitrate
    HcDialogCard(onDismiss = onDismiss) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = onDismiss) {
                Icon(Icons.Default.ArrowBack, "返回", tint = Info, modifier = Modifier.size(20.dp))
            }
            Text("高级画面设置", fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = Info)
        }
        Spacer(Modifier.height(4.dp))
        Text(
            "最高帧率跟随电脑显示器刷新率（${maxFps}Hz）；编码：${r.videoCodec.ifBlank { "协商中" }}。",
            fontSize = 10.sp,
            color = Faint,
        )
        Spacer(Modifier.height(8.dp))
        Column(Modifier.heightIn(max = 520.dp).verticalScroll(rememberScrollState())) {
            Text("帧率 ${r.fps}fps", fontSize = 11.sp, color = Muted)
            Slider(
                value = r.fps.toFloat().coerceIn(1f, maxFps.toFloat()),
                onValueChange = { r.fps = it.toInt().coerceIn(1, maxFps) },
                valueRange = 1f..maxFps.toFloat().coerceAtLeast(2f),
                colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent),
            )
            Text(
                "画面大小：${if (r.viewWidth <= 0) "自适应（跟随手机画布）" else "${r.viewWidth}px"}",
                fontSize = 11.sp,
                color = Muted,
            )
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                RemoteChip("自适应", active = r.viewWidth <= 0) { r.viewWidth = 0 }
                listOf(960, 1280, 1600, 1920, 2560, 3840).filter { it <= maxWidth }.forEach { w ->
                    RemoteChip("${w}px", active = r.viewWidth == w) { r.viewWidth = w }
                }
            }
            if (r.viewWidth > 0) {
                Slider(
                    value = r.viewWidth.toFloat().coerceIn(320f, maxWidth.toFloat()),
                    onValueChange = { r.viewWidth = ((it.toInt() / 32) * 32).coerceIn(320, maxWidth) },
                    valueRange = 320f..maxWidth.toFloat().coerceAtLeast(321f),
                    colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent),
                )
            }
            Text("画面模式", fontSize = 11.sp, color = Muted)
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                RemoteChip("铺满（裁掉黑边）", active = r.displayFill) { r.displayFill = true }
                RemoteChip("适应（完整显示）", active = !r.displayFill) { r.displayFill = false }
            }
            Text("画面缩放（手机读桌面小字）", fontSize = 11.sp, color = Muted)
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                listOf(1f to "100%", 1.25f to "125%", 1.5f to "150%", 2f to "200%").forEach { (z, label) ->
                    RemoteChip(label, active = kotlin.math.abs(r.zoom - z) < 0.01f) { r.zoom = z }
                }
            }
            Text(
                "铺满会等比放大到盖住整块屏幕，上下或左右会裁掉一点桌面；适应则完整的桌面都在，但会有黑边。",
                fontSize = 9.sp,
                color = Faint,
            )
            val effMbps = r.effectiveBitrate / 1000.0
            val setMbps = r.bitrate / 1000.0
            Text(
                if (r.effectiveBitrate != r.bitrate) {
                    "码率 ${String.format(Locale.US, "%.1f", setMbps)} Mbps（网络自适应当前 " +
                        "${String.format(Locale.US, "%.1f", effMbps)} Mbps · 最高 ${maxBitrate / 1000}Mbps）"
                } else {
                    "码率 ${String.format(Locale.US, "%.1f", setMbps)} Mbps（最高 ${maxBitrate / 1000}Mbps，画质由码率控制）"
                },
                fontSize = 11.sp,
                color = Muted,
            )
            Slider(
                value = r.bitrate.toFloat().coerceIn(256f, maxBitrate.toFloat()),
                onValueChange = {
                    val k = ((it / 100f).toInt() * 100).coerceIn(256, maxBitrate)
                    r.bitrate = k
                },
                valueRange = 256f..maxBitrate.toFloat().coerceAtLeast(512f),
                colors = SliderDefaults.colors(thumbColor = Accent, activeTrackColor = Accent),
            )
            if (r.monitors.size > 1) {
                Spacer(Modifier.height(4.dp))
                Text("显示器（切换后只显示选中的那一台）", fontSize = 11.sp, color = Muted)
                Spacer(Modifier.height(4.dp))
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    r.monitors.forEachIndexed { i, m ->
                        RemoteChip(
                            (if (m.primary) "主屏" else "屏 ${i + 1}") + " ${m.w}×${m.h}",
                            active = r.monitorIndex == m.index,
                        ) {
                            r.selectMonitor(m.index)
                        }
                    }
                }
            }
        }
        Spacer(Modifier.height(12.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Button(
                onClick = {
                    r.sendView()
                    onDismiss()
                },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("应用", color = Color.White) }
            TextButton(onClick = onDismiss) { Text("取消", color = Muted) }
        }
    }
}

private fun formatBytes(n: Long): String = when {
    n >= 1024 * 1024 -> String.format(Locale.US, "%.1f MB", n / 1024.0 / 1024.0)
    n >= 1024 -> String.format(Locale.US, "%.0f KB", n / 1024.0)
    else -> "$n B"
}

@Composable
fun SettingsScreen(vm: AppVm) {
    val sctx = LocalContext.current
    @Suppress("DEPRECATION")
    val appVer = remember(sctx) {
        runCatching { sctx.packageManager.getPackageInfo(sctx.packageName, 0).versionName }
            .getOrNull() ?: "?"
    }
    var localAccess by remember { mutableStateOf(hasLocalStorageAccess(sctx)) }
    val requestLocalAccess = rememberLocalAccessRequest {
        localAccess = hasLocalStorageAccess(sctx)
    }
    var dlDir by remember { mutableStateOf(normDownloadDir(vm.store.downloadSubdir)) }
    var dlEdit by remember { mutableStateOf(dlDir) }
    var videoDec by remember { mutableStateOf(vm.store.videoDecoder) }
    // 顶部卡片页导航：选中哪个分类，下面就显示哪一页
    var section by remember { mutableStateOf(SetSection.Server) }
    val gap = 12.dp
    val wide = LocalHcWindow.current.twoColumn

    Column(Modifier.fillMaxSize()) {
        SettingsTabs(section, wide) { section = it }
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState())) {
            when (section) {
                SetSection.Server -> SettingsServerCard(vm)

                SetSection.Connection -> {
                    SettingsConnectionCard(vm)
                    Spacer(Modifier.height(gap))
                    SettingsDiscoveryCard(vm)
                }

                SetSection.Remote -> SettingsRemoteAccessCard(vm)

                SetSection.Background -> SettingsBackgroundCard(vm)

                SetSection.Transfer -> {
                    SettingsTransferCard(vm)
                    Spacer(Modifier.height(gap))
                    SettingsQueueCard(vm)
                    Spacer(Modifier.height(gap))
                    SettingsDownloadCard(
                        dlDir = dlDir,
                        dlEdit = dlEdit,
                        onChange = { dlEdit = it },
                        onSave = {
                            val n = normDownloadDir(dlEdit)
                            vm.store.downloadSubdir = n
                            dlDir = n
                            dlEdit = n
                            vm.notice = "下载目录已改为 下载/$n"
                        },
                    )
                    Spacer(Modifier.height(gap))
                    SettingsLocalCard(
                        granted = localAccess,
                        defaultPath = defaultLocalDir(sctx, dlDir).absolutePath,
                        onRequest = { requestLocalAccess() },
                        onRecheck = { localAccess = hasLocalStorageAccess(sctx) },
                    )
                }

                SetSection.Player -> SettingsVideoCard(videoDec) { mode, label ->
                    videoDec = mode
                    vm.store.videoDecoder = mode
                    vm.notice = "视频解码已设为$label（下次打开视频生效）"
                }

                SetSection.Logs -> {
                    SettingsLogCard(vm)
                    Spacer(Modifier.height(gap))
                    SettingsFeedbackCard(vm)
                    vm.lastUploadError?.let { err ->
                        Spacer(Modifier.height(gap))
                        HcCard(Modifier.fillMaxWidth()) {
                            Text("最近一次上传错误", fontWeight = FontWeight.SemiBold, fontSize = 13.sp, color = Crashed)
                            Text(err, fontSize = 11.sp, color = Info)
                        }
                    }
                    Spacer(Modifier.height(gap))
                    SettingsUpdateCard(vm, appVer)
                    Spacer(Modifier.height(gap))
                    SettingsTermsCard(vm)
                    Spacer(Modifier.height(gap))
                    HcCard(Modifier.fillMaxWidth()) {
                        Text("关于", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
                        Spacer(Modifier.height(4.dp))
                        Text("HTTPcore v$appVer · Rust 服务端 + 安卓客户端", fontSize = 11.sp, color = Muted)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "支持Windows客户端、手机APP与服务端互联，Windows客户端开发中",
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = AccentDeep,
                        )
                        Spacer(Modifier.height(10.dp))
                        TextButton(onClick = { vm.unpair() }) {
                            Text("断开并清除配对", color = Crashed)
                        }
                    }
                }
            }
            Spacer(Modifier.height(12.dp))
        }
    }
}

/** 设置分类（顶部卡片页导航用）：顺序就是卡片顺序。 */
private enum class SetSection(
    val title: String,
    val icon: ImageVector,
) {
    Server("服务器", Icons.Default.Settings),
    Connection("连接与发现", Icons.Default.Wifi),
    Background("后台与通知", Icons.Default.Notifications),
    Remote("远程访问", Icons.Default.Link),
    Transfer("传输与存储", Icons.Default.Download),
    Player("播放", Icons.Default.Movie),
    Logs("日志与关于", Icons.Default.List),
}

/** 顶部的一排可切换卡片：手机 3 个一行（两行放完），宽屏一行放完。 */
@Composable
private fun SettingsTabs(selected: SetSection, wide: Boolean, onPick: (SetSection) -> Unit) {
    val cols = if (wide) SetSection.values().size else 3
    val gap = 8.dp
    Column(Modifier.fillMaxWidth()) {
        SetSection.values().toList().chunked(cols).forEach { row ->
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(gap),
            ) {
                row.forEach { s ->
                    TabCard(s.title, s.icon, selected == s, Modifier.weight(1f)) { onPick(s) }
                }
                repeat(cols - row.size) { Spacer(Modifier.weight(1f)) }
            }
            Spacer(Modifier.height(gap))
        }
    }
}

/** 方形卡片页签（不用 Material 的胶囊指示器）。 */
@Composable
private fun TabCard(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    Surface(
        modifier = modifier
            .height(56.dp)
            .clip(RoundedCornerShape(14.dp))
            .clickable(onClick = onClick),
        shape = RoundedCornerShape(14.dp),
        color = if (selected) Mint else CardWhite,
        border = BorderStroke(1.dp, if (selected) Accent else CardStroke),
        shadowElevation = if (selected) 2.dp else 0.dp,
    ) {
        Column(
            Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.Center,
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(
                icon,
                null,
                tint = if (selected) AccentDeep else Muted,
                modifier = Modifier.size(18.dp),
            )
            Spacer(Modifier.height(3.dp))
            Text(
                title,
                fontSize = 11.sp,
                color = if (selected) AccentDeep else Info,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
@Composable
private fun SettingsServerCard(vm: AppVm) {
    var showAddr by remember { mutableStateOf(false) }
    var editDevName by remember { mutableStateOf(false) }
    var devNameBuf by remember { mutableStateOf("") }
    HcCard(Modifier.fillMaxWidth()) {
        Text("服务器", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(6.dp))
        InfoRow("名称", vm.server?.serverName ?: vm.store.serverName)
        Row(
            Modifier.fillMaxWidth().padding(vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("本机名称", fontSize = 12.sp, color = Muted, modifier = Modifier.width(58.dp))
            Text(
                vm.deviceDisplayName,
                fontSize = 12.sp,
                color = Info,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = {
                devNameBuf = vm.deviceDisplayName
                editDevName = true
            }) { Text("修改", color = Accent, fontSize = 12.sp) }
        }
        Text(
            "其他设备会显示这个名称；不能重复，留空恢复型号名 ${Build.MODEL}。",
            fontSize = 10.sp,
            color = Faint,
        )
        Spacer(Modifier.height(4.dp))
        InfoRow("连接", vm.connectionLabel.substringBefore(" · ").ifBlank { "未连接" })
        Row(Modifier.fillMaxWidth().padding(vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("地址", fontSize = 12.sp, color = Muted, modifier = Modifier.width(58.dp))
            val base = vm.api.base
            // 连接地址不展示 IPv6（前缀随时会变，也没必要露出来）；IPv4/域名默认隐藏。
            val text = when {
                base.isBlank() -> "-"
                isIpv6Endpoint(base) -> "IPv6 地址已隐藏"
                showAddr -> prettyEndpoint(base)
                else -> "••••••••••••••••"
            }
            Text(text, fontSize = 12.sp, color = Info, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            if (base.isNotBlank() && !isIpv6Endpoint(base)) {
                IconButton(onClick = { showAddr = !showAddr }, modifier = Modifier.size(30.dp)) {
                    Icon(
                        if (showAddr) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                        if (showAddr) "隐藏地址" else "显示地址",
                        tint = Faint,
                        modifier = Modifier.size(17.dp),
                    )
                }
            }
        }
        InfoRow("版本", "协议 v${vm.server?.protocol ?: 2} · 服务端 ${vm.server?.version ?: "-"}")
        InfoRow("指纹", vm.server?.macHash ?: "-")
    }
    if (editDevName) {
        AlertDialog(
            onDismissRequest = { editDevName = false },
            title = { Text("修改本机名称", color = Info) },
            text = {
                Column {
                    Text(
                        "名称在所有设备间不能重复；留空表示恢复型号名（${Build.MODEL}）。",
                        fontSize = 11.sp,
                        color = Muted,
                    )
                    Spacer(Modifier.height(8.dp))
                    OutlinedTextField(
                        value = devNameBuf,
                        onValueChange = { devNameBuf = it.take(32) },
                        label = { Text("设备名称") },
                        placeholder = { Text("例如：大肥鱼的手机") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(10.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    editDevName = false
                    vm.renameSelfDevice(devNameBuf)
                }) { Text("保存", color = Accent) }
            },
            dismissButton = {
                TextButton(onClick = { editDevName = false }) { Text("取消", color = Muted) }
            },
        )
    }
}

/**
 * 连接方式：
 * - 自动（默认）：局域网优先，离开局域网后只按稳定的 DDNS / frp 入口回连；
 *   IPv6 直连和直连 IP 不参与自动选择（前缀/公网 IP 会变，试了只会白等）。
 * - 手动：固定用户选中的地址，不会被自动发现或看门狗切走。
 */
@Composable
private fun SettingsConnectionCard(vm: AppVm) {
    var addr by remember { mutableStateOf("") }
    var showAddr by remember { mutableStateOf(false) }
    val manual = vm.lineMode == "manual"
    HcCard(Modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("连接方式", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
            Spacer(Modifier.weight(1f))
            val dot = when {
                vm.wsOnline -> Running
                vm.online -> Color(0xFFE2B038)
                else -> Crashed
            }
            Pill(
                if (vm.connectionKind.isBlank()) "未连接" else endpointKindLabel(vm.connectionKind),
                dot,
            )
        }
        Spacer(Modifier.height(4.dp))
        Text(
            if (manual) {
                "只连你选中的地址，不会自动切换。"
            } else {
                "局域网优先；离开后按 DDNS → frp → 手动地址回连。"
            },
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(6.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("线路", fontSize = 11.sp, color = Muted)
            Spacer(Modifier.width(8.dp))
            LineModeButton("自动", !manual) { vm.chooseLineMode("auto") }
            Spacer(Modifier.width(8.dp))
            LineModeButton("手动", manual) { vm.chooseLineMode("manual") }
        }
        Spacer(Modifier.height(6.dp))
        Row(Modifier.fillMaxWidth().padding(vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("当前", fontSize = 12.sp, color = Muted, modifier = Modifier.width(58.dp))
            val kind = if (vm.connectionKind.isBlank()) "未连接" else endpointKindLabel(vm.connectionKind)
            val base = vm.api.base
            val addrText = when {
                base.isBlank() -> ""
                isIpv6Endpoint(base) -> " · IPv6 地址已隐藏"
                showAddr -> " · ${prettyEndpoint(base)}"
                else -> " · ••••••••••••••"
            }
            Text(kind + addrText, fontSize = 12.sp, color = Info, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            if (base.isNotBlank() && !isIpv6Endpoint(base)) {
                IconButton(onClick = { showAddr = !showAddr }, modifier = Modifier.size(28.dp)) {
                    Icon(
                        if (showAddr) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                        if (showAddr) "隐藏地址" else "显示地址",
                        tint = Faint,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }
        }
        val learned = vm.learnedEndpoints.filterNot { isIpv6Endpoint(it.url) }
        if (learned.isEmpty() && vm.manualEndpoints.isEmpty()) {
            Spacer(Modifier.height(6.dp))
            Text(
                "还没有远程地址：电脑启用穿透并在局域网连接一次后会自动记住。",
                fontSize = 11.sp,
                color = Faint,
            )
        } else {
            if (learned.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                Text("服务端下发的稳定线路", fontSize = 11.sp, fontWeight = FontWeight.SemiBold, color = Muted)
                learned.forEach { ep ->
                    EndpointRow(
                        ep,
                        active = ep.url == vm.api.base,
                        onDelete = null,
                        onUse = if (manual) ({ vm.useEndpoint(ep) }) else null,
                    )
                }
            }
            if (vm.manualEndpoints.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                Text("手动添加", fontSize = 11.sp, fontWeight = FontWeight.SemiBold, color = Muted)
                vm.manualEndpoints.forEach { ep ->
                    EndpointRow(
                        ep,
                        active = ep.url == vm.api.base,
                        onDelete = { vm.removeManualEndpoint(ep.url) },
                        onUse = if (manual) ({ vm.useEndpoint(ep) }) else null,
                    )
                }
            }
        }
        Spacer(Modifier.height(8.dp))
        OutlinedTextField(
            value = addr,
            onValueChange = { addr = it },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
            label = { Text("远程地址（域名 / IP，可带端口）") },
            placeholder = { Text("例如 home.example.com:48620 或 1.2.3.4:48620") },
        )
        Spacer(Modifier.height(6.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                onClick = {
                    if (vm.addManualEndpoint(addr)) addr = ""
                },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("添加地址") }
            if (!manual) {
                TextButton(onClick = { vm.reconnectBest() }) { Text("重新选择最佳线路", color = Accent) }
            }
        }
        Spacer(Modifier.height(2.dp))
        Text(
            "手填地址只影响这台手机；建议用 DDNS 域名或 frp。",
            fontSize = 10.sp,
            color = Faint,
        )
    }
}

@Composable
private fun LineModeButton(label: String, selected: Boolean, onClick: () -> Unit) {
    Button(
        onClick = onClick,
        shape = RoundedCornerShape(9.dp),
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 5.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = if (selected) Accent else RowBg,
            contentColor = if (selected) Color.White else Muted,
        ),
    ) {
        Text(label, fontSize = 12.sp)
    }
}

/** 局域网配对成功后自动下发的访问密钥：默认隐藏，可显示/复制给异地家人。 */
@Composable
private fun SettingsRemoteAccessCard(vm: AppVm) {
    var show by remember { mutableStateOf(false) }
    val ctx = LocalContext.current
    HcCard(Modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("访问密钥", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
            Spacer(Modifier.weight(1f))
            Pill(
                when {
                    vm.remoteKey.isBlank() -> "未下发"
                    vm.remoteKeyEnabled -> "可异地直接连接"
                    else -> "服务端未开启"
                },
                if (vm.remoteKeyEnabled) Running else Color(0xFFE2B038),
            )
        }
        Spacer(Modifier.height(4.dp))
        if (vm.remoteKey.isBlank()) {
            Text(
                "局域网配对后会自动下发到这里。",
                fontSize = 11.sp,
                color = Muted,
            )
        } else if (!vm.remoteKeyEnabled) {
            // 电脑端没勾选「允许异地设备用访问密钥直接配对」时，密钥不生效，不展示。
            Text(
                "电脑「安全 → 访问密钥」里的开关未开启，异地设备暂时不能用密钥直接配对。",
                fontSize = 11.sp,
                color = Muted,
            )
        } else {
            Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(if (show) groupRemoteKey(vm.remoteKey) else "•••••••• •••••••• •••••••• ••••••••", fontSize = 12.sp, color = AccentDeep, modifier = Modifier.weight(1f))
                IconButton(onClick = { show = !show }, modifier = Modifier.size(30.dp)) {
                    Icon(
                        if (show) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                        if (show) "隐藏密钥" else "显示密钥",
                        tint = Faint,
                        modifier = Modifier.size(17.dp),
                    )
                }
                TextButton(onClick = {
                    val cm = ctx.getSystemService(android.content.ClipboardManager::class.java)
                    cm?.setPrimaryClip(android.content.ClipData.newPlainText("HTTPcore 访问密钥", vm.remoteKey))
                    vm.notice = "访问密钥已复制"
                }) { Text("复制", color = Accent, fontSize = 12.sp) }
            }
            Text(
                "异地配对时选「访问密钥」，填电脑显示的完整地址和这串密钥即可。",
                fontSize = 11.sp,
                color = Muted,
            )
        }
    }
}

@Composable
private fun EndpointRow(
    ep: RemoteEndpoint,
    active: Boolean,
    onDelete: (() -> Unit)?,
    onUse: (() -> Unit)? = null,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .padding(vertical = 2.dp)
            .background(if (active) Mint else Color.Transparent, RoundedCornerShape(9.dp))
            .padding(horizontal = 8.dp, vertical = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            if (ep.kind == "lan") Icons.Default.Wifi else Icons.Default.Link,
            null,
            tint = if (active) Accent else Faint,
            modifier = Modifier.size(16.dp),
        )
        Spacer(Modifier.width(8.dp))
        Column(Modifier.weight(1f)) {
            Text(
                if (ep.kind == "frp" && ep.label.isNotBlank()) ep.label else endpointKindLabel(ep.kind),
                fontSize = 12.sp,
                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                color = if (active) AccentDeep else Info,
            )
            Text(
                // IPv6 字面量一律不展示（前缀随时会变）；地址本身仍可用于手动线路。
                if (isIpv6Endpoint(ep.url)) "IPv6 地址已隐藏" else prettyEndpoint(ep.url),
                fontSize = 10.sp,
                color = Muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (active) {
            Text("使用中", fontSize = 10.sp, color = Accent)
        } else if (onUse != null) {
            TextButton(onClick = onUse) { Text("使用", fontSize = 11.sp, color = Accent) }
        }
        if (onDelete != null) {
            IconButton(onClick = onDelete, modifier = Modifier.size(30.dp)) {
                Icon(Icons.Default.Delete, "删除", tint = Faint, modifier = Modifier.size(17.dp))
            }
        }
    }
}

@Composable
private fun SettingsDiscoveryCard(vm: AppVm) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("发现", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "同一 Wi-Fi 下重新找这台电脑，并用服务器指纹确认身份。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(8.dp))
        Row {
            Button(
                onClick = { vm.rescan() },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("重新扫描") }
            Spacer(Modifier.width(8.dp))
            TextButton(onClick = { vm.refreshMessages() }) { Text("同步消息", color = Accent) }
        }
    }
}

@Composable
private fun SettingsTransferCard(vm: AppVm) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("传输", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "上传与下载支持断点续传；文件夹保持目录结构逐文件传输。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(10.dp))
        // 「电脑能不能直接发文件过来」：默认勾选 = 点一下电脑上的下载就直接开始，
        // 取消勾选 = 每次先弹确认框，避免电脑（或被远程控制的人）往手机里塞东西。
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = vm.pushAutoAccept,
                onCheckedChange = { vm.updatePushAutoAccept(it) },
            )
            Spacer(Modifier.width(2.dp))
            Column(Modifier.weight(1f)) {
                Text("允许电脑直接向这台手机发送文件", fontSize = 13.sp, color = Info)
                Text(
                    if (vm.pushAutoAccept) {
                        "电脑点「下载到设备」后直接开始下载，不用每次确认。"
                    } else {
                        "电脑下发文件时手机会先弹窗，点「接受」才开始下载。"
                    },
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }
        Spacer(Modifier.height(10.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = vm.peerAnnounce,
                onCheckedChange = { vm.updatePeerAnnounce(it) },
            )
            Spacer(Modifier.width(2.dp))
            Column(Modifier.weight(1f)) {
                Text("通告此设备（设备互聊）", fontSize = 13.sp, color = Info)
                Text(
                    if (vm.peerAnnounce) {
                        "其他已通告设备能看到这台设备，可互相发消息；文件发送还取决于对方是否开启接收。"
                    } else {
                        "默认关闭：不会被其他设备发现，也不能与其他设备通信。"
                    },
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }
        // 未通告此设备时互聊本身不生效，文件接收开关也不显示。
        if (vm.peerAnnounce) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Checkbox(
                    checked = vm.peerAcceptFiles,
                    onCheckedChange = { vm.updatePeerAcceptFiles(it) },
                )
                Spacer(Modifier.width(2.dp))
                Column(Modifier.weight(1f)) {
                    Text("允许接受其他设备发送的文件", fontSize = 13.sp, color = Info)
                    Text(
                        if (vm.peerAcceptFiles) {
                            "其他设备可以给这台设备发文件，保存到「下载/${vm.store.downloadSubdir}」。"
                        } else {
                            "只收发消息；对方发文件时会提示「对方不允许文件」。"
                        },
                        fontSize = 10.sp,
                        color = Faint,
                    )
                }
            }
        }
    }
}

/**
 * 后台与通知（v1.37）。
 *
 * 这一页解决的问题很具体：Android 的省电策略默认会把「常驻长连接」冻结掉，
 * 用户只装个 App 是收不到后台消息的。所以除了开关，还要把系统层面的三件事
 * 明确引导出来：通知权限、电池优化「无限制」、厂商自启动管理。
 */
/**
 * 同意条款后请求一次通知权限（Android 13+）。用户拒绝也不会阻断使用，
 * 只是后台消息提醒会没有声音/横幅，设置页可以再引导去开。
 */
private fun requestNotificationAfterTerms(vm: AppVm, activity: Activity?) {
    if (activity == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
    if (activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
        PackageManager.PERMISSION_GRANTED
    ) return
    vm.store.notiAskedOnce = true
    runCatching {
        activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 9002)
        HLog.i("后台", "同意条款后请求通知权限")
    }
}

@Composable
private fun SettingsBackgroundCard(vm: AppVm) {
    val ctx = LocalContext.current
    val activity = remember(ctx) { ctx.findActivity() }
    val owner = LocalLifecycleOwner.current
    var notiOk by remember { mutableStateOf(PowerGuide.notificationsEnabled(ctx)) }
    var batteryOk by remember { mutableStateOf(PowerGuide.ignoringBatteryOptimizations(ctx)) }
    var bgRun by remember { mutableStateOf(vm.store.backgroundRun) }
    var boot by remember { mutableStateOf(vm.store.bootStart) }
    // 从系统设置页返回时重新读状态：用户可能刚在里面开了通知/关了电池优化。
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e ->
            if (e == Lifecycle.Event.ON_RESUME) {
                notiOk = PowerGuide.notificationsEnabled(ctx)
                batteryOk = PowerGuide.ignoringBatteryOptimizations(ctx)
                bgRun = vm.store.backgroundRun
                boot = vm.store.bootStart
            }
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }

    HcCard(Modifier.fillMaxWidth()) {
        Text("后台与通知", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "后台服务独立运行；需要通知权限、电池优化「无限制」和自启动权限，点「权限引导」逐项设置。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(10.dp))

        // 后台运行
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = bgRun,
                onCheckedChange = {
                    bgRun = it
                    vm.setBackgroundRun(it)
                    // 开启后台运行但还没给通知权限：顺手请求一次，否则后台服务没法提醒。
                    if (it && !PowerGuide.notificationsEnabled(ctx)) {
                        requestNotificationAfterTerms(vm, activity)
                    }
                },
            )
            Column(Modifier.weight(1f)) {
                Text("后台运行（常驻通知）", fontSize = 13.sp, color = Info)
                Text(
                    if (bgRun) "后台服务运行时显示常驻通知，新消息、下发和下载完成会通知。"
                    else "关闭后 App 退到后台不再保持连接。",
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }
        // 开机自启
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = boot,
                onCheckedChange = {
                    boot = it
                    vm.setBootStart(it)
                },
            )
            Column(Modifier.weight(1f)) {
                Text("开机自启", fontSize = 13.sp, color = Info)
                Text(
                    "重启手机后自动恢复后台服务。",
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }

        Spacer(Modifier.height(8.dp))
        HorizontalDivider(color = CardStroke)
        Spacer(Modifier.height(8.dp))

        // 系统状态 + 引导
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("通知权限", fontSize = 12.sp, color = Muted, modifier = Modifier.width(72.dp))
            Text(
                if (notiOk) "已开启" else "未开启",
                fontSize = 12.sp,
                color = if (notiOk) AccentDeep else Crashed,
            )
            Spacer(Modifier.weight(1f))
            TextButton(onClick = { PowerGuide.openNotificationSettings(ctx) }) {
                Text(if (notiOk) "系统设置" else "去开启", color = Accent)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("通知样式", fontSize = 12.sp, color = Muted, modifier = Modifier.width(72.dp))
            Text("横幅弹出 / 提示音", fontSize = 12.sp, color = Muted)
            Spacer(Modifier.weight(1f))
            TextButton(onClick = { PowerGuide.openMessageChannelSettings(ctx) }) {
                Text("新消息设置", color = Accent)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("电池优化", fontSize = 12.sp, color = Muted, modifier = Modifier.width(72.dp))
            Text(
                if (batteryOk) "无限制" else "可能被限制",
                fontSize = 12.sp,
                color = if (batteryOk) AccentDeep else Crashed,
            )
            Spacer(Modifier.weight(1f))
            TextButton(onClick = { PowerGuide.requestIgnoreBatteryOptimizations(ctx) }) {
                Text(if (batteryOk) "查看" else "设为无限制", color = Accent)
            }
        }
        Text(
            "部分系统会限制后台连接：请把电池优化设为「无限制」，并允许自启动。",
            fontSize = 10.sp,
            color = Faint,
        )
        Spacer(Modifier.height(4.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                onClick = { vm.openPermissionGuide() },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
            ) { Text("权限引导", fontSize = 12.sp) }
            Button(
                onClick = { PowerGuide.openAutoStartSettings(ctx) },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
            ) { Text("打开自启动管理", fontSize = 12.sp) }
        }
    }
}

/** 更新：开关 + 镜像 + 真实检查 GitHub Releases（只检查，不自动安装）。 */
@Composable
private fun SettingsUpdateCard(vm: AppVm, appVer: String) {
    val ctx = LocalContext.current
    var auto by remember { mutableStateOf(vm.store.updateAuto) }
    var mirror by remember { mutableStateOf(vm.store.updateMirror) }
    HcCard(Modifier.fillMaxWidth()) {
        Text("更新", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "当前版本 v$appVer；检查 GitHub Releases（${UpdateApi.REPO}），可指定镜像前缀加速访问。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(10.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(
                checked = auto,
                onCheckedChange = {
                    auto = it
                    vm.store.updateAuto = it
                },
            )
            Column(Modifier.weight(1f)) {
                Text("自动检查更新", fontSize = 13.sp, color = Info)
                Text(
                    "只检查新版本，不自动下载安装。",
                    fontSize = 10.sp,
                    color = Faint,
                )
            }
        }
        Spacer(Modifier.height(6.dp))
        OutlinedTextField(
            value = mirror,
            onValueChange = { mirror = it },
            modifier = Modifier.fillMaxWidth(),
            label = { Text("镜像地址（留空 = 直连 GitHub）", fontSize = 11.sp) },
            placeholder = { Text("https://ghproxy.example", fontSize = 11.sp) },
            singleLine = true,
        )
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                onClick = {
                    vm.store.updateMirror = mirror.trim()
                    vm.notice = if (mirror.isBlank()) "已改为直连 GitHub" else "镜像地址已保存"
                },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
            ) { Text("保存镜像", fontSize = 12.sp) }
            Button(
                onClick = { vm.checkUpdate(appVer) },
                enabled = !vm.updateChecking,
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text(if (vm.updateChecking) "正在检查…" else "检查更新", fontSize = 12.sp) }
        }
        vm.updateMsg?.let { msg ->
            Spacer(Modifier.height(6.dp))
            Text(
                msg,
                fontSize = 10.5.sp,
                color = if (vm.updateOk) AccentDeep else Crashed,
                lineHeight = 16.sp,
            )
        }
        if (vm.updateReleaseUrl != null || vm.updateApkUrl != null) {
            Spacer(Modifier.height(6.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                vm.updateReleaseUrl?.let { url ->
                    Button(
                        onClick = {
                            runCatching {
                                ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                            }
                        },
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
                    ) { Text("打开发布页", fontSize = 12.sp) }
                }
                vm.updateApkUrl?.let { url ->
                    Button(
                        onClick = {
                            runCatching {
                                ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                            }
                        },
                        shape = RoundedCornerShape(10.dp),
                        colors = ButtonDefaults.buttonColors(containerColor = Mint, contentColor = Info),
                    ) { Text("下载 Android 安装包", fontSize = 12.sp) }
                }
            }
        }
        if (vm.store.lastUpdateCheckMs > 0) {
            Spacer(Modifier.height(4.dp))
            Text("上次检查 ${hm(vm.store.lastUpdateCheckMs)}", fontSize = 10.sp, color = Faint)
        }
    }
}

/** 使用条款（v1.37）：状态与全文查看。移动端不提供「撤回同意并退出」入口
 *  （同意只在首启闸门做一次；要停止使用直接退出 App 即可）。 */
@Composable
private fun SettingsTermsCard(vm: AppVm) {
    var showText by remember { mutableStateOf(false) }
    HcCard(Modifier.fillMaxWidth()) {
        Text("使用条款", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "已同意 v${vm.store.termsVersion} · ${hm(vm.store.termsAcceptedMs)}",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            "请确保服务端为您信任的环境。文件共享、远程桌面与公网穿透都可能让别人访问这台电脑；" +
                "不同意条款时程序会直接退出，不建立任何连接。",
            fontSize = 10.sp,
            color = Faint,
        )
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButton(onClick = { showText = true }) { Text("查看完整条款", color = Accent) }
        }
    }
    if (showText) {
        TermsTextDialog(onDismiss = { showText = false })
    }
}

/** 条款全文窗口（设置页里重新阅读；首启也是同一个窗口样式，内容同一份）。 */
@Composable
private fun TermsTextDialog(onDismiss: () -> Unit) {
    val ctx = LocalContext.current
    val text = remember { Terms.read(ctx) }
    val (title, version) = remember(text) { Terms.heading(text) }
    val sections = remember(text) { Terms.sections(text) }
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Box(
            Modifier
                .fillMaxSize()
                .padding(horizontal = 20.dp, vertical = 28.dp),
            contentAlignment = Alignment.Center,
        ) {
            Surface(
                shape = RoundedCornerShape(20.dp),
                color = CardWhite,
                border = BorderStroke(1.dp, CardStroke),
                shadowElevation = 8.dp,
                modifier = Modifier
                    .fillMaxWidth()
                    .widthIn(max = LocalHcWindow.current.dialogMax)
                    .fillMaxHeight(0.78f),
            ) {
                Column(Modifier.padding(horizontal = 18.dp, vertical = 16.dp)) {
                    Text(title, fontSize = 17.sp, fontWeight = FontWeight.Bold, color = Info)
                    Text(version, fontSize = 11.sp, color = Muted)
                    Spacer(Modifier.height(8.dp))
                    TermsTextBody(sections, Modifier.weight(1f).fillMaxWidth())
                    Spacer(Modifier.height(8.dp))
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center) {
                        TextButton(onClick = onDismiss) { Text("关闭", color = Accent) }
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsVideoCard(videoDec: String, onPick: (String, String) -> Unit) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("视频解码", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "自动优先硬解，失败回退软解；手机和电脑都支持硬解/软解。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf(
                "auto" to "自动",
                "hardware" to "硬件",
                "software" to "软件",
            ).forEach { (mode, label) ->
                val on = videoDec == mode
                Button(
                    onClick = { onPick(mode, label) },
                    shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = if (on) Accent else Mint,
                        contentColor = if (on) Color.White else Info,
                    ),
                ) { Text(label, fontSize = 12.sp) }
            }
        }
        Spacer(Modifier.height(4.dp))
        Text(
            "当前：${
                when (videoDec) {
                    "hardware" -> "硬件解码"
                    "software" -> "软件解码"
                    else -> "自动"
                }
            }",
            fontSize = 10.sp,
            color = Faint,
        )
    }
}

@Composable
private fun SettingsLogCard(vm: AppVm) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("运行日志", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "日志自动写入应用私有目录，默认保留最近 7 天。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(8.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Button(
                onClick = { vm.exportLogs() },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("导出运行日志") }
            Spacer(Modifier.width(8.dp))
            TextButton(onClick = { vm.clearLogs() }) { Text("清空日志", color = Muted) }
        }
        Spacer(Modifier.height(4.dp))
        Text(
            "闪退或传输失败时，把导出的 zip 发给开发者即可定位。",
            fontSize = 10.sp,
            color = Faint,
        )
    }
}

@Composable
private fun SettingsFeedbackCard(vm: AppVm) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("意见反馈", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "将遇到的问题发送至以下邮箱（点击邮箱即可复制）：",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(8.dp))
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            listOf(
                "2660241902@qq.com",
                "patriciajasuary582@gmail.com",
            ).forEach { email ->
                Surface(
                    shape = RoundedCornerShape(8.dp),
                    color = Mint,
                    border = BorderStroke(1.dp, Accent),
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(8.dp))
                        .clickable { vm.copyText(email, "反馈邮箱") },
                ) {
                    Text(
                        email,
                        fontSize = 12.5.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = AccentDeep,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp),
                    )
                }
            }
        }
        Spacer(Modifier.height(8.dp))
        Text(
            "邮件格式：标题「httpcore问题反馈」 + 正文说明问题 + 日志附件（可先点「导出运行日志」）。",
            fontSize = 11.sp,
            color = Muted,
            lineHeight = 16.sp,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            "欢迎反馈，邮件由大肥鱼接收，预计处理时间为 72 小时。",
            fontSize = 11.sp,
            color = Muted,
            lineHeight = 16.sp,
        )
    }
}

@Composable
private fun SettingsDownloadCard(
    dlDir: String,
    dlEdit: String,
    onChange: (String) -> Unit,
    onSave: () -> Unit,
) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("下载保存位置", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "Android 10+ 写入「下载」目录；支持多级子目录，如 HTTPcore/接收。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(8.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = dlEdit,
                onValueChange = onChange,
                singleLine = true,
                label = { Text("子目录") },
                modifier = Modifier.weight(1f),
                shape = RoundedCornerShape(10.dp),
            )
            Spacer(Modifier.width(8.dp))
            Button(
                onClick = onSave,
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("保存") }
        }
        Spacer(Modifier.height(4.dp))
        Text("当前：下载/$dlDir", fontSize = 10.sp, color = Faint)
    }
}

@Composable
private fun SettingsLocalCard(
    granted: Boolean,
    defaultPath: String,
    onRequest: () -> Unit,
    onRecheck: () -> Unit,
) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("本地文件", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            if (Build.VERSION.SDK_INT >= 30) {
                "浏览手机文件需要「所有文件访问」权限；只读写你点开的文件。"
            } else {
                "浏览手机文件需要存储读写权限。"
            },
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(6.dp))
        InfoRow("状态", if (granted) "已授权" else "未授权")
        InfoRow("默认进入", defaultPath)
        Spacer(Modifier.height(6.dp))
        Row {
            Button(
                onClick = onRequest,
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text(if (granted) "重新授权" else "授予文件访问权限") }
            Spacer(Modifier.width(8.dp))
            TextButton(onClick = onRecheck) { Text("重新检查", color = Accent) }
        }
    }
}

@Composable
private fun SettingsQueueCard(vm: AppVm) {
    HcCard(Modifier.fillMaxWidth()) {
        Text("计划任务", fontWeight = FontWeight.SemiBold, fontSize = 15.sp, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "服务端不在线时，消息和文件先排队，连上后自动处理。",
            fontSize = 11.sp,
            color = Muted,
        )
        Spacer(Modifier.height(6.dp))
        InfoRow("待处理", "${vm.outbox.size} 项")
        Row {
            Button(
                onClick = {
                    if (vm.online) vm.flushOutbox()
                    else vm.notice = "服务端不在线，连接后会自动处理"
                },
                shape = RoundedCornerShape(10.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
            ) { Text("立即处理") }
            Spacer(Modifier.width(8.dp))
            TextButton(onClick = { vm.clearUploads() }) {
                Text("清理已结束", color = Muted)
            }
        }
    }
}

@Composable
fun InfoRow(k: String, v: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
        Text(k, fontSize = 12.sp, color = Muted, modifier = Modifier.width(58.dp))
        Text(v, fontSize = 12.sp, color = Info, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

// ===================================================================== 工具

/** 解析电脑概览页二维码：httpcore://pair?host=...&port=...&code=...&fp=... */
private data class PairQr(val host: String, val port: Int, val code: String, val fp: String?)

private fun parsePairQr(text: String): PairQr? {
    val u = runCatching { Uri.parse(text) }.getOrNull() ?: return null
    if (u.scheme != "httpcore" || u.host != "pair") return null
    val host = u.getQueryParameter("host")?.trim().orEmpty()
    val port = u.getQueryParameter("port")?.toIntOrNull() ?: 48620
    val code = u.getQueryParameter("code")?.trim()?.uppercase().orEmpty()
    val fp = u.getQueryParameter("fp")?.trim()?.takeIf { it.isNotEmpty() }
    if (host.isEmpty() || code.length != 6 || !code.all { it.code < 128 && it.isLetterOrDigit() }) return null
    return PairQr(host, port, code, fp)
}

private fun Throwable.isNetworkLike(): Boolean =
    this is java.io.IOException || this is java.net.SocketTimeoutException || this is java.net.ConnectException

internal fun humanSize(n: Long): String {    val u = arrayOf("B", "KB", "MB", "GB", "TB")
    var v = n.toDouble()
    var i = 0
    while (v >= 1024 && i < u.size - 1) {
        v /= 1024; i++
    }
    return if (i == 0) "$n${u[i]}" else String.format(Locale.US, "%.1f%s", v, u[i])
}

private fun hm(ts: Long): String {
    if (ts <= 0) return ""
    val f = SimpleDateFormat("MM-dd HH:mm", Locale.getDefault())
    return f.format(Date(ts))
}
