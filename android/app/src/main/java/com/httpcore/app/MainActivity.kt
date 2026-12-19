package com.httpcore.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels

class MainActivity : ComponentActivity() {
    private val vm: AppVm by viewModels()

    /** 前台心跳：每 5 秒刷新一次，:bg 后台进程靠它判断 App 是否还在前台。 */
    private val fgHandler = Handler(Looper.getMainLooper())
    private val fgTicker = object : Runnable {
        override fun run() {
            if (BackgroundService.appForeground) {
                runCatching { BgBridge.markForeground(applicationContext) }
                fgHandler.postDelayed(this, 5_000L)
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // 运行日志尽早初始化：后面任何页面/网络/崩溃都有地方落盘。
        HLog.init(applicationContext)
        HLog.i("UI", "MainActivity.onCreate（savedInstanceState=${savedInstanceState != null}）")
        // 全面屏 / 刘海屏：内容铺满屏幕，由 Compose 的 safeDrawing 负责避让系统栏和挖孔。
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT),
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        handleIntent(intent)
        // v1.41：通知权限不再在 Activity 里偷偷抢先弹系统框 —— 统一由启动后的「权限引导」逐项请求
        //（有跳过按钮，跳过也不阻断使用）。setContent { HcApp(vm) } 里根据 permGuideDone 决定是否显示引导。
        setContent { HcApp(vm) }
    }

    override fun onStart() {
        super.onStart()
        // 主界面在前台：消息由界面自己提示，后台服务不再弹系统通知
        BackgroundService.appForeground = true
        runCatching { BgBridge.markForeground(applicationContext) }
        fgHandler.removeCallbacks(fgTicker)
        fgHandler.post(fgTicker)
        // 重启/回前台时把「检查更新」的消息基线同步一下，避免打开 App 后
        // 后台服务又把刚看过的消息弹成通知；同时同步后台进程可能记下的手动断开状态。
        vm.onAppForeground()
    }

    override fun onStop() {
        // 退到后台 / 被划掉：把当前最新消息记成“已看”，后台服务不再补通知旧消息。
        BackgroundService.appForeground = false
        fgHandler.removeCallbacks(fgTicker)
        runCatching { vm.onAppBackground() }
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        HLog.i("UI", "MainActivity.onNewIntent action=${intent.action} type=${intent.type}")
        handleIntent(intent)
    }

    override fun onDestroy() {
        BackgroundService.appForeground = false
        fgHandler.removeCallbacks(fgTicker)
        HLog.i("UI", "MainActivity.onDestroy（isFinishing=$isFinishing）")
        super.onDestroy()
    }

    /**
     * 接收文件管理器「分享 / 发送到 HTTPcore」。
     *
     * - `ACTION_SEND` + `EXTRA_STREAM`：单个文件/图片/视频；
     * - `ACTION_SEND_MULTIPLE`：多选；
     * - 纯文本仍然走原来的消息框逻辑（和旧版一致）。
     *
     * 文件交给 `AppVm.shareFiles`：上传到共享目录「手机分享」并发一条文件消息。
     */
    private fun handleIntent(i: Intent?) {
        if (i == null) return
        // v1.41.2：点「设备消息」通知直接打开对应设备的互聊页
        i.getStringExtra(HcNotifications.EXTRA_PEER_ID)?.let { peer ->
            if (peer.isNotBlank()) {
                HLog.i("UI", "通知跳转设备互聊：${peer.take(12)}…")
                vm.openPeer(peer)
                i.removeExtra(HcNotifications.EXTRA_PEER_ID)
            }
        }
        when (i.action) {
            Intent.ACTION_SEND -> {
                val uris = shareUris(i)
                if (uris.isNotEmpty()) {
                    HLog.i("分享", "收到 ${uris.size} 个分享文件（type=${i.type}）")
                    vm.shareFiles(uris)
                    return
                }
                if (i.type?.startsWith("text/") == true) {
                    i.getStringExtra(Intent.EXTRA_TEXT)?.let { vm.shareText(it) }
                }
            }

            Intent.ACTION_SEND_MULTIPLE -> {
                val uris = shareUris(i)
                if (uris.isNotEmpty()) {
                    HLog.i("分享", "收到 ${uris.size} 个分享文件（多选，type=${i.type}）")
                    vm.shareFiles(uris)
                }
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun shareUris(i: Intent): List<Uri> {
        val out = mutableListOf<Uri>()
        when (i.action) {
            Intent.ACTION_SEND -> {
                val one: Uri? = i.getParcelableExtra(Intent.EXTRA_STREAM)
                if (one != null) out.add(one)
            }

            Intent.ACTION_SEND_MULTIPLE -> {
                val many: ArrayList<Uri>? = i.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                if (many != null) out.addAll(many)
            }
        }
        // 有些文件管理器把多选放在 ClipData 里而不是 EXTRA_STREAM，两处都收。
        i.clipData?.let { clip ->
            for (k in 0 until clip.itemCount) {
                clip.getItemAt(k).uri?.let { u -> if (!out.contains(u)) out.add(u) }
            }
        }
        return out
    }

    /** Android 13+ 通知权限：同意条款后首次启动问一次；用户拒绝也不反复骚扰。 */
    private fun askNotificationOnce() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        if (!vm.termsAccepted) return
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        ) return
        val store = vm.store
        if (store.notiAskedOnce) return
        store.notiAskedOnce = true
        HLog.i("后台", "请求通知权限")
        runCatching {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_NOTI)
        }
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_NOTI) {
            val ok = grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED
            HLog.i("后台", "通知权限结果：${if (ok) "已授予" else "被拒绝"}")
            if (!ok) {
                vm.notice = "没有通知权限：后台收到消息时无法提醒，可在设置页重新开启"
            }
        }
    }

    companion object {
        private const val REQ_NOTI = 9001
    }
}