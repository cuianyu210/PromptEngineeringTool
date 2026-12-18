package com.promptforge.app.platform

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import java.security.KeyStoreException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The key is never exported, logged, backed up, or sent through the Tauri bridge. */
internal class KeystoreCipher(private val alias: String = KEY_ALIAS) {
    fun protect(plain: ByteArray): ByteArray {
        require(plain.size <= MAX_PLAINTEXT_BYTES) { "Input too large" }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        // Android Keystore supplies a fresh random IV; callers cannot choose/reuse it.
        cipher.init(Cipher.ENCRYPT_MODE, loadKey(create = true))
        cipher.updateAAD(AAD)
        val encrypted = cipher.doFinal(plain)
        check(cipher.iv.size == IV_BYTES)
        return cipher.iv + encrypted
    }

    fun unprotect(payload: ByteArray): ByteArray {
        require(payload.size in OVERHEAD..MAX_PLAINTEXT_BYTES + OVERHEAD) { "Invalid length" }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        // A missing/invalid key is a hard error. Never generate a replacement on read.
        cipher.init(Cipher.DECRYPT_MODE, loadKey(create = false),
            GCMParameterSpec(TAG_BITS, payload, 0, IV_BYTES))
        cipher.updateAAD(AAD)
        return cipher.doFinal(payload, IV_BYTES, payload.size - IV_BYTES)
    }

    private fun loadKey(create: Boolean): SecretKey = synchronized(KEY_LOCK) {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (store.containsAlias(alias)) {
            return@synchronized store.getKey(alias, null) as? SecretKey
                ?: throw KeyStoreException("Unexpected key type")
        }
        if (!create) throw KeyStoreException("Credential key unavailable")
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(KeyGenParameterSpec.Builder(alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setRandomizedEncryptionRequired(true)
            .setUserAuthenticationRequired(false)
            .build())
        generator.generateKey()
    }

    companion object {
        const val MAX_PLAINTEXT_BYTES = 1024 * 1024
        const val IV_BYTES = 12
        const val TAG_BITS = 128
        const val OVERHEAD = IV_BYTES + TAG_BITS / 8
        const val KEY_ALIAS = "com.promptforge.app.credentials.v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private val KEY_LOCK = Any()
        // Authenticates both application identity and the Rust envelope's format/domain.
        private val AAD = "com.promptforge.app/forge-platform/PFGS\u0001\u0002"
            .toByteArray(Charsets.UTF_8)
    }
}
