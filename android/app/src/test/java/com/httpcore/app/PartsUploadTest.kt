package com.httpcore.app

import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.util.Collections
import java.util.concurrent.atomic.AtomicLong

/** 大文件多连接分片上传的客户端流程：start -> N 个 part -> commit。 */
class PartsUploadTest {
    private lateinit var server: MockWebServer
    private lateinit var api: Api
    private lateinit var dir: File

    @Before
    fun setUp() {
        dir = File(System.getProperty("java.io.tmpdir"), "hc_parts_test_" + System.nanoTime())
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

    @Test
    fun parallel_upload_uses_parts_and_commits() = runBlocking {
        val total = 17L * 1024 * 1024 + 123
        val file = File(dir, "big.bin")
        file.writeBytes(ByteArray(total.toInt()) { (it % 251).toByte() })
        val partPaths = Collections.synchronizedList(ArrayList<String>())

        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val p = request.path ?: ""
                return when {
                    p.contains("/api/fs/upload/parts/start") -> MockResponse().setBody(
                        """{"session":"s-1","total":$total,"part_size":8388608,
                            "received":[],"done":false}"""
                    )
                    p.contains("/api/fs/upload/part?") -> {
                        partPaths.add(p)
                        MockResponse().setBody("""{"ok":true}""")
                    }
                    p.contains("/api/fs/upload/parts/commit") -> MockResponse().setBody(
                        """{"done":true,"session":"s-1","path":"big.bin","size":$total,
                            "sha256":"","renamed":false,"skipped":false}"""
                    )
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }

        val lastProgress = AtomicLong(0)
        val receipt = api.uploadParallel(
            path = "big.bin",
            source = FileUploadSource(file),
            total = total,
            session = "s-1",
            concurrency = 3,
            onProgress = { done, _ -> lastProgress.set(done) },
        )
        assertEquals("big.bin", receipt.path)
        assertEquals(total, receipt.size)
        assertEquals(total, lastProgress.get())
        assertEquals(3, partPaths.size)
        assertTrue(partPaths.all { it.contains("offset=") && it.contains("length=") })
    }
}