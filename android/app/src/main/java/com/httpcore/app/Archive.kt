package com.httpcore.app

import com.github.junrar.Archive as RarArchive
import com.github.junrar.exception.CrcErrorException
import com.github.junrar.exception.InitDeciphererFailedException
import com.github.junrar.exception.RarException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import net.lingala.zip4j.ZipFile
import net.lingala.zip4j.exception.ZipException
import org.apache.commons.compress.PasswordRequiredException
import org.apache.commons.compress.archivers.sevenz.SevenZFile
import org.apache.commons.compress.archivers.tar.TarArchiveInputStream
import org.apache.commons.compress.compressors.bzip2.BZip2CompressorInputStream
import org.apache.commons.compress.compressors.gzip.GzipCompressorInputStream
import org.apache.commons.compress.compressors.xz.XZCompressorInputStream
import org.apache.commons.compress.compressors.zstandard.ZstdCompressorInputStream
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.FilterOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.security.DigestOutputStream
import java.security.MessageDigest
import java.util.zip.Deflater
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * 内置压缩/解压工具链。
 *
 * 压缩：只用 java.util.zip 流式写 zip（自动打包上传就是这一条路，自己的包不加密）。
 * 解压：zip（含密码/AES/分卷，交给 zip4j）、7z（commons-compress，含密码、分卷先合并）、
 *      rar（junrar，尽力解，含密码与多卷）、tar 家族（commons-compress + gz/bz2/xz/zst 解压流）。
 *
 * 安全约定：
 *  - 条目名一律做 Windows/Android 非法字符替换；
 *  - 拒绝绝对路径、盘符、以及任何 ../ 越级路径；
 *  - 条目数上限 20 万、解压总量上限 64GB，超了直接中止（防压缩炸弹）；
 *  - 只解外层：解出来的内层压缩包原样落盘，绝不递归再解。
 */

/**
 * 打包条目：zip 内相对路径（始终用 / 分隔，可带多级目录）+ 数据来源。
 *
 * [file] 是「本地文件」这条最常用的路：直接读盘，不复制。
 * [open] 非空时优先用它（相册 / SAF 的 Uri）：边读边写进 zip，
 * 不再先整包复制一份进 cacheDir —— 2~3 GB 的文件夹，那一份复制就是白写 3 GB。
 */
data class PackEntry(
    val file: File,
    val name: String,
    val open: (() -> InputStream?)? = null,
    val size: Long = file.length(),
    val mtime: Long = file.lastModified(),
)

/** 打包结果：写进去的条目数 + 整包 SHA-256（写 zip 时顺带算出，不用再读一遍）。 */
data class PackResult(val count: Int, val sha256: String)

/** 解压结果 */
data class ExtractResult(
    val files: Int,
    val dirs: Int,
    val bytes: Long,
    val format: String,
    val skipped: Int = 0,
)

/** 解压异常：调用方可凭 NeedsPassword/WrongPassword 弹密码框，其余按普通失败提示。 */
sealed class ArchiveException(message: String, cause: Throwable? = null) : Exception(message, cause) {
    /** 压缩包有密码，还没拿到 */
    class NeedsPassword(val format: String) :
        ArchiveException("这个压缩包（$format）有密码，请输入密码后重试")

    /** 密码不对 */
    class WrongPassword(val format: String) :
        ArchiveException("密码不对，请重新输入（$format）")

    /** 这个格式当前解不了，但原文件要保留 */
    class Unsupported(val format: String) :
        ArchiveException("暂不支持解压 $format 格式，原压缩包已保留")

    /** 条目路径不安全（../、绝对路径、盘符） */
    class UnsafeEntry(val entry: String) :
        ArchiveException("压缩包内含不安全路径，已拒绝解压：$entry")

    /** 超过条目数/解压总量限制 */
    class TooLarge(val detail: String) :
        ArchiveException("压缩包内容超出安全限制（$detail），已停止解压")

    /** 包损坏、格式不对、读取失败 */
    class BadArchive(val detail: String, cause: Throwable? = null) :
        ArchiveException("压缩包损坏或无法读取：$detail", cause)
}

object ArchiveLimits {
    const val MAX_ENTRIES = 200_000
    const val MAX_TOTAL_BYTES = 64L * 1024 * 1024 * 1024
    const val MAX_NAME_LENGTH = 200
}

/** 认得的容器/压缩格式 */
enum class ArchiveFormat(val label: String) {
    ZIP("zip"),
    SEVEN_Z("7z"),
    RAR("rar"),
    TAR("tar"),
    TAR_GZ("tar.gz"),
    TAR_BZ2("tar.bz2"),
    TAR_XZ("tar.xz"),
    TAR_ZST("tar.zst"),
    GZ("gz"),
    BZ2("bz2"),
    XZ("xz"),
    ZST("zst"),
}

// ---------------------------------------------------------------- 对外小工具

/** 文件名看起来是不是压缩包（含分卷后缀）。用于「单个压缩包下载只保存、不自动解压」。 */
fun isArchiveFileName(name: String): Boolean = detectFormatByName(name) != null

/** 文件名对应的格式标签，认不出返回 null。 */
fun archiveFormatLabel(name: String): String? = detectFormatByName(name)?.label

/** 传进来的某一卷，是否属于分卷集合（.z01、.7z.001、.part2.rar、.r00）。 */
fun isSplitVolumeName(name: String): Boolean {
    val n = name.lowercase()
    return n.matches(Regex(".*\\.z\\d{2}$")) ||
        n.matches(Regex(".*\\.7z\\.\\d{3}$")) ||
        n.matches(Regex(".*\\.part\\d+\\.rar$")) ||
        n.matches(Regex(".*\\.r\\d{2}$"))
}

// ---------------------------------------------------------------- 压缩（zip 流式写）

/**
 * 把若干本地文件 / 可读流打成一个 zip。
 *
 * 数据直接边读边写进 zip：本地文件是 FileInputStream，相册/SAF 是 ContentResolver 的流，
 * 都不需要先复制一份到 cacheDir。整包 SHA-256 在写 zip 的同时算出来（写出去的字节
 * 就是最终文件内容），上传时直接带上，不用再从头读一遍 2~3 GB 的包。
 *
 * @param entries 每个条目 = zip 内相对路径 + 数据来源
 * @param rootFolder 非空时给所有条目再套一层同名根目录（文件夹上传用，解压后得到同名文件夹）
 * @return 条目数 + 整包摘要
 */
fun packZip(
    entries: List<PackEntry>,
    out: File,
    rootFolder: String? = null,
    onProgress: (Int, Int) -> Unit = { _, _ -> },
    token: CancelToken? = null,
    onBytes: (Long, Long) -> Unit = { _, _ -> },
): PackResult {
    if (entries.isEmpty()) return PackResult(0, "")
    HLog.i("压缩", "开始打包：${entries.size} 个条目 → ${out.name}（根目录=${rootFolder ?: "-"}）")
    out.parentFile?.mkdirs()
    val root = rootFolder?.let { safeZipSegment(it) }?.takeIf { it.isNotEmpty() }
    val used = HashSet<String>()
    var count = 0
    val total = entries.size
    // 上百个小文件时 default 压缩级别在手机上会明显拖时间；BEST_SPEED 换一点体积
    val manySmall = total >= 200
    // 1.7GB 视频这类巨无霸，按"文件数"报进度会一直停在 0/1；
    // 改成按字节报，进度条和"已处理"数字才会动。
    val totalBytes = entries.sumOf { e -> if (e.size > 0) e.size else 0L }
    var doneBytes = 0L
    var lastByteReport = 0L
    onBytes(0L, totalBytes)
    val md = MessageDigest.getInstance("SHA-256")
    // 摘要放在缓冲里层：zip 写出的每段字节都原样流进 md，256 KiB 一次 update，
    // 比每几 KB 调一次 MessageDigest 省很多 CPU。
    BufferedOutputStream(DigestOutputStream(FileOutputStream(out), md), 256 * 1024).use { fileOut ->
        ZipOutputStream(fileOut).use { zos ->
            for (e in entries) {
                token?.check()
                if (e.open == null && !e.file.isFile) continue
                val rawName = e.name.replace('\\', '/').trim().trimStart('/')
                if (rawName.isEmpty()) continue
                if (shouldSkipForPack(rawName)) continue
                var rel = rawName.split('/')
                    .filter { it.isNotEmpty() && it != "." && it != ".." }
                    .joinToString("/") { safeZipSegment(it) }
                if (rel.isEmpty()) continue
                if (root != null) rel = "$root/$rel"
                rel = uniqueName(rel, used)
                // 先把流打开、读出第一块：打不开或读不出内容的条目直接跳过，
                // 不会在 zip 里留下一个「本地头写了、数据是空」的空壳。
                val input = e.open?.invoke() ?: runCatching { FileInputStream(e.file) }.getOrNull()
                if (input == null) continue
                val buf = ByteArray(256 * 1024)
                try {
                    val first = try {
                        input.read(buf)
                    } catch (io: java.io.IOException) {
                        -1
                    }
                    if (first <= 0) continue
                    val entry = ZipEntry(rel)
                    entry.time = e.mtime.takeIf { it > 0 } ?: System.currentTimeMillis()
                    // 视频/图片/音频/压缩包本来就不 compressible：
                    // 用 NO_COMPRESSION 省掉 1.7GB 级别的纯 CPU 压缩；大文件至少 BEST_SPEED。
                    zos.setLevel(
                        when {
                            isAlreadyCompressed(e.name) -> Deflater.NO_COMPRESSION
                            // 上百个小文件 / 大小未知时用 BEST_SPEED：手机上少烧 CPU；
                            // 大文件也避免 DEFAULT 慢慢磨。
                            manySmall || e.size <= 0 || e.size > 64L * 1024 * 1024 ->
                                Deflater.BEST_SPEED
                            else -> Deflater.DEFAULT_COMPRESSION
                        },
                    )
                    zos.putNextEntry(entry)
                    try {
                        zos.write(buf, 0, first)
                        doneBytes += first
                        while (true) {
                            token?.check()
                            val n = input.read(buf)
                            if (n <= 0) break
                            zos.write(buf, 0, n)
                            doneBytes += n
                            val now = System.currentTimeMillis()
                            if (now - lastByteReport >= 300) {
                                lastByteReport = now
                                onBytes(doneBytes, totalBytes)
                            }
                        }
                    } catch (io: java.io.IOException) {
                        // 中途读失败没法回滚已写的条目：整包作废（调用方会删掉半成品），
                        // 但错误要指名道姓，用户才知道是哪个文件读不出来。
                        throw java.io.IOException("打包「${e.name}」时读取失败：${io.message}", io)
                    }
                    zos.closeEntry()
                } finally {
                    runCatching { input.close() }
                }
                count++
                onBytes(doneBytes, totalBytes)
                if (count % 5 == 0 || count == total) onProgress(count, total)
            }
        }
    }
    // 中心目录也走同一路摘要，digest() 拿到的就是整个 zip 文件的 SHA-256
    val digest = md.digest().joinToString("") { "%02x".format(it) }
    HLog.i("压缩", "打包完成：${out.name}，$count 个条目，${out.length()} B，sha=${digest.take(12)}…")
    return PackResult(count, digest)
}

/** 已经是压缩格式的文件再 deflate 只会白白吃 CPU，大视频尤其明显。 */
internal fun isAlreadyCompressed(name: String): Boolean {
    val ext = name.substringAfterLast('.', "").lowercase()
    if (ext.isEmpty()) return false
    return ext in setOf(
        // 视频
        "mp4", "mkv", "mov", "avi", "webm", "m4v", "flv", "wmv", "mpg", "mpeg", "ts", "3gp", "m2ts",
        // 音频
        "mp3", "aac", "flac", "m4a", "ogg", "oga", "opus", "wma", "amr", "ape",
        // 图片
        "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "bmp",
        // 压缩包/安装包/文档
        "zip", "7z", "rar", "gz", "bz2", "xz", "zst", "lz4", "apk", "aab", "jar",
        "docx", "xlsx", "pptx", "odt", "ods", "odp", "pdf",
    )
}

/** 临时文件/半成品不进 zip（.hcupload、*.part、*.tmp 等）。
 *  注意只在 .hcupload 这类前缀和明确的临时后缀上过滤，普通隐藏文件不动。 */
private fun shouldSkipForPack(rel: String): Boolean {
    val n = rel.substringAfterLast('/').lowercase()
    if (n.startsWith(".hcupload") || n.startsWith("hcupload")) return true
    if (n.endsWith(".part") || n.endsWith(".tmp") || n.endsWith(".hcupload")) return true
    if (rel.split('/').any { it == "__MACOSX" }) return true
    return false
}

private fun uniqueName(rel: String, used: MutableSet<String>): String {
    if (used.add(rel)) return rel
    val dir = rel.substringBeforeLast('/', "")
    val base = rel.substringAfterLast('/')
    val stem = base.substringBeforeLast('.', base)
    val ext = if (base.contains('.')) "." + base.substringAfterLast('.') else ""
    var i = 2
    while (true) {
        val cand = (if (dir.isEmpty()) "" else "$dir/") + "$stem ($i)$ext"
        if (used.add(cand)) return cand
        i++
    }
}

// ---------------------------------------------------------------- 对外：解压

/**
 * 解压到 destDir（通常是缓存里的临时目录，再由上层逐文件写入系统「下载」）。
 *
 * 挂起函数，内部切到 Dispatchers.IO。
 * 需要密码抛 [ArchiveException.NeedsPassword]，密码不对抛 [ArchiveException.WrongPassword]。
 *
 * @param onProgress 每写一个文件、以及写大文件时每 200ms 回调一次
 *   (已解文件数, 已解字节数, 预计总字节数)；total 为 0 表示这个格式事先算不出总量。
 */
suspend fun extractArchive(
    archive: File,
    destDir: File,
    password: String? = null,
    token: CancelToken? = null,
    onProgress: (Int, Long, Long) -> Unit = { _, _, _ -> },
): ExtractResult = withContext(Dispatchers.IO) {
    extractArchiveBlocking(archive, destDir, password, token, onProgress)
}

/** 同步版本：给已经在 IO 线程的调用方用。 */
fun extractArchiveBlocking(
    archive: File,
    destDir: File,
    password: String? = null,
    token: CancelToken? = null,
    onProgress: (Int, Long, Long) -> Unit = { _, _, _ -> },
): ExtractResult {
    token?.check()
    if (!archive.exists() || !archive.isFile || archive.length() == 0L) {
        throw ArchiveException.BadArchive("文件不存在或为空：${archive.name}")
    }
    val fmt = detectFormat(archive)
        ?: throw ArchiveException.Unsupported(archive.name.substringAfterLast('.', "未知格式"))
    HLog.i(
        "解压",
        "开始解压：${archive.name}（${fmt.label}，${archive.length()} B）→ ${destDir.absolutePath}",
    )
    destDir.mkdirs()
    val ctx = ExtractCtx(destDir, onProgress, token)
    try {
        when (fmt) {
            ArchiveFormat.ZIP -> extractZip(archive, ctx, password)
            ArchiveFormat.SEVEN_Z -> extractSevenZ(archive, ctx, password)
            ArchiveFormat.RAR -> extractRar(archive, ctx, password)
            ArchiveFormat.TAR -> FileInputStream(archive).use { extractTar(it, ctx) }
            ArchiveFormat.TAR_GZ -> extractTarCompressed(archive, ctx, ArchiveFormat.GZ)
            ArchiveFormat.TAR_BZ2 -> extractTarCompressed(archive, ctx, ArchiveFormat.BZ2)
            ArchiveFormat.TAR_XZ -> extractTarCompressed(archive, ctx, ArchiveFormat.XZ)
            ArchiveFormat.TAR_ZST -> extractTarCompressed(archive, ctx, ArchiveFormat.ZST)
            ArchiveFormat.GZ -> extractSingleStream(archive, ctx, ArchiveFormat.GZ)
            ArchiveFormat.BZ2 -> extractSingleStream(archive, ctx, ArchiveFormat.BZ2)
            ArchiveFormat.XZ -> extractSingleStream(archive, ctx, ArchiveFormat.XZ)
            ArchiveFormat.ZST -> extractSingleStream(archive, ctx, ArchiveFormat.ZST)
        }
        // 收尾再报一次：小文件被节流时，最后一两个条目也能在 UI 上落定。
        ctx.report(force = true)
    } catch (e: ArchiveException) {
        throw e
    } catch (e: CancelledException) {
        throw e
    } catch (e: PasswordRequiredException) {
        throw ArchiveException.NeedsPassword(fmt.label)
    } catch (e: ZipException) {
        throw mapZipError(e, fmt.label, password)
    } catch (e: RarException) {
        throw mapRarError(e, password)
    } catch (e: UnsatisfiedLinkError) {
        // zstd 依赖原生库，个别设备/ABI 没带上时别崩，退回「暂不支持」
        throw ArchiveException.Unsupported(fmt.label)
    } catch (e: NoClassDefFoundError) {
        throw ArchiveException.Unsupported(fmt.label)
    } catch (e: Exception) {
        HLog.e("解压", "解压失败：${archive.name}", e)
        throw ArchiveException.BadArchive("${archive.name}：${humanMessage(e)}", e)
    }
    HLog.i(
        "解压",
        "解压完成：${archive.name}，${ctx.files} 个文件 / ${ctx.dirs} 个目录 / ${ctx.bytes} B，跳过 ${ctx.skipped}",
    )
    return ExtractResult(ctx.files, ctx.dirs, ctx.bytes, fmt.label, ctx.skipped)
}

// ---------------------------------------------------------------- 格式识别

fun detectFormatByName(rawName: String): ArchiveFormat? {
    val n = rawName.lowercase().trim()
    if (n.isEmpty()) return null
    if (n.matches(Regex(".*\\.7z\\.\\d{3}$"))) return ArchiveFormat.SEVEN_Z
    return when {
        n.endsWith(".tar.gz") || n.endsWith(".tgz") || n.endsWith(".taz") -> ArchiveFormat.TAR_GZ
        n.endsWith(".tar.bz2") || n.endsWith(".tbz2") || n.endsWith(".tbz") -> ArchiveFormat.TAR_BZ2
        n.endsWith(".tar.xz") || n.endsWith(".txz") -> ArchiveFormat.TAR_XZ
        n.endsWith(".tar.zst") || n.endsWith(".tzst") || n.endsWith(".tar.zstd") -> ArchiveFormat.TAR_ZST
        n.endsWith(".tar") -> ArchiveFormat.TAR
        n.endsWith(".zip") || n.endsWith(".zipx") || n.matches(Regex(".*\\.z\\d{2}$")) -> ArchiveFormat.ZIP
        n.endsWith(".7z") -> ArchiveFormat.SEVEN_Z
        n.endsWith(".rar") || n.matches(Regex(".*\\.part\\d+\\.rar$")) || n.matches(Regex(".*\\.r\\d{2}$")) -> ArchiveFormat.RAR
        n.endsWith(".gz") || n.endsWith(".gzip") -> ArchiveFormat.GZ
        n.endsWith(".bz2") || n.endsWith(".bzip2") -> ArchiveFormat.BZ2
        n.endsWith(".xz") -> ArchiveFormat.XZ
        n.endsWith(".zst") || n.endsWith(".zstd") -> ArchiveFormat.ZST
        else -> null
    }
}

private fun detectFormat(file: File): ArchiveFormat? {
    detectFormatByName(file.name)?.let { return it }
    // 没扩展名时看魔术字节
    val head = ByteArray(512)
    val n = runCatching { FileInputStream(file).use { it.read(head) } }.getOrDefault(-1)
    if (n < 4) return null
    fun b(i: Int) = head[i].toInt() and 0xff
    return when {
        b(0) == 0x50 && b(1) == 0x4B -> ArchiveFormat.ZIP
        b(0) == 0x37 && b(1) == 0x7A && b(2) == 0xBC && b(3) == 0xAF -> ArchiveFormat.SEVEN_Z
        b(0) == 0x52 && b(1) == 0x61 && b(2) == 0x72 && b(3) == 0x21 -> ArchiveFormat.RAR
        b(0) == 0x1F && b(1) == 0x8B -> ArchiveFormat.GZ
        b(0) == 0x42 && b(1) == 0x5A && b(2) == 0x68 -> ArchiveFormat.BZ2
        b(0) == 0xFD && b(1) == 0x37 && b(2) == 0x7A && b(3) == 0x58 -> ArchiveFormat.XZ
        b(0) == 0x28 && b(1) == 0xB5 && b(2) == 0x2F && b(3) == 0xFD -> ArchiveFormat.ZST
        n > 262 && head[257].toInt() == 0x75 && head[258].toInt() == 0x73 &&
            head[259].toInt() == 0x74 && head[260].toInt() == 0x61 && head[261].toInt() == 0x72 -> ArchiveFormat.TAR
        else -> null
    }
}

// ---------------------------------------------------------------- 条目落盘（含安全校验）

private class ExtractCtx(
    destDir: File,
    private val onProgress: (Int, Long, Long) -> Unit,
    private val token: CancelToken? = null,
) {
    /**
     * 解压根目录的 canonical 形式，整个解压只算一次。
     * 以前每个条目都 `destDir.canonicalFile` + `target.canonicalFile`，几百上千个文件的包
     * 光 realpath 就要多花几秒；这里先把根定死，条目名再做非法字符/越级过滤。
     */
    private val root: File = destDir.canonicalFile
    var files = 0
    var dirs = 0
    var bytes = 0L
    var skipped = 0
    /** 预计解压总量；0 = 不知道（进度条走不确定动画） */
    private var total = 0L
    private var lastReportAt = 0L

    /**
     * 解压进度回调很频繁：每写一个文件、每 200ms 写大文件都会调一次。
     * 上千个小文件时如果每个都 post 到主线程，Compose 会被重组淹没（表现为整机卡顿）。
     * 这里统一节流到 ~8 次/秒，收尾 [force] 保证最后一帧一定落到 UI。
     */
    fun report(force: Boolean = false) {
        val now = System.currentTimeMillis()
        if (!force && now - lastReportAt < 120) return
        lastReportAt = now
        onProgress(files, bytes, total)
    }

    /** 给合并分卷、rar 解码这类不经过 [file] 的长循环用。 */
    fun checkCancelled() {
        token?.check()
    }

    /** zip 这类能事先算总量的格式，进来先报一次总量，进度条才不是「转圈」。 */
    fun expectTotal(n: Long) {
        if (n <= 0) return
        total = n
        report(force = true)
    }

    fun dir(rawName: String) {
        token?.check()
        val name = rawName.replace('\\', '/').trim().trimEnd('/')
        if (name.isEmpty() || name == ".") return
        val target = safeResolve(root, name)
        target.mkdirs()
        dirs++
        countGuard()
        report()
    }

    fun file(rawName: String, input: InputStream) {
        token?.check()
        writeFile(rawName) { out ->
            // 256 KiB：手机上顺序写盘时 syscall 次数再砍一半
            val buf = ByteArray(256 * 1024)
            while (true) {
                token?.check()
                val n = input.read(buf)
                if (n <= 0) break
                out.write(buf, 0, n)
            }
        }
    }

    fun writeFile(rawName: String, write: (OutputStream) -> Unit) {
        token?.check()
        val name = rawName.replace('\\', '/').trim().trimEnd('/')
        if (name.isEmpty() || name == ".") return
        val target = safeResolve(root, name)
        target.parentFile?.mkdirs()
        val live = longArrayOf(0)
        FileOutputStream(target).use { raw ->
            // 边写边报字节：大文件解压时进度条和「已解压 X GB」才会动，
            // 而不是等整个文件写完才跳一下（以前还把这个「文件数」当字节显示成 5 B）。
            // CountingOutputStream 每一块都检查取消令牌：rar 这类库自己往流里写、
            // 不再经过 ctx.file 的读循环，以前取消后要等整个条目解完才停。
            val counting = CountingOutputStream(raw, token) { n ->
                live[0] += n
                val now = System.currentTimeMillis()
                if (now - lastReportAt >= 120) {
                    lastReportAt = now
                    onProgress(files, bytes + live[0], total)
                }
            }
            write(counting)
            bytes += counting.count
        }
        files++
        countGuard()
        report()
    }

    fun skip() {
        skipped++
    }

    private fun countGuard() {
        if (files + dirs > ArchiveLimits.MAX_ENTRIES) {
            throw ArchiveException.TooLarge("条目数超过 ${ArchiveLimits.MAX_ENTRIES}")
        }
        if (bytes > ArchiveLimits.MAX_TOTAL_BYTES) {
            throw ArchiveException.TooLarge("解压总量超过 ${ArchiveLimits.MAX_TOTAL_BYTES / (1024 * 1024 * 1024)}GB")
        }
    }
}

internal class CountingOutputStream(
    out: OutputStream,
    private val token: CancelToken? = null,
    private val onChunk: (Long) -> Unit,
) : FilterOutputStream(out) {
    var count = 0L

    override fun write(b: Int) {
        token?.check()
        out.write(b)
        count++
        onChunk(1L)
    }

    override fun write(b: ByteArray, off: Int, len: Int) {
        token?.check()
        out.write(b, off, len)
        count += len
        onChunk(len.toLong())
    }
}

/** Windows/Android 非法字符替换（逐字符处理，避免正则转义坑）。 */
private const val ILLEGAL_NAME_CHARS = "\\/:*?\"<>|"

private val RESERVED_NAMES = setOf(
    "CON", "PRN", "AUX", "NUL",
    "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
    "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
)

private fun safeZipSegment(raw: String): String = sanitizeSegment(raw)

private fun sanitizeSegment(raw: String): String {
    val sb = StringBuilder()
    for (c in raw) {
        when {
            c in ILLEGAL_NAME_CHARS -> sb.append('_')
            c.code < 0x20 || c.code == 0x7F -> sb.append('_')
            else -> sb.append(c)
        }
    }
    var s = sb.toString().trim().trimEnd('.', ' ')
    if (s.isEmpty() || s == "." || s == "..") s = "_"
    if (s.length > ArchiveLimits.MAX_NAME_LENGTH) s = s.take(ArchiveLimits.MAX_NAME_LENGTH)
    val stem = s.substringBefore('.').uppercase()
    if (stem in RESERVED_NAMES) s = "_$s"
    return s
}

/**
 * 把压缩包里的相对名解析为 root 下绝对安全的 File；不安全就抛 UnsafeEntry。
 *
 * [root] 必须是 canonical 的目录：条目名只做「非法字符替换 + 拒绝绝对路径/盘符/.. 」，
 * 不再对每个文件调用 canonicalFile（几千个条目的包能省实打实的几秒）。
 */
private fun safeResolve(root: File, rawName: String): File {
    val norm = rawName.replace('\\', '/')
    if (norm.startsWith("/")) throw ArchiveException.UnsafeEntry(rawName)
    // 盘符 C: 与 URL 形式一律拒绝
    if (norm.length >= 2 && norm[1] == ':' && norm[0].isLetter()) throw ArchiveException.UnsafeEntry(rawName)
    if (norm.contains("://")) throw ArchiveException.UnsafeEntry(rawName)
    val parts = norm.split('/').filter { it.isNotEmpty() && it != "." }
    if (parts.isEmpty()) throw ArchiveException.UnsafeEntry(rawName)
    if (parts.any { it == ".." }) throw ArchiveException.UnsafeEntry(rawName)
    var cur = root
    for (p in parts) {
        // sanitizeSegment 已保证不含 / \ : 等，拼出来不可能越出 root
        cur = File(cur, sanitizeSegment(p))
    }
    return cur
}

// ---------------------------------------------------------------- zip（zip4j：密码/AES/分卷）

private fun extractZip(archive: File, ctx: ExtractCtx, password: String?) {
    val main = resolveZipMain(archive)
    val zf = ZipFile(main, password?.toCharArray())
    try {
        val headers = zf.fileHeaders
        if (headers.size > ArchiveLimits.MAX_ENTRIES) {
            throw ArchiveException.TooLarge("条目数超过 ${ArchiveLimits.MAX_ENTRIES}")
        }
        val encrypted = headers.any { it.isEncrypted }
        if (encrypted && password.isNullOrEmpty()) throw ArchiveException.NeedsPassword("zip")
        // 中央目录里就有每个条目的原始大小：先报给 UI，进度条能按字节走
        ctx.expectTotal(headers.sumOf { h -> if (h.isDirectory) 0L else h.uncompressedSize })
        for (h in headers) {
            val name = h.fileName ?: continue
            if (h.isDirectory) {
                ctx.dir(name)
                continue
            }
            try {
                val ins = zf.getInputStream(h)
                ins.use { ctx.file(name, it) }
            } catch (e: ZipException) {
                throw mapZipError(e, "zip", password, encrypted)
            }
        }
    } finally {
        runCatching { zf.close() }
    }
}

private fun mapZipError(
    e: ZipException,
    format: String,
    password: String?,
    encrypted: Boolean = true,
): ArchiveException {
    val t = e.type
    if (t == ZipException.Type.WRONG_PASSWORD) {
        return if (password.isNullOrEmpty()) ArchiveException.NeedsPassword(format)
        else ArchiveException.WrongPassword(format)
    }
    if (t == ZipException.Type.CHECKSUM_MISMATCH && encrypted) {
        return if (password.isNullOrEmpty()) ArchiveException.NeedsPassword(format)
        else ArchiveException.WrongPassword(format)
    }
    if (t == ZipException.Type.UNSUPPORTED_ENCRYPTION) {
        return ArchiveException.Unsupported("$format（加密方式不认识）")
    }
    return ArchiveException.BadArchive(e.message ?: "zip 读取失败", e)
}

/** 传进来的是 .z01/.z02 时换回主卷 .zip；否则原样返回。 */
private fun resolveZipMain(archive: File): File {
    val n = archive.name.lowercase()
    if (n.matches(Regex(".*\\.z\\d{2}$"))) {
        val base = archive.name.substringBeforeLast('.')
        val main = File(archive.parentFile, "$base.zip")
        if (main.exists()) return main
    }
    return archive
}

// ---------------------------------------------------------------- 7z（commons-compress；分卷先合并）

private fun extractSevenZ(archive: File, ctx: ExtractCtx, password: String?) {
    val merged = mergeSevenZVolumes(archive, ctx)
    val src = merged ?: archive
    try {
        val zf = try {
            SevenZFile(src, password?.toCharArray())
        } catch (e: PasswordRequiredException) {
            throw ArchiveException.NeedsPassword("7z")
        } catch (e: Exception) {
            // 7z 头部加密但密码为空时，commons 有的版本抛 IOException 而不是 PasswordRequiredException
            if (password.isNullOrEmpty() && looksLikePasswordError(e)) {
                throw ArchiveException.NeedsPassword("7z")
            }
            throw e
        }
        zf.use { z ->
            try {
                // 中央目录里就有每个条目的原始大小，先报总量，进度条能按字节走
                ctx.expectTotal(z.entries.sumOf { if (it.isDirectory) 0L else it.size })
                while (true) {
                    val entry = z.nextEntry ?: break
                    val name = entry.name ?: continue
                    if (entry.isDirectory) {
                        ctx.dir(name)
                        continue
                    }
                    if (!entry.hasStream()) {
                        ctx.skip()
                        continue
                    }
                    try {
                        // 顺序读：SevenZFile 本身就是「当前条目」的 InputStream。
                        // getInputStream(entry) 是随机访问入口，solid 7z 里换条目时会重新找
                        // 解码起点；700 个小音频挨个 random access 会慢到 1~2 MiB/s。
                        // SevenZFile 本身不是 InputStream（1.27 只提供 read 方法），套一层薄适配
                        val cur = object : InputStream() {
                            override fun read(): Int = z.read()
                            override fun read(b: ByteArray, off: Int, len: Int): Int = z.read(b, off, len)
                        }
                        ctx.file(name, cur)
                    } catch (e: Exception) {
                        if (password.isNullOrEmpty() && looksLikePasswordError(e)) {
                            throw ArchiveException.NeedsPassword("7z")
                        }
                        if (!password.isNullOrEmpty() && looksLikePasswordError(e)) {
                            throw ArchiveException.WrongPassword("7z")
                        }
                        throw e
                    }
                }
            } catch (e: Exception) {
                if (e is ArchiveException) throw e
                if (password.isNullOrEmpty() && looksLikePasswordError(e)) {
                    throw ArchiveException.NeedsPassword("7z")
                }
                if (!password.isNullOrEmpty() && looksLikePasswordError(e)) {
                    throw ArchiveException.WrongPassword("7z")
                }
                throw e
            }
        }
    } finally {
        if (merged != null) runCatching { merged.delete() }
    }
}

private fun looksLikePasswordError(e: Throwable): Boolean {
    val m = (e.message ?: "").lowercase()
    return m.contains("password") || m.contains("encrypted") || m.contains("decrypt")
}

/** 输入任意一卷 .7z.00N 时，把全部卷按序号拼成临时文件；单卷 .7z 返回 null。 */
private fun mergeSevenZVolumes(archive: File, ctx: ExtractCtx): File? {
    val m = Regex("^(.*)\\.7z\\.(\\d{3})$", RegexOption.IGNORE_CASE).find(archive.name)
        ?: return null
    val base = m.groupValues[1]
    val dir = archive.parentFile ?: return null
    val vols = (dir.listFiles() ?: emptyArray())
        .mapNotNull { f ->
            val mm = Regex("^" + Regex.escape(base) + "\\.7z\\.(\\d{3})$", RegexOption.IGNORE_CASE)
                .find(f.name) ?: return@mapNotNull null
            f to mm.groupValues[1].toInt()
        }
        .sortedBy { it.second }
    if (vols.size <= 1) return null
    val tmp = File(
        System.getProperty("java.io.tmpdir") ?: dir.path,
        "hc_7z_${System.currentTimeMillis()}_${(Math.random() * 1_000_000).toInt()}.7z",
    )
    try {
        FileOutputStream(tmp).use { out ->
            val buf = ByteArray(256 * 1024)
            for ((f, _) in vols) {
                // 分卷合并可能要拷几 GB：每一块都让取消令牌有机会生效
                FileInputStream(f).use { input ->
                    while (true) {
                        ctx.checkCancelled()
                        val n = input.read(buf)
                        if (n <= 0) break
                        out.write(buf, 0, n)
                    }
                }
            }
        }
        return tmp
    } catch (e: Exception) {
        runCatching { tmp.delete() }
        throw ArchiveException.BadArchive("分卷合并失败：${humanMessage(e)}", e)
    }
}

// ---------------------------------------------------------------- rar（junrar，尽力解）

private fun extractRar(archive: File, ctx: ExtractCtx, password: String?) {
    val main = rarFirstVolume(archive)
    val ra = try {
        RarArchive(main)
    } catch (e: RarException) {
        throw mapRarError(e, password)
    }
    ra.use { a ->
        if (!password.isNullOrEmpty()) runCatching { a.setPassword(password) }
        val protected = runCatching { a.isPasswordProtected }.getOrDefault(false)
        if (protected && password.isNullOrEmpty()) throw ArchiveException.NeedsPassword("rar")
        try {
            while (true) {
                val fh = a.nextFileHeader() ?: break
                val name = fh.fileNameString?.takeIf { it.isNotEmpty() }
                    ?: fh.fileNameW?.takeIf { it.isNotEmpty() }
                    ?: continue
                if (fh.isDirectory) {
                    ctx.dir(name)
                    continue
                }
                if (fh.isEncrypted && password.isNullOrEmpty()) {
                    throw ArchiveException.NeedsPassword("rar")
                }
                try {
                    ctx.writeFile(name) { out -> a.extractFile(fh, out) }
                } catch (e: RarException) {
                    throw mapRarError(e, password)
                }
            }
        } catch (e: ArchiveException) {
            throw e
        } catch (e: RarException) {
            throw mapRarError(e, password)
        }
    }
}

private fun mapRarError(e: RarException, password: String?): ArchiveException {
    if (e is CrcErrorException || e is InitDeciphererFailedException) {
        return if (password.isNullOrEmpty()) ArchiveException.NeedsPassword("rar")
        else ArchiveException.WrongPassword("rar")
    }
    val m = (e.message ?: "").lowercase()
    if (m.contains("unsupported rar 5") || m.contains("unsupportedrarv5")) {
        return ArchiveException.Unsupported("rar（5.x 加密/压缩方式）")
    }
    if (looksLikePasswordError(e) || e is com.github.junrar.exception.UnsupportedRarEncryptedException) {
        return if (password.isNullOrEmpty()) ArchiveException.NeedsPassword("rar")
        else ArchiveException.WrongPassword("rar")
    }
    return ArchiveException.BadArchive(e.message ?: "rar 读取失败", e)
}

/** 传进来的是分卷（part2.rar / .r00）时换回第一卷。 */
private fun rarFirstVolume(archive: File): File {
    val n = archive.name.lowercase()
    val part = Regex("^(.*\\.part)(\\d+)(\\.rar)$", RegexOption.IGNORE_CASE).find(archive.name)
    if (part != null && part.groupValues[2].toInt() > 1) {
        val first = File(archive.parentFile, part.groupValues[1] + "1" + part.groupValues[3])
        if (first.exists()) return first
    }
    if (n.matches(Regex(".*\\.r\\d{2}$"))) {
        val base = archive.name.substringBeforeLast('.')
        val first = File(archive.parentFile, "$base.rar")
        if (first.exists()) return first
    }
    return archive
}

// ---------------------------------------------------------------- tar 家族 / 单文件压缩流

private fun extractTarCompressed(archive: File, ctx: ExtractCtx, comp: ArchiveFormat) {
    try {
        openDecompressor(archive, comp).use { input -> extractTar(input, ctx) }
    } catch (e: ArchiveException) {
        throw e
    } catch (e: UnsatisfiedLinkError) {
        throw ArchiveException.Unsupported(comp.label)
    } catch (e: NoClassDefFoundError) {
        throw ArchiveException.Unsupported(comp.label)
    } catch (e: Exception) {
        if (e is ArchiveException) throw e
        throw ArchiveException.BadArchive("${archive.name}：${humanMessage(e)}", e)
    }
}

private fun extractSingleStream(archive: File, ctx: ExtractCtx, comp: ArchiveFormat) {
    val outName = singleFileName(archive, comp)
    try {
        openDecompressor(archive, comp).use { input -> ctx.file(outName, input) }
    } catch (e: ArchiveException) {
        throw e
    } catch (e: UnsatisfiedLinkError) {
        throw ArchiveException.Unsupported(comp.label)
    } catch (e: NoClassDefFoundError) {
        throw ArchiveException.Unsupported(comp.label)
    } catch (e: Exception) {
        if (e is ArchiveException) throw e
        throw ArchiveException.BadArchive("${archive.name}：${humanMessage(e)}", e)
    }
}

/** 单文件压缩包解出来的文件名：去掉压缩后缀，解不出名字就用原名补 .out。 */
private fun singleFileName(archive: File, comp: ArchiveFormat): String {
    val n = archive.name
    val lower = n.lowercase()
    val stripped = when (comp) {
        ArchiveFormat.GZ -> n.dropLast(if (lower.endsWith(".gzip")) 5 else 3)
        ArchiveFormat.BZ2 -> n.dropLast(if (lower.endsWith(".bzip2")) 6 else 4)
        ArchiveFormat.XZ -> n.dropLast(3)
        ArchiveFormat.ZST -> n.dropLast(if (lower.endsWith(".zstd")) 5 else 4)
        else -> n
    }.trim().ifEmpty { "解压内容" }
    if (stripped == n) return "$n.out"
    return stripped
}

private fun openDecompressor(archive: File, comp: ArchiveFormat): InputStream {
    val raw = BufferedInputStream(FileInputStream(archive), 256 * 1024)
    return when (comp) {
        ArchiveFormat.GZ -> GzipCompressorInputStream(raw, true)
        ArchiveFormat.BZ2 -> BZip2CompressorInputStream(raw, true)
        ArchiveFormat.XZ -> XZCompressorInputStream(raw, true)
        ArchiveFormat.ZST -> ZstdCompressorInputStream(raw)
        else -> raw
    }
}

private fun extractTar(input: InputStream, ctx: ExtractCtx) {
    TarArchiveInputStream(input).use { tin ->
        while (true) {
            val entry = tin.nextEntry ?: break
            val name = entry.name ?: continue
            if (entry.isDirectory) {
                ctx.dir(name)
                continue
            }
            if (entry.isSymbolicLink || entry.isLink) {
                // 不跟随链接，避免把解压目录指到别处
                ctx.skip()
                continue
            }
            if (!tin.canReadEntryData(entry)) {
                ctx.skip()
                continue
            }
            try {
                ctx.file(name, tin)
            } catch (e: ArchiveException) {
                throw e
            }
        }
    }
}

// ---------------------------------------------------------------- 杂项

private fun humanMessage(e: Throwable): String =
    e.message?.takeIf { it.isNotBlank() } ?: e.javaClass.simpleName