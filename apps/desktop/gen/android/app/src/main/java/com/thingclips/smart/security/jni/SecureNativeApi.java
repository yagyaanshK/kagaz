package com.thingclips.smart.security.jni;

import android.content.Context;

/**
 * The class Tuya's native library (libthing_security) binds its JNI
 * functions to. Reproduced here — Tuya does not ship it to Kagaz — so the
 * app can call the signing primitives directly, the way the Wipro app does.
 * See kagaz-core lights/wipro.rs (the Signer trait) and KagazWipro.kt.
 *
 * The native library and its asset (fixed_key.bmp) are NOT in this source;
 * they travel with the built app (gitignored jniLibs/ and assets/).
 *
 * Signatures match the decompiled Tuya SDK:
 *   doCommandNative(ctx, 0, appSecret, appId, false)  -> initialise
 *   doCommandNative(ctx, 1, signString, null,  false) -> 64-hex signature
 *   getChKey(ctx, appId)                              -> 8-hex session tag
 *   getEncryptoKey(requestId, ecode|null)             -> 16-byte body key
 *
 * ALL nine native methods the real class declares are here, even the ones
 * Kagaz never calls. The library registers every one of them in its
 * JNI_OnLoad; if a single method is missing, registration fails and the
 * whole library refuses to load ("Bad JNI version returned from
 * JNI_OnLoad"), which is what a phone showed on 2027-01-01. The desktop
 * signer escaped this because it runs the real app's own class under unidbg.
 */
public final class SecureNativeApi {
    static {
        // The algorithm library first; the security library needs it.
        try {
            System.loadLibrary("thing_security_algorithm");
        } catch (Throwable ignored) {
        }
        System.loadLibrary("thing_security");
    }

    public static native Object doCommandNative(Context context, int cmd, byte[] data, byte[] data2, boolean z);

    public static native String getChKey(Context context, byte[] appId);

    public static native byte[] getEncryptoKey(String requestId, String ecode);

    // Declared for registration only: Kagaz's sign-in does not call these,
    // but the library registers them all at load and fails if one is absent.
    public static native String computeDigest(String str, String str2);

    public static native String decryptResponseData(String str, String str2);

    public static native byte[] encryptPostData(String str, byte[] bArr);

    public static native String genKey(String str, String str2, String str3);

    public static native String getConfig(Context context, String str, String str2);

    public static native String testSign(Context context);

    private SecureNativeApi() {
    }
}
