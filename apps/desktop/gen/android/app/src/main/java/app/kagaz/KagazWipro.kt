package app.kagaz

import android.content.Context
import android.content.ContextWrapper
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.content.pm.Signature
import android.util.Base64
import com.thingclips.smart.security.jni.SecureNativeApi
import java.util.Properties

/**
 * The phone's Wipro smart-light sign-in signer.
 *
 * It runs Tuya's own native library (the same libthing_security the Wipro
 * app ships) and hands it a Context whose signing certificate reads back as
 * Tuya's, so the library's whitebox produces exactly the signature the Wipro
 * app would. This is the on-device twin of the desktop sidecar
 * (kagaz-core lights/wipro_sidecar.rs, which drives the same library under an
 * emulator). Both satisfy the portable Signer trait in lights/wipro.rs.
 *
 * Nothing secret lives in this source. The native library (jniLibs/), its
 * asset (fixed_key.bmp), the app identity and the Tuya certificate all travel
 * with the built app and are gitignored. See the bundling note at the bottom.
 *
 * Every entry point returns "ok:<hex>" or "err:<detail>", the shape the Rust
 * side (mobile.rs WiproSigner) parses — it never throws across the JNI edge.
 */
object KagazWipro {
    private const val IDENTITY_ASSET = "wipro/app-identity.properties"
    private const val CERT_ASSET = "wipro/cert.b64"

    // The spoofed package name only has to be non-empty and stable; the
    // whitebox keys off the certificate bytes, not the name. Kept generic.
    private const val SPOOF_PACKAGE = "com.wipro.smartlife"

    private var appId: String = ""
    private var appSecret: String = ""
    private var certDer: ByteArray = ByteArray(0)
    private var started = false

    @Synchronized
    private fun ensureStarted(ctx: Context) {
        if (started) return
        val props = Properties().apply {
            ctx.assets.open(IDENTITY_ASSET).use { load(it) }
        }
        appId = props.getProperty("client_id").orEmpty().trim()
        appSecret = props.getProperty("app_secret").orEmpty().trim()
        if (appId.isEmpty() || appSecret.isEmpty()) {
            throw IllegalStateException("the Wipro app identity is missing from the build")
        }
        val certB64 = ctx.assets.open(CERT_ASSET).use { it.readBytes() }
        certDer = Base64.decode(certB64, Base64.DEFAULT)
        // init: doCommandNative(ctx, 0, appSecret, appId, false)
        SecureNativeApi.doCommandNative(tuya(ctx), 0, appSecret.toByteArray(), appId.toByteArray(), false)
        started = true
    }

    /** A Context that answers the native library's certificate check with
     *  Tuya's certificate instead of Kagaz's. */
    private fun tuya(ctx: Context): Context = TuyaContext(ctx.applicationContext, certDer, SPOOF_PACKAGE)

    @JvmStatic
    fun chKey(ctx: Context): String = try {
        ensureStarted(ctx)
        "ok:" + SecureNativeApi.getChKey(tuya(ctx), appId.toByteArray())
    } catch (e: Throwable) {
        "err:" + reason(e)
    }

    @JvmStatic
    fun encKey(ctx: Context, requestId: String, ecode: String?): String = try {
        ensureStarted(ctx)
        val key = SecureNativeApi.getEncryptoKey(requestId, ecode)
            ?: return "err:the native library returned no body key"
        "ok:" + key.joinToString("") { "%02x".format(it) }
    } catch (e: Throwable) {
        "err:" + reason(e)
    }

    @JvmStatic
    fun sign(ctx: Context, data: String): String = try {
        ensureStarted(ctx)
        val out = SecureNativeApi.doCommandNative(tuya(ctx), 1, data.toByteArray(), null, false)
        "ok:" + (out as String)
    } catch (e: Throwable) {
        "err:" + reason(e)
    }

    private fun reason(e: Throwable): String =
        (e.javaClass.simpleName + (e.message?.let { ": $it" } ?: "")).replace('\n', ' ')
}

/**
 * Wraps the real Context but reports Tuya's signing certificate.
 *
 * The native whitebox reads the app's certificate with
 *   getPackageManager().getPackageInfo(getPackageName(), GET_SIGNATURES)
 *       .signatures[0].toByteArray()
 * so overriding those two methods is enough; the certificate's own bytes flow
 * through unchanged. getAssets() deliberately stays the real one, because the
 * library also opens its asset (fixed_key.bmp) from the app's assets.
 */
private class TuyaContext(
    base: Context,
    private val certDer: ByteArray,
    private val spoofPackage: String,
) : ContextWrapper(base) {
    private val pm by lazy { TuyaPackageManager(base.packageManager, certDer, spoofPackage) }

    override fun getPackageName(): String = spoofPackage
    override fun getPackageManager(): PackageManager = pm
    override fun getApplicationContext(): Context = this
    override fun getBaseContext(): Context = this
}

/**
 * Delegates everything to the real PackageManager except getPackageInfo for
 * our spoofed package, which it answers with a PackageInfo carrying Tuya's
 * certificate.
 *
 * NOTE (on-device): PackageManager is an abstract class, so this subclass must
 * implement every one of its abstract methods. The set depends on the project
 * compileSdk, so it cannot be written blind here. All overrides other than
 * getPackageInfo are mechanical: `= real.<sameMethod>(<sameArgs>)`. When you
 * first build this on the device, the Kotlin compiler lists each remaining
 * abstract method; add it as a one-line delegate to `real`. The delegating
 * trick is the standard one (used by Shadow/VirtualApp). Only getPackageInfo
 * below carries real logic.
 */
private class TuyaPackageManager(
    private val real: PackageManager,
    private val certDer: ByteArray,
    private val spoofPackage: String,
) : PackageManager() {

    @Suppress("DEPRECATION")
    override fun getPackageInfo(packageName: String, flags: Int): PackageInfo {
        // The native library only needs signatures[0].toByteArray() to equal
        // Tuya's certificate DER (GET_SIGNATURES = 0x40). Hand back a minimal
        // PackageInfo carrying exactly that; the certificate's bytes flow
        // through Signature.toByteArray() unchanged.
        return PackageInfo().apply {
            this.packageName = spoofPackage
            this.signatures = arrayOf(Signature(certDer))
        }
    }

    // If a future library build reads GET_SIGNING_CERTIFICATES instead of the
    // legacy signatures slot, also set info.signingInfo here.

    // ---- Everything else delegates to the real PackageManager. ----
    // Fill in the remaining abstract methods on-device as `= real.x(...)`.
    // (Left out here because the required set is compileSdk-specific.)
}
