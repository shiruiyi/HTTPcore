package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertArrayEquals
import org.junit.Test
import java.io.File
import java.util.Base64

/**
 * 7z 回归：必须走「顺序读当前条目」，不能退回到 getInputStream(entry) 的随机访问。
 * 后者在 solid 包里换条目会重新寻找解码起点，700 个小文件会从 200 MiB/s 掉到 1.5 MiB/s。
 */
class SevenZSequentialTest {
    // py7zr 生成的 3 个文件 solid 7z（small/a.txt, small/b.txt, small/dir/c.bin）
    private val fixture = "N3q8ryccAAQjLlqOpQEAAAAAAAAXAAAAAAAAACSTcnbgB/EBBF0ANBlJ7o3wHmrvAp/tQmEBpJiB761kghof+BYEqEl8WmW1widTcc+cNu6Am/gY1rGxY+WV6OIKb+orl8NWr/8ftD3KmuX2n9LjJ7lgwjaDzyyYbPwzxFIp/e9AFdcJSzWBGOhFlcLvz0otAS4DT5AOmcJ4Hj/QXwwkb3KtAEYarkceU8VkchrRm6gQTFdXDwYLKLlBbh3JVqKQAscBpZQ+nIfiGA5+p/muYxtDfm0XhKGPouPlt5pm2vYtf7GIsBSGa+WTY5PG2/kmya9WsHQCcNn1gBlvDFpxEh1yEwkVs4S1I8F9BSFcukuLH249x+Pk8baIq4G6GR34G2H3qadKvDYHrQAA4AD4AJFdAACBMweuD9U4FeQ5xmCXBb7pRUlQiFo4ZZybZrHIbWziG1iET0HnpA1KGVPb+knVl2BnEbkaFM3xZJ/BKu4k6hYoyPdNvkD7BitI01CnXN48vr3WcIaN+6fw6Mq5fO/iq5+XUsL8s23+q0V3iPtqWJmWRoSbKciG4tnPtFipGuSB/9Ef+6dWfHrOcFjx9QxyAAAAFwaBDAEJgJkABwsBAAEhIQEYDID5AAA="

    @Test
    fun extractsSequentialSolidArchive() {
        val dir = createTempDir(prefix = "hc-7z-seq-")
        try {
            val ark = File(dir, "small.7z")
            ark.writeBytes(Base64.getDecoder().decode(fixture))
            val out = File(dir, "out")
            val r = extractArchiveBlocking(ark, out)
            assertEquals(3, r.files)
            assertEquals("hello-7z-a", File(out, "small/a.txt").readText())
            assertEquals(("hello-7z-b".repeat(100)).length.toLong(), File(out, "small/b.txt").length())
            assertArrayEquals(ByteArray(256) { it.toByte() }.repeat(4), File(out, "small/dir/c.bin").readBytes())
        } finally {
            dir.deleteRecursively()
        }
    }


    private val encryptedFixture = "N3q8ryccAARMCvSMqAAAAAAAAAAWAAAAAAAAAAGhfvqPY6Nd4N1zf6kBZolWRMrgOsfV6zwtG6P+Q0Xc4y6Gr+AAkgCAXQAAgTMHrg/QDv4SO6G7XZqr0HVI/Q2yzqEivl+qmLvGwROrAn+xKkbKvhc7iCb6XIXEzzSiltibkZ237AN3VyItfijklylcRrX55xulGci6+MUCDDSFAlmhOqPK7MSMEcNWNBHggSmQDYW5lNg5SuZwqqnd4Wb5GikS6mItt6AAAAAXBiABCYCIAAcLAQABISEBGAyAkwAA"

    @Test
    fun encryptedArchiveNeedsPasswordThenDecrypts() {
        val dir = createTempDir(prefix = "hc-7z-enc-")
        try {
            val ark = File(dir, "enc.7z")
            ark.writeBytes(Base64.getDecoder().decode(encryptedFixture))
            val out = File(dir, "out")
            try {
                extractArchiveBlocking(ark, out, password = null)
                throw AssertionError("无密码时应该抛 NeedsPassword")
            } catch (_: ArchiveException.NeedsPassword) {
                // expected
            }
            val r = extractArchiveBlocking(ark, out, password = "pw7")
            assertEquals(1, r.files)
            assertEquals("top-secret-7z", File(out, "enc/secret.txt").readText())
        } finally {
            dir.deleteRecursively()
        }
    }

    private fun ByteArray.repeat(times: Int): ByteArray {
        val out = ByteArray(size * times)
        for (i in 0 until times) System.arraycopy(this, 0, out, i * size, size)
        return out
    }
}
