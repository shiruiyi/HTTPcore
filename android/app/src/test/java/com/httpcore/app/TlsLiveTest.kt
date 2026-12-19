package com.httpcore.app

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * 本地临时联调（不提交）：连真实 HTTPS 服务端，验证 OkHttp + 指纹固定的实际握手。
 * 服务端没起时自动跳过。
 */
class TlsLiveTest {
    private val base = System.getenv("HC_TLS_BASE") ?: "https://127.0.0.1:48677"
    private val fp = System.getenv("HC_TLS_FP").orEmpty()

    @Test
    fun pinnedHttpsAcceptsOnlyExpectedFingerprint() {
        runBlocking {
            assumeTrue(fp.isNotBlank())
            val ok = Api(base, tlsPin = fp)
            val info = ok.info()
            assertEquals(2, info.protocol)
            assertEquals(fp, info.tlsFp.lowercase())
            assertEquals(fp.lowercase(), ok.observedTlsFp?.lowercase())

            val bad = Api(base, tlsPin = "00".repeat(32))
            assertThrows(Exception::class.java) { runBlocking { bad.info() } }
        }
    }

    @Test
    fun wsUrlUsesWss() {
        val api = Api("https://192.168.1.7:48620")
        assertEquals("wss://192.168.1.7:48620/api/ws", api.wsUrl())
    }
}