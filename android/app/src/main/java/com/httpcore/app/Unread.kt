package com.httpcore.app

/**
 * 未读计数：比 [readId] 新、且不是本机发出的消息。
 *
 * 本机发出的消息 from=android 且 device 是配对时上报的机型名（Build.MODEL），
 * 所以别的手机 / 电脑发来的都算未读，自己刚发出去的那条不会顶个红点。
 */
internal fun countUnread(messages: List<Message>, readId: Long, selfDevice: String): Int =
    messages.count { m ->
        m.id > readId && !(m.from == "android" && m.device == selfDevice)
    }