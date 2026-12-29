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

    private SecureNativeApi() {
    }
}
