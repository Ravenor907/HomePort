package app.homeport

import android.content.ContentUris
import android.content.Context
import android.net.Uri
import android.provider.MediaStore
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

// Android 9 (API 28): saveToDownloads then uses the app's own Downloads folder, no MediaStore.
@Config(sdk = [28])
@RunWith(RobolectricTestRunner::class)
class FilesTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    private fun tempFile(name: String, content: String): File =
        File(context.cacheDir, name).apply { writeText(content) }

    @Test
    fun `saveToDownloads copies the file into the Homeport folder and returns it`() {
        val src = tempFile("src1.txt", "hello")
        val folder = Files.saveToDownloads(context, src.path, "greeting.txt")
        val saved = File(folder, "greeting.txt")
        assertTrue("the file should be saved in $folder", saved.isFile)
        assertEquals("hello", saved.readText())
    }

    @Test
    fun `saveToDownloads removes the temporary source file`() {
        val src1 = tempFile("src2.txt", "first")
        Files.saveToDownloads(context, src1.path, "note.txt")
        assertFalse("the temp file must be removed after saving", src1.exists())
        // Also on the collision path.
        val src2 = tempFile("src3.txt", "second")
        Files.saveToDownloads(context, src2.path, "note.txt")
        assertFalse("the temp file must be removed on the collision path too", src2.exists())
    }

    @Test
    fun `saveToDownloads gives a name that already exists a number`() {
        val folder = Files.saveToDownloads(context, tempFile("a.txt", "one").path, "note.txt")
        Files.saveToDownloads(context, tempFile("b.txt", "two").path, "note.txt")
        Files.saveToDownloads(context, tempFile("c.txt", "three").path, "note.txt")
        assertEquals("one", File(folder, "note.txt").readText())
        assertEquals("two", File(folder, "note (1).txt").readText())
        assertEquals("three", File(folder, "note (2).txt").readText())
    }

    @Test
    fun `saveToDownloads handles a name with no extension`() {
        val folder = Files.saveToDownloads(context, tempFile("d", "one").path, "README")
        Files.saveToDownloads(context, tempFile("e", "two").path, "README")
        Files.saveToDownloads(context, tempFile("f", "three").path, "README")
        assertEquals("one", File(folder, "README").readText())
        assertEquals("two", File(folder, "README (1)").readText())
        assertEquals("three", File(folder, "README (2)").readText())
    }

    @Test
    fun `saveToDownloads numbers a name that is only a dot`() {
        // A name that starts with a dot has an empty stem, so the numbered copy comes out
        // with a leading space (" (1).hidden"). That is what the app does today.
        val folder = Files.saveToDownloads(context, tempFile("g", "one").path, ".hidden")
        Files.saveToDownloads(context, tempFile("h", "two").path, ".hidden")
        assertEquals("one", File(folder, ".hidden").readText())
        assertTrue("the numbered copy should exist", File(folder, " (1).hidden").isFile)
        assertEquals("two", File(folder, " (1).hidden").readText())
    }

    @Test
    fun `Files open returns null for a file it cannot read`() {
        // Under Robolectric no content provider is registered, so nothing can be opened;
        // the function must swallow the failure and return null rather than throw.
        assertNull(Files.open(context, Uri.parse("content://app.homeport.nope/missing")))
        assertNull(Files.open(context, Uri.fromFile(File(context.cacheDir, "does-not-exist"))))
    }
}

// Android 10 (API 29): saveToDownloads then goes through MediaStore.Downloads instead of a folder.
@Config(sdk = [29])
@RunWith(RobolectricTestRunner::class)
class FilesMediaStoreTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    private fun tempFile(name: String, content: String): File =
        File(context.cacheDir, name).apply { writeText(content) }

    @Test
    fun `saveToDownloads on Android 10 stores the file in MediaStore Downloads`() {
        val src = tempFile("ms-src.txt", "hello media store")
        val returned = Files.saveToDownloads(context, src.path, "greeting.txt")
        assertEquals("Downloads/Homeport", returned)
        assertFalse("the temp file must be removed", src.exists())

        val cursor = context.contentResolver.query(
            MediaStore.Downloads.EXTERNAL_CONTENT_URI,
            arrayOf(MediaStore.Downloads._ID, MediaStore.Downloads.DISPLAY_NAME, MediaStore.Downloads.MIME_TYPE, MediaStore.Downloads.IS_PENDING),
            "${MediaStore.Downloads.DISPLAY_NAME} = ?", arrayOf("greeting.txt"), null,
        )
        assertNotNull("the file should be in MediaStore Downloads", cursor)
        cursor!!.use { c ->
            assertTrue("there should be one row", c.moveToFirst())
            val id = c.getLong(0)
            assertEquals("greeting.txt", c.getString(1))
            assertEquals("text/plain", c.getString(2))
            assertEquals("IS_PENDING must be cleared after saving", 0, c.getInt(3))
            context.contentResolver
                .openInputStream(ContentUris.withAppendedId(MediaStore.Downloads.EXTERNAL_CONTENT_URI, id))!!
                .use { ins -> assertEquals("hello media store", ins.readBytes().toString(Charsets.UTF_8)) }
        }
    }
}