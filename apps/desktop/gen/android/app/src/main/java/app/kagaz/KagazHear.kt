package app.kagaz

// The phone's ears for music mode, lights that move with the sound
// (hearing.rs): the microphone, or what the phone itself plays. Nothing of
// the sound is kept or sent; only how the lights are to look leaves Kagaz.
//
// Android gives what the phone plays only as part of sharing the screen, so
// it asks that each time. Kagaz never makes a picture of it. Apps may keep
// their sound from others; then only silence comes.

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.util.Log
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import app.tauri.PermissionState
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

object KagazHear {
    private const val TAG = "KagazHear"
    private const val RATE = 48_000
    private const val FRAME = RATE / 50 // 20 ms

    /** A doorbell call is talking: the microphone is the call's. */
    @Volatile var calling = false

    @Volatile private var now: Ear? = null

    /** Apps can hear what the phone plays since Android 10. */
    fun own() = Build.VERSION.SDK_INT >= 29

    /** Takes the place of the listening before. */
    @Synchronized
    fun start(context: Context, id: Int, projection: MediaProjection?) {
        now?.close()
        now = Ear(context.applicationContext, id, projection).also { it.start() }
    }

    val listening: Boolean get() = now != null

    /** Stop, on the notification: false when there is nothing to stop. */
    fun stopAsked(): Boolean {
        val ear = now ?: return false
        return try {
            KagazNative.hearStopAsked(ear.number)
            true
        } catch (e: Throwable) {
            false
        }
    }

    /** The listening `id` is over; a newer one is left alone. */
    @Synchronized
    fun stop(id: Int) {
        val ear = now ?: return
        if (ear.number != id) return
        ear.close()
        now = null
        try {
            ear.context.stopService(Intent(ear.context, KagazHearService::class.java))
        } catch (e: Throwable) {
        }
    }

    private class Ear(val context: Context, val number: Int, val projection: MediaProjection?) : Thread("kagaz-hear") {
        @Volatile private var open = true
        private var kept = false

        private val gone = object : MediaProjection.Callback() {
            override fun onStop() {
                if (open) ended("the phone stopped sharing its sound")
            }
        }

        init {
            // Android wants to be told of this before anything is taken.
            projection?.registerCallback(gone, Handler(Looper.getMainLooper()))
        }

        fun close() {
            open = false
            try {
                if (currentThread() !== this) join(1000)
            } catch (e: InterruptedException) {
            }
            projection?.let {
                try {
                    it.unregisterCallback(gone)
                    it.stop()
                } catch (e: Throwable) {
                }
            }
        }

        private fun ended(why: String) {
            Log.i(TAG, "ended: $why")
            tell { KagazNative.hearEnded(number, why) }
        }

        private fun tell(what: () -> Unit) {
            try {
                what()
            } catch (e: Throwable) {
                // No Rust side: nothing to light.
                open = false
            }
        }

        private fun keep(k: Boolean) {
            if (k == kept) return
            kept = k
            Log.i(TAG, if (k) "only silence comes" else "sound comes again")
            tell { KagazNative.hearKept(number, k) }
        }

        override fun run() {
            try {
                Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            } catch (e: Exception) {
            }
            // The lights go on with the screen off.
            val awake = context.getSystemService(PowerManager::class.java)
                ?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "kagaz:music")
            try {
                @SuppressLint("WakelockTimeout") // let go of at the end
                awake?.acquire()
                listen()
            } finally {
                try {
                    awake?.release()
                } catch (e: Throwable) {
                }
            }
        }

        private fun listen() {
            var failed = 0
            while (open) {
                if (calling && projection == null) {
                    rest(200)
                    continue
                }
                val rec = if (projection == null) microphone() else itself(projection)
                if (rec == null) {
                    // Another app may have it for a moment.
                    if (++failed == 20) ended(if (projection == null) "the microphone could not be used" else "the phone's sound could not be taken")
                    rest(300)
                    continue
                }
                val began = System.nanoTime()
                pump(rec)
                try {
                    rec.stop()
                } catch (e: Exception) {
                }
                rec.release()
                if (System.nanoTime() - began > 5_000_000_000L) failed = 0 else failed++
                if (failed >= 20) ended("the phone stopped listening")
                if (open) rest(300)
            }
        }

        private fun rest(ms: Long) {
            try {
                Thread.sleep(ms)
            } catch (e: InterruptedException) {
            }
        }

        /** Sends what comes, until it breaks or is over. */
        private fun pump(rec: AudioRecord) {
            val channels = rec.channelCount
            val buf = ShortArray(FRAME * channels)
            val both = ShortArray(FRAME * 2)
            val am = context.getSystemService(AudioManager::class.java)
            var silent = 0 // plain silence in a row, in 20 ms
            var frames = 0
            var loudest = 0
            while (open && !(calling && projection == null)) {
                var got = 0
                while (got < buf.size && open) {
                    val n = rec.read(buf, got, buf.size - got)
                    if (n <= 0) return
                    got += n
                }
                var peak = 0
                for (v in buf) {
                    val a = if (v < 0) -v.toInt() else v.toInt()
                    if (a > peak) peak = a
                }
                val out = if (channels == 2) buf else {
                    for (i in 0 until FRAME) {
                        both[2 * i] = buf[i]
                        both[2 * i + 1] = buf[i]
                    }
                    both
                }
                tell { KagazNative.hearPcm(number, out) }
                // Plain silence: a microphone that works always gives some
                // noise, and what the phone plays is silence only when
                // nothing plays or the app playing keeps it.
                silent = if (peak > 0) 0 else silent + 1
                if (peak > 0) keep(false)
                else if (silent >= 200 && silent % 50 == 0) keep(projection == null || am?.isMusicActive == true)
                if (peak > loudest) loudest = peak
                if (++frames % 500 == 0) {
                    Log.i(TAG, "loudest $loudest of 32767 in 10 s")
                    loudest = 0
                }
            }
        }

        /** As for speech recognition: the level is left as it is, so loud and
         *  soft stay apart, which is what the lights show. */
        @SuppressLint("MissingPermission") // asked for before (KagazHearPlugin)
        private fun microphone(): AudioRecord? {
            for (source in intArrayOf(MediaRecorder.AudioSource.VOICE_RECOGNITION, MediaRecorder.AudioSource.MIC)) {
                val rec = made(1) { it.setAudioSource(source) } ?: continue
                return rec
            }
            return null
        }

        @SuppressLint("NewApi") // offered from Android 10 (own)
        private fun itself(projection: MediaProjection): AudioRecord? {
            val what = AudioPlaybackCaptureConfiguration.Builder(projection)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()
            return made(2) { it.setAudioPlaybackCaptureConfig(what) }
        }

        @SuppressLint("MissingPermission")
        private fun made(channels: Int, from: (AudioRecord.Builder) -> Unit): AudioRecord? {
            val mask = if (channels == 2) AudioFormat.CHANNEL_IN_STEREO else AudioFormat.CHANNEL_IN_MONO
            val least = AudioRecord.getMinBufferSize(RATE, mask, AudioFormat.ENCODING_PCM_16BIT)
            var rec: AudioRecord? = null
            try {
                rec = AudioRecord.Builder()
                    .also(from)
                    .setAudioFormat(
                        AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(RATE).setChannelMask(mask).build()
                    )
                    .setBufferSizeInBytes(maxOf(least, FRAME * 2 * channels * 4))
                    .build()
                rec.startRecording()
                if (rec.recordingState == AudioRecord.RECORDSTATE_RECORDING) {
                    Log.i(TAG, "listening to ${if (projection == null) "the microphone" else "what the phone plays"}")
                    return rec
                }
            } catch (e: Throwable) {
                Log.w(TAG, "cannot listen", e)
            }
            rec?.release()
            return null
        }
    }
}

/** Keeps Kagaz listening while the person is in another app or the phone is
 *  locked: Android wants a notification for that, and it carries Stop. */
class KagazHearService : Service() {
    companion object {
        private const val CHANNEL = "kagaz-music"
        private const val ID = 4208
        private const val STOP = "app.kagaz.MUSIC_STOP"
        private var done: ((String?) -> Unit)? = null

        /** `then` hears null once it listens, else why not. `data` is the
         *  person's leave to hear what the phone plays; without it, the
         *  microphone. */
        fun begin(context: Context, id: Int, code: Int, data: Intent?, then: (String?) -> Unit) {
            done = then
            val i = Intent(context, KagazHearService::class.java).putExtra("id", id).putExtra("code", code)
            if (data != null) i.putExtra("data", data)
            try {
                ContextCompat.startForegroundService(context, i)
            } catch (e: Throwable) {
                done = null
                then(e.message ?: "Android would not let Kagaz listen")
            }
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP) {
            if (!KagazHear.stopAsked()) stopSelf()
            return START_NOT_STICKY
        }
        @Suppress("DEPRECATION")
        val data: Intent? = intent?.getParcelableExtra("data")
        try {
            val n = notification(data != null)
            when {
                Build.VERSION.SDK_INT >= 29 && data != null -> startForeground(ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
                Build.VERSION.SDK_INT >= 30 -> startForeground(ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
                else -> startForeground(ID, n)
            }
            val projection = data?.let {
                getSystemService(MediaProjectionManager::class.java).getMediaProjection(intent?.getIntExtra("code", 0) ?: 0, it)
                    ?: throw IllegalStateException("Android did not give the phone's sound")
            }
            KagazHear.start(this, intent?.getIntExtra("id", 0) ?: 0, projection)
            finish(null)
        } catch (e: Throwable) {
            Log.w("KagazHear", "cannot start", e)
            finish(e.message ?: "Android would not let Kagaz listen")
            // What was listened to before goes on.
            if (!KagazHear.listening) stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun finish(error: String?) {
        val d = done
        done = null
        d?.invoke(error)
    }

    private fun notification(own: Boolean): android.app.Notification {
        if (Build.VERSION.SDK_INT >= 26) {
            getSystemService(NotificationManager::class.java).createNotificationChannel(
                NotificationChannel(CHANNEL, "Lights with music", NotificationManager.IMPORTANCE_LOW).apply {
                    description = "Shown while lights move with the sound, with a button to stop"
                    setShowBadge(false)
                }
            )
        }
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), flags)
        val stop = PendingIntent.getService(this, 0, Intent(this, KagazHearService::class.java).setAction(STOP), flags)
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_stat_kagaz)
            .setContentTitle("Lights are moving with the music")
            .setContentText(if (own) "Listening to what this phone plays" else "Listening with the microphone")
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(0, "Stop", stop)
            .build()
    }

    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= 24) stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }
}

@InvokeArg
class HearArgs {
    var id: Int = 0
    var own: Boolean = false
}

/** Android's questions before it listens. */
@TauriPlugin(
    permissions = [
        Permission(strings = [Manifest.permission.RECORD_AUDIO], alias = "sound"),
        Permission(strings = ["android.permission.POST_NOTIFICATIONS"], alias = "notice"),
    ]
)
class KagazHearPlugin(private val activity: Activity) : Plugin(activity) {
    /** Resolves once it listens. First, once, the microphone's permission
     *  (Android files taking what the phone plays under it too), with the
     *  notification's; then, for what the phone plays, each time: share? */
    @Command
    fun hear(invoke: Invoke) {
        val own = invoke.parseArgs(HearArgs::class.java).own
        if (own && !KagazHear.own()) {
            invoke.reject("Android 10 or later is needed to hear what the phone plays")
            return
        }
        // Android shares one thing at a time: this would end the TV's picture.
        if (own && KagazTv.live) {
            invoke.reject("This phone is showing on a TV. Stop that first, or listen with the microphone")
            return
        }
        val ask = mutableListOf<String>()
        if (getPermissionState("sound") != PermissionState.GRANTED) ask.add("sound")
        // Without it there is no Stop on the lock screen, but it works.
        if (Build.VERSION.SDK_INT >= 33 && getPermissionState("notice") == PermissionState.PROMPT) ask.add("notice")
        if (ask.isEmpty()) allowed(invoke) else requestPermissionForAliases(ask.toTypedArray(), invoke, "answered")
    }

    @PermissionCallback
    fun answered(invoke: Invoke) {
        if (getPermissionState("sound") == PermissionState.GRANTED) {
            allowed(invoke)
        } else {
            invoke.reject("Kagaz may not use the microphone. Allow it in Android\u2019s settings: Apps, Kagaz, Permissions")
        }
    }

    private fun allowed(invoke: Invoke) {
        val args = invoke.parseArgs(HearArgs::class.java)
        if (!args.own) {
            begin(invoke, 0, null)
            return
        }
        val pm = activity.getSystemService(MediaProjectionManager::class.java)
        // The whole phone, not one app: the sound comes from any.
        val ask = if (Build.VERSION.SDK_INT >= 34) pm.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
            else pm.createScreenCaptureIntent()
        startActivityForResult(invoke, ask, "consented")
    }

    @ActivityCallback
    fun consented(invoke: Invoke, result: ActivityResult) {
        val data = result.data
        if (result.resultCode != Activity.RESULT_OK || data == null) {
            invoke.reject("The phone\u2019s sound was not shared. Start again to allow it, or listen with the microphone")
            return
        }
        begin(invoke, result.resultCode, data)
    }

    private fun begin(invoke: Invoke, code: Int, data: Intent?) {
        KagazHearService.begin(activity, invoke.parseArgs(HearArgs::class.java).id, code, data) { error ->
            activity.runOnUiThread {
                if (error == null) invoke.resolve(JSObject()) else invoke.reject(error)
            }
        }
    }
}
