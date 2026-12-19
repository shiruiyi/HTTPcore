package com.httpcore.app

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.BatteryFull
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.PhotoCamera
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver

/**
 * 启动权限引导（v1.41）。
 *
 * 首次启动（同意条款之后）逐项引导用户开启 App 需要的权限：
 * 通知 → 电池优化「无限制」→ 自启动 / 后台保护 → 所有文件访问（可选）→ 相机（可选）。
 * 每一步都可以「跳过」，跳过（或全部跳过）也直接进入 App；设置页可以重新打开本页复查。
 *
 * 说明：自启动 / 厂商后台保护没有可靠的系统 API 可查询，这里只能打开对应设置页并在返回后
 * 视为「已前往设置」，交给用户自己确认；其余权限返回页面时按系统真实状态刷新。
 */
private data class PermGuideStep(
    val key: String,
    val icon: ImageVector,
    val title: String,
    val tag: String,
    val desc: String,
    val optional: Boolean,
)

private fun Context.findActivityOrNull(): Activity? {
    var c: Context = this
    while (c is ContextWrapper) {
        if (c is Activity) return c
        c = c.baseContext
    }
    return null
}

@Composable
internal fun PermissionGuideScreen(vm: AppVm) {
    val ctx = LocalContext.current
    val owner = LocalLifecycleOwner.current

    val steps = remember(ctx) {
        listOf(
            PermGuideStep(
                key = "noti",
                icon = Icons.Filled.Notifications,
                title = "通知权限",
                tag = "新消息提醒 · 后台常驻",
                desc = "允许 HTTPcore 发送通知。电脑发来的消息、其他设备在「设备互聊」发来的消息、下发文件会用系统默认通知音并横幅弹出提醒；" +
                    "后台常驻状态也靠通知显示。",
                optional = false,
            ),
            PermGuideStep(
                key = "battery",
                icon = Icons.Filled.BatteryFull,
                title = "电池优化「无限制」",
                tag = "锁屏后长连接不被冻结",
                desc = "把 HTTPcore 设为不受电池优化限制。否则锁屏后系统可能冻结后台网络，" +
                    "电脑端看起来就像是「手机断开了」。",
                optional = false,
            ),
            PermGuideStep(
                key = "auto",
                icon = Icons.Filled.Settings,
                title = "自启动与后台保护",
                tag = "划掉最近任务后仍保持连接",
                desc = "国产 ROM 在划掉最近任务时可能把整个 App（含独立进程里的后台服务）一起清理。" +
                    "请在厂商设置里允许 HTTPcore 自启动 / 后台活动，并在最近任务卡片上把本 App 锁定（下拉或点锁）。",
                optional = false,
            ),
            PermGuideStep(
                key = "storage",
                icon = Icons.Filled.Folder,
                title = "所有文件访问",
                tag = "本机文件 · 解压 · 指定下载目录",
                desc = "浏览手机文件、压缩/解压、把下载文件直接写进「下载」目录需要文件访问权限。" +
                    "不授权也能收发消息、使用 App 自己的目录。",
                optional = true,
            ),
            PermGuideStep(
                key = "camera",
                icon = Icons.Filled.PhotoCamera,
                title = "相机",
                tag = "扫码配对 · 拍照发送",
                desc = "扫描电脑上的配对二维码、拍照发消息时需要。不授权不影响手动输入地址配对和收发消息。",
                optional = true,
            ),
        )
    }

    var index by remember { mutableIntStateOf(0) }
    // 每次从系统设置/授权框返回都 ++，让下面的权限状态按系统真实值重新读取。
    var refreshTick by remember { mutableIntStateOf(0) }
    var notiRequested by remember { mutableStateOf(false) }
    var openedAuto by remember { mutableStateOf(false) }
    var autoHandled by remember { mutableStateOf(false) }
    // 从「自启动设置」返回的次数：只有回到本页（ON_RESUME）才推进，避免刚点「去设置」就跳步。
    var autoReturn by remember { mutableIntStateOf(0) }
    val openedAutoState = rememberUpdatedState(openedAuto)

    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e ->
            if (e == Lifecycle.Event.ON_RESUME) {
                refreshTick++
                if (openedAutoState.value) autoReturn++
            }
        }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }

    val notifLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { refreshTick++ }
    val camLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { refreshTick++ }
    val askStorage = rememberLocalAccessRequest { refreshTick++ }

    val step = steps[index.coerceIn(0, steps.lastIndex)]

    // 从「自启动管理」返回：无法查询真实开关状态，按用户已经去过设置处理并自动进入下一步。
    LaunchedEffect(autoReturn) {
        if (autoReturn > 0) {
            autoReturn = 0
            if (openedAuto && steps.getOrNull(index)?.key == "auto") {
                openedAuto = false
                autoHandled = true
                refreshTick++
                if (index < steps.lastIndex) index++ else vm.finishPermissionGuide()
            }
        }
    }

    fun grantedNow(key: String): Boolean = when (key) {
        "noti" -> PowerGuide.notificationsEnabled(ctx) &&
            (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ctx.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)

        "battery" -> PowerGuide.ignoringBatteryOptimizations(ctx)
        "auto" -> autoHandled
        "storage" -> hasLocalStorageAccess(ctx)
        "camera" -> ctx.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
        else -> false
    }

    // 读取 refreshTick 让重组随返回/授权结果刷新。
    @Suppress("UNUSED_VARIABLE")
    val tick = refreshTick
    val ok = grantedNow(step.key)

    val hint = when (step.key) {
        "noti" ->
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                "点「去授权」会弹出系统通知权限框；如果之前选过「不再询问」，会跳到本 App 的通知设置页。" +
                    "若收到消息只有通知栏图标、没有横幅弹出或没声音，请到 系统设置 → 通知 → HTTPcore →「新消息」/「设备消息」" +
                    "里打开「横幅通知 / 悬浮通知 / 锁屏通知」并选系统提示音（设置 → 后台与通知 →「新消息设置」可直达）。"
            } else {
                "点「去授权」打开本 App 的通知设置页，确认允许通知。"
            }

        "battery" -> "点「去设置」后在系统页面选「无限制 / 允许后台高耗电」；返回后这里会自动变成已授权。"
        "auto" -> PowerGuide.oemBackgroundHint(ctx)
        "storage" -> "Android 11 及以上会打开「所有文件访问」开关页；旧系统走存储读写授权框。返回后自动刷新状态。"
        "camera" -> "点「去授权」后允许相机即可；只在扫码或拍照时才调用相机。"
        else -> ""
    }

    val primaryText = when {
        ok -> if (index == steps.lastIndex) "完成" else "下一步"
        step.key == "battery" || step.key == "auto" -> "去设置"
        else -> "去授权"
    }
    val statusText = when {
        ok -> if (step.key == "auto") "已前往设置" else "已授权"
        step.optional -> "未授权 · 可选"
        step.key == "auto" -> "需手动开启"
        else -> "未授权"
    }
    val statusBg = if (ok) Mint else Color(0xFFFFF0F0)
    val statusFg = when {
        ok -> AccentDeep
        step.optional || step.key == "auto" -> Muted
        else -> Crashed
    }

    fun goNext() {
        if (index >= steps.lastIndex) vm.finishPermissionGuide() else index++
    }

    fun doAction() {
        when (step.key) {
            "noti" -> {
                val act = ctx.findActivityOrNull()
                val permGranted = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                    ctx.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !permGranted) {
                    if (notiRequested && act != null &&
                        !act.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)
                    ) {
                        // 用户之前选了「不再询问」：系统框不会再弹，只能去应用通知设置手动开启。
                        PowerGuide.openNotificationSettings(ctx)
                    } else {
                        notiRequested = true
                        notifLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                    }
                } else {
                    // 系统权限有了但通知总开关被关：去应用通知设置打开。
                    PowerGuide.openNotificationSettings(ctx)
                }
            }

            "battery" -> {
                if (!PowerGuide.requestIgnoreBatteryOptimizations(ctx)) {
                    vm.notice = "打不开电池优化设置，请在系统设置 → 应用 → HTTPcore 里手动设为无限制"
                }
            }

            "auto" -> {
                if (PowerGuide.openAutoStartSettings(ctx)) {
                    openedAuto = true
                } else {
                    vm.notice = "打不开自启动设置，请在系统设置里手动允许 HTTPcore 自启动 / 后台运行"
                }
            }

            "storage" -> askStorage()
            "camera" -> camLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    BackHandler {
        if (index > 0) index-- else vm.finishPermissionGuide()
    }

    Column(
        Modifier
            .fillMaxSize()
            .background(Brush.verticalGradient(listOf(BgTop, BgBottom)))
            .windowInsetsPadding(WindowInsets.safeDrawing)
            .padding(horizontal = 20.dp, vertical = 14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                "HTTPcore · 启动设置",
                fontSize = 12.sp,
                color = AccentDeep,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.weight(1f),
            )
            Text(
                "跳过全部",
                fontSize = 12.sp,
                color = Muted,
                modifier = Modifier
                    .clickable { vm.finishPermissionGuide() }
                    .padding(horizontal = 8.dp, vertical = 6.dp),
            )
        }
        Spacer(Modifier.height(4.dp))
        Text("按提示逐项授权", fontSize = 22.sp, fontWeight = FontWeight.Bold, color = Info)
        Spacer(Modifier.height(4.dp))
        Text(
            "每个步骤都能点「跳过」，不授权也能直接进入 App；之后可在「设置 → 后台与通知 → 权限引导」重新打开。",
            fontSize = 12.sp,
            color = Muted,
            lineHeight = 18.sp,
        )
        Spacer(Modifier.height(14.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                "第 ${index + 1} / ${steps.size} 步",
                fontSize = 12.sp,
                color = AccentDeep,
                fontWeight = FontWeight.SemiBold,
            )
            Spacer(Modifier.weight(1f))
            Text(step.title, fontSize = 11.sp, color = Faint)
        }
        Spacer(Modifier.height(6.dp))
        LinearProgressIndicator(
            progress = { (index + 1f) / steps.size },
            modifier = Modifier.fillMaxWidth().height(5.dp),
            color = Accent,
            trackColor = Mint,
        )
        Spacer(Modifier.height(16.dp))

        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            HcCard(Modifier.fillMaxWidth()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        Modifier.size(44.dp).background(Mint, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(step.icon, contentDescription = null, tint = Accent, modifier = Modifier.size(24.dp))
                    }
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        Text(step.title, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = Info)
                        Text(step.tag, fontSize = 11.sp, color = Muted)
                    }
                    Spacer(Modifier.width(8.dp))
                    Box(
                        Modifier
                            .background(statusBg, RoundedCornerShape(20.dp))
                            .padding(horizontal = 9.dp, vertical = 4.dp),
                    ) {
                        Text(statusText, fontSize = 10.sp, color = statusFg, fontWeight = FontWeight.Medium)
                    }
                }
                Spacer(Modifier.height(12.dp))
                Text(step.desc, fontSize = 12.sp, color = Muted, lineHeight = 19.sp)
                Spacer(Modifier.height(10.dp))
                Box(
                    Modifier
                        .fillMaxWidth()
                        .background(Mint, RoundedCornerShape(10.dp))
                        .padding(horizontal = 12.dp, vertical = 9.dp),
                ) {
                    Text(hint, fontSize = 11.sp, color = Info, lineHeight = 17.sp)
                }
            }
            Spacer(Modifier.height(10.dp))
            Text(
                "提示：权限只用于对应的功能，App 不会上传与本机文件无关的内容；随时可以回到系统设置里关闭。",
                fontSize = 10.sp,
                color = Faint,
            )
        }

        Spacer(Modifier.height(10.dp))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            OutlinedButton(
                onClick = { goNext() },
                shape = RoundedCornerShape(12.dp),
                border = BorderStroke(1.dp, CardStroke),
                modifier = Modifier.weight(0.38f).height(46.dp),
            ) {
                Text("跳过", color = Muted, fontSize = 14.sp)
            }
            Button(
                onClick = { if (ok) goNext() else doAction() },
                shape = RoundedCornerShape(12.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
                modifier = Modifier.weight(0.62f).height(46.dp),
            ) {
                Text(primaryText, color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}