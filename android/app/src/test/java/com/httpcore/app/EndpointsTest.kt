package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 连接方式：局域网优先、远程兜底的候选顺序与地址规范化。 */
class EndpointsTest {

    @Test
    fun builds_bracketed_url_for_ipv6_and_plain_for_ipv4() {
        assertEquals("https://192.168.1.2:48620", baseOf("192.168.1.2", 48620))
        assertEquals("https://[2408:8000::1]:48620", baseOf("2408:8000::1", 48620))
        assertEquals("https://[2408:8000::1]:6000", baseOf("[2408:8000::1]", 6000))
    }

    @Test
    fun parses_hosts_ports_and_ipv6() {
        assertEquals("home.example.com" to 48620, hostPortOf("home.example.com"))
        assertEquals("home.example.com" to 6000, hostPortOf("home.example.com:6000"))
        assertEquals("2408::1" to 48620, hostPortOf("2408::1"))
        assertEquals("2408::1" to 6000, hostPortOf("[2408::1]:6000"))
        assertEquals("2408::1" to 6000, hostPortOf("https://[2408::1]:6000/"))
        assertNull(hostPortOf(""))
        assertNull(hostPortOf("host:notaport"))
    }

    @Test
    fun pair_target_accepts_full_server_address_without_port_field() {
        // 手动配对/异地连接只填一个完整地址：电脑「穿透」页显示什么就粘什么。
        assertEquals("home.example.com" to 48620, pairTargetOf("home.example.com"))
        assertEquals("192.168.2.61" to 48620, pairTargetOf("192.168.2.61"))
        assertEquals("home.example.com" to 48620, pairTargetOf(" https://home.example.com:48620/ "))
        assertEquals("frp.example.com" to 443, pairTargetOf("https://frp.example.com"))
        assertEquals("2408::1" to 48620, pairTargetOf("https://[2408::1]:48620"))
        assertEquals("2408::1" to 48620, pairTargetOf("2408::1"))
        assertNull(pairTargetOf(""))
        assertNull(pairTargetOf("host:notaport"))
    }

    @Test
    fun normalizes_manual_addresses_to_https() {
        assertEquals("https://home.example.com:48620", normalizeEndpointUrl("home.example.com"))
        assertEquals("https://home.example.com:6000", normalizeEndpointUrl("home.example.com:6000"))
        assertEquals("https://home.example.com:6000", normalizeEndpointUrl("http://home.example.com:6000"))
        // 服务端下发的 frp 域名 / 反代入口通常不带端口（443），不能擅自补 48620
        assertEquals("https://home.example.com", normalizeEndpointUrl("https://home.example.com"))
        assertEquals("https://[2408::1]", normalizeEndpointUrl("https://[2408::1]"))
        assertEquals("https://[2408::1]:48620", normalizeEndpointUrl("[2408::1]"))
        assertNull(normalizeEndpointUrl("   "))
    }

    @Test
    fun lan_is_always_first_then_stable_ddns_frp_manual() {
        val lan = listOf(RemoteEndpoint("lan", "局域网", "https://192.168.1.2:48620"))
        val learned = listOf(
            RemoteEndpoint("frp", "frp", "https://frp.example.com:6000"),
            RemoteEndpoint("ddns", "IPv6 DDNS", "https://home.duckdns.org:48620"),
            RemoteEndpoint("ipv6", "IPv6 直连", "https://[2408::1]:48620"),
            RemoteEndpoint("ipv4", "IPv4 直连", "https://1.2.3.4:48620"),
        )
        val manual = listOf(RemoteEndpoint("manual", "手动地址", "https://manual.example.com:48620"))
        val ordered = orderEndpoints(lan, null, learned, manual)
        // 直连 IP（ipv4/ipv6）会随网络变化，自动线路不再尝试。
        assertEquals(listOf("lan", "ddns", "frp", "manual"), ordered.map { it.kind })
    }

    @Test
    fun ipv6_literals_never_enter_auto_candidates() {
        assertTrue(isIpv6Endpoint("https://[2408:8000::1]:48620"))
        assertTrue(isIpv6Endpoint("https://2408:8000::1"))
        assertFalse(isIpv6Endpoint("https://home.duckdns.org:48620"))
        assertFalse(isIpv6Endpoint("https://1.2.3.4:48620"))

        val ordered = orderEndpoints(
            lan = emptyList(),
            lastActive = RemoteEndpoint("manual", "手动地址", "https://[2408::1]:48620"),
            learned = listOf(RemoteEndpoint("ddns", "DDNS", "https://[2408::1]:48620")),
            manual = listOf(RemoteEndpoint("manual", "手动地址", "https://[2408::1]:48620")),
        )
        assertEquals(emptyList<RemoteEndpoint>(), ordered)
    }

    @Test
    fun learned_ddns_comes_before_frp_and_last_active_is_only_a_fallback() {
        // 用户要求自动线路固定「局域网 → DDNS → frp」：上次连的是 frp 也不能插队。
        val learned = listOf(
            RemoteEndpoint("frp", "frp", "https://frp.example.com:6000"),
            RemoteEndpoint("ddns", "DDNS 域名", "https://home.duckdns.org:48620"),
        )
        val lastUsedFrp = RemoteEndpoint("frp", "frp", "https://frp-old.example.com:6000")
        val ordered = orderEndpoints(listOf(), lastUsedFrp, learned, emptyList())
        assertEquals(listOf("ddns", "frp", "frp"), ordered.map { it.kind })
        assertEquals("https://frp-old.example.com:6000", ordered.last().url)
        assertEquals("https://home.duckdns.org:48620", ordered.first().url)
    }

    @Test
    fun deduplicates_urls_and_keeps_lan_first() {
        val lan = listOf(RemoteEndpoint("lan", "局域网", "https://192.168.1.2:48620"))
        val learned = listOf(
            RemoteEndpoint("ddns", "DDNS", "https://192.168.1.2:48620"),
            RemoteEndpoint("ddns", "DDNS", "https://home.example.com:48620"),
            RemoteEndpoint("ddns", "DDNS", "https://home.example.com:48620"),
        )
        val last = RemoteEndpoint("ddns", "DDNS", "https://home.example.com:48620")
        val ordered = orderEndpoints(lan, last, learned, emptyList())
        assertEquals(2, ordered.size)
        assertEquals("lan", ordered[0].kind)
        assertEquals("https://home.example.com:48620", ordered[1].url)
    }

    @Test
    fun recognizes_lan_only_hosts() {
        assertEquals(true, isLanHost("192.168.1.2"))
        assertEquals(true, isLanHost("10.0.0.5"))
        assertEquals(true, isLanHost("172.20.1.1"))
        assertEquals(true, isLanHost("fe80::1"))
        assertEquals(true, isLanHost("fd00::1"))
        assertEquals(true, isLanHost("127.0.0.1"))
        assertEquals(false, isLanHost("1.2.3.4"))
        assertEquals(false, isLanHost("home.example.com"))
        assertEquals(false, isLanHost("fd.example.com"))
    }

    @Test
    fun saved_endpoints_roundtrip_through_json() {
        val saved = SavedEndpoints(
            serverId = "sid",
            learned = listOf(RemoteEndpoint("ipv6", "IPv6 直连", "https://[2408::1]:48620")),
            manual = listOf(RemoteEndpoint("manual", "手动地址", "https://home.example.com:6000")),
        )
        val back = decodeSavedEndpoints(encodeSavedEndpoints(saved))
        assertEquals(saved, back)
        assertEquals(SavedEndpoints(), decodeSavedEndpoints("not json"))
    }
}