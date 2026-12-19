package com.httpcore.app

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.SystemClock
import android.view.Surface
import java.nio.ByteBuffer
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger

/**
 * 远程桌面 H.264（Annex B）解码器：MediaCodec 硬解直接渲染到 Surface（TextureView）。
 *
 * - 单线程串行处理配置/重置/喂帧；Surface 销毁时同步释放解码器，避免原生层渲染到已销毁 Surface 闪退。
 * - 配置 CSD 自动兼容「带/不带起始码」两种写法，硬解失败再试软件解码器。
 * - 配置失败或硬解一直无输出时先重建一次解码器并要关键帧，仍无输出再回调 [onFallback] 切 MJPEG。
 * - **解码永远优先「腾出缓冲」再「喂新帧」**：MediaCodec 的输入缓冲被占满时，唯一出路是先把已解出的
 *   输出还给解码器（drain），而不是像以前那样直接重建解码器。以前每遇到一次输入缓冲不足就
 *   stop/release/configure 一遍，画面要黑 1~2 秒、还要一个 IDR，一秒能撞好几次 ——
 *   这就是「一会儿顺、一会儿卡住不动」的主因。
 * - 网络突发送来一堆帧时，队列超过上限就丢掉积压、进入「等 IDR」状态：只从关键帧重新开始解，
 *   绝不会把花屏/参考链断掉的画面画出来。
 * - 队列有上限，解码跟不上时丢旧帧并请求关键帧，不会无限堆积内存（也就不会把延迟越拖越大）。
 * - 解码线程和主线程的所有接口都兜底 catch(Throwable)，异常只会导致重建/回退，不会把 App 带崩。
 */
class RemoteH264Decoder(
    private val onNeedKeyframe: () -> Unit,
    private val onFallback: (String) -> Unit,
    /** 真正送进显示的一帧（releaseOutputBuffer(render=true)）：界面用它显示「实际画了多少帧」。 */
    private val onRendered: () -> Unit = {},
) {
    private sealed class Msg {
        data class Feed(
            val data: ByteArray,
            val offset: Int,
            val length: Int,
            val w: Int,
            val h: Int,
            val key: Boolean,
            val gen: Int,
        ) : Msg()
        data class SetSurface(val surface: Surface?) : Msg()
        object Reset : Msg()
    }

    private companion object {
        /**
         * 最多缓存 12 帧（约 200ms）。再多的帧对交互式远程控制没有意义：
         * 解码器落后时继续排队只会把延迟越积越大，最后「画面在放，鼠标却像隔了一层」。
         */
        const val MAX_QUEUED_FRAMES = 12
        /** 单次循环最多处理多少条消息：太多会长时间占着锁，挡住 Surface 解绑。 */
        const val MAX_BATCH = 8
    }

    private val queue = LinkedBlockingQueue<Msg>()
    private val generation = AtomicInteger(0)
    private val stopped = AtomicBoolean(false)
    private val lock = Any()

    @Volatile private var surface: Surface? = null
    private var codec: MediaCodec? = null

    /** 解码器暂时拿不到输入缓冲时，这一帧先留在这里，下一轮 drain 之后再喂。 */
    private var pending: Msg.Feed? = null
    /** 丢过帧 / 刚重建解码器：参考链已经不可信，只从下一个关键帧开始解，避免花屏。 */
    @Volatile private var waitKey = false
    /** WS 线程上「队列溢出 → 要关键帧」的限频时间戳（关键帧风暴会把本来就紧的带宽打爆）。 */
    @Volatile private var lastOverflowKeyAt = 0L
    /** 因为跟不上而丢弃的帧数（只在日志里看，不刷界面）。 */
    private val droppedFrames = AtomicInteger(0)

    private var sps: ByteArray? = null
    private var pps: ByteArray? = null
    private var csdKey: String = ""
    private var lastW = 0
    private var lastH = 0
    private var ptsUs = 0L
    private var framesSinceConfig = 0L
    private var configuredAt = 0L
    private var configureFailures = 0
    private var fallbackRequested = false
    private var fedSinceOutput = false
    private var lastFeedAt = 0L
    private var stallRecoveries = 0
    private var lastKeyRequestAt = 0L
    private val bufferInfo = MediaCodec.BufferInfo()

    init {
        val t = Thread({ loop() }, "httpcore-remote-h264")
        t.isDaemon = true
        t.start()
    }

    fun feed(data: ByteArray, offset: Int, length: Int, w: Int, h: Int, key: Boolean) {
        if (stopped.get() || length <= 0 || offset < 0 || offset + length > data.size) return
        // 队列上限：解码明显落后时丢掉积压并只从关键帧重新开始，别把延迟越拖越大。
        if (queue.size >= MAX_QUEUED_FRAMES) {
            queue.clear()
            droppedFrames.incrementAndGet()
            // 关键帧本身就能重开参考链，不用额外再要；否则限频要一个 IDR。
            if (!key) {
                waitKey = true
                val now = SystemClock.elapsedRealtime()
                if (now - lastOverflowKeyAt >= 300L) {
                    lastOverflowKeyAt = now
                    try {
                        onNeedKeyframe()
                    } catch (_: Throwable) {
                    }
                }
            }
        }
        queue.offer(Msg.Feed(data, offset, length, w, h, key, generation.get()))
    }

    fun setSurface(s: Surface?) {
        if (stopped.get()) return
        if (s == null) {
            // TextureView 的 Surface 即将销毁：先同步释放 MediaCodec，再返回，避免原生层踩已销毁 Surface。
            try {
                synchronized(lock) {
                    surface = null
                    releaseCodecLocked()
                }
            } catch (_: Throwable) {
            }
            return
        }
        synchronized(lock) { surface = s }
        queue.offer(Msg.SetSurface(s))
    }

    fun reset() {
        if (stopped.get()) return
        generation.incrementAndGet()
        queue.offer(Msg.Reset)
    }

    private fun loop() {
        try {
            while (!stopped.get()) {
                val first = try {
                    queue.poll(4, TimeUnit.MILLISECONDS)
                } catch (_: InterruptedException) {
                    null
                }
                try {
                    synchronized(lock) {
                        // 顺序很重要：先把解出来的画面还给解码器（输入缓冲才会回来），
                        // 再喂新帧；否则输入缓冲被占满时只能重建解码器（以前就是这么卡的）。
                        drainOutputLocked()
                        var m = first
                        var guard = 0
                        while (m != null && guard++ < MAX_BATCH) {
                            when (m) {
                                is Msg.SetSurface -> onSurfaceLocked(m.surface)
                                is Msg.Reset -> onResetLocked()
                                is Msg.Feed -> if (m.gen == generation.get()) {
                                    onFeedLocked(m)
                                    // 每喂一帧立刻把它送进解码器并回收输出。
                                    // 以前整批 8 条消息处理完才 drainInput：网络抖动/流转发
                                    // 让两条以上帧前后脚到队列时，后一条会覆盖 pending、
                                    // 把 waitKey 置 true，整批帧被丢掉还要等一个 IDR；
                                    // 真机在大屏/高码率下就表现成 30fps + 隔几秒卡一下。
                                    drainInputLocked()
                                    drainOutputLocked()
                                }
                            }
                            m = queue.poll()
                        }
                        drainInputLocked()
                        drainOutputLocked()
                        checkWatchdogLocked()
                    }
                } catch (t: Throwable) {
                    handleThreadError(t)
                }
            }
        } finally {
            try {
                synchronized(lock) { releaseCodecLocked() }
            } catch (_: Throwable) {
            }
        }
    }

    private fun handleThreadError(t: Throwable) {
        var notify = false
        try {
            synchronized(lock) {
                releaseCodecLocked()
                if (!fallbackRequested) {
                    fallbackRequested = true
                    notify = true
                }
            }
        } catch (_: Throwable) {
        }
        if (notify) {
            try {
                onFallback("解码线程异常（${t.javaClass.simpleName}）")
            } catch (_: Throwable) {
            }
        }
    }

    private fun onResetLocked() {
        releaseCodecLocked()
        pending = null
        waitKey = true
        sps = null
        pps = null
        csdKey = ""
        lastW = 0
        lastH = 0
        configureFailures = 0
        fallbackRequested = false
        fedSinceOutput = false
        lastFeedAt = 0L
        stallRecoveries = 0
    }

    private fun onSurfaceLocked(s: Surface?) {
        releaseCodecLocked()
        if (s == null || !s.isValid) return
        if (sps != null && pps != null) {
            if (configureLocked(lastW, lastH)) {
                onNeedKeyframe()
            } else {
                maybeFallbackLocked("H.264 解码器初始化失败")
            }
        }
    }

    private fun onFeedLocked(msg: Msg.Feed) {
        if (msg.w > 0 && msg.h > 0) {
            lastW = msg.w
            lastH = msg.h
        }
        // 即使 Surface 还没就绪也要先记住 SPS/PPS，否则 Surface 晚到会永远等不到配置。
        val found = scanNals(msg.data, msg.offset, msg.length)
        var changed = false
        if (found.sps != null) {
            if (!found.sps.contentEquals(sps)) {
                sps = found.sps
                changed = true
            }
        }
        if (found.pps != null) {
            if (!found.pps.contentEquals(pps)) {
                pps = found.pps
                changed = true
            }
        }
        if (changed) {
            val k = "${sps?.size}:${sps?.contentHashCode()}:${pps?.size}:${pps?.contentHashCode()}"
            if (k != csdKey) {
                csdKey = k
                releaseCodecLocked()
                waitKey = true
            }
        }
        val isKey = msg.key || found.key
        // 等关键帧状态：参考链已断，P 帧解出来只会是花屏，直接丢到下一个 IDR。
        if (waitKey && !isKey) {
            droppedFrames.incrementAndGet()
            requestKeyframeThrottled()
            return
        }
        if (isKey) waitKey = false
        if (pending == null) {
            pending = msg
        } else if (isKey) {
            // 新来的是关键帧：直接替换待解帧，从 IDR 重新开始，不会花屏。
            pending = msg
        } else {
            // 解码器还在忙：丢掉最旧的待解帧（延迟优先）。参考链断了，让下一个 IDR 接上。
            droppedFrames.incrementAndGet()
            pending = msg
            waitKey = true
            requestKeyframeThrottled()
        }
    }

    /** 把 pending 帧送进解码器；输入缓冲暂时拿不到就留着，下一轮 drain 后再试。 */
    private fun drainInputLocked() {
        val msg = pending ?: return
        val s = surface
        if (s == null || !s.isValid) return
        val isKey = msg.key
        if (codec == null) {
            if (sps == null || pps == null) {
                if (!isKey) requestKeyframeThrottled()
                return
            }
            if (!configureLocked(lastW, lastH)) {
                configureFailures += 1
                // 静态桌面时服务端不会主动再发帧：不请求关键帧的话可能只失败一次就永远停在这里。
                requestKeyframeThrottled()
                if (configureFailures >= 2) maybeFallbackLocked("H.264 解码器配置失败")
                return
            }
            configureFailures = 0
            // 新解码器接不上之前的参考帧：只从关键帧重新开始。
            waitKey = true
        }
        val c = codec ?: return
        // 等关键帧状态：P 帧喂进去只会花屏，继续要 IDR 并保留这一帧。
        if (waitKey && !isKey) {
            requestKeyframeThrottled()
            return
        }
        if (isKey) waitKey = false
        val idx = try {
            // 超时 0：拿不到缓冲就走人，先把输出 drain 出来再说。
            // 以前这里等 8ms 然后「重建解码器」，一次瞬时满载就黑屏 1~2 秒。
            c.dequeueInputBuffer(0L)
        } catch (_: Throwable) {
            recoverLocked()
            return
        }
        if (idx < 0) return
        try {
            val buf = c.getInputBuffer(idx)
            buf?.clear()
            if (buf == null || buf.capacity() < msg.length) {
                c.queueInputBuffer(idx, 0, 0, ptsUs, 0)
                recoverLocked()
                return
            }
            buf.put(msg.data, msg.offset, msg.length)
            val flags = if (isKey) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            c.queueInputBuffer(idx, 0, msg.length, ptsUs, flags)
            ptsUs += 16_666L
            pending = null
            fedSinceOutput = true
            lastFeedAt = SystemClock.elapsedRealtime()
        } catch (_: Throwable) {
            recoverLocked()
        }
    }

    private fun configureLocked(w: Int, h: Int): Boolean {
        val s = surface
        val sp = sps
        val pp = pps
        if (s == null || !s.isValid || sp == null || pp == null) return false
        val cw = ((if (w > 0) w else 1280) / 2 * 2).coerceAtLeast(2)
        val ch = ((if (h > 0) h else 720) / 2 * 2).coerceAtLeast(2)
        releaseCodecLocked()
        val names = arrayOf<String?>(null, "c2.android.avc.decoder", "OMX.google.h264.decoder")
        val csdVars = booleanArrayOf(true, false)
        for (name in names) {
            for (withStart in csdVars) {
                var c: MediaCodec? = null
                try {
                    val fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, cw, ch)
                    fmt.setByteBuffer("csd-0", ByteBuffer.wrap(if (withStart) sp else stripStartCode(sp)))
                    fmt.setByteBuffer("csd-1", ByteBuffer.wrap(if (withStart) pp else stripStartCode(pp)))
                    fmt.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 8 * 1024 * 1024)
                    fmt.setInteger(MediaFormat.KEY_FRAME_RATE, 60)
                    // 注意：不要在这里设置 KEY_LOW_LATENCY。很多硬解/软解（实测高通 OMX 和
                    // OMX.google.h264.decoder）会在 configure 阶段直接返回
                    // OMX_ErrorUnsupportedSetting(-1010)，导致所有解码器全部初始化失败、黑屏。
                    c = if (name == null) {
                        MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                    } else {
                        MediaCodec.createByCodecName(name)
                    }
                    c.configure(fmt, s, null, 0)
                    c.start()
                    codec = c
                    ptsUs = 0
                    framesSinceConfig = 0
                    fedSinceOutput = false
                    lastFeedAt = 0L
                    configuredAt = SystemClock.elapsedRealtime()
                    // 新解码器从任意帧开始都接不上参考链：等下一个关键帧。
                    waitKey = true
                    return true
                } catch (_: Throwable) {
                    try {
                        c?.release()
                    } catch (_: Throwable) {
                    }
                    releaseCodecLocked()
                }
            }
        }
        return false
    }

    private fun stripStartCode(nal: ByteArray): ByteArray {
        var off = 0
        if (nal.size >= 4 && nal[0].toInt() == 0 && nal[1].toInt() == 0 && nal[2].toInt() == 0 && nal[3].toInt() == 1) {
            off = 4
        } else if (nal.size >= 3 && nal[0].toInt() == 0 && nal[1].toInt() == 0 && nal[2].toInt() == 1) {
            off = 3
        }
        return if (off == 0) nal else nal.copyOfRange(off, nal.size)
    }

    private fun recoverLocked() {
        releaseCodecLocked()
        waitKey = true
        if (surface != null && sps != null && pps != null) {
            if (configureLocked(lastW, lastH)) {
                onNeedKeyframe()
            } else {
                maybeFallbackLocked("H.264 解码器异常")
            }
        } else {
            onNeedKeyframe()
        }
    }

    private fun checkWatchdogLocked() {
        val c = codec ?: return
        if (c != codec) return
        val now = SystemClock.elapsedRealtime()
        if (framesSinceConfig == 0L && configuredAt > 0 && now - configuredAt > 3500L) {
            stallOrFallbackLocked("H.264 解码器无画面输出")
        } else if (fedSinceOutput && lastFeedAt > 0 && now - lastFeedAt > 4000L) {
            // 之前有输出、后来喂了帧却长时间不出画面：先重建一次解码器 + 要关键帧，
            // 避免一次瞬时卡顿就永久切到很慢的 JPEG 兼容模式。
            stallOrFallbackLocked("H.264 解码器长时间无输出")
        }
    }

    private fun requestKeyframeThrottled() {
        val now = SystemClock.elapsedRealtime()
        if (now - lastKeyRequestAt < 250L) return
        lastKeyRequestAt = now
        try {
            onNeedKeyframe()
        } catch (_: Throwable) {
        }
    }

    private fun stallOrFallbackLocked(reason: String) {
        stallRecoveries += 1
        if (stallRecoveries <= 1) {
            recoverLocked()
        } else {
            maybeFallbackLocked(reason)
        }
    }

    private fun maybeFallbackLocked(reason: String) {
        if (fallbackRequested) return
        fallbackRequested = true
        releaseCodecLocked()
        onFallback(reason)
    }

    private fun releaseCodecLocked() {
        val c = codec ?: return
        codec = null
        framesSinceConfig = 0
        configuredAt = 0
        fedSinceOutput = false
        lastFeedAt = 0L
        waitKey = true
        try {
            c.stop()
        } catch (_: Throwable) {
        }
        try {
            c.release()
        } catch (_: Throwable) {
        }
    }

    private fun drainOutputLocked() {
        val c = codec ?: return
        try {
            var guard = 0
            while (guard++ < 32) {
                val idx = c.dequeueOutputBuffer(bufferInfo, 0)
                when {
                    idx >= 0 -> {
                        c.releaseOutputBuffer(idx, true)
                        framesSinceConfig += 1
                        fedSinceOutput = false
                        stallRecoveries = 0
                        try {
                            onRendered()
                        } catch (_: Throwable) {
                        }
                    }
                    idx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> continue
                    idx == MediaCodec.INFO_OUTPUT_BUFFERS_CHANGED -> continue
                    else -> break
                }
            }
        } catch (_: Throwable) {
            recoverLocked()
        }
    }

    private data class Nals(val sps: ByteArray?, val pps: ByteArray?, val key: Boolean)

    private fun scanNals(data: ByteArray, offset: Int, length: Int): Nals {
        var sps: ByteArray? = null
        var pps: ByteArray? = null
        var key = false
        var nalStart = -1
        val end = offset + length
        var pos = offset
        fun handle(start: Int, e0: Int) {
            if (e0 <= start) return
            val type = data[start].toInt() and 0x1f
            if (type == 5) key = true
            if (type == 7 || type == 8) {
                var e = e0
                while (e > start && data[e - 1].toInt() == 0) e--
                if (e <= start) return
                val payload = data.copyOfRange(start, e)
                val withPrefix = ByteArray(4 + payload.size)
                withPrefix[0] = 0
                withPrefix[1] = 0
                withPrefix[2] = 0
                withPrefix[3] = 1
                System.arraycopy(payload, 0, withPrefix, 4, payload.size)
                if (type == 7) sps = withPrefix else pps = withPrefix
            }
        }
        while (pos + 2 < end) {
            if (data[pos].toInt() == 0 && data[pos + 1].toInt() == 0 && data[pos + 2].toInt() == 1) {
                val scStart = if (pos > offset && data[pos - 1].toInt() == 0) pos - 1 else pos
                if (nalStart >= 0) handle(nalStart, scStart)
                nalStart = pos + 3
                pos = nalStart
            } else {
                pos++
            }
        }
        if (nalStart in offset until end) handle(nalStart, end)
        return Nals(sps, pps, key)
    }
}