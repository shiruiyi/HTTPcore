package com.httpcore.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 安卓端必须与 Rust 端 fp_proof() 逐字节一致，否则每次配对都会被误判成中间人。 */
class TlsTest {
    private val sid = "11111111-2222-3333-4444-555555555555"
    private val fp = "7ba9220c4acbf0c23f0b361cf4dbae0c9bf147f5db7d8f4847a73ad68bcafe13"

    @Test
    fun pairProofMatchesRustHmac() {
        assertEquals(
            "1c6906dc7906fef9b0524b9d967b647cb66d610d34c12cd82b775ca3afbabff2",
            HcTls.pairProof(sid, fp, "123456"),
        )
    }

    @Test
    fun remoteKeyProofMatchesRustHmac() {
        // 远程密钥配对复用同一个 fp_proof 算法，只是 key 从 6 位码换成 32 位密钥。
        assertEquals(
            "eac71be04e4449105d29dde52ded28654858c0a6cb69d75ad1aab8a2cd36eeeb",
            HcTls.pairProof(sid, fp, "0123456789abcdef0123456789abcdef"),
        )
    }

    @Test
    fun verifyPairProofAcceptsUppercaseAndRejectsTampered() {
        val proof = "1c6906dc7906fef9b0524b9d967b647cb66d610d34c12cd82b775ca3afbabff2"
        assertTrue(HcTls.verifyPairProof(sid, fp, "123456", proof.uppercase()))
        assertFalse(HcTls.verifyPairProof(sid, fp, "654321", proof))
        assertFalse(HcTls.verifyPairProof(sid, fp.dropLast(1) + "0", "123456", proof))
        assertFalse(HcTls.verifyPairProof(sid, fp, "123456", ""))
    }

    @Test
    fun sha256HexMatchesKnownVector() {
        assertEquals(
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
            "hello".toByteArray().sha256Hex(),
        )
    }
}