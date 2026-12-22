package app.kagaz

/** Only the public device-list row text, never an account or detail page.
 * Online state and OS are not exposed by Tailscale's row semantics. */
internal data class TailscaleDevice(val name: String, val address: String)

internal object TailscaleRows {
    fun address(value: String): Boolean {
        val s = value.trim()
        val octets = s.split('.')
        if (octets.size == 4 && octets.all { it.isNotEmpty() && it.all(Char::isDigit) && it.toIntOrNull() in 0..255 }) {
            return octets[0].toInt() == 100 && octets[1].toInt() in 64..127 && s != "100.100.100.100"
        }
        // Strict numeric IPv6 only: never resolve a name while parsing UI.
        if (!s.startsWith("fd7a:115c:a1e0:", ignoreCase = true) ||
            !s.all { it in "0123456789abcdefABCDEF:" }) return false
        return runCatching { java.net.InetAddress.getByName(s) is java.net.Inet6Address }.getOrDefault(false)
    }

    fun parse(texts: List<String>): TailscaleDevice? {
        val lines = texts.flatMap { it.lines() }.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        val ips = lines.filter(::address)
        if (ips.size != 1) return null // Reject containers spanning several devices.
        val ip = ips.single()
        val labels = lines.filter { it != ip }
        if (labels.size != 1) return null
        val name = labels.single()
        if (name.length > 253 || name.any { it.isISOControl() } || name.contains('@') || address(name)) return null
        return TailscaleDevice(name, ip)
    }
}

/** A failed, cancelled or partial pass never replaces a completed list. */
internal class TailscaleCollection(private val limit: Int = 512) {
    private val rows = linkedMapOf<String, TailscaleDevice>()
    private var previous: List<String>? = null
    fun add(page: List<TailscaleDevice>) {
        val addresses = page.map { it.address }.toSet()
        // A sticky self/header row must not conceal a skipped page. The
        // previous page's trailing device must still be visible after a
        // bounded forward scroll, rather than just any shared address.
        require(previous == null || previous!!.lastOrNull() in addresses) {
            "Tailscale skipped rows during scrolling. No partial list was saved."
        }
        for (row in page) {
            val old = rows[row.address]
            require(old == null || old.name == row.name) { "The device list changed during refresh. Try again." }
            rows[row.address] = row
            require(rows.size <= limit) { "The list is too large for this experimental reader." }
        }
        previous = page.map { it.address }.distinct()
    }
    fun result(): List<TailscaleDevice> = rows.values.toList()
}
