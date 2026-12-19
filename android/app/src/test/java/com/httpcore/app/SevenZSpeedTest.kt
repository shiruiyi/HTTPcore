package com.httpcore.app

import org.junit.Test
import java.io.File

/**
 * 多小文件解压基准（可选）：
 * - HC_7Z_FIXTURE 指向一个 7z：验证 solid 包顺序读路径（以前随机访问 700 个小文件只有 1.5 MiB/s）
 * - HC_ZIP_FIXTURE 指向一个 zip：量一下 zip4j 逐条目随机读的吞吐
 */
class SevenZSpeedTest {
    @Test
    fun manySmallZipEntriesThroughput() {
        val path = System.getenv("HC_ZIP_FIXTURE")?.takeIf { it.isNotBlank() } ?: return
        val archive = File(path)
        if (!archive.isFile) return
        val dir = createTempDir(prefix = "hc-zip-speed-")
        try {
            val dest = File(dir, "out")
            val t0 = System.nanoTime()
            val r = extractArchiveBlocking(archive, dest)
            val sec = (System.nanoTime() - t0) / 1e9
            println("zip 解压: ${r.files} 个文件 ${r.bytes / 1024 / 1024} MiB, 用时 ${"%.2f".format(sec)}s = ${"%.1f".format(r.bytes / 1024.0 / 1024.0 / sec)} MiB/s")
            dest.deleteRecursively()
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun manySmallEntriesThroughput() {
        val path = System.getenv("HC_7Z_FIXTURE")?.takeIf { it.isNotBlank() } ?: return
        val archive = File(path)
        if (!archive.isFile) {
            println("skip: 找不到 HC_7Z_FIXTURE=$path")
            return
        }
        val dir = createTempDir(prefix = "hc-7z-speed-")
        try {
            repeat(2) { round ->
                val dest = File(dir, "out_$round")
                val t0 = System.nanoTime()
                var lastFiles = 0
                var lastBytes = 0L
                val r = extractArchiveBlocking(archive, dest, onProgress = { f, b, _ ->
                    lastFiles = f; lastBytes = b
                })
                val sec = (System.nanoTime() - t0) / 1e9
                println(
                    "7z 解压 #$round: ${r.files} 个文件 ${r.bytes / 1024 / 1024} MiB, " +
                        "用时 ${"%.2f".format(sec)}s = ${"%.1f".format(r.bytes / 1024.0 / 1024.0 / sec)} MiB/s " +
                        "(最后回调 $lastFiles 个 / ${lastBytes / 1024 / 1024} MiB)"
                )
                dest.deleteRecursively()
            }
        } finally {
            dir.deleteRecursively()
        }
    }
}
