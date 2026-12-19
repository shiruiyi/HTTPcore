package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.fail
import org.junit.Test
import java.io.IOException

/**
 * 暂停/取消中断网络读时，OkHttp 报的是 `java.io.IOException: socket closed`。
 * 以前它被当成「网络故障」一路冒到界面，用户暂停下载就会看到「下载失败：socket closed」。
 * 这里锁住「暂停 → PausedException / 取消 → CancelledException」的翻译。
 */
class PauseExceptionTest {
    @Test
    fun pausedSocketClosedBecomesPausedException() {
        val token = CancelToken()
        token.pause()
        try {
            token.throwIfStopped(IOException("socket closed"))
            fail("暂停时应该抛 PausedException")
        } catch (e: PausedException) {
            assertEquals("已暂停", e.message)
        }
    }

    @Test
    fun cancelledSocketClosedBecomesCancelledException() {
        val token = CancelToken()
        token.cancel()
        try {
            token.throwIfStopped(IOException("Canceled"))
            fail("取消时应该抛 CancelledException")
        } catch (e: CancelledException) {
            assertEquals("已取消", e.message)
        }
    }

    @Test
    fun normalNetworkErrorIsRethrown() {
        val token = CancelToken()
        val original = IOException("connection reset")
        try {
            token.throwIfStopped(original)
            fail("普通网络错误必须原样抛出")
        } catch (e: IOException) {
            assertEquals("connection reset", e.message)
        }
    }

    @Test
    fun resumeClearsPausedFlag() {
        val token = CancelToken()
        token.pause()
        token.resume()
        val original = IOException("socket closed")
        try {
            token.throwIfStopped(original)
            fail("恢复后不应再当暂停")
        } catch (e: IOException) {
            assertEquals("socket closed", e.message)
        }
    }
}