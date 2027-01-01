package app.kagaz

import android.content.Context
import android.content.ContextWrapper
import android.content.pm.PackageManager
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
 * with the built app and are gitignored.
 *
 * Every entry point returns "ok:<hex>" or "err:<detail>", the shape the Rust
 * side (mobile.rs WiproSigner) parses — it never throws across the JNI edge.
 */
object KagazWipro {
    private const val IDENTITY_ASSET = "wipro/app-identity.properties"
    private const val CLIENT_ASSET = "wipro/app-identity.toml"
    private const val CERT_ASSET = "wipro/cert.b64"

    // The whitebox folds the package name into the signing key, so it must be
    // exactly the one the real Wipro app uses ("wipro.com" — the value the
    // desktop signer's emulator reports, which the server accepts). A wrong
    // name produces a signature Tuya rejects with "Invalid client".
    private const val SPOOF_PACKAGE = "wipro.com"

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

    /** Who the sign-in says it is, for the Rust side (AppIdentity). */
    @JvmStatic
    fun identity(ctx: Context): String = try {
        "ok:" + ctx.assets.open(CLIENT_ASSET).use { it.readBytes().decodeToString() }
    } catch (e: Throwable) {
        "err:" + reason(e)
    }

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
    private val pm by lazy { TuyaPackageManager(base.packageManager, certDer) }

    override fun getPackageName(): String = spoofPackage
    override fun getPackageManager(): PackageManager = pm
    override fun getApplicationContext(): Context = this
    override fun getBaseContext(): Context = this
}
