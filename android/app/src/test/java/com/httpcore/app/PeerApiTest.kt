package com.httpcore.app

import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** v1.39 协议回归：客户端门禁头、设备互聊状态/消息解析、允许文件开关字段。 */
class PeerApiTest {
    private lateinit var server: MockWebServer
    private lateinit var api: Api

    @Before
    fun setUp() {
        server = MockWebServer()
        server.start()
        api = Api(server.url("/").toString().trimEnd('/'))
    }

    @After
    fun tearDown() {
        server.shutdown()
    }

    @Test
    fun everyRequestCarriesClientGateHeaderAndParsesPeerState() = runBlocking {
        server.enqueue(
            MockResponse().setBody(
                """{"self_id":"me","self_name":"手机","announce":true,"accept_files":false,
                    "peers":[{"id":"p1","name":"PhoneB","model":"Pixel 7","accept_files":false,
                              "online":true,"last_seen":123}]}"""
            )
        )
        val st = api.peerState()
        val req = server.takeRequest()
        assertEquals("/api/peer/state", req.path)
        assertEquals("2", req.getHeader("X-HC-Client"))
        assertEquals("me", st.selfId)
        assertTrue(st.announce)
        assertFalse(st.acceptFiles)
        assertEquals(1, st.peers.size)
        assertFalse(st.peers[0].acceptFiles)
        assertTrue(st.peers[0].online)
    }

    @Test
    fun peerPrefSendsOnlyProvidedSwitches() = runBlocking {
        server.enqueue(MockResponse().setBody("""{"self_id":"me","announce":false,"accept_files":true}"""))
        val st = api.peerPref(acceptFiles = true)
        val body = server.takeRequest().body.readUtf8()
        assertTrue(body.contains("\"accept_files\":true"))
        assertFalse("未传的开关不能覆盖服务端值: $body", body.contains("\"announce\""))
        assertTrue(st.acceptFiles)
    }

    @Test
    fun parsesPeerFileMessage() = runBlocking {
        server.enqueue(
            MockResponse().setBody(
                """{"self_id":"me","peer":"p1","max_id":9,"messages":[
                    {"id":9,"ts":100,"from":"p1","from_name":"PhoneB","to":"me","to_name":"手机",
                     "kind":"file","text":"请查收","file":{"id":3,"name":"a.txt","size":5}}]}"""
            )
        )
        val page = api.peerMessages("p1")
        assertTrue(server.takeRequest().path!!.startsWith("/api/peer/messages?peer=p1"))
        assertEquals(1, page.messages.size)
        assertEquals("file", page.messages[0].kind)
        assertEquals("a.txt", page.messages[0].file?.name)
        assertEquals(5L, page.messages[0].file?.size)
    }
}
