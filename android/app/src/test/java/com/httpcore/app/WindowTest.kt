package com.httpcore.app

import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 平板适配的门槛都在 [HcWindow] 里，单测把「手机 / 平板 / 横屏」几类典型尺寸钉住，
 * 避免以后改数字时把手机布局一起改成侧栏或两列。
 */
class WindowTest {

    private fun win(w: Int, h: Int, smallest: Int) = HcWindow(w, h, smallest)

    @Test
    fun phonePortraitKeepsBottomBarAndNarrowBubble() {
        // Redmi 5 Plus：411 x 843dp
        val w = win(411, 843, 411)
        assertFalse(w.isTablet)
        assertFalse(w.useRail)
        assertFalse(w.twoColumn)
        assertEquals(300.dp, w.bubbleMax)
        assertEquals(104.dp, w.gridMin)
        assertEquals(9.dp, w.rowVertical)
        assertNull(w.contentMax)
        assertEquals(440.dp, w.dialogMax)
    }

    @Test
    fun phoneLandscapeUsesRailButNoTwoColumn() {
        // 手机横屏：宽了，但“设备最小边”还是手机，不能当平板用
        val w = win(843, 411, 411)
        assertFalse(w.isTablet)
        assertTrue(w.useRail)
        assertFalse(w.twoColumn)
        // 横过来窗口有 843dp，气泡跟着放宽；网格密度仍按手机算
        assertEquals(460.dp, w.bubbleMax)
        assertEquals(104.dp, w.gridMin)
    }

    @Test
    fun tabletPortraitUsesRailAndSingleColumnSettings() {
        // 10 寸平板竖屏：800 x 1280dp
        val w = win(800, 1280, 800)
        assertTrue(w.isTablet)
        assertTrue(w.useRail)
        assertFalse(w.twoColumn) // 800 < 900，设置页保持单列
        assertEquals(460.dp, w.bubbleMax)
        assertEquals(128.dp, w.gridMin)
        assertEquals(12.dp, w.rowVertical)
        assertNull(w.contentMax) // 800 < 840，不需要收窄
        assertEquals(520.dp, w.dialogMax)
    }

    @Test
    fun tabletLandscapeCapsContentAndUsesTwoColumns() {
        // 10 寸平板横屏（Pixel Tablet 2560x1600 @320dpi）：1280 x 800dp
        val w = win(1280, 800, 800)
        assertTrue(w.isTablet)
        assertTrue(w.useRail)
        assertTrue(w.twoColumn)
        assertEquals(1000.dp, w.contentMax)
        assertEquals(460.dp, w.bubbleMax)
        assertEquals(520.dp, w.dialogMax)
    }

    @Test
    fun sevenInchTabletLandscape() {
        // 7 寸平板横屏：1024 x 600dp
        val w = win(1024, 600, 600)
        assertTrue(w.isTablet)
        assertTrue(w.useRail)
        assertTrue(w.twoColumn)
        assertEquals(1000.dp, w.contentMax)
    }

    @Test
    fun splitScreenShrinksBackToBottomBar() {
        // 平板分屏：窗口只有 500dp 宽时退回底栏布局
        val w = win(500, 800, 800)
        assertTrue(w.isTablet)
        assertFalse(w.useRail)
        assertFalse(w.twoColumn)
        assertNull(w.contentMax)
    }
}