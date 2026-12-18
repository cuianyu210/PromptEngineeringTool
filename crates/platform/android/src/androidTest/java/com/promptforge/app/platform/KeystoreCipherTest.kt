package com.promptforge.app.platform

import android.security.keystore.KeyInfo
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.security.KeyStore
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.crypto.SecretKeyFactory
import javax.crypto.SecretKey
import org.junit.After
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

/** Instrumented tests use unique aliases, never the application's credential key. */
@RunWith(AndroidJUnit4::class)
class KeystoreCipherTest {
    private val aliases = mutableListOf<String>()
    private fun alias(): String = "com.promptforge.app.platform.test.${UUID.randomUUID()}"
        .also { aliases.add(it) }
    private fun store(): KeyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    @After
    fun clean() { val store = store(); aliases.forEach { store.deleteEntry(it) } }

    @Test
    fun binaryUnicodeEmptyAndBoundaryRoundtrip() {
        val crypto = KeystoreCipher(alias())
        listOf(byteArrayOf(), byteArrayOf(0, -1, -128, 0), "凭据🔒\u0000\n".toByteArray(),
            ByteArray(KeystoreCipher.MAX_PLAINTEXT_BYTES) { 0xA5.toByte() }).forEach {
            assertArrayEquals(it, crypto.unprotect(crypto.protect(it)))
        }
        assertFails { crypto.protect(ByteArray(KeystoreCipher.MAX_PLAINTEXT_BYTES + 1)) }
    }

    @Test
    fun randomizedIvAndNonExportableAes256Key() {
        val alias = alias()
        val crypto = KeystoreCipher(alias)
        val plain = "never store this as plaintext".toByteArray()
        val first = crypto.protect(plain)
        val second = crypto.protect(plain)
        assertFalse(first.copyOfRange(0, 12).contentEquals(second.copyOfRange(0, 12)))
        val key = store().getKey(alias, null) as SecretKey
        assertNull(key.encoded)
        val info = SecretKeyFactory.getInstance("AES", "AndroidKeyStore")
            .getKeySpec(key, KeyInfo::class.java) as KeyInfo
        assertEquals(256, info.keySize)
        assertArrayEquals(arrayOf("GCM"), info.blockModes)
        assertArrayEquals(arrayOf("NoPadding"), info.encryptionPaddings)
        // StrongBox/TEE backing varies by device and is intentionally not assumed.
    }

    @Test
    fun everyIvCiphertextAndTagByteIsAuthenticated() {
        val crypto = KeystoreCipher(alias())
        val payload = crypto.protect("integrity".toByteArray())
        payload.indices.forEach { i ->
            val bad = payload.clone()
            bad[i] = (bad[i].toInt() xor 1).toByte()
            assertFails { crypto.unprotect(bad) }
        }
        (0 until payload.size).forEach { n -> assertFails { crypto.unprotect(payload.copyOf(n)) } }
        assertFails { crypto.unprotect(payload + byteArrayOf(0)) }
    }

    @Test
    fun wrongKeyAndLostKeyFailClosedWithoutRecreation() {
        val alias = alias()
        val crypto = KeystoreCipher(alias)
        val payload = crypto.protect("saved secret".toByteArray())
        val wrong = KeystoreCipher(alias())
        wrong.protect(byteArrayOf(1))
        assertFails { wrong.unprotect(payload) }
        store().deleteEntry(alias)
        assertFails { crypto.unprotect(payload) }
        assertFalse(store().containsAlias(alias))
    }

    @Test
    fun survivesNewInstanceAndConcurrentFirstUse() {
        val alias = alias()
        val executor = Executors.newFixedThreadPool(4)
        try {
            val results = (0..7).map { n -> executor.submit<ByteArray> {
                KeystoreCipher(alias).protect(byteArrayOf(n.toByte()))
            } }.map { it.get(30, TimeUnit.SECONDS) }
            results.forEachIndexed { n, payload ->
                assertArrayEquals(byteArrayOf(n.toByte()), KeystoreCipher(alias).unprotect(payload))
            }
        } finally { executor.shutdownNow() }
    }

    private fun assertFails(block: () -> Unit) {
        try { block() } catch (_: Exception) { return }
        fail("Invalid input was accepted")
    }
}
