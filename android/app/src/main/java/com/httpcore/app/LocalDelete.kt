package com.httpcore.app

import java.io.File
import java.nio.file.Files

/** 一次本地删除的累计结果：成功文件数 + 失败项数。 */
internal class DeleteStats {
    var deleted = 0
    var failed = 0
}

/**
 * 递归删除本地文件/目录，并在每个条目完成后回调一次（上层按时间节流刷 UI）。
 *
 * 为什么不直接用 [File.deleteRecursively]：
 * - 它不报进度，几百个文件时界面只能干等；
 * - 它中途出错就停，用户不知道删了几个、还剩几个；
 * - 它没有取消点，删除大目录时只能等系统把这一棵树走完。
 *
 * 这里每个条目都检查 [CancelToken]；取消时已经删掉的不再恢复（删除本来就不可撤销），
 * 但能立刻停下来，并把「已删 N 个」如实告诉用户。符号链接只删链接本身，不跟进目标。
 */
internal fun deleteLocalTree(
    root: File,
    token: CancelToken? = null,
    stats: DeleteStats = DeleteStats(),
    onEntry: (DeleteStats) -> Unit = {},
): DeleteStats {
    token?.check()
    val symlink = runCatching { Files.isSymbolicLink(root.toPath()) }.getOrDefault(false)
    // 断掉的符号链接 exists() 会是 false，但它本身仍是一个要删的目录项。
    if (!symlink && !root.exists()) return stats
    if (symlink) {
        if (runCatching { root.delete() }.getOrDefault(false)) {
            stats.deleted++
        } else {
            stats.failed++
        }
        onEntry(stats)
        return stats
    }
    if (root.isDirectory) {
        // 目录读不出来时别假装删成功：listFiles() == null 会走到最后的 delete()，失败计数。
        val children = runCatching { root.listFiles() }.getOrNull()
        if (children != null) {
            for (child in children) {
                token?.check()
                deleteLocalTree(child, token, stats, onEntry)
            }
        }
    }
    if (runCatching { root.delete() }.getOrDefault(false)) {
        stats.deleted++
    } else {
        stats.failed++
    }
    onEntry(stats)
    return stats
}