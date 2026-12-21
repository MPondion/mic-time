package io.github.mpondion.mictime

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.KeyPermanentlyInvalidatedException
import java.io.File
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import uniffi.mic_android.SavedPc
import uniffi.mic_android.generateIdentity

/**
 * The phone's identity and its paired PCs, in the app's private storage.
 * The identity is encrypted with a key that never leaves Android Keystore.
 * The PC list holds public keys only.
 */
object Vault {
    private const val ALIAS = "mictime-identity"
    private const val GCM = "AES/GCM/NoPadding"

    fun identity(context: Context): ByteArray {
        val file = File(context.filesDir, "identity.bin")
        if (file.exists()) {
            val stored = file.readBytes()
            // Starting over loses every pairing, so only when the key or the file is truly gone. Any
            // other trouble with the Keystore may pass, and is shown instead.
            val opened = try {
                if (stored.size <= 12) null else {
                    val cipher = Cipher.getInstance(GCM)
                    cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, stored, 0, 12))
                    cipher.doFinal(stored, 12, stored.size - 12)
                }
            } catch (_: AEADBadTagException) {
                null
            } catch (_: KeyPermanentlyInvalidatedException) {
                null
            } catch (e: Exception) {
                throw IllegalStateException(
                    "Could not unlock this phone's key. Try again, or restart the phone.", e,
                )
            }
            if (opened != null && opened.size == 64) return opened
            // The Keystore key is gone (for example after a reset): start again.
            // Paired PCs will have to pair again.
            File(context.filesDir, "pcs.txt").delete()
        }
        val identity = generateIdentity()
        val cipher = Cipher.getInstance(GCM)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        replace(file, cipher.iv + cipher.doFinal(identity))
        return identity
    }

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    fun pcs(context: Context): List<SavedPc> =
        File(context.filesDir, "pcs.txt").takeIf { it.exists() }?.readLines().orEmpty()
            .mapNotNull { line ->
                val parts = line.split('\t')
                if (parts.size != 3 || parts[0].length != 64) return@mapNotNull null
                val key = runCatching {
                    ByteArray(32) { parts[0].substring(it * 2, it * 2 + 2).toInt(16).toByte() }
                }.getOrNull() ?: return@mapNotNull null
                SavedPc(key, parts[1], parts[2])
            }

    /** Forgets one PC while the engine is off. */
    fun forget(context: Context, name: String, fingerprint: String) =
        savePcs(context, pcs(context).filterNot { it.name == name && it.fingerprint == fingerprint })

    fun savePcs(context: Context, pcs: List<SavedPc>) {
        val text = pcs.joinToString("") { pc ->
            val hex = pc.key.joinToString("") { "%02x".format(it) }
            val name = pc.name.replace(Regex("[\t\r\n]"), " ")
            "$hex\t$name\t${pc.fingerprint}\n"
        }
        replace(File(context.filesDir, "pcs.txt"), text.toByteArray())
    }

    /** In one step, so a crash leaves the old file and not half of the new one. */
    private fun replace(file: File, data: ByteArray) {
        val fresh = File(file.path + ".new")
        fresh.writeBytes(data)
        check(fresh.renameTo(file)) { "Could not save ${file.name}" }
    }
}
