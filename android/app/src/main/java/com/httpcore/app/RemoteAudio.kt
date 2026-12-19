package com.httpcore.app

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack

/**
 * 远程声音播放：服务端把电脑上正在播放的声音采成 PCM（`HCA1` 帧）发过来，
 * 这里直接喂给 [AudioTrack]（16-bit 交错）。
 *
 * 两条铁律：
 * 1. **绝不阻塞画面**：`write` 用 `WRITE_NON_BLOCKING`，手机端消费不过来就丢掉这一包，
 *    声音宁可卡一下，也不能把 WebSocket 回调线程拖住拖慢视频；
 * 2. **格式变了就重建**：原生（48k/立体声）↔ 流畅（24k/单声道）切换时采样率/声道会变，
 *    AudioTrack 必须重建，否则会一直放不出声。
 */
internal class RemoteAudioSink {
    private var track: AudioTrack? = null
    private var rate = 0
    private var channels = 0

    /** 最近一次成功写入的时间（毫秒），菜单里用来看「声音到底有没有在走」。 */
    @Volatile
    var lastWriteAt: Long = 0
        private set

    /** 收到的音频总字节数，会话统计/排障用。 */
    @Volatile
    var totalBytes: Long = 0
        private set

    fun feed(rate: Int, channels: Int, data: ByteArray, offset: Int, length: Int) {
        if (rate <= 0 || channels !in 1..2 || length <= 0) return
        if (offset < 0 || offset + length > data.size) return
        var t = track
        if (t == null || rate != this.rate || channels != this.channels) {
            runCatching { t?.pause() }
            runCatching { t?.flush() }
            runCatching { t?.release() }
            t = create(rate, channels)
            track = t
            this.rate = rate
            this.channels = channels
            if (t == null) return
        }
        try {
            val n = t.write(data, offset, length, AudioTrack.WRITE_NON_BLOCKING)
            if (n > 0) {
                totalBytes += n.toLong()
                lastWriteAt = System.currentTimeMillis()
            }
        } catch (_: Throwable) {
            // 设备被占用 / 蓝牙切换 / 音频服务重启：直接扔掉重建，下一包再来。
            stop()
        }
    }

    private fun create(rate: Int, channels: Int): AudioTrack? = try {
        val mask = if (channels == 1) {
            AudioFormat.CHANNEL_OUT_MONO
        } else {
            AudioFormat.CHANNEL_OUT_STEREO
        }
        val format = AudioFormat.Builder()
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .setSampleRate(rate)
            .setChannelMask(mask)
            .build()
        val minBuf = AudioTrack.getMinBufferSize(rate, mask, AudioFormat.ENCODING_PCM_16BIT)
        // 缓冲区给 3 倍下限（≈几百毫秒），网络抖一下不至于立刻断音；上限防止低端机内存吃紧。
        val bufBytes = if (minBuf > 0) (minBuf * 3).coerceIn(minBuf, 512 * 1024) else rate
        AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                    .build(),
            )
            .setAudioFormat(format)
            .setBufferSizeInBytes(bufBytes)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()
            .also { it.play() }
    } catch (_: Throwable) {
        null
    }

    fun stop() {
        val t = track
        track = null
        rate = 0
        channels = 0
        if (t != null) {
            runCatching { t.pause() }
            runCatching { t.flush() }
            runCatching { t.release() }
        }
    }

    fun resetStats() {
        totalBytes = 0
        lastWriteAt = 0
    }
}