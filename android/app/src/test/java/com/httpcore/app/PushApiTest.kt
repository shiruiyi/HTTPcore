package com.httpcore.app

import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import java.io.File
import java.security.MessageDigest

/**
 * v1.31 协议回归：
 * - 电脑下发任务的清单解析（分页、文件夹 dest）；
 * - 文件夹/多选下载走 /api/fs/manifest，不再请求 /api/fs/zip；
 * - **上传状态查询失败时绝不能从 0 重传**（换网络「从头开始」的老问题）。
 */
class PushApiTest {
    private lateinit var server: MockWebServer
    private lateinit var api: Api
    private lateinit var dir: File

    @Before
    fun setUp() {
        dir = File(System.getProperty("java.io.tmpdir"), "hc_push_test_" + System.nanoTime())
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
    fun parses_current_job_and_paged_items() = runBlocking {
        server.enqueue(
            MockResponse().setBody(
                """{"online":true,"queued":2,"job":{"id":7,"title":"照片","root":"",
                    "files":2,"dirs":1,"total_bytes":12,"created":1,"status":"sent",
                    "device_name":"Pixel"}}"""
            )
        )
        val (job, queued) = api.pushCurrent()
        assertEquals(2, queued)
        assertEquals(7L, job!!.id)
        assertEquals("照片", job.title)

        server.enqueue(
            MockResponse().setBody(
                """{"id":7,"title":"照片","root":"","total":3,"offset":0,"next_offset":2,
                    "items":[
                      {"path":"照片/a.jpg","dest":"照片/a.jpg","name":"a.jpg","size":10,"mtime":1,"is_dir":false},
                      {"path":"照片/b.jpg","dest":"照片/b.jpg","name":"b.jpg","size":2,"mtime":1,"is_dir":false}
                    ]}"""
            )
        )
        val page = api.pushItems(7, 0, 2)
        assertEquals(2, page.items.size)
        assertEquals(2, page.nextOffset)
        assertEquals("照片/a.jpg", page.items[0].dest)
    }

    @Test
    fun manifest_returns_file_list_not_zip() = runBlocking {
        server.enqueue(
            MockResponse().setBody(
                """{"files":2,"dirs":1,"total_bytes":99,"items":[
                     {"path":"照片/a.jpg","dest":"照片/a.jpg","name":"a.jpg","size":90,"is_dir":false},
                     {"path":"照片/空","dest":"照片/空","name":"空","size":0,"is_dir":true}
                   ]}"""
            )
        )
        val m = api.manifest(listOf("照片"))
        assertEquals(2, m.items.size)
        assertEquals(1, m.dirs)
        assertTrue(m.items.any { it.isDir && it.dest == "照片/空" })
        val req = server.takeRequest()
        assertEquals("/api/fs/manifest", req.path)
    }

    @Test
    fun upload_status_failure_does_not_restart_from_zero() = runBlocking {
        val file = File(dir, "a.bin").apply { writeBytes(ByteArray(1000) { (it % 251).toByte() }) }
        // 换网瞬间 uploadStatus 失败：必须抛错让队列重试，不能当作「服务端没有半成品」从 0 开始
        server.enqueue(MockResponse().setResponseCode(503))
        try {
            api.upload("a.bin", file)
            fail("状态查询失败时不应继续上传")
        } catch (e: ApiException) {
            assertEquals(503, e.code)
        }
        assertEquals(1, server.requestCount)
        assertTrue(server.takeRequest().path!!.startsWith("/api/fs/upload/status"))
    }

    @Test
    fun upload_resumes_from_server_offset() = runBlocking {
        val bytes = ByteArray(1000) { (it % 251).toByte() }
        val file = File(dir, "a.bin").apply { writeBytes(bytes) }
        val sha = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
        server.enqueue(MockResponse().setBody("""{"path":"a.bin","uploaded":400,"size":1000,"exists":true}"""))
        server.enqueue(
            MockResponse().setBody(
                """{"done":true,"path":"a.bin","size":1000,"sha256":"$sha"}"""
            )
        )
        api.upload("a.bin", file)
        assertEquals(2, server.requestCount)
        server.takeRequest() // status
        val up = server.takeRequest()
        assertTrue("续传必须带服务端已有偏移", up.path!!.contains("offset=400"))
        assertTrue(up.path!!.contains("total=1000"))
    }
}