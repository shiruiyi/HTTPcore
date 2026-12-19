package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 更新检查的纯逻辑测试（v1.44 起真实检查 GitHub Releases，但解析仍可离线单测）：
 * 镜像前缀与版本比较必须和服务端 `src/update.rs` 的规则一致，
 * 否则同一个版本在两端会给出「有新版本 / 已是最新」两种答案。
 */
class UpdateTest {
    @Test
    fun mirrorPrefixAppliedOnceAndIdempotent() {
        assertEquals("https://github.com/a/b", UpdateApi.withMirror("", "https://github.com/a/b"))
        assertEquals(
            "https://ghproxy.example/https://github.com/a/b",
            UpdateApi.withMirror("https://ghproxy.example/", "https://github.com/a/b"),
        )
        val m = "https://ghproxy.example"
        val once = UpdateApi.withMirror(m, "https://github.com/a/b")
        assertEquals(once, UpdateApi.withMirror(m, once))
    }

    @Test
    fun versionCompareIgnoresPrefixAndPrerelease() {
        assertTrue(UpdateApi.isNewer("1.35.0", "1.36.0"))
        assertTrue(UpdateApi.isNewer("1.35.0", "v1.36.0"))
        assertFalse(UpdateApi.isNewer("1.36.0", "1.35.9"))
        assertFalse(UpdateApi.isNewer("1.36.0", "1.36"))
        assertTrue("不能按字符串比较", UpdateApi.isNewer("1.9.0", "1.10.0"))
        assertTrue(UpdateApi.isNewer("1.36.0", "1.37.0-beta.1"))
        assertFalse(UpdateApi.isNewer("1.36.0", "1.36.0"))
        assertFalse(UpdateApi.isNewer("1.36.0", ""))
    }

    @Test
    fun repoPointsToRealProjectAndUrlsAreStable() {
        assertEquals("shiruiyi/HTTPcore", UpdateApi.REPO)
        assertEquals(
            "https://api.github.com/repos/shiruiyi/HTTPcore/releases/latest",
            UpdateApi.latestApiUrl(),
        )
        assertEquals("https://github.com/shiruiyi/HTTPcore/releases", UpdateApi.releasesPageUrl())
    }

    @Test
    fun parseReleasePicksAssetsAndAppliesMirror() {
        val body = """
            {
              "tag_name": "v1.44.0",
              "html_url": "https://github.com/shiruiyi/HTTPcore/releases/tag/v1.44.0",
              "body": "新版本说明",
              "assets": [
                {"name":"HTTPcore-1.44.0.exe","browser_download_url":"https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-1.44.0.exe"},
                {"name":"HTTPcore-1.44.0.apk","browser_download_url":"https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-1.44.0.apk"},
                {"name":"README.md","browser_download_url":"https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/README.md"}
              ]
            }
        """.trimIndent()
        val r = UpdateApi.parseRelease("1.43.0", "https://ghproxy.example",
            "https://api.github.com/repos/shiruiyi/HTTPcore/releases/latest", body)
        assertTrue(r.ok)
        assertTrue(r.newer)
        assertEquals("1.44.0", r.latest)
        assertEquals(
            "https://ghproxy.example/https://github.com/shiruiyi/HTTPcore/releases/download/v1.44.0/HTTPcore-1.44.0.exe",
            r.exeUrl,
        )
        assertTrue(r.apkUrl.endsWith("HTTPcore-1.44.0.apk"))
        assertTrue(r.note.contains("发现新版本 v1.44.0"))
        val same = UpdateApi.parseRelease("1.44.0", "", "u", body)
        assertFalse(same.newer)
        assertEquals("已是最新版本 v1.44.0", same.note)
    }

    @Test
    fun parseReleaseRejectsBadJsonAndMissingTag() {
        val bad = UpdateApi.parseRelease("1.43.0", "", "u", "not-json")
        assertFalse(bad.ok)
        val empty = UpdateApi.parseRelease("1.43.0", "", "u", "{}")
        assertFalse(empty.ok)
    }

    @Test
    fun parseAtomReleaseFallsBackWhenApiLimited() {
        val feed = """
            <?xml version="1.0" encoding="UTF-8"?>
            <feed xmlns="http://www.w3.org/2005/Atom">
              <entry>
                <title>v1.45.0</title>
                <link type="text/html" rel="alternate" href="https://github.com/shiruiyi/HTTPcore/releases/tag/v1.45.0"/>
              </entry>
            </feed>
        """.trimIndent()
        val r = UpdateApi.parseAtomRelease("1.44.0", "https://ghproxy.example",
            "https://api.github.com/x", feed)!!
        assertEquals("1.45.0", r.latest)
        assertTrue(r.newer)
        assertEquals(
            "https://ghproxy.example/https://github.com/shiruiyi/HTTPcore/releases/tag/v1.45.0",
            r.releaseUrl,
        )
        assertTrue(r.apkUrl.endsWith("/releases/download/v1.45.0/HTTPcore-1.45.0.apk"))
        assertEquals(null, UpdateApi.parseAtomRelease("1.44.0", "", "u", "<feed></feed>"))
    }

    @Test
    fun autoCheckIsDueOnceADay() {
        val now = 1_000_000_000_000L
        assertFalse(UpdateApi.autoDue(false, 0L, now))
        assertTrue(UpdateApi.autoDue(true, 0L, now))
        assertFalse(UpdateApi.autoDue(true, now - 1000L, now))
        assertTrue(UpdateApi.autoDue(true, now - UpdateApi.AUTO_INTERVAL_MS, now))
    }

    @Test
    fun termsSectionsSplitAndKeepTrustWarning() {
        // 单测没有真实 Context，只验证纯文本解析：assets 读取由 App 启动时保证。
        val sample = "标题\n版本 1\n\n【请确保服务端为您信任的环境】\n正文一\n\n【开源许可】\n正文二"
        val (title, version) = Terms.heading(sample)
        assertEquals("标题", title)
        assertEquals("版本 1", version)
        val secs = Terms.sections(sample)
        assertEquals(2, secs.size)
        assertEquals("请确保服务端为您信任的环境", secs[0].first)
        assertEquals(listOf("正文一"), secs[0].second)
        assertEquals("开源许可", secs[1].first)
        // 条款版本号必须和服务端一致（src/terms.rs 的 VERSION）
        assertEquals(1, Terms.VERSION)
    }
}