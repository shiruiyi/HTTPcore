package com.httpcore.app

import java.security.KeyStore
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSession
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/** 字节数组的小写 hex SHA-256。 */
fun ByteArray.sha256Hex(): String {
    val md = MessageDigest.getInstance("SHA-256")
    return md.digest(this).joinToString("") { "%02x".format(it) }
}

/** 证书 DER 的 SHA-256 指纹（小写 hex）。 */
fun certFingerprint(cert: X509Certificate): String = cert.encoded.sha256Hex()

/**
 * 服务器证书校验：**指纹固定为主，公共 CA 链为「自动续期」兜底**。
 *
 * 1. 指纹等于配对时固定的值 → 放行（比 CA 校验更强，不依赖任何 CA）。
 * 2. 指纹变了（Let's Encrypt 90 天续期会换证书）→ 只有同时满足下面两条才放行，
 *    并标记 [caValidated]，由上层用已认证的 `/api/info` 确认是同一台服务端后再
 *    更新指纹：
 *      - 证书链能通过系统根证书校验（自己拼的证书、中间人自签证书一律失败）；
 *      - 证书 SAN 里包含配对时记录的服务端域名（别的域名的合法证书也混不进来）。
 * 3. 两条都不满足 → 直接让 TLS 握手失败。
 *
 * `expected == null` 只用于配对前的探测：此时不信任但记录观察到的指纹，真正信任
 * 发生在配对证明（HMAC(配对码, server_id|指纹)）校验通过之后。
 */
class TlsPinTrust(
    expectedFp: String?,
    expectedDomain: String? = null,
) : X509TrustManager {
    @Volatile
    var expected: String? = expectedFp?.trim()?.takeIf { it.isNotEmpty() }

    /** 配对时服务端声明的域名（DDNS），用于续期时校验新证书的 SAN。 */
    @Volatile
    var domain: String? = expectedDomain?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }

    @Volatile
    var observed: String? = null
        private set

    /** 这次放行是因为「公共 CA + 域名匹配」，而不是指纹匹配（续期场景）。 */
    @Volatile
    var caValidated: Boolean = false
        private set

    private val system: X509TrustManager = defaultTrustManager()

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        // 客户端证书认证未启用
    }

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val leaf = chain?.firstOrNull() ?: throw CertificateException("服务器没有提供 TLS 证书")
        try {
            leaf.checkValidity()
        } catch (e: CertificateException) {
            throw CertificateException("服务器证书已过期或尚未生效", e)
        }
        val fp = certFingerprint(leaf)
        observed = fp
        val want = expected
        if (want == null || fp.equals(want, ignoreCase = true)) {
            caValidated = false
            return
        }
        // 指纹变了：只接受「公共 CA 签发 + SAN 命中已记录域名」的续期证书。
        if (acceptRenewed(chain, leaf)) {
            caValidated = true
            return
        }
        // 最常见的原因其实是「服务端换过证书」：自签 ↔ 自动 Let's Encrypt、导入新证书、
        // 或自动证书过期回退自签。证书变了就必须重新配对一次（配对码证明会重新绑定指纹）；
        // 没换过证书才考虑中间人。两种都说清楚，别让用户以为「换了条线路就认证不过」。
        throw CertificateException(
            "服务器证书已更换（例如从自签切到自动 Let's Encrypt，或证书过期回退）：" +
                "请重新配对一次。如果确认没换过证书，则连接可能被中间人劫持" +
                "（期望 $want，实际 $fp）"
        )
    }

    private fun acceptRenewed(chain: Array<out X509Certificate>, leaf: X509Certificate): Boolean {
        val dom = domain ?: return false
        return try {
            system.checkServerTrusted(chain, "TLS")
            sanMatches(leaf, dom)
        } catch (_: Exception) {
            false
        }
    }

    /** 只比 DNS 类型 SAN；允许 `*.example.com` 匹配一级子域。 */
    private fun sanMatches(cert: X509Certificate, dom: String): Boolean {
        val sans = cert.subjectAlternativeNames ?: return false
        for (entry in sans) {
            val type = (entry.getOrNull(0) as? Int) ?: continue
            val value = (entry.getOrNull(1) as? String)?.trim()?.lowercase() ?: continue
            if (type != 2) continue
            if (value == dom) return true
            if (value.startsWith("*.")) {
                val suffix = value.substring(1) // ".example.com"
                val rest = dom.removeSuffix(suffix)
                if (dom.endsWith(suffix) && rest.isNotEmpty() && !rest.contains('.')) return true
            }
        }
        return false
    }

    override fun getAcceptedIssuers(): Array<X509Certificate> = system.acceptedIssuers

    /** OkHttp 的 HostnameVerifier 也走同一套校验；局域网 IP 会变，主机名不参与信任判断。 */
    fun verify(session: SSLSession?): Boolean {
        return try {
            @Suppress("UNCHECKED_CAST")
            val chain = (session?.peerCertificates as? Array<X509Certificate>) ?: emptyArray()
            checkServerTrusted(chain, session?.protocol ?: "TLS")
            true
        } catch (_: Exception) {
            false
        }
    }

    fun sslContext(): SSLContext = SSLContext.getInstance("TLS").apply {
        init(null, arrayOf(this@TlsPinTrust), null)
    }

    companion object {
        private fun defaultTrustManager(): X509TrustManager {
            val tmf = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
            tmf.init(null as KeyStore?)
            return tmf.trustManagers.filterIsInstance<X509TrustManager>().first()
        }
    }
}

object HcTls {
    /**
     * 与 Rust 端 `fp_proof()` 完全一致：
     * HMAC-SHA256(key = 6 位配对码或 32 位远程密钥, msg = server_id + "|" + 证书指纹)。
     * 中间人不知道密钥，无法用自己的证书生成这个证明。
     */
    fun pairProof(serverId: String, fingerprint: String, code: String): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(code.toByteArray(Charsets.UTF_8), "HmacSHA256"))
        val msg = "$serverId|$fingerprint".toByteArray(Charsets.UTF_8)
        return mac.doFinal(msg).joinToString("") { "%02x".format(it) }
    }

    fun verifyPairProof(serverId: String, fingerprint: String, code: String, proof: String?): Boolean {
        if (serverId.isBlank() || fingerprint.isBlank() || proof.isNullOrBlank()) return false
        val got = pairProof(serverId, fingerprint, code)
        return MessageDigest.isEqual(
            got.toByteArray(Charsets.UTF_8),
            proof.trim().lowercase().toByteArray(Charsets.UTF_8),
        )
    }
}