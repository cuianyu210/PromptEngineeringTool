package com.promptforge.app.platform

import android.app.Activity
import android.util.Base64
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class CryptoArgs { var data: String = "" }

@TauriPlugin
class ForgePlatformPlugin(activity: Activity) : Plugin(activity) {
    private val crypto = KeystoreCipher()

    @Command
    fun protect(invoke: Invoke) = run(invoke, encrypt = true)

    @Command
    fun unprotect(invoke: Invoke) = run(invoke, encrypt = false)

    private fun run(invoke: Invoke, encrypt: Boolean) {
        var input: ByteArray? = null
        var output: ByteArray? = null
        try {
            val args = invoke.parseArgs(CryptoArgs::class.java)
            val maxInput = KeystoreCipher.MAX_PLAINTEXT_BYTES +
                if (encrypt) 0 else KeystoreCipher.OVERHEAD
            input = decodeBounded(args.data, maxInput)
            args.data = ""
            output = if (encrypt) crypto.protect(input) else crypto.unprotect(input)
            val result = JSObject()
            result.put("data", Base64.encodeToString(output, Base64.NO_WRAP))
            invoke.resolve(result)
        } catch (_: Exception) {
            // Exception messages and arguments can contain secrets. Return a fixed error.
            invoke.reject("Android 凭据操作失败：密文无效或 Keystore 密钥不可用")
        } finally {
            input?.fill(0)
            output?.fill(0)
        }
    }

    private fun decodeBounded(encoded: String, maxBytes: Int): ByteArray {
        require(encoded.length <= ((maxBytes + 2) / 3) * 4)
        val decoded = Base64.decode(encoded, Base64.NO_WRAP)
        if (decoded.size > maxBytes ||
            Base64.encodeToString(decoded, Base64.NO_WRAP) != encoded) {
            decoded.fill(0)
            throw IllegalArgumentException("Invalid payload")
        }
        return decoded
    }
}
