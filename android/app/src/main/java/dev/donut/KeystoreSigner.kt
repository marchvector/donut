package dev.donut

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.math.BigInteger
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import uniffi.donut_ffi.DeviceSigner
import uniffi.donut_ffi.DonutException

/** The device SSH key: P-256 in the Android Keystore (StrongBox when present). Never exported. */
class KeystoreSigner private constructor(
    private val privateKey: PrivateKey,
    private val publicKey: ECPublicKey,
    val strongBox: Boolean,
) : DeviceSigner {

    override fun publicKeyOpenssh(): String {
        val blob = ByteArrayOutputStream()
        blob.sshString("ecdsa-sha2-nistp256".toByteArray())
        blob.sshString("nistp256".toByteArray())
        blob.sshString(byteArrayOf(0x04) + publicKey.w.affineX.fixed32() + publicKey.w.affineY.fixed32())
        return "ecdsa-sha2-nistp256 ${Base64.encodeToString(blob.toByteArray(), Base64.NO_WRAP)} donut-android"
    }

    override fun signDer(data: ByteArray): ByteArray = try {
        Signature.getInstance("SHA256withECDSA").run {
            initSign(privateKey)
            update(data)
            sign() // DER, which is what the core expects
        }
    } catch (e: Exception) {
        throw DonutException.Key("sign failed: ${e.message}")
    }

    companion object {
        private const val ALIAS = "dev.donut.device-key"

        fun loadOrCreate(): KeystoreSigner {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (!ks.containsAlias(ALIAS)) generate()
            val entry = ks.getEntry(ALIAS, null) as KeyStore.PrivateKeyEntry
            val strong = runCatching {
                val info = java.security.KeyFactory.getInstance(entry.privateKey.algorithm, "AndroidKeyStore")
                    .getKeySpec(entry.privateKey, android.security.keystore.KeyInfo::class.java)
                info.securityLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX
            }.getOrDefault(false)
            return KeystoreSigner(entry.privateKey, entry.certificate.publicKey as ECPublicKey, strong)
        }

        private fun generate() {
            fun spec(strongBox: Boolean) = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setDigests(KeyProperties.DIGEST_SHA256)
                .setIsStrongBoxBacked(strongBox)
                .build()
            val gen = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore")
            try {
                gen.initialize(spec(true)); gen.generateKeyPair()
            } catch (_: StrongBoxUnavailableException) {
                gen.initialize(spec(false)); gen.generateKeyPair()
            }
        }
    }
}

private fun ByteArrayOutputStream.sshString(b: ByteArray) {
    val n = b.size
    write(byteArrayOf((n ushr 24).toByte(), (n ushr 16).toByte(), (n ushr 8).toByte(), n.toByte()))
    write(b)
}

/** Unsigned big-endian, left-padded/trimmed to 32 bytes. */
private fun BigInteger.fixed32(): ByteArray {
    val raw = toByteArray().dropWhile { it == 0.toByte() }.toByteArray()
    return ByteArray(32 - raw.size) + raw
}
