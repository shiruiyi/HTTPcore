package com.httpcore.app

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 分段续传布局回归：
 *
 * 以前换网后按「当前网络」重新算连接数（局域网 8、外网 2），却拿旧 sidecar 的 done[]
 * 去套新段边界；文件长度刚好等于总大小，SHA-256 却对不上 → 用户看到「切换网络后继续
 * 下载，下完提示校验失败」。这里锁住「续传沿用首次布局」这个契约。
 */
class SegLayoutTest {
    private val total = 5L * 1024 * 1024 * 1024 + 12345

    @Test
    fun freshLayoutCoversWholeFileWithoutGaps() {
        for (c in 2..8) {
            val l = segLayoutFor(total, c)
            assertEquals("连接数 $c 时总长度必须等于文件大小", total, l.total)
            assertTrue("每段必须非空", l.lens.all { it > 0 })
            val starts = l.starts()
            val ends = l.ends()
            assertEquals(0L, starts.first())
            assertEquals(total, ends.last())
            for (i in 1 until l.n) assertEquals(ends[i - 1], starts[i])
        }
    }

    @Test
    fun tinyFileLayoutHasNoZeroLengthSegment() {
        for (c in 2..8) {
            val l = segLayoutFor(1L, c)
            assertEquals(1L, l.total)
            assertTrue(l.lens.all { it > 0 })
        }
    }

    @Test
    fun resumeReusesStoredLayoutWhenConnectionsChange() {
        // 首次在局域网：8 段
        val first = segLayoutFor(total, 8)
        assertEquals(8, first.n)
        val done = LongArray(first.n) { first.lens[it] / 2 }
        val raw = encodeSegSidecar(first, done)

        // 换到外网后自动连接数只剩 2：必须从 sidecar 读回 8 段布局，
        // 绝不能按 2 段重新切（那样 done[] 会拼到错误偏移 → 校验失败）。
        val resumed = decodeSegLayout(raw, total)
        assertNotNull(resumed)
        assertEquals(8, resumed!!.n)
        assertArrayEquals(first.lens, resumed.lens)
        val restored = decodeSegDone(raw, resumed)
        assertNotNull(restored)
        assertArrayEquals(done, restored)
        assertNotEquals(segLayoutFor(total, 2).n, resumed.n)
    }

    @Test
    fun sidecarOfAnotherFileIsRejected() {
        val raw = encodeSegSidecar(segLayoutFor(total, 6), LongArray(6))
        assertNull(decodeSegLayout(raw, total - 1))
    }

    @Test
    fun legacyJsonSidecarIsRejectedInsteadOfMisread() {
        // v1.32 的旧格式只有 done[]、没有布局：必须当无效，从头按新布局下。
        assertNull(decodeSegLayout("{\"done\":[1,2,3,4]}", total))
    }

    @Test
    fun doneCountMismatchIsRejected() {
        val l = segLayoutFor(total, 4)
        val lines = encodeSegSidecar(l, LongArray(l.n)).lines()
        val bad = lines.take(3).joinToString("\n") + "\n0,0,0"
        assertNull(decodeSegDone(bad, l))
    }

    @Test
    fun doneOutOfRangeIsRejected() {
        val l = segLayoutFor(total, 4)
        val lines = encodeSegSidecar(l, LongArray(l.n)).lines()
        val bad = lines.take(3).joinToString("\n") + "\n" +
            l.lens.joinToString(",") + "999"
        // 最后一段超长
        val bad2 = lines.take(3).joinToString("\n") + "\n" +
            l.lens.mapIndexed { i, v -> if (i == 0) v + 1 else 0L }.joinToString(",")
        assertNull(decodeSegDone(bad, l))
        assertNull(decodeSegDone(bad2, l))
    }

    @Test
    fun blankOrBrokenSidecarIsRejected() {
        assertNull(decodeSegLayout(null, total))
        assertNull(decodeSegLayout("", total))
        assertNull(decodeSegLayout("hcseg2", total))
        assertNull(decodeSegLayout("hcseg2\n$total\n", total))
        assertNull(decodeSegLayout("hcseg2\n$total\n0,-1\n0,0", total))
        assertNull(decodeSegLayout("hcseg2\n$total\n1,2,3\n0,0,0", total))
    }
}