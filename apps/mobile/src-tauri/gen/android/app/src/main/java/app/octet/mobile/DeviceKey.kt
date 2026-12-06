package app.octet.mobile

// The device's Connect key, sealed with an AES key that is made in Android's
// key store and never leaves it (AES-GCM, 256 bits, not exportable). Only the
// sealed bytes are written to the app's folder (`connect/device.sealed`, by the
// Rust side, `src/phone.rs`). Shared by the plugin (the app seals and opens it
// through `OctetPlugin`) and by `ConnectService` (the quiet line opens it for
// its session), so both do it the one same way. The opened key is handed on
// in memory only, never written anywhere.

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

object DeviceKey {
  private const val STORE = "AndroidKeyStore"
  private const val ALIAS = "octet-device-key"
  private const val IV = 12
  private const val TAG_BITS = 128
  // Bound into every seal: a sealed text made for something else does not open.
  private val BOUND = "octet connect device key".toByteArray()

  /** Said when it cannot be done; its message is a sentence for a person. */
  class Refused(message: String) : Exception(message)

  private fun store(): KeyStore = KeyStore.getInstance(STORE).apply { load(null) }

  private fun existingKey(): SecretKey? =
    (store().getEntry(ALIAS, null) as? KeyStore.SecretKeyEntry)?.secretKey

  private fun key(): SecretKey {
    existingKey()?.let { return it }
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
    generator.init(
      KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build()
    )
    return generator.generateKey()
  }

  fun seal(plain: ByteArray): ByteArray {
    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    // The key store picks the nonce itself.
    cipher.init(Cipher.ENCRYPT_MODE, key())
    cipher.updateAAD(BOUND)
    return cipher.iv + cipher.doFinal(plain)
  }

  fun open(sealed: ByteArray): ByteArray {
    val key = existingKey() ?: throw Refused("The phone's key store no longer has Octet's key.")
    if (sealed.size <= IV) throw Refused("That is not something Octet sealed.")
    val cipher = Cipher.getInstance("AES/GCM/NoPadding")
    cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, sealed.copyOfRange(0, IV)))
    cipher.updateAAD(BOUND)
    return cipher.doFinal(sealed.copyOfRange(IV, sealed.size))
  }

  /** The key kept under `dir` (the app's data folder), opened, as its text; null when none is kept. */
  fun openKept(dir: File): String? {
    val file = File(File(dir, "connect"), "device.sealed")
    if (!file.isFile) return null
    return String(open(file.readBytes()), Charsets.UTF_8)
  }
}
