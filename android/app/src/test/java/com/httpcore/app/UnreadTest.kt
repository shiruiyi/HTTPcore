package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Test

/** 导航栏数字气泡的计数规则：来消息能看到条数，点开消息页后归零。 */
class UnreadTest {

    private fun msg(id: Long, from: String, device: String = "") =
        Message(id = id, ts = id, from = from, device = device, kind = "text", text = "x")

    @Test
    fun only_messages_newer_than_read_line_are_unread() {
        val list = listOf(
            msg(1, "pc", "电脑"),
            msg(2, "pc", "电脑"),
            msg(3, "pc", "电脑"),
        )
        assertEquals(2, countUnread(list, readId = 1, selfDevice = "Pixel"))
        assertEquals(0, countUnread(list, readId = 3, selfDevice = "Pixel"))
    }

    @Test
    fun own_messages_do_not_count_but_other_phones_do() {
        val list = listOf(
            msg(10, "android", "Pixel 7"), // 自己发的
            msg(11, "android", "Redmi Note"), // 另一台手机
            msg(12, "pc", "电脑"), // 电脑
        )
        // 只跳过「from=android 且设备名等于本机」的那条
        assertEquals(2, countUnread(list, readId = 9, selfDevice = "Pixel 7"))
        // 服务端历史消息（都在已读线以下）不冒红点
        assertEquals(0, countUnread(list, readId = 12, selfDevice = "Pixel 7"))
    }

    @Test
    fun unknown_device_name_counts_as_incoming() {
        val list = listOf(msg(20, "android", ""))
        assertEquals(1, countUnread(list, readId = 0, selfDevice = "Pixel 7"))
    }
}