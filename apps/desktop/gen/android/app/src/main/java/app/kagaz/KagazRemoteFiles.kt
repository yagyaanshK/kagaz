package app.kagaz

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** Scoped file access only: selected content URIs in, downloaded files out. */
internal object KagazRemoteFiles {
    fun importFiles(activity: Activity, uris: List<String>): JSONObject {
        require(uris.size in 1..256)
        val root = File(activity.cacheDir, "remote-send/${UUID.randomUUID()}")
        check(root.mkdirs())
        val paths = mutableListOf<String>()
        var remaining = 8L * 1024 * 1024 * 1024
        try {
            for ((index, value) in uris.withIndex()) {
                val uri = Uri.parse(value)
                require(uri.scheme == "content" && !uri.authority.isNullOrBlank())
                val rawName = activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                    if (it.moveToFirst() && !it.isNull(0)) it.getString(0) else null
                } ?: "Selected file ${index + 1}"
                val name = RemoteFilePolicy.name(rawName)
                // A separate parent prevents two equal selected names overwriting.
                val parent = File(root, index.toString()).also { check(it.mkdir()) }
                val file = File(parent, name)
                val source = activity.contentResolver.openInputStream(uri) ?: error("Could not read selected file")
                source.use { input -> file.outputStream().use { output -> remaining -= RemoteFilePolicy.copy(input, output, remaining) } }
                paths.add(file.absolutePath)
            }
            return JSONObject().put("paths", JSONArray(paths)).put("batch", root.absolutePath)
        } catch (error: Exception) {
            root.deleteRecursively()
            throw error
        }
    }

    fun saveFiles(activity: Activity, paths: List<String>, folder: String?, label: String?): JSONObject {
        require(paths.isNotEmpty() && paths.size <= 4096)
        val cache = File(activity.cacheDir, "received")
        val batchName = "Remote files ${UUID.randomUUID().toString().take(8)}"
        val resolver = activity.contentResolver
        val created = mutableListOf<Uri>()
        var count = 0
        var visited = 0
        val tree = folder?.let(Uri::parse)
        val rootDocument = tree?.let { DocumentsContract.buildDocumentUriUsingTree(it, DocumentsContract.getTreeDocumentId(it)) }
        val batchDocument = rootDocument?.let {
            DocumentsContract.createDocument(resolver, it, DocumentsContract.Document.MIME_TYPE_DIR, batchName)
                ?: error("Could not create the selected folder")
        }
        if (batchDocument != null) created.add(batchDocument)
        val legacyRoot = if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q && tree == null) {
            File(activity.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), "Kagaz/$batchName").also { check(it.mkdirs()) }
        } else null
        fun save(source: File, parent: Uri?, relative: String, depth: Int) {
            require(depth <= 32 && ++visited <= 10000)
            require(RemoteFilePolicy.inside(cache, source))
            val name = RemoteFilePolicy.name(source.name)
            if (source.isDirectory) {
                val document = parent?.let {
                    DocumentsContract.createDocument(resolver, it, DocumentsContract.Document.MIME_TYPE_DIR, name)
                        ?: error("Could not create a received folder")
                }
                val children = source.listFiles() ?: error("Could not read the received folder")
                if (legacyRoot != null) check(File(legacyRoot, "$relative$name").mkdirs())
                for (child in children) save(child, document, "$relative$name/", depth + 1)
            } else {
                require(source.isFile)
                val uri = if (parent != null) {
                    DocumentsContract.createDocument(resolver, parent, "application/octet-stream", name)
                        ?: error("Could not create the received file")
                } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    val values = ContentValues().apply {
                        put(MediaStore.Downloads.DISPLAY_NAME, name)
                        put(MediaStore.Downloads.MIME_TYPE, "application/octet-stream")
                        put(MediaStore.Downloads.RELATIVE_PATH, "Download/Kagaz/$batchName/$relative")
                        put(MediaStore.Downloads.IS_PENDING, 1)
                    }
                    resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: error("Could not save in Downloads")
                } else null
                if (uri != null) {
                    created.add(uri)
                    val out = resolver.openOutputStream(uri) ?: error("Could not open received file")
                    out.use { output -> source.inputStream().use { input -> RemoteFilePolicy.copy(input, output) } }
                    if (parent == null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        resolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
                    }
                } else {
                    source.copyTo(File(legacyRoot!!, "$relative$name"), overwrite = false)
                }
                ++count
            }
        }
        try {
            for (path in paths) save(File(path), batchDocument, "", 0)
            val location = if (tree != null) "${label ?: "Your folder"}/$batchName"
                else if (legacyRoot != null) "Kagaz app storage/Download/Kagaz/$batchName"
                else "Downloads/Kagaz/$batchName"
            return JSONObject().put("count", paths.size).put("files", count).put("location", location).put("folder", folder)
        } catch (error: Exception) {
            for (uri in created.asReversed()) runCatching {
                if (DocumentsContract.isDocumentUri(activity, uri)) DocumentsContract.deleteDocument(resolver, uri)
                else resolver.delete(uri, null, null)
            }
            legacyRoot?.deleteRecursively()
            throw error
        }
    }

    // ClipboardManager must be used while Kagaz is foreground. No polling
    // or background clipboard observer is registered.
    fun readClipboard(activity: Activity): JSONObject {
        val manager = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val clip = manager.primaryClip ?: return JSONObject()
        if (clip.itemCount == 0) return JSONObject()
        val item = clip.getItemAt(0)
        val result = JSONObject()
        item.text?.toString()?.takeIf { it.length <= 1024 * 1024 }?.let { result.put("text", it) }
        val uri = item.uri
        if (uri != null) result.put("uri", uri.toString())
        return result
    }

    fun readClipboardImage(activity: Activity, result: JSONObject): JSONObject {
        val uri = result.optString("uri").takeIf { it.isNotEmpty() }?.let(Uri::parse)
        result.remove("uri")
        if (uri?.scheme == "content" && resolverType(activity, uri)?.startsWith("image/") == true) {
            val file = File(activity.cacheDir, "remote-clipboard/${UUID.randomUUID()}")
            check(file.parentFile!!.isDirectory || file.parentFile!!.mkdirs())
            try {
                val input = activity.contentResolver.openInputStream(uri) ?: return result
                input.use { source -> file.outputStream().use { RemoteFilePolicy.copy(source, it, 64L * 1024 * 1024) } }
                result.put("picture", file.absolutePath)
            } catch (error: Exception) { file.delete(); throw error }
        }
        return result
    }

    private fun resolverType(activity: Activity, uri: Uri) = activity.contentResolver.getType(uri)

    private fun cleanupClipboard(activity: Activity) {
        val root = File(activity.cacheDir, "remote-clipboard")
        val cutoff = System.currentTimeMillis() - 24L * 60 * 60 * 1000
        root.listFiles()?.filter { it.isFile && it.lastModified() < cutoff }?.forEach { it.delete() }
    }

    fun writeClipboard(activity: Activity, text: String?, picture: String?) {
        cleanupClipboard(activity)
        val manager = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val data = if (picture != null) {
            val file = File(picture)
            require(RemoteFilePolicy.inside(File(activity.cacheDir, "remote-clipboard"), file) && file.isFile)
            ClipData.newUri(activity.contentResolver, "Remote picture", FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", file))
        } else ClipData.newPlainText("Remote clipboard", text ?: return)
        manager.setPrimaryClip(data)
    }
}
