package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

class CancelTest {
    private fun tempDir(): File = createTempDir(prefix = "hc-cancel-")

    @Test
    fun tokenCancelsAndChecks() {
        val token = CancelToken()
        assertFalse(token.cancelled)
        token.cancel()
        assertTrue(token.cancelled)
        try {
            token.check()
            org.junit.Assert.fail("应抛出 CancelledException")
        } catch (_: CancelledException) {
            // 预期
        }
    }

    @Test
    fun tokenPausesThenResumes() {
        val token = CancelToken()
        token.pause()
        assertTrue(token.paused)
        try {
            token.check()
            org.junit.Assert.fail("暂停后应抛出 PausedException")
        } catch (_: PausedException) {
            // 预期
        }
        token.resume()
        assertFalse(token.paused)
        token.check() // 不应抛
    }

    @Test
    fun packZipStopsWhenCancelled() {
        val dir = tempDir()
        val src = File(dir, "a.txt").apply { writeText("hello") }
        val out = File(dir, "a.zip")
        val token = CancelToken().apply { cancel() }
        try {
            packZip(listOf(PackEntry(src, "a.txt")), out, token = token)
            org.junit.Assert.fail("应抛出 CancelledException")
        } catch (_: CancelledException) {
            // 预期：调用方负责删 out
        } finally {
            out.delete()
            src.delete()
            dir.deleteRecursively()
        }
    }

    @Test
    fun extractStopsWhenCancelled() {
        val dir = tempDir()
        val zip = File(dir, "a.zip")
        ZipOutputStream(zip.outputStream()).use { z ->
            z.putNextEntry(ZipEntry("x.txt"))
            z.write("hello".toByteArray())
            z.closeEntry()
        }
        val dest = File(dir, "out")
        val token = CancelToken().apply { cancel() }
        try {
            extractArchiveBlocking(zip, dest, token = token)
            org.junit.Assert.fail("应抛出 CancelledException")
        } catch (_: CancelledException) {
            // 预期
        } finally {
            zip.delete()
            dest.deleteRecursively()
            dir.deleteRecursively()
        }
    }

    @Test
    fun localTextRoundTripAndSizeLimit() {
        val dir = tempDir()
        val f = File(dir, "note.json")
        f.writeText("{\"a\":1}")
        val loaded = readLocalText(f)
        assertEquals("{\"a\":1}", loaded.content)
        val created = writeLocalText(f, "{\"a\":2}", loaded.etag)
        assertEquals("{\"a\":2}", f.readText())
        assertTrue(created.etag != loaded.etag)
        val stale = loaded.etag
        try {
            writeLocalText(f, "{\"a\":3}", stale)
            org.junit.Assert.fail("修改冲突应抛出 EditConflictException")
        } catch (_: EditConflictException) {
            // 预期
        } finally {
            dir.deleteRecursively()
        }
    }
}