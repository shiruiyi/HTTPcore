package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * v1.32 自适应连接数：
 * - 外网固定 2（带宽有限，开多了互相抢）；
 * - 局域网 4~8，按文件数/总大小/最大文件混合判断；
 * - 一个大文件拿多段，很多小文件拿多文件并发。
 */
class AdaptiveTransferTest {
    private val mb = 1024L * 1024
    private val gb = 1024L * mb

    @Test
    fun external_is_always_two() {
        assertEquals(2, adaptiveConnections(1, 3 * gb, 3 * gb, lan = false))
        assertEquals(2, adaptiveConnections(500, 20 * gb, 2 * gb, lan = false))
    }

    @Test
    fun lan_scales_with_file_count_and_size() {
        assertEquals(4, adaptiveConnections(1, 10 * mb, 10 * mb, lan = true))
        assertEquals(5, adaptiveConnections(3, 10 * mb, 10 * mb, lan = true))
        assertEquals(6, adaptiveConnections(10, 10 * mb, 10 * mb, lan = true))
        assertEquals(8, adaptiveConnections(40, 100 * mb, 10 * mb, lan = true))
        // 单个 3 GB：至少 6 条，总量再 +1
        assertTrue(adaptiveConnections(1, 3 * gb, 3 * gb, lan = true) >= 6)
        // 永远不超过 8
        assertTrue(adaptiveConnections(999, 100 * gb, 50 * gb, lan = true) <= 8)
    }

    @Test
    fun single_large_file_gets_all_extra_connections() {
        val c = 6
        val w = adaptiveWeights(listOf(3 * gb), c, 32 * mb)
        assertEquals(c, w[0])
    }

    @Test
    fun many_small_files_each_get_one() {
        val sizes = List(1000) { 200 * 1024L }
        val w = adaptiveWeights(sizes, 6, 32 * mb)
        assertTrue(w.all { it == 1 })
    }

    @Test
    fun two_large_files_split_connections() {
        val w = adaptiveWeights(listOf(3 * gb, 2 * gb), 6, 32 * mb)
        assertEquals(3, w[0])
        assertEquals(3, w[1])
    }

    @Test
    fun dominant_large_file_reserves_half_even_with_many_small_files() {
        val sizes = listOf(5 * gb) + List(200) { 200 * 1024L }
        val w = adaptiveWeights(sizes, 6, 32 * mb)
        assertEquals("大文件应拿一半连接，不能和 200 个小文件排队", 3, w[0])
        assertTrue(w.drop(1).all { it == 1 })
    }

    @Test
    fun tiny_files_do_not_get_multi_connection() {
        val w = adaptiveWeights(listOf(1 * mb, 2 * mb), 6, 32 * mb)
        assertEquals(1, w[0])
        assertEquals(1, w[1])
    }
}