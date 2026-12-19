package com.httpcore.app

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * 本机凭据落盘加密（v1.39 安全审计）。
 *
 * 配对令牌、客户端签名密钥、远程访问密钥、证书指纹都属于「拿到就能冒充/连接」的凭据；
 * 以前它们明文躺在 SharedPreferences（备份/root/同应用数据目录都能直接看到）和
 * `bg_config.json` 里。现在统一用 Android Keystore 里的 AES-256-GCM 密钥加密：
 * - 密钥由系统 Keystore 托管，应用只能调用加解密，导不出明文；
 * - 每次加密随机 IV，密文格式 `hcenc2:<base64(iv|cipher)>`；
 * - 老版本明文读到后照常返回（兼容升级），下一次写入会自动变成密文；
 * - Keystore 不可用（极少数定制系统/模拟器）时退回明文并写日志，不能让用户直接打不开 App。
 */
object SecureBox {
    private const val ALIAS = "httpcore_store_aes_v1"
    private const val PREFIX = "hcenc2:"
    private const val IV_LEN = 12
    private const val TAG_BITS = 128

    fun isEncrypted(v: String): Boolean = v.startsWith(PREFIX)

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.secretKey?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(
                ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        return gen.generateKey()
    }

    fun encrypt(plain: String): String {
        if (plain.isEmpty()) return ""
        if (isEncrypted(plain)) return plain
        return try {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key())
            val iv = cipher.iv
            val ct = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
            val all = ByteArray(iv.size + ct.size)
            System.arraycopy(iv, 0, all, 0, iv.size)
            System.arraycopy(ct, 0, all, iv.size, ct.size)
            PREFIX + Base64.encodeToString(all, Base64.NO_WRAP)
        } catch (t: Throwable) {
            HLog.w("安全", "凭据加密失败，暂以明文保存：${t.message}")
            plain
        }
    }

    /** 解密失败（例如换机恢复备份导致 Keystore 密钥不匹配）返回空，调用方按「未配对」处理。 */
    fun decrypt(stored: String): String {
        if (stored.isEmpty()) return ""
        if (!isEncrypted(stored)) return stored
        return try {
            val all = Base64.decode(stored.removePrefix(PREFIX), Base64.NO_WRAP)
            if (all.size <= IV_LEN) return ""
            val iv = all.copyOfRange(0, IV_LEN)
            val ct = all.copyOfRange(IV_LEN, all.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, iv))
            String(cipher.doFinal(ct), Charsets.UTF_8)
        } catch (t: Throwable) {
            HLog.e("安全", "凭据解密失败（Keystore 密钥可能已失效），按未配对处理", t)
            ""
        }
    }
}
