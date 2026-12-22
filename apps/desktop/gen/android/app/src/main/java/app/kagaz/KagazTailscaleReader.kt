package app.kagaz

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.accessibilityservice.GestureDescription
import android.app.Activity
import android.app.KeyguardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Bundle
import android.os.Looper
import android.os.SystemClock
import android.graphics.Path
import android.graphics.Rect
import android.provider.Settings
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import org.json.JSONArray
import org.json.JSONObject

/** Experimental, explicit refresh only. No screenshots, clipboard,
 * network requests, disk cache, login-screen reading or general UI automation. */
object KagazTailscaleReader {
    internal const val PACKAGE = "com.tailscale.ipn"
    internal var service: KagazTailscaleAccess? = null
    private var state = "idle"
    private var message = ""
    private var completed = emptyList<TailscaleDevice>()

    private fun installed(c: Context) = runCatching { c.packageManager.getPackageInfo(PACKAGE, 0) }.isSuccess

    fun enabled(c: Context): Boolean {
        val name = ComponentName(c, KagazTailscaleAccess::class.java)
        val manager = c.getSystemService(Context.ACCESSIBILITY_SERVICE) as android.view.accessibility.AccessibilityManager
        return manager.getEnabledAccessibilityServiceList(AccessibilityServiceInfo.FEEDBACK_ALL_MASK).any {
            ComponentName(it.resolveInfo.serviceInfo.packageName, it.resolveInfo.serviceInfo.name) == name
        }
    }

    // All controller access is on the main looper. Polling returns only
    // completed rows, never partially collected text or accessibility nodes.
    fun perform(activity: Activity, action: String): JSONObject {
        check(Looper.myLooper() == Looper.getMainLooper())
        when (action) {
            "status" -> if (!enabled(activity)) clear("idle", "")
            "settings" -> {
                service?.cancel(false)
                clear("idle", "")
                // The per-service details action requires a system-only
                // permission on some Android versions. Use the public entry.
                openAccessibilitySettings(activity)
            }
            "refresh" -> {
                check(installed(activity)) { "Install and connect Tailscale on this phone first." }
                check(enabled(activity)) { "Enable Kagaz’s Tailscale reader in Android Accessibility first." }
                val reader = service ?: error("Android is starting the reader. Try again in a moment.")
                val launch = activity.packageManager.getLaunchIntentForPackage(PACKAGE)
                    ?: error("Tailscale cannot be opened on this phone.")
                // No previous account's rows survive the start of a new pass.
                clear("reading", "Reading Tailscale’s device list…")
                reader.begin()
                try { activity.startActivity(launch) }
                catch (_: Exception) { reader.cancel(false); error("Tailscale could not be opened.") }
            }
            "cancel", "forget" -> { service?.cancel(false); clear("idle", "") }
            else -> error("Unknown Tailscale reader action.")
        }
        return snapshot(activity)
    }

    private fun openAccessibilitySettings(activity: Activity) {
        try { activity.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
        catch (_: Exception) {
            error("Open Android Settings → Accessibility → Kagaz experimental Tailscale reader to enable access, then return to Kagaz.")
        }
    }

    private fun snapshot(c: Context): JSONObject = JSONObject().apply {
        put("installed", installed(c)); put("enabled", enabled(c)); put("state", state); put("message", message)
        put("peers", JSONArray().apply {
            for (row in completed) put(JSONObject().apply {
                put("name", row.name); put("address", row.address)
                put("os", ""); put("online", JSONObject.NULL)
            })
        })
    }
    private fun clear(next: String, why: String) { state = next; message = why; completed = emptyList() }
    internal fun failed(why: String) = clear("error", why)
    internal fun finished(rows: List<TailscaleDevice>) {
        completed = rows; state = "complete"
        message = "Read ${rows.size} devices from Tailscale. Online status and operating systems are not exposed by its device rows."
    }
}

class KagazTailscaleAccess : AccessibilityService() {
    private val handler = Handler(Looper.getMainLooper())
    private var active = false
    private var opened = false
    private var deadline = 0L
    private var backwards = true
    private var steps = 0
    private var lastPage: List<TailscaleDevice>? = null
    private var unchanged = 0
    private var atEnd = false
    private var generation = 0
    private var collected = TailscaleCollection()
    private val tick = Runnable { inspect() }
    private val timeout = Runnable {
        if (active) fail("Refresh timed out. Open Tailscale’s unfiltered device list and try again.")
    }

    override fun onServiceConnected() { KagazTailscaleReader.service = this }
    override fun onInterrupt() = cancel(false)
    override fun onDestroy() {
        cancel(false)
        if (KagazTailscaleReader.service === this) KagazTailscaleReader.service = null
        super.onDestroy()
    }
    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        // Never inspect event text. An active pass samples only the
        // currently foreground Tailscale list, on a bounded timer below.
    }

    internal fun begin() {
        handler.removeCallbacks(tick)
        handler.removeCallbacks(timeout)
        active = true; opened = false; backwards = true; steps = 0
        ++generation
        lastPage = null; unchanged = 0; atEnd = false; collected = TailscaleCollection()
        deadline = SystemClock.elapsedRealtime() + 60_000
        handler.postDelayed(timeout, 60_000)
        handler.postDelayed(tick, 800)
    }

    internal fun cancel(returnToKagaz: Boolean) {
        if (!active) return
        active = false; handler.removeCallbacks(tick); handler.removeCallbacks(timeout); collected = TailscaleCollection(); lastPage = null
        KagazTailscaleReader.failed("Refresh cancelled. No device list was saved.")
        if (returnToKagaz) goBack()
    }

    private fun fail(why: String, returnToKagaz: Boolean = true) {
        active = false; handler.removeCallbacks(tick); handler.removeCallbacks(timeout); collected = TailscaleCollection(); lastPage = null
        KagazTailscaleReader.failed(why)
        if (returnToKagaz) goBack()
    }

    private fun goBack() {
        // Return only while Tailscale is still foreground. Never steal
        // focus from a person who left it or opened system Settings.
        val root = rootInActiveWindow ?: return
        try {
            if (root.packageName?.toString() != KagazTailscaleReader.PACKAGE) return
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT))
        } catch (_: Exception) { /* User can return manually. */ }
        finally { root.recycle() }
    }

    private fun children(n: AccessibilityNodeInfo): List<AccessibilityNodeInfo> =
        (0 until n.childCount).mapNotNull { n.getChild(it) }

    private fun texts(n: AccessibilityNodeInfo, depth: Int = 0): List<String> {
        if (depth > 18 || !n.isVisibleToUser || n.isPassword || n.isEditable) return emptyList()
        val result = mutableListOf<String>()
        n.text?.toString()?.takeIf { it.isNotBlank() }?.let { result.add(it) }
        for (child in children(n)) try { result.addAll(texts(child, depth + 1)) } finally { child.recycle() }
        return result
    }

    private fun rows(n: AccessibilityNodeInfo, depth: Int = 0): List<TailscaleDevice> {
        if (depth > 18 || !n.isVisibleToUser || n.isPassword || n.isEditable) return emptyList()
        if (n.isClickable) TailscaleRows.parse(texts(n))?.let { return listOf(it) }
        val found = mutableListOf<TailscaleDevice>()
        for (child in children(n)) try { found.addAll(rows(child, depth + 1)) } finally { child.recycle() }
        return found.distinct()
    }

    private fun filtered(n: AccessibilityNodeInfo, depth: Int = 0): Boolean {
        if (depth > 18 || !n.isVisibleToUser) return false
        if (n.isPassword) return true
        if (n.isEditable && !n.text.isNullOrBlank()) return true
        for (child in children(n)) try { if (filtered(child, depth + 1)) return true } finally { child.recycle() }
        return false
    }

    private fun list(n: AccessibilityNodeInfo, depth: Int = 0): AccessibilityNodeInfo? {
        if (depth > 18 || !n.isVisibleToUser) return null
        if ((n.collectionInfo != null || n.isScrollable) && rows(n).isNotEmpty()) return AccessibilityNodeInfo.obtain(n)
        for (child in children(n)) try { list(child, depth + 1)?.let { return it } } finally { child.recycle() }
        return null
    }

    private fun inspect() {
        if (!active) return // No window reads at all outside a requested refresh.
        if (SystemClock.elapsedRealtime() >= deadline) { fail("Refresh timed out. Open Tailscale’s unfiltered device list and try again."); return }
        if ((getSystemService(Context.KEYGUARD_SERVICE) as KeyguardManager).isKeyguardLocked) {
            fail("The phone locked during refresh. No list was saved.", false); return
        }
        val root = rootInActiveWindow
        if (root == null) { handler.postDelayed(tick, 500); return }
        try {
            if (root.packageName?.toString() != KagazTailscaleReader.PACKAGE) {
                if (opened || SystemClock.elapsedRealtime() > deadline - 52_000) {
                    fail("Tailscale left the foreground. Refresh cancelled.", false); return
                }
                handler.postDelayed(tick, 500); return
            }
            opened = true
            if (filtered(root)) { fail("Clear Tailscale’s search and open its device list, then refresh again."); return }
            val list = list(root)
            if (list == null) {
                if (SystemClock.elapsedRealtime() > deadline - 52_000) {
                    fail("Open Tailscale’s device list with its VPN connected, then refresh again. This reader does not sign in or change settings."); return
                }
                handler.postDelayed(tick, 600); return
            }
            try {
                check(++steps <= 100) { "The list took too many scrolls. No partial list was saved." }
                val page = rows(list)
                if (page == lastPage) unchanged++ else unchanged = 0
                lastPage = page
                if (backwards) {
                    if (scroll(list, AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD)) {
                        check(unchanged < 3) { "Tailscale’s list stopped responding to scrolling. Try again." }
                        handler.postDelayed(tick, 750); return
                    }
                    backwards = false; unchanged = 0
                }
                collected.add(page)
                if (atEnd) {
                    check(unchanged > 0 && list.actionList.none { it.id == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD }) {
                        "The device list changed before refresh finished. Try again."
                    }
                    val done = collected.result()
                    check(done.isNotEmpty()) { "No device rows could be read. No previous list was kept." }
                    active = false; handler.removeCallbacks(tick); handler.removeCallbacks(timeout); lastPage = null; collected = TailscaleCollection()
                    KagazTailscaleReader.finished(done); goBack(); return
                }
                val forward = list.actionList.any { it.id == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD }
                check(!forward || unchanged < 3) { "Tailscale’s list stopped responding to scrolling. No partial list was saved." }
                atEnd = !forward
                if (forward) swipeList(list) else handler.postDelayed(tick, 500)
            } finally { list.recycle() }
        } catch (_: Exception) {
            fail("The device list changed or could not be read completely. Open Tailscale’s unfiltered device list and try again.")
        } finally { root.recycle() }
    }

    private fun swipeList(list: AccessibilityNodeInfo) {
        // Compose does not implement scroll-to-position or honor smaller
        // page amounts. A slow, short vertical swipe stays inside this
        // list and leaves overlap, verified by TailscaleCollection.
        val root = rootInActiveWindow ?: error("Tailscale is no longer visible.")
        val area = Rect()
        try {
            check(root.packageName?.toString() == KagazTailscaleReader.PACKAGE)
            val window = Rect(); root.getBoundsInScreen(window)
            list.getBoundsInScreen(area)
            check(area.intersect(window) && area.width() > 40 && area.height() > 120)
        } finally { root.recycle() }
        val token = generation
        val x = area.exactCenterX()
        val path = Path().apply {
            moveTo(x, area.top + area.height() * 0.75f)
            lineTo(x, area.top + area.height() * 0.40f)
        }
        val gesture = GestureDescription.Builder().addStroke(GestureDescription.StrokeDescription(path, 0, 1000)).build()
        val dispatched = dispatchGesture(gesture, object : GestureResultCallback() {
            override fun onCompleted(gestureDescription: GestureDescription) {
                if (active && token == generation) handler.postDelayed(tick, 350)
            }
            override fun onCancelled(gestureDescription: GestureDescription) {
                if (active && token == generation) fail("Scrolling was interrupted. No partial list was saved.", false)
            }
        }, handler)
        check(dispatched) { "Android could not scroll the list. No partial list was saved." }
    }

    private fun scroll(list: AccessibilityNodeInfo, action: Int): Boolean {
        // Compose can use the entire window's height for a default page,
        // skipping rows beneath Tailscale's large header. Ask for overlap
        // through both the platform and AndroidX granular-scroll keys.
        // If an older UI ignores them, the overlap check rejects the pass.
        val args = Bundle().apply {
            putFloat("android.view.accessibility.action.ARGUMENT_SCROLL_AMOUNT_FLOAT", 0.4f)
            putFloat("androidx.core.view.accessibility.action.ARGUMENT_SCROLL_AMOUNT_FLOAT", 0.4f)
        }
        return list.performAction(action, args)
    }
}
