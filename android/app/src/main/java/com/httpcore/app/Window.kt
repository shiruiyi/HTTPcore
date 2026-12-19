package com.httpcore.app

import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * 窗口尺寸参数：手机 / 平板 / 折叠屏 / 横屏共用一套。
 *
 * [smallestDp] 取 `smallestScreenWidthDp`（设备最小边，和当前方向无关）：
 * 10 寸平板横竖都是 700+，所以横过来不会被当成手机；手机横屏虽然 width 有 800+，
 * 但最小边还是 400 左右，网格密度/行高仍按手机算，只把导航换成侧栏。
 */
data class HcWindow(
    val widthDp: Int,
    val heightDp: Int,
    val smallestDp: Int,
) {
    /** 平板（>= 7 寸）：决定网格密度、行高、弹窗最大宽度。 */
    val isTablet: Boolean get() = smallestDp >= 600

    /** 宽度够放侧边导航栏：平板 + 横屏手机都走 Rail，把底部空间留给内容。 */
    val useRail: Boolean get() = widthDp >= 600

    /** 够宽到能排两列（设置页）。 */
    val twoColumn: Boolean get() = widthDp >= 900

    /** 消息气泡最大宽度：窄屏 300dp 刚合适，600dp 以上（平板/横屏）放宽到 460dp 才不显得挤。 */
    val bubbleMax: Dp get() = if (widthDp >= 600) 460.dp else 300.dp

    /** 平铺视图的网格单元最小宽度。 */
    val gridMin: Dp get() = if (isTablet) 128.dp else 104.dp

    /** 内容区最大宽度。宽屏居中，卡片不会被拉成一条横幅；null = 不限制。 */
    val contentMax: Dp? get() = if (widthDp >= 840) 1000.dp else null

    /** 文件列表行高（垂直内边距）：平板上手指更远，行高放大一点。 */
    val rowVertical: Dp get() = if (isTablet) 12.dp else 9.dp

    /** 自绘弹窗的最大宽度（系统 AlertDialog 自己会适配，不用管）。 */
    val dialogMax: Dp get() = if (isTablet) 520.dp else 440.dp
}

internal val LocalHcWindow = compositionLocalOf { HcWindow(360, 640, 360) }

@Composable
internal fun rememberHcWindow(): HcWindow {
    val cfg = LocalConfiguration.current
    return remember(cfg.screenWidthDp, cfg.screenHeightDp, cfg.smallestScreenWidthDp) {
        HcWindow(
            widthDp = cfg.screenWidthDp,
            heightDp = cfg.screenHeightDp,
            smallestDp = cfg.smallestScreenWidthDp,
        )
    }
}