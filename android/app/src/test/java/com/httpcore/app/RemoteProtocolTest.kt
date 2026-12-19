package com.httpcore.app

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 服务端 /api/remote/info 与 remote_hello 的字段契约（防止两端字段名漂移）。 */
class RemoteProtocolTest {
    @Test
    fun parsesRemoteInfoResponse() {
        val json = """
            {
              "protocol": 1,
              "enabled": true,
              "allowed": true,
              "input_enabled": true,
              "available": true,
              "screen": {"w": 2560, "h": 1440},
              "monitors": [
                {"index": 0, "primary": true,  "x": 0,     "y": 0,   "w": 2560, "h": 1440},
                {"index": 1, "primary": false, "x": -1366, "y": 532, "w": 1366, "h": 768}
              ],
              "monitor": 0,
              "error": null,
              "defaults": {"fps": 60, "max_width": 0, "width": 0, "bitrate": 16000},
              "limits": {"max_fps": 144, "max_width": 3840, "max_bitrate": 40000, "refresh_hz": 144},
              "sessions": [],
              "busy": false
            }
        """.trimIndent()
        val info = HcJson.decodeFromString<RemoteInfo>(json)
        assertTrue(info.enabled)
        assertTrue(info.allowed)
        assertTrue(info.available)
        assertEquals(2560, info.screen?.w)
        assertEquals(1440, info.screen?.h)
        assertEquals(2, info.monitors.size)
        assertTrue(info.monitors[0].primary)
        assertEquals(-1366, info.monitors[1].x)
        assertEquals(60, info.defaults?.fps)
        assertEquals(0, info.defaults?.width)
        assertEquals(16000, info.defaults?.bitrate)
        assertEquals(3840, info.limits?.maxWidth)
        assertEquals(40000, info.limits?.maxBitrate)
        assertEquals(144, info.limits?.refreshHz)
        assertNull(info.error)
    }

    @Test
    fun missingOptionalFieldsFallBackToSafeDefaults() {
        // 老服务端没有远程字段时，客户端应显示「不支持/不可用」，而不是崩溃。
        val info = HcJson.decodeFromString<RemoteInfo>("""{"protocol":0}""")
        assertFalse(info.enabled)
        assertFalse(info.allowed)
        assertFalse(info.available)
        assertEquals(emptyList<RemoteMonitor>(), info.monitors)
        // 老服务端没有 defaults/limits：客户端自己回退到默认值，而不是假装拿到了值。
        assertNull(info.defaults)
        assertNull(info.limits)
    }

    @Test
    fun doubleTapRequiresSameSpotAndShortGap() {
        // 同一位置、200ms 内 → 双击（第二次会用第一次坐标发第二击）。
        assertTrue(RemoteTap.isDouble(1200, 1000, 0.500f, 0.500f, 0.505f, 0.510f))
        // 超过双击时间 → 两次独立单击。
        assertFalse(RemoteTap.isDouble(1700, 1000, 0.500f, 0.500f, 0.500f, 0.500f))
        // 位置差太远 → 不是同一目标。
        assertFalse(RemoteTap.isDouble(1200, 1000, 0.620f, 0.500f, 0.500f, 0.500f))
        // 没有上一击。
        assertFalse(RemoteTap.isDouble(1200, 0, 0.500f, 0.500f, 0.500f, 0.500f))
    }

    @Test
    fun packedFrameParsesHeaderAndBody() {
        val header = """{"type":"frame","codec":"h264","key":true,"w":2,"h":2}""".toByteArray()
        val body = byteArrayOf(0, 0, 0, 1, 0x65, 0x11, 0x22)
        val buf = ByteArray(8 + header.size + body.size)
        "HCF1".toByteArray().copyInto(buf, 0)
        buf[4] = ((header.size ushr 24) and 0xff).toByte()
        buf[5] = ((header.size ushr 16) and 0xff).toByte()
        buf[6] = ((header.size ushr 8) and 0xff).toByte()
        buf[7] = (header.size and 0xff).toByte()
        header.copyInto(buf, 8)
        body.copyInto(buf, 8 + header.size)
        assertTrue(RemoteFramePacker.hasMagic(buf))
        val pf = RemoteFramePacker.parse(buf)!!
        assertEquals(8, pf.headerOffset)
        assertEquals(header.size, pf.headerLength)
        assertEquals(8 + header.size, pf.bodyOffset)
        assertEquals(body.size, pf.bodyLength)
        assertEquals(String(header), String(buf, pf.headerOffset, pf.headerLength))
        assertArrayEquals(body, buf.copyOfRange(pf.bodyOffset, pf.bodyOffset + pf.bodyLength))
    }

    @Test
    fun packedFrameRejectsBrokenLengthAndRawPayload() {
        // 原始 Annex B / JPEG 不能被误判成打包帧
        assertFalse(RemoteFramePacker.hasMagic(byteArrayOf(0, 0, 0, 1, 0x65)))
        assertFalse(RemoteFramePacker.hasMagic(byteArrayOf(0xff.toByte(), 0xd8.toByte(), 0xff.toByte())))
        // 头长比整条消息还大：拒绝而不是越界崩溃
        val bad = ByteArray(12)
        "HCF1".toByteArray().copyInto(bad, 0)
        bad[7] = 100
        assertTrue(RemoteFramePacker.hasMagic(bad))
        assertNull(RemoteFramePacker.parse(bad))
    }

    @Test
    fun unknownFieldsAreIgnoredForForwardCompatibility() {
        val info = HcJson.decodeFromString<RemoteInfo>(
            """{"enabled":true,"allowed":true,"available":true,"future_field":{"x":1},"audio":false}""",
        )
        assertTrue(info.enabled)
        assertTrue(info.allowed)
    }
}