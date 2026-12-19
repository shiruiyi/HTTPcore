package com.httpcore.app

import org.junit.Test
import java.io.File

class PackManySpeedTest {
    @Test
    fun pack700SmallFiles() {
        if (System.getenv("HC_PACK_BENCH") != "1") return
        val dir = createTempDir(prefix = "hc-pack-bench-")
        val src = File(dir, "src").apply { mkdirs() }
        val block = ByteArray(10 * 1024) { (it * 17).toByte() }
        for (i in 0 until 700) File(src, "f%04d.txt".format(i)).writeBytes(block)
        val entries = src.listFiles()!!.map { PackEntry(it, it.name) }
        repeat(2) { round ->
            val out = File(dir, "out_$round.zip")
            val t0 = System.nanoTime()
            val r = packZip(entries, out)
            val sec = (System.nanoTime() - t0) / 1e9
            println("pack ${r.count} files ${out.length()/1024} KiB in ${"%.3f".format(sec)}s = ${"%.0f".format(r.count/sec)} files/s")
            out.delete()
        }
        dir.deleteRecursively()
    }
}
