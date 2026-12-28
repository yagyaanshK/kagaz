package app.kagaz

import java.io.File
import java.io.InputStream
import java.io.OutputStream

/** Names and stream bounds for user-selected remote-session files. */
internal object RemoteFilePolicy {
    fun name(value: String): String {
        require(value.isNotBlank() && value != "." && value != ".." && value.length <= 255 &&
            value.none { it == '/' || it == '\\' || it.isISOControl() }) { "Unusable file name" }
        return value
    }

    fun inside(root: File, file: File): Boolean = file.canonicalFile.toPath().startsWith(root.canonicalFile.toPath())

    fun copy(input: InputStream, output: OutputStream, maximum: Long = 8L * 1024 * 1024 * 1024): Long {
        val buffer = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
            val read = input.read(buffer)
            if (read < 0) return total
            require(total <= maximum - read) { "The selected files exceed this transfer's size limit" }
            output.write(buffer, 0, read)
            total += read
        }
    }
}
