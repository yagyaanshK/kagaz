package app.kagaz

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings

/**
 * May Kagaz reach devices on the network it is on? Android 17 asks the person
 * first ("Nearby devices"); without it every connection to a printer, a light
 * or a camera at home fails. The page explains, then asks (lan-access.js).
 */
object KagazLan {
    private const val PERMISSION = "android.permission.ACCESS_LOCAL_NETWORK"

    fun allowed(context: Context): Boolean = Build.VERSION.SDK_INT < 37 ||
        context.checkSelfPermission(PERMISSION) == PackageManager.PERMISSION_GRANTED

    /** Android's own question, and its answer: "ok"; "no"; or "blocked" when
     *  Android does not show it any more and only its settings can change it. */
    fun ask(context: Context): String {
        if (allowed(context)) return "ok"
        KagazBle.ask { it.requestPermissions(arrayOf(PERMISSION), KagazBle.ASK_LAN) }
        if (allowed(context)) return "ok"
        val again = MainActivity.onScreen()?.shouldShowRequestPermissionRationale(PERMISSION) ?: true
        return if (again) "no" else "blocked"
    }

    /** Kagaz's page in Android's settings. */
    fun settings(context: Context) {
        context.startActivity(
            Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        )
    }
}
