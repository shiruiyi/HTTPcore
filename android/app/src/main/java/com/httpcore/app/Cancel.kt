package com.httpcore.app

import okhttp3.Call

/** 用户主动取消当前传输/打包/解压。调用方按「不是失败」处理，但要清理半成品。 */
class CancelledException(message: String = "已取消") : Exception(message)

/** 用户主动暂停：保留 .part / 服务端临时包，之后可以接着传。 */
class PausedException(message: String = "已暂停") : Exception(message)

/**
 * 取消/暂停令牌：阻塞式 OkHttp 调用不会因为协程 cancel 而立刻返回，
 * 所以这里保存当前所有 Call，并在读/写循环里逐块检查。
 *
 * v1.32 起大文件会同时开 2~8 条连接（多线程上传/分段下载），
 * 一个令牌必须能同时取消所有连接，否则取消后还有几条连接在偷偷跑。
 */
class CancelToken {
    @Volatile
    var cancelled = false
        private set

    @Volatile
    var paused = false
        private set

    private val calls = java.util.Collections.synchronizedSet(mutableSetOf<Call>())

    fun attach(call: Call) {
        calls.add(call)
        if (cancelled || paused) runCatching { call.cancel() }
    }

    fun detach(call: Call) {
        calls.remove(call)
    }

    fun cancel() {
        cancelled = true
        synchronized(calls) { calls.toList() }.forEach { runCatching { it.cancel() } }
    }

    /** 暂停：中断当前 HTTP，但调用方要保留半成品。 */
    fun pause() {
        paused = true
        synchronized(calls) { calls.toList() }.forEach { runCatching { it.cancel() } }
    }

    /** 从暂停恢复：新请求会重新 attach，旧 Call 已经取消。 */
    fun resume() {
        paused = false
    }

    fun check() {
        if (cancelled) throw CancelledException()
        if (paused) throw PausedException()
    }
}