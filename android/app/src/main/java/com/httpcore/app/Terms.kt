package com.httpcore.app

import android.content.Context

/**
 * 使用条款（v1.37）。
 *
 * 正文只有一份：仓库根目录 `docs/TERMS.md`。Gradle 在 preBuild 时复制进 assets，
 * Rust 服务端用 `include_str!` 编进 exe —— 双端显示的是同一段文字，不会各写一版。
 *
 * 条款不是形式主义：文件共享、远程桌面、公网穿透都可能把用户电脑上的内容
 * 暴露出去。首启必须同意；不同意就退出 App，不建立任何连接。
 */
object Terms {
    /** 条款版本：正文有实质变化时 +1，双端据此要求重新同意。 */
    const val VERSION = 1

    /** 读取条款全文；assets 缺失时给出明确提示而不是空白页。 */
    fun read(ctx: Context): String = runCatching {
        ctx.assets.open("TERMS.md").bufferedReader().use { it.readText() }
    }.getOrElse { e ->
        HLog.e("条款", "读取 assets/TERMS.md 失败", e)
        "使用条款文件缺失（assets/TERMS.md）。\n请重新安装完整的 App 安装包；" +
            "缺失条款时不提供任何网络功能。"
    }

    /** 总标题与版本行（前两个非空行）。 */
    fun heading(text: String): Pair<String, String> {
        val lines = text.lines().map { it.trim() }.filter { it.isNotEmpty() }
        return (lines.getOrNull(0) ?: "HTTPcore 使用条款") to (lines.getOrNull(1) ?: "")
    }

    /**
     * 按【小节】切分：返回 `(标题, 正文行)` 列表，UI 用来排小标题 + 段落。
     * 不引入 Markdown 依赖，条款正文本身就是纯文本格式。
     */
    fun sections(text: String): List<Pair<String, List<String>>> {
        val out = mutableListOf<Pair<String, MutableList<String>>>()
        for (raw in text.lines()) {
            val line = raw.trim()
            if (line.isEmpty()) continue
            if (line.startsWith("【") && line.endsWith("】")) {
                out.add(line.substring(1, line.length - 1) to mutableListOf())
                continue
            }
            if (out.isEmpty()) continue
            out.last().second.add(line)
        }
        return out.map { it.first to it.second.toList() }
    }
}