package com.httpcore.app

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.KeyboardHide
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

// ---------------------------------------------------------------------------
// 自制软键盘：手机只当「物理键盘」，把 Windows 虚拟键码（VK）一个个发过去，
// 中文/日文/符号全部由电脑上自己的输入法组词。不再用 KEYEVENTF_UNICODE 直接
// 注入最终文本（那条路会把输入法的候选框整个跳过，中文输入体验很差）。
// ---------------------------------------------------------------------------

/** 一个按键：普通键发 VK；mod 非空表示修饰键（只切换本地状态）；close 表示收起键盘。 */
internal data class KbKey(
    val label: String,
    val vk: Int = 0,
    val weight: Float = 1f,
    val mod: String? = null,
    val close: Boolean = false,
    /** 长按连发（退格 / 方向键）。 */
    val repeatable: Boolean = false,
    /** 功能键（颜色更深，和字母区分开）。 */
    val fn: Boolean = false,
    /** 发送时不带本地粘住的修饰键（「中/英」必须是一次裸 Shift）。 */
    val bareMods: Boolean = false,
)

// Windows VK 码
private const val VK_BACK = 0x08
private const val VK_TAB = 0x09
private const val VK_RETURN = 0x0D
private const val VK_SHIFT = 0x10
private const val VK_CTRL = 0x11
private const val VK_ALT = 0x12
private const val VK_CAPS = 0x14
private const val VK_ESC = 0x1B
private const val VK_SPACE = 0x20
private const val VK_LEFT = 0x25
private const val VK_UP = 0x26
private const val VK_RIGHT = 0x27
private const val VK_DOWN = 0x28
private const val VK_LWIN = 0x5B
private const val VK_OEM_1 = 0xBA // ;
private const val VK_OEM_PLUS = 0xBB // =
private const val VK_OEM_COMMA = 0xBC // ,
private const val VK_OEM_MINUS = 0xBD // -
private const val VK_OEM_PERIOD = 0xBE // .
private const val VK_OEM_2 = 0xBF // /
private const val VK_OEM_3 = 0xC0 // `
private const val VK_OEM_4 = 0xDB // [
private const val VK_OEM_5 = 0xDC // \
private const val VK_OEM_6 = 0xDD // ]
private const val VK_OEM_7 = 0xDE // '

private fun letter(c: Char, weight: Float = 1f): KbKey =
    KbKey(c.uppercaseChar().toString(), 0x41 + (c.uppercaseChar() - 'A'), weight)

private fun digit(c: Char): KbKey = KbKey(c.toString(), 0x30 + (c - '0'))

/**
 * 5 行布局。第一行带 Esc/数字/退格，最后一行是修饰键 + 空格 + 方向键 + 收起，
 * 空格权重给足（中文输入法选词主要靠空格），方向键长按连发。
 */
private val KB_ROWS: List<List<KbKey>> = listOf(
    listOf(
        KbKey("Esc", VK_ESC, 1.05f, fn = true),
        digit('1'), digit('2'), digit('3'), digit('4'), digit('5'),
        digit('6'), digit('7'), digit('8'), digit('9'), digit('0'),
        KbKey("-", VK_OEM_MINUS), KbKey("=", VK_OEM_PLUS),
        KbKey("⌫", VK_BACK, 1.35f, repeatable = true, fn = true),
    ),
    listOf(
        KbKey("Tab", VK_TAB, 1.25f, fn = true),
        letter('q'), letter('w'), letter('e'), letter('r'), letter('t'),
        letter('y'), letter('u'), letter('i'), letter('o'), letter('p'),
        KbKey("[", VK_OEM_4), KbKey("]", VK_OEM_6), KbKey("\\", VK_OEM_5),
    ),
    listOf(
        KbKey("Caps", VK_CAPS, 1.4f, fn = true),
        letter('a'), letter('s'), letter('d'), letter('f'), letter('g'),
        letter('h'), letter('j'), letter('k'), letter('l'),
        KbKey(";", VK_OEM_1), KbKey("'", VK_OEM_7),
        KbKey("↵", VK_RETURN, 1.5f, fn = true),
    ),
    listOf(
        KbKey("⇧", VK_SHIFT, 1.4f, mod = "shift", fn = true),
        letter('z'), letter('x'), letter('c'), letter('v'), letter('b'),
        letter('n'), letter('m'),
        KbKey(",", VK_OEM_COMMA), KbKey(".", VK_OEM_PERIOD), KbKey("/", VK_OEM_2),
        KbKey("⇧", VK_SHIFT, 1.4f, mod = "shift", fn = true),
    ),
    listOf(
        KbKey("Ctrl", VK_CTRL, 1.1f, mod = "ctrl", fn = true),
        KbKey("Win", VK_LWIN, 1.05f, mod = "win", fn = true),
        KbKey("Alt", VK_ALT, 1.0f, mod = "alt", fn = true),
        // 中/英：给电脑发一次 Shift（微软拼音/Sogou 默认用它切中英文），不占用本地修饰键状态。
        KbKey("中/英", VK_SHIFT, 1.15f, fn = true, bareMods = true),
        KbKey("空格", VK_SPACE, 3.4f),
        KbKey("←", VK_LEFT, 0.95f, repeatable = true, fn = true),
        KbKey("↑", VK_UP, 0.85f, repeatable = true, fn = true),
        KbKey("↓", VK_DOWN, 0.85f, repeatable = true, fn = true),
        KbKey("→", VK_RIGHT, 0.95f, repeatable = true, fn = true),
        KbKey("⌨", 0, 1.0f, close = true, fn = true),
    ),
)

private val KbPanelBg = Color(0xF20C130F)
private val KbKeyBg = Color(0xFF1D2A22)
private val KbFnBg = Color(0xFF111A15)
private val KbText = Color(0xFFEAF4EC)
private val KbFnText = Color(0xFF9CC3A8)
private val KbAccent = Color(0xFF4F8A5B)

/**
 * 软键盘面板：铺在画面下方，不改变视频区域尺寸（只是盖在上面），
 * 平板横屏也不会把按键拉成一块块砖——按键按权重自适应宽度，高度由面板高度平均分配。
 */
@Composable
internal fun RemoteSoftKeyboard(
    r: RemoteController,
    mods: Set<String>,
    onToggleMod: (String) -> Unit,
    onClose: () -> Unit,
    height: Dp,
    modifier: Modifier = Modifier,
) {
    val keyH = height / KB_ROWS.size
    val labelSize = if (keyH < 34.dp) 12.sp else 15.sp
    val fnSize = if (keyH < 34.dp) 10.sp else 12.sp
    Column(
        modifier
            .fillMaxWidth()
            .height(height)
            // 面板自己吃掉落在按键缝里的触摸，别让下面的远程画面收到一次误点击。
            .pointerInput(Unit) { detectTapGestures { } }
            .clip(RoundedCornerShape(topStart = 14.dp, topEnd = 14.dp))
            .background(KbPanelBg)
            .padding(horizontal = 4.dp, vertical = 4.dp),
    ) {
        KB_ROWS.forEach { row ->
            Row(
                Modifier.fillMaxWidth().weight(1f).padding(vertical = 1.5.dp),
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                row.forEach { key ->
                    KbKeyButton(
                        key = key,
                        mods = mods,
                        labelSize = if (key.fn) fnSize else labelSize,
                        onToggleMod = onToggleMod,
                        onClose = onClose,
                        onSend = { k -> sendKbKey(r, k, mods, onToggleMod) },
                        modifier = Modifier.weight(key.weight).fillMaxHeight(),
                    )
                }
            }
        }
    }
}

/** 普通键：带本地修饰键一起发；修饰键：只切换状态；收起：关面板。 */
private fun sendKbKey(
    r: RemoteController,
    key: KbKey,
    mods: Set<String>,
    onToggleMod: (String) -> Unit,
) {
    if (key.close) return
    val m = key.mod
    if (m != null) {
        onToggleMod(m)
        return
    }
    if (!r.inputEnabled || key.vk == 0) return
    // 「中/英」用裸 Shift，其余键带上当前粘住的修饰键（Ctrl+C / Alt+Tab 之类）。
    val useMods = if (key.bareMods) emptyList() else mods.toList()
    r.sendKey(key.vk, useMods)
}

@Composable
private fun KbKeyButton(
    key: KbKey,
    mods: Set<String>,
    labelSize: TextUnit,
    onToggleMod: (String) -> Unit,
    onClose: () -> Unit,
    onSend: (KbKey) -> Unit,
    modifier: Modifier = Modifier,
) {
    val active = key.mod != null && mods.contains(key.mod)
    var pressed by remember { mutableStateOf(false) }
    val bg = when {
        active -> KbAccent
        pressed -> Color(0xFF33503F)
        key.fn -> KbFnBg
        else -> KbKeyBg
    }
    Box(
        modifier
            .clip(RoundedCornerShape(7.dp))
            .background(bg)
            .pointerInput(key.label, key.vk, key.mod, key.close) {
                detectTapGestures(
                    onPress = {
                        pressed = true
                        if (key.close) {
                            onClose()
                        } else if (key.mod != null) {
                            onToggleMod(key.mod)
                        } else {
                            onSend(key)
                            if (key.repeatable) {
                                // 长按连发：先等 380ms，再每 55ms 补一次，像真键盘一样。
                                coroutineScope {
                                    val job = launch {
                                        delay(380)
                                        while (true) {
                                            onSend(key)
                                            delay(55)
                                        }
                                    }
                                    try {
                                        tryAwaitRelease()
                                    } finally {
                                        job.cancel()
                                    }
                                }
                            } else {
                                tryAwaitRelease()
                            }
                        }
                        pressed = false
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            key.label,
            color = if (active) Color.White else if (key.fn) KbFnText else KbText,
            fontSize = labelSize,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
            textAlign = TextAlign.Center,
            maxLines = 1,
        )
    }
}

/**
 * 悬浮键盘按钮：默认落在右侧偏下，可以按住拖到任何位置（位置按比例记在
 * [RemoteController] 里，转屏后还在原处）；点一下开关软键盘。
 * 键盘打开时按钮自动抬到面板上方，不会压到按键。
 */
@Composable
internal fun RemoteKeyboardFab(
    r: RemoteController,
    open: Boolean,
    area: IntSize,
    reservedBottom: Dp = 0.dp,
    onToggle: () -> Unit,
) {
    if (area.width <= 0 || area.height <= 0) return
    val density = LocalDensity.current
    val sizePx = with(density) { 46.dp.toPx() }
    val margin = with(density) { 8.dp.toPx() }
    val reservedPx = with(density) { reservedBottom.toPx() }
    val half = sizePx / 2f
    val minX = margin + half
    val maxX = (area.width - margin - half).coerceAtLeast(minX)
    val minY = margin + half
    val maxY = (area.height - reservedPx - margin - half).coerceAtLeast(minY)
    val cx = (r.kbButtonX * area.width).coerceIn(minX, maxX)
    val cy = (r.kbButtonY * area.height).coerceIn(minY, maxY)
    val latest = rememberUpdatedState(Offset(cx, cy))
    Box(
        Modifier
            .offset { IntOffset((cx - half).roundToInt(), (cy - half).roundToInt()) }
            .size(46.dp)
            .shadow(6.dp, CircleShape)
            .clip(CircleShape)
            .background(if (open) KbAccent else Color(0xE6141F19))
            .pointerInput(area) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    // 先吃掉按下事件，否则底层画面会同时收到一次点击。
                    down.consume()
                    val start = latest.value
                    var total = Offset.Zero
                    var moved = false
                    while (true) {
                        val ev = awaitPointerEvent()
                        val ch = ev.changes.firstOrNull { it.id == down.id } ?: break
                        if (!ch.pressed) break
                        val d = ch.positionChange()
                        if (d != Offset.Zero) {
                            total += d
                            if (!moved && total.getDistance() > viewConfiguration.touchSlop) moved = true
                            if (moved) {
                                ch.consume()
                                val nx = (start.x + total.x).coerceIn(minX, maxX)
                                val ny = (start.y + total.y).coerceIn(minY, maxY)
                                r.kbButtonX = nx / area.width
                                r.kbButtonY = ny / area.height
                            }
                        }
                    }
                    if (!moved) onToggle()
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            if (open) Icons.Default.KeyboardHide else Icons.Default.Keyboard,
            contentDescription = if (open) "收起键盘" else "打开键盘",
            tint = Color.White,
            modifier = Modifier.size(22.dp),
        )
    }
}