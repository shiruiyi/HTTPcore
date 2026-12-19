package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.File

class LocalDeleteTest {
    private fun tempDir(): File = createTempDir(prefix = "hc-delete-")

    @Test
    fun deletesNestedTreeAndReports() {
        val dir = tempDir()
        try {
            val root = File(dir, "root").apply { mkdirs() }
            File(root, "a.txt").writeText("a")
            val sub = File(root, "sub").apply { mkdirs() }
            File(sub, "b.txt").writeText("b")
            File(sub, "c.txt").writeText("c")

            var callbacks = 0
            val stats = deleteLocalTree(root) { callbacks++ }

            assertFalse(root.exists())
            assertEquals(0, stats.failed)
            // 3 个文件 + sub 目录 + root 目录
            assertEquals(5, stats.deleted)
            assertEquals(stats.deleted, callbacks)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun cancelStopsMidTreeAndLeavesRest() {
        val dir = tempDir()
        try {
            val root = File(dir, "root").apply { mkdirs() }
            repeat(40) { i -> File(root, "f$i.txt").writeText("x$i") }
            val token = CancelToken()
            var seen = 0
            try {
                deleteLocalTree(root, token) {
                    seen++
                    if (seen == 3) token.cancel()
                }
                fail("取消后应抛出 CancelledException")
            } catch (_: CancelledException) {
                // 预期
            }
            assertTrue(root.exists())
            assertTrue((root.listFiles()?.size ?: 0) > 0)
            assertTrue(seen >= 3)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun countingStreamChecksCancel() {
        val token = CancelToken()
        val out = ByteArrayOutputStream()
        val counting = CountingOutputStream(out, token) {}
        counting.write(byteArrayOf(1, 2, 3, 4), 0, 4)
        assertEquals(4L, counting.count)
        token.cancel()
        try {
            counting.write(byteArrayOf(5, 6), 0, 2)
            fail("取消后写流应抛出 CancelledException")
        } catch (_: CancelledException) {
            // 预期：解压库自己往流里写时也能立刻停
        }
    }

    @Test
    fun missingPathIsNoOp() {
        val dir = tempDir()
        try {
            val stats = deleteLocalTree(File(dir, "gone"))
            assertEquals(0, stats.deleted)
            assertEquals(0, stats.failed)
        } finally {
            dir.deleteRecursively()
        }
    }
}