package com.httpcore.app

import okio.Buffer
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.fail
import org.junit.Test
import java.io.File
import java.security.MessageDigest

/**
 * 上传请求体流水线回归：环形缓冲 3 块、每块 512 KiB，必须
 * 1) 原样写出全部字节（不越界、不重复、不丢尾块）；
 * 2) 边写边算的摘要与整文件 SHA-256 一致；
 * 3) 取消令牌在读写两侧都生效，不会留下等不到结束标记的线程。
 */
class UploadBodyTest {
    private fun tempDir(): File = createTempDir(prefix = "hc-upload-body-")

    @Test
    fun streamsWholeFileAndDigest() {
        val dir = tempDir()
        try {
            val data = ByteArray(2 * 1024 * 1024 + 123) { i -> (i * 37 + 11).toByte() }
            val file = File(dir, "payload.bin").apply { writeBytes(data) }
            val md = MessageDigest.getInstance("SHA-256")
            val body = ChunkedUploadBody(FileUploadSource(file), 0, data.size.toLong(), md)
            assertEquals(data.size.toLong(), body.contentLength())

            val out = Buffer()
            body.writeTo(out)

            val written = out.readByteArray()
            assertArrayEquals(data, written)
            val want = MessageDigest.getInstance("SHA-256").digest(data).joinToString("") { "%02x".format(it) }
            val got = md.digest().joinToString("") { "%02x".format(it) }
            assertEquals(want, got)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun cancelBeforeWriteStopsImmediately() {
        val dir = tempDir()
        try {
            val data = ByteArray(1024 * 1024) { 1 }
            val file = File(dir, "payload.bin").apply { writeBytes(data) }
            val token = CancelToken().apply { cancel() }
            val body = ChunkedUploadBody(FileUploadSource(file), 0, data.size.toLong(), null, token)
            try {
                body.writeTo(Buffer())
                fail("取消后写请求体应抛出 CancelledException")
            } catch (_: CancelledException) {
                // 预期
            }
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun partialRangeWritesExactlyRequestedBytes() {
        val dir = tempDir()
        try {
            val data = ByteArray(1024 * 1024) { i -> i.toByte() }
            val file = File(dir, "payload.bin").apply { writeBytes(data) }
            val body = ChunkedUploadBody(FileUploadSource(file), 300_000, 500_000, null)
            val out = Buffer()
            body.writeTo(out)
            assertArrayEquals(data.copyOfRange(300_000, 800_000), out.readByteArray())
        } finally {
            dir.deleteRecursively()
        }
    }
}