package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File
import java.util.zip.ZipFile

/**
 * 打包：条目可以直接从流写（相册/SAF），整包 SHA-256 在写的同时算出来。
 * 这两点是「2~3 GB 批量上传慢」的两个冤枉路：先整包复制进 cacheDir、再整包读一遍算摘要。
 */
class PackZipTest {
    private fun tempDir(): File = createTempDir(prefix = "hc-pack-")

    @Test
    fun packFromStreamsMatchesFileHashAndEntries() {
        val dir = tempDir()
        val out = File(dir, "a.zip")
        val payload = ByteArray(300 * 1024) { (it % 251).toByte() }
        try {
            val result = packZip(
                listOf(
                    PackEntry(
                        file = File("clip.mp4"),
                        name = "clip.mp4",
                        open = { ByteArrayInputStream(payload) },
                        size = payload.size.toLong(),
                    ),
                    PackEntry(
                        file = File("note.txt"),
                        name = "note.txt",
                        open = { ByteArrayInputStream("hello httpcore".toByteArray()) },
                        size = 14,
                    ),
                ),
                out,
                rootFolder = "文件夹",
            )
            assertEquals(2, result.count)
            // 摘要必须等于磁盘上这个 zip 的真实 SHA-256（否则服务端整包校验会误杀）
            assertEquals(out.sha256Hex(), result.sha256)

            ZipFile(out).use { z ->
                assertEquals(2, z.size())
                val clip = z.getEntry("文件夹/clip.mp4")
                assertNotNull(clip)
                // 已压缩格式走 Stored：内容字节原样
                z.getInputStream(clip).use { it.readBytes() }
                    .let { assertTrue(it.contentEquals(payload)) }
                val note = z.getEntry("文件夹/note.txt")
                assertNotNull(note)
                z.getInputStream(note).use { ins ->
                    assertEquals("hello httpcore", ins.readBytes().toString(Charsets.UTF_8))
                }
            }
        } finally {
            out.delete()
            dir.deleteRecursively()
        }
    }

    @Test
    fun unreadableStreamEntryIsSkippedNotLeftEmpty() {
        val dir = tempDir()
        val out = File(dir, "b.zip")
        try {
            val result = packZip(
                listOf(
                    PackEntry(File("gone.bin"), "gone.bin", open = { null }, size = 10),
                    PackEntry(File("empty.bin"), "empty.bin", open = { ByteArrayInputStream(ByteArray(0)) }, size = 0),
                    PackEntry(File("ok.txt"), "ok.txt", open = { ByteArrayInputStream("x".toByteArray()) }, size = 1),
                ),
                out,
            )
            // 打不开 / 读不出内容的条目直接跳过，不会在 zip 里留空壳
            assertEquals(1, result.count)
            ZipFile(out).use { z ->
                assertEquals(1, z.size())
                assertNull(z.getEntry("gone.bin"))
                assertNull(z.getEntry("empty.bin"))
                assertNotNull(z.getEntry("ok.txt"))
            }
        } finally {
            out.delete()
            dir.deleteRecursively()
        }
    }

    @Test
    fun localFileEntriesStillWork() {
        val dir = tempDir()
        val src = File(dir, "a.txt").apply { writeText("hello") }
        val out = File(dir, "c.zip")
        try {
            val result = packZip(listOf(PackEntry(src, "a.txt")), out)
            assertEquals(1, result.count)
            assertEquals(out.sha256Hex(), result.sha256)
        } finally {
            out.delete()
            src.delete()
            dir.deleteRecursively()
        }
    }
}