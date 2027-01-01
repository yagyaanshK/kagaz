package app.kagaz

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper

/** Kagaz's Rust code (main.rs, mobile.rs) and Android, both ways, without
 *  the Tauri plugin: plugin calls need the app's window, and the doorbell
 *  rings (and signs in again) while the window is closed. */
object KagazNative {
    const val OPEN = 0
    const val ANSWER = 1
    const val DECLINE = 2
    const val HANGUP = 3

    private var app: Context? = null
    private val main = Handler(Looper.getMainLooper())

    /** Rust keeps this class (and its Java VM) to call the methods below. */
    @JvmStatic external fun hello()

    /** Called by MainActivity before the app starts, so Rust can call in
     *  from the beginning. */
    fun attach(context: Context) {
        app = context.applicationContext
        try {
            Rust.hashCode() // loads the library, as the activity would next
            hello()
        } catch (e: Throwable) {
        }
    }

    // ---- Android to Rust: the ring notification's card and buttons.

    @JvmStatic external fun ring(action: Int)

    /** The call is in (or out of) a picture-in-picture window. */
    @JvmStatic external fun pip(on: Boolean)

    /** The call's microphone (CallMic): 8 kHz 16-bit mono PCM, little-endian. */
    @JvmStatic external fun micPcm(data: ByteArray)

    /** What the call's microphone is doing (CallMic), as JSON, for the page. */
    @JvmStatic external fun micState(json: String)

    /** Music mode's sound (KagazHear, hearing.rs), by the listening's number:
     *  48 kHz 16-bit stereo; only silence comes though something plays; it
     *  ended, and why; Stop was tapped on its notification. */
    @JvmStatic external fun hearPcm(id: Int, data: ShortArray)

    @JvmStatic external fun hearKept(id: Int, kept: Boolean)

    @JvmStatic external fun hearEnded(id: Int, why: String)

    @JvmStatic external fun hearStopAsked(id: Int)

    fun sendPip(on: Boolean) {
        try {
            pip(on)
        } catch (e: Throwable) {
        }
    }

    /** False when the Rust side is not running (Android restarted only the
     *  service): there is no line, so no call to act on. */
    fun send(action: Int): Boolean = try {
        ring(action)
        true
    } catch (e: Throwable) {
        false
    }

    // ---- Rust to Android, from Rust's own threads.

    /** A call's phase changed: ring for `peer` while "ringing", stop
     *  otherwise; once it is over ("idle"), the lock screen is back. */
    @JvmStatic
    fun callChanged(phase: String, peer: String, tone: String, silent: Boolean, vibrate: Boolean) {
        val context = app ?: return
        main.post {
            KagazCallService.ring(context, if (phase == "ringing") peer else null, tone, silent, vibrate)
            val talking = phase != "idle" && phase != "ringing"
            KagazCallService.microphone(talking)
            KagazHear.calling = talking
            MainActivity.inCall(talking)
            if (phase == "idle") MainActivity.callOver()
        }
    }

    @JvmStatic fun secretGet(name: String): String? = KagazSecrets.get(app!!, name)

    @JvmStatic fun secretSet(name: String, value: String) = KagazSecrets.set(app!!, name, value)

    @JvmStatic fun secretDelete(name: String) = KagazSecrets.delete(app!!, name)

    // ---- The fans' Bluetooth (KagazBle), from Rust's own threads.

    @JvmStatic
    fun bleScan(millis: Int, ask: Boolean): String {
        val context = app ?: return "err:other:Android is not ready"
        return KagazBle.scan(context, millis, ask)
    }

    /** Every Bluetooth device heard, named or not, with its maker clues, for
     *  the "Found over Bluetooth" card (kagaz-core bluetooth/phone.rs). */
    @JvmStatic
    fun bleSweep(millis: Int, ask: Boolean): String {
        val context = app ?: return "err:other:Android is not ready"
        return KagazBle.sweep(context, millis, ask)
    }

    // ---- Rust to Android: devices on this network (KagazLan).

    @JvmStatic fun lanAllowed(): Boolean = app?.let { KagazLan.allowed(it) } ?: true

    @JvmStatic fun lanAsk(): String = app?.let { KagazLan.ask(it) } ?: "no"

    @JvmStatic fun lanSettings() { app?.let { KagazLan.settings(it) } }

    // ---- Rust to Android: music mode's listening (KagazHear).

    @JvmStatic fun hearOwn(): Boolean = KagazHear.own()

    @JvmStatic fun hearStop(id: Int) = KagazHear.stop(id)

    /** May Kagaz look for Bluetooth devices now (permission given, Bluetooth on)? */
    @JvmStatic
    fun bleAllowed(): Boolean {
        val context = app ?: return false
        return KagazBle.ready(context)
    }

    @JvmStatic
    fun bleExchange(address: String, service: String, write: String, read: String, command: String?): String {
        val context = app ?: return "err:other:Android is not ready"
        return KagazBle.exchange(context, address, service, write, read, command)
    }

    @JvmStatic fun bleClose(address: String) = KagazBle.close(address)

    // ---- Rust to Android: Wipro smart-light sign-in (KagazWipro).

    @JvmStatic
    fun wiproIdentity(): String {
        val context = app ?: return "err:Android is not ready"
        return KagazWipro.identity(context)
    }

    @JvmStatic
    fun wiproChKey(): String {
        val context = app ?: return "err:Android is not ready"
        return KagazWipro.chKey(context)
    }

    @JvmStatic
    fun wiproEncKey(requestId: String, ecode: String?): String {
        val context = app ?: return "err:Android is not ready"
        return KagazWipro.encKey(context, requestId, ecode)
    }

    @JvmStatic
    fun wiproSign(data: String): String {
        val context = app ?: return "err:Android is not ready"
        return KagazWipro.sign(context, data)
    }
}

/** Decline on the ring notification: this phone stops ringing (the other
 *  devices ring on) without opening Kagaz. */
class KagazRingReceiver : BroadcastReceiver() {
    companion object {
        const val ACTION_DECLINE = "app.kagaz.DECLINE"
        /** Hang up, from the call's picture-in-picture window. */
        const val ACTION_HANGUP = "app.kagaz.HANGUP"
    }

    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            ACTION_DECLINE -> {
                KagazCallService.ring(context, null)
                KagazNative.send(KagazNative.DECLINE)
            }
            ACTION_HANGUP -> KagazNative.send(KagazNative.HANGUP)
        }
    }
}
