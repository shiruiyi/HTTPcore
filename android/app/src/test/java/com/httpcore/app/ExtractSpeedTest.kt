package com.httpcore.app

import org.junit.Test
import java.io.File
import java.io.FileOutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream

/**
 * 解压吞吐基准：跑的是 App 真正用的 extractArchiveBlocking。
 * 只是量一下「大文件（Stored）解压是不是慢得离谱」，不参与断言。
 */
class ExtractSpeedTest {
    private fun tempDir(): File = createTempDir(prefix = "hc-extract-")

    private fun makeZip(out: File, bigBytes: Int, smallFiles: Int, compressed: Boolean) {
        FileOutputStream(out).use { fos ->
            ZipOutputStream(fos).use { zos ->
                if (compressed) zos.setLevel(java.util.zip.Deflater.BEST_SPEED)
                val block = ByteArray(4 * 1024 * 1024) { (it * 31).toByte() }
                zos.putNextEntry(ZipEntry("big.bin"))
                var left = bigBytes
                while (left > 0) {
                    val n = minOf(block.size, left)
                    zos.write(block, 0, n)
                    left -= n
                }
                zos.closeEntry()
                for (i in 0 until smallFiles) {
                    zos.putNextEntry(ZipEntry("many/f$i.txt"))
                    zos.write("hello $i".toByteArray())
                    zos.closeEntry()
                }
            }
        }
    }

    @Test
    fun extractionThroughput() {
        val dir = tempDir()
        val bigMiB = 128
        try {
            val zip = File(dir, "big.zip")
            makeZip(zip, bigMiB * 1024 * 1024, 200, compressed = false)
            println("包大小: ${zip.length() / 1024 / 1024} MiB")

            // 1) App 自己的解压（zip4j）
            repeat(2) { round ->
                val dest = File(dir, "app_$round")
                val t0 = System.nanoTime()
                var cbFiles = 0
                var cbBytes = 0L
                var cbTotal = 0L
                val r = extractArchiveBlocking(zip, dest, onProgress = { f, b, t -> cbFiles = f; cbBytes = b; cbTotal = t })
                val sec = (System.nanoTime() - t0) / 1e9
                println("app 解压 #$round: ${r.files} 个文件 ${r.bytes / 1024 / 1024} MiB 用时 ${
                    "%.2f".format(sec)
                }s = ${"%.0f".format(r.bytes / 1024.0 / 1024.0 / sec)} MiB/s（回调到 $cbFiles/$cbBytes，预计总量 $cbTotal）")
                dest.deleteRecursively()
            }

            // 2) 纯 java.util.zip 参考（同一份包）
            val dest2 = File(dir, "jdk")
            val t1 = System.nanoTime()
            var total = 0L
            var files = 0
            ZipFile(zip).use { z ->
                for (i in 0 until z.size()) {
                    val e = z.getEntry(z.entries().toList()[i].name)
                    if (e.isDirectory) continue
                    val target = File(dest2, e.name)
                    target.parentFile?.mkdirs()
                    z.getInputStream(e).use { ins ->
                        FileOutputStream(target).use { outs ->
                            val buf = ByteArray(256 * 1024)
                            while (true) {
                                val n = ins.read(buf)
                                if (n <= 0) break
                                outs.write(buf, 0, n)
                                total += n
                            }
                        }
                    }
                    files++
                }
            }
            val sec2 = (System.nanoTime() - t1) / 1e9
            println("jdk 解压: $files 个文件 ${total / 1024 / 1024} MiB 用时 ${
                "%.2f".format(sec2)
            }s = ${"%.0f".format(total / 1024.0 / 1024.0 / sec2)} MiB/s")
            dest2.deleteRecursively()
        } finally {
            dir.deleteRecursively()
        }
    }
}