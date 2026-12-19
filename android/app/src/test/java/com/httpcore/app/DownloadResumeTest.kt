package com.httpcore.app

import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import okio.Buffer
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.fail
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.security.MessageDigest

/**
 * 下载落点回归：最终文件必须是调用方给的 dest（App 里是「下载」里的 direct），
 * 而不是缓存临时文件。以前 dest 被传成 cacheTmp，下完检查 direct 时永远为空。
 */
class DownloadResumeTest {
    private lateinit var server: MockWebServer
    private lateinit var api: Api
    private lateinit var dir: File
    private val payload = ByteArray(3 * 1024 * 1024 + 777).also { java.util.Random(7).nextBytes(it) }
    private val sha = MessageDigest.getInstance("SHA-256").digest(payload).joinToString("") { "%02x".format(it) }

    @Before
    fun setUp() {
        dir = File(System.getProperty("java.io.tmpdir"), "hc_dl_test_" + System.nanoTime())
        dir.mkdirs()
        server = MockWebServer()
        server.start()
        api = Api(server.url("/").toString().trimEnd('/'))
    }

    @After
    fun tearDown() {
        server.shutdown()
        dir.deleteRecursively()
    }

    private fun raw(withHash: Boolean, chunked: Boolean = false): MockResponse {
        val b = Buffer().write(payload)
        val r = if (chunked) MockResponse().setChunkedBody(b, 64 * 1024)
        else MockResponse().setBody(b)
        if (withHash) r.addHeader("X-Hc-Sha256", sha)
        return r
    }


    @Test
    fun writesToFinalDestAndLeavesNoPart() = runBlocking {
        server.enqueue(raw(withHash = true))
        val dest = File(dir, "download.bin")
        val part = File(dir, ".download.bin.hcpart")
        val n = api.downloadResume("/api/fs/raw?path=x", dest, partFile = part)
        assertEquals(payload.size.toLong(), n)
        assertTrue("最终文件必须落在 dest", dest.isFile)
        assertArrayEquals(payload, dest.readBytes())
        assertFalse(".hcpart 半成品必须清掉", part.exists())
    }

    @Test
    fun resumesFromExistingPartWithRange() = runBlocking {
        server.enqueue(
            MockResponse()
                .setResponseCode(206)
                .addHeader("Content-Range", "bytes 5-9/10")
                .setBody("world"),
        )
        val dest = File(dir, "resume.bin")
        val part = File(dir, "resume.bin.part")
        part.writeText("hello")
        val n = api.downloadResume("/api/fs/raw?path=x", dest, partFile = part)
        assertEquals(10L, n)
        assertEquals("helloworld", dest.readText())
        val req = server.takeRequest()
        assertEquals("bytes=5-", req.getHeader("Range"))
        assertFalse(part.exists())
    }

    @Test
    fun networkDropKeepsPartForResume() = runBlocking {
        val body = ByteArray(2 * 1024 * 1024) { 7 }
        server.enqueue(
            MockResponse()
                .setBody(Buffer().write(body))
                .setSocketPolicy(SocketPolicy.DISCONNECT_DURING_RESPONSE_BODY),
        )
        val dest = File(dir, "drop.bin")
        val part = File(dir, "drop.bin.part")
        try {
            api.downloadResume("/api/fs/raw?path=x", dest, partFile = part)
            fail("断网应该抛异常")
        } catch (_: java.io.IOException) {
            // 预期
        }
        assertTrue("断网后 .part 必须保留给续传", part.exists())
        assertFalse(dest.exists())
    }

    @Test
    fun streamWithoutContentLengthWritesWholeFile() = runBlocking {
        server.enqueue(raw(withHash = false, chunked = true))
        val dest = File(dir, "stream.zip")
        val n = api.downloadResume("/api/fs/raw?path=folder", dest)
        assertEquals(payload.size.toLong(), n)
        assertArrayEquals(payload, dest.readBytes())
    }

    @Test
    fun missingHeaderFallsBackToHashAndReportsVerifyPhase() = runBlocking {
        server.enqueue(raw(withHash = false))
        server.enqueue(MockResponse().setBody("""{"sha256":"$sha"}"""))
        val phases = mutableListOf<String>()
        val dest = File(dir, "verify.bin")
        api.downloadResume(
            "/api/fs/raw?path=x",
            dest,
            verifyPath = "x",
            onPhase = { synchronized(phases) { phases.add(it) } },
        )
        assertArrayEquals(payload, dest.readBytes())
        assertTrue("校验前必须回调 校验中", synchronized(phases) { phases.contains("校验中") })
    }
}
