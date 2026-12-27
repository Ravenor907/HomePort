package app.homeport

import android.Manifest
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import android.webkit.MimeTypeMap
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import java.io.File

/** A file ready for the Rust core: an open descriptor it takes over, plus its name and size. */
class Outgoing(val fd: Int, val name: String, val size: Long)

/**
 * Choosing files to send: asks once whether Homeport may show how they are doing
 * (whatever the answer, sending goes on), then opens the phone's own file picker.
 * To be made together with its screen, not later.
 */
class FilePicker(private val screen: ComponentActivity, picked: (List<Uri>) -> Unit) {
    private val choose = screen.registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { picked(it) }
    private val askNotify = screen.registerForActivityResult(ActivityResultContracts.RequestPermission()) { choose.launch(ANY) }

    fun open() {
        val ask = Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(screen, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        if (ask) askNotify.launch(Manifest.permission.POST_NOTIFICATIONS) else choose.launch(ANY)
    }

    private companion object { val ANY = arrayOf("*/*") }
}

object Files {
    /** Opens a picked or shared file for sending, or null if it can't be read. */
    fun open(context: Context, uri: Uri): Outgoing? = try {
        var name: String? = null
        var size = -1L
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                c.getColumnIndex(OpenableColumns.DISPLAY_NAME).takeIf { it >= 0 && !c.isNull(it) }?.let { name = c.getString(it) }
                c.getColumnIndex(OpenableColumns.SIZE).takeIf { it >= 0 && !c.isNull(it) }?.let { size = c.getLong(it) }
            }
        }
        val fileName = name ?: uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "file"
        val pfd = context.contentResolver.openFileDescriptor(uri, "r") ?: throw IllegalStateException()
        if (OsConstants.S_ISREG(Os.fstat(pfd.fileDescriptor).st_mode) || size >= 0) {
            Outgoing(pfd.detachFd(), fileName, size)
        } else {
            // A stream of unknown length: copy it first so its size is known.
            val dir = File(context.cacheDir, "outgoing").apply { mkdirs() }
            val tmp = File.createTempFile("send", null, dir)
            ParcelFileDescriptor.AutoCloseInputStream(pfd).use { input -> tmp.outputStream().use { input.copyTo(it) } }
            val length = tmp.length()
            val copy = ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY)
            tmp.delete() // Still readable through the open descriptor.
            Outgoing(copy.detachFd(), fileName, length)
        }
    } catch (e: Exception) {
        null
    }

    /** Closes a descriptor that won't be sent after all. */
    fun discard(f: Outgoing) {
        runCatching { ParcelFileDescriptor.adoptFd(f.fd).close() }
    }

    /**
     * Moves a file received from the PC into Downloads/Homeport. Returns where it went,
     * in plain words. The temporary file is removed either way.
     */
    fun saveToDownloads(context: Context, path: String, name: String): String {
        val src = File(path)
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                val ext = name.substringAfterLast('.', "").lowercase()
                val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, name)
                    put(MediaStore.Downloads.MIME_TYPE, mime)
                    put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Homeport")
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                val resolver = context.contentResolver
                val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    ?: throw IllegalStateException("Android wouldn't create the file")
                try {
                    resolver.openOutputStream(uri)!!.use { out -> src.inputStream().use { it.copyTo(out) } }
                    resolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
                } catch (e: Exception) {
                    resolver.delete(uri, null, null)
                    throw e
                }
                return "Downloads/Homeport"
            }
            // Android 9 and older: the app's own Downloads folder needs no permission.
            val dir = File(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: context.filesDir, "Homeport")
            dir.mkdirs()
            var dest = File(dir, name)
            var n = 1
            while (dest.exists()) {
                val stem = name.substringBeforeLast('.', name)
                val ext = name.substringAfterLast('.', "").let { if (it.isEmpty() || it == name) "" else ".$it" }
                dest = File(dir, "$stem (${n++})$ext")
            }
            src.copyTo(dest)
            return dest.parent ?: "Downloads"
        } finally {
            src.delete()
        }
    }
}
