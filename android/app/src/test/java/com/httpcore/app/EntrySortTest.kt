package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** 双端排序一致性：复制进来的旧文件（mtime 很旧、created 新）要排在前面。 */
class EntrySortTest {
    private fun e(name: String, mtime: Long, created: Long) =
        Entry(name = name, path = name, mtime = mtime, created = created)

    @Test
    fun sortsByFreshMaxOfMtimeAndCreated() {
        val list = listOf(
            e("老素材.jpg", 100, 0),
            e("刚复制进来.jpg", 100, 900),
            e("刚改过的.txt", 800, 0),
            e("同时间-b.txt", 500, 0),
            e("同时间-a.txt", 500, 0),
        )
        val sorted = list.byFresh()
        assertEquals(
            listOf("刚复制进来.jpg", "刚改过的.txt", "同时间-a.txt", "同时间-b.txt", "老素材.jpg"),
            sorted.map { it.name },
        )
        assertTrue(sorted.first().freshMs() == 900L)
    }

    @Test
    fun createdFieldDecodesFromServerJson() {
        val e = HcJson.decodeFromString(
            Entry.serializer(),
            """{"name":"a","path":"a","is_dir":false,"size":1,"mtime":100,"created":200,"kind":"other"}""",
        )
        assertEquals(200L, e.created)
        assertEquals(200L, e.freshMs())
    }
}
