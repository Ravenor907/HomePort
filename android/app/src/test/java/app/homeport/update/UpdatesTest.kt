package app.homeport.update

import com.sun.net.httpserver.HttpServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.io.File
import java.io.IOException
import java.net.InetSocketAddress
import java.security.MessageDigest

// Robolectric so the real org.json (from android-all) is on the classpath, not the stubbed
// android.jar one; the rest (HTTP, files, digests) is plain JVM.
@RunWith(RobolectricTestRunner::class)
class UpdatesTest {
    private var server: StubServer? = null
    private val tempDirs = mutableListOf<File>()

    @After
    fun tearDown() {
        server?.stop()
        server = null
        tempDirs.forEach { it.deleteRecursively() }
        tempDirs.clear()
    }

    private fun tempDir(name: String): File =
        File.createTempFile("hpupd", name).apply { delete(); mkdirs() }.also { tempDirs.add(it) }

    private fun sha256(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    private fun startServer(status: Int, body: ByteArray): StubServer {
        val s = StubServer(status, body).also { it.start() }
        server = s
        return s
    }

    private fun startServer(status: Int, body: ByteArray, declaredLength: Long): StubServer {
        val s = StubServer(status, body, declaredLength).also { it.start() }
        server = s
        return s
    }

    /** A tiny HTTP server on 127.0.0.1 that returns a fixed status and body. */
    private class StubServer(val status: Int, val body: ByteArray, val declaredLength: Long? = null) {
        @Volatile var requests = 0
        private var http: HttpServer? = null
        val baseUrl: String get() = "http://127.0.0.1:${http!!.address.port}"

        fun start() {
            val s = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0)
            s.createContext("/") { ex ->
                requests++
                if (status in 200..299) {
                    ex.sendResponseHeaders(status, declaredLength ?: body.size.toLong())
                    ex.responseBody.use { it.write(body) }
                } else {
                    ex.sendResponseHeaders(status, -1)
                    ex.responseBody.close()
                }
            }
            s.start()
            http = s
        }

        fun stop() { http?.stop(0) }
    }

    // ---- isNewer ----

    @Test
    fun `isNewer compares the numbers between dots`() {
        assertTrue(Updates.isNewer("0.10", "0.9"))
        assertFalse(Updates.isNewer("0.9", "0.10"))
        assertFalse(Updates.isNewer("1.0", "1.0"))
        assertTrue(Updates.isNewer("0.20", "0.19"))
        assertFalse(Updates.isNewer("0.19", "0.20"))
    }

    @Test
    fun `isNewer ignores a leading v and surrounding spaces`() {
        assertTrue(Updates.isNewer("v0.20", "0.19"))
        assertTrue(Updates.isNewer(" 0.20 ", "0.19"))
        assertFalse(Updates.isNewer("v0.20", "v0.20"))
    }

    @Test
    fun `isNewer treats missing parts as zero`() {
        assertFalse(Updates.isNewer("1.2", "1.2.0"))
        assertTrue(Updates.isNewer("1.2.1", "1.2"))
        assertFalse(Updates.isNewer("1.2", "1.2.1"))
    }

    @Test
    fun `isNewer only reads the digits at the start of each part`() {
        // "0.9-beta" reads as 0.9, so 1.0 is newer.
        assertTrue(Updates.isNewer("1.0", "0.9-beta"))
        assertFalse(Updates.isNewer("0.9", "0.9-beta"))
    }

    @Test
    fun `isNewer really compares a v-prefixed version whose first number is not zero`() {
        // The leading "v" must be stripped before the numbers are compared. If it were not,
        // "v1.0" would read as 0.0 and the comparison would go the wrong way.
        assertTrue(Updates.isNewer("v1.0", "0.9"))
        assertFalse(Updates.isNewer("v0.9", "v1.0"))
        // A v-prefixed and a plain version of the same number are equal.
        assertFalse(Updates.isNewer("v1.2.3", "1.2.3"))
        assertFalse(Updates.isNewer("1.2.3", "v1.2.3"))
        // The tail decides when the head matches.
        assertTrue(Updates.isNewer("1.2.4", "v1.2.3"))
        assertFalse(Updates.isNewer("v1.2.3", "1.2.4"))
    }

    // ---- latest ----

    @Test
    fun `latest reads a good manifest`() {
        val sha = "a".repeat(64)
        val json = """{"version":"0.21","notes":"what's new","phone":{"url":"http://example/app.apk","sha256":"$sha"}}"""
        val s = startServer(200, json.toByteArray())
        val r = Updates.latest(s.baseUrl + "/latest.json", "phone")
        assertEquals("0.21", r.version)
        assertEquals("what's new", r.notes)
        assertEquals("http://example/app.apk", r.url)
        assertEquals(sha, r.sha256)
    }

    @Test
    fun `latest lowercases and trims the checksum`() {
        val sha = "A".repeat(64)
        val json = """{"version":"1","phone":{"url":"http://e/a.apk","sha256":"  $sha  "}}"""
        val s = startServer(200, json.toByteArray())
        val r = Updates.latest(s.baseUrl, "phone")
        assertEquals(sha.lowercase(), r.sha256)
    }

    @Test
    fun `latest throws when the part is missing`() {
        val json = """{"version":"1","notes":""}"""
        val s = startServer(200, json.toByteArray())
        try {
            Updates.latest(s.baseUrl, "phone")
            fail("expected an IOException for a missing part")
        } catch (e: IOException) {
            assertTrue(e.message!!.isNotEmpty())
        }
    }

    @Test
    fun `latest throws when the checksum is not 64 hex chars`() {
        val json = """{"version":"1","phone":{"url":"http://e/a.apk","sha256":"deadbeef"}}"""
        val s = startServer(200, json.toByteArray())
        try {
            Updates.latest(s.baseUrl, "phone")
            fail("expected an IOException for a bad checksum")
        } catch (e: IOException) {
            assertTrue(e.message!!.isNotEmpty())
        }
    }

    @Test
    fun `latest throws when the checksum is one character short or long`() {
        // 63 and 65 hex characters must both be rejected, not just a wildly wrong one.
        for (len in intArrayOf(63, 65)) {
            val sha = "a".repeat(len)
            val json = """{"version":"1","phone":{"url":"http://e/a.apk","sha256":"$sha"}}"""
            val s = startServer(200, json.toByteArray())
            try {
                Updates.latest(s.baseUrl, "phone")
                fail("expected an IOException for a $len character checksum")
            } catch (e: IOException) {
                assertTrue(e.message!!.isNotEmpty())
            } finally {
                s.stop()
            }
        }
    }

    @Test
    fun `latest throws when the 64 character checksum holds a non-hex digit`() {
        // Exactly 64 characters but a 'g' in the middle: still not a valid SHA-256.
        val sha = "a".repeat(32) + "g" + "a".repeat(31)
        assertEquals(64, sha.length)
        val json = """{"version":"1","phone":{"url":"http://e/a.apk","sha256":"$sha"}}"""
        val s = startServer(200, json.toByteArray())
        try {
            Updates.latest(s.baseUrl, "phone")
            fail("expected an IOException for a non-hex checksum")
        } catch (e: IOException) {
            assertTrue(e.message!!.isNotEmpty())
        }
    }

    @Test
    fun `latest accepts a mixed-case 64 character checksum and lowercases it`() {
        // 64 valid hex characters in mixed case must be accepted and normalised to lower case.
        val sha = "A1B2C3D4E5F6".repeat(5) + "abcd"
        assertEquals(64, sha.length)
        val json = """{"version":"1","phone":{"url":"http://e/a.apk","sha256":"$sha"}}"""
        val s = startServer(200, json.toByteArray())
        val r = Updates.latest(s.baseUrl, "phone")
        assertEquals(sha.lowercase(), r.sha256)
    }

    @Test
    fun `latest throws when the manifest is too large`() {
        val big = ByteArray(70 * 1024) { b -> (b % 256).toByte() } // over the 64 KiB cap
        val s = startServer(200, big)
        try {
            Updates.latest(s.baseUrl, "phone")
            fail("expected an IOException for an oversized manifest")
        } catch (e: IOException) {
            assertTrue(e.message!!.contains("too large"))
        }
    }

    @Test
    fun `latest throws when the manifest is one byte over the 64 KiB cap`() {
        // Pins the exact MAX_MANIFEST boundary from above: 64 KiB + 1 byte must be refused.
        val big = ByteArray(64 * 1024 + 1)
        val s = startServer(200, big)
        try {
            Updates.latest(s.baseUrl, "phone")
            fail("expected an IOException for a manifest one byte over the cap")
        } catch (e: IOException) {
            assertTrue(e.message!!.contains("too large"))
        }
    }

    @Test
    fun `latest throws a plain-words reason on a 404`() {
        val s = startServer(404, ByteArray(0))
        try {
            Updates.latest(s.baseUrl, "phone")
            fail("expected an IOException for a 404")
        } catch (e: IOException) {
            assertTrue(e.message!!.contains("couldn't reach"))
        }
    }

    // ---- apkFile and isReady ----

    @Test
    fun `apkFile names the file after the version`() {
        val dir = tempDir("apk")
        val r = Release("0.21", "", "http://e/a.apk", "a".repeat(64))
        assertEquals("Homeport-update-0.21.apk", Updates.apkFile(dir, r).name)
    }

    @Test
    fun `isReady is true only when the file exists and matches the checksum`() {
        val dir = tempDir("ready")
        val content = "hello".toByteArray()
        val sha = sha256(content)
        val r = Release("1", "", "http://e/a.apk", sha)
        val f = File(dir, "a.apk")
        // Missing file: not ready.
        assertFalse(Updates.isReady(f, r))
        // Right content: ready.
        f.writeBytes(content)
        assertTrue(Updates.isReady(f, r))
        // Wrong checksum: not ready.
        assertFalse(Updates.isReady(f, Release("1", "", "http://e/a.apk", "0".repeat(64))))
    }

    // ---- download ----

    @Test
    fun `download fetches the apk and checks it`() {
        val apk = ByteArray(1000) { it.toByte() }
        val sha = sha256(apk)
        val s = startServer(200, apk)
        val dir = tempDir("dl")
        val r = Release("0.21", "", s.baseUrl + "/a.apk", sha)
        val result = Updates.download(r, dir)
        assertEquals("Homeport-update-0.21.apk", result.name)
        assertTrue(result.isFile)
        org.junit.Assert.assertArrayEquals(apk, result.readBytes())
        assertTrue(Updates.isReady(result, r))
        assertEquals(1, s.requests)
    }

    @Test
    fun `download throws on a wrong checksum and leaves nothing behind`() {
        val apk = ByteArray(1000) { it.toByte() }
        val s = startServer(200, apk)
        val dir = tempDir("dlbad")
        val r = Release("0.21", "", s.baseUrl + "/a.apk", "0".repeat(64))
        try {
            Updates.download(r, dir)
            fail("expected an IOException for a wrong checksum")
        } catch (e: IOException) {
            assertTrue(e.message!!.contains("damaged"))
        }
        // The partial file and the destination must not survive.
        assertFalse(File(dir, "Homeport-update.part").exists())
        assertFalse(File(dir, "Homeport-update-0.21.apk").exists())
    }

    @Test
    fun `download returns an existing good file without touching the network`() {
        val apk = ByteArray(1000) { it.toByte() }
        val sha = sha256(apk)
        val dir = tempDir("dlexist")
        val dest = File(dir, "Homeport-update-0.21.apk")
        dest.writeBytes(apk)
        // A dead address: if the code tried to download it would fail.
        val r = Release("0.21", "", "http://127.0.0.1:1/a.apk", sha)
        val result = Updates.download(r, dir)
        assertEquals(dest, result)
    }

    @Test
    fun `download removes older Homeport downloads but keeps other files`() {
        val apk = ByteArray(1000) { it.toByte() }
        val sha = sha256(apk)
        val s = startServer(200, apk)
        val dir = tempDir("dlold")
        File(dir, "Homeport-update-0.19.apk").writeBytes(byteArrayOf(1))
        File(dir, "Homeport-update.part").writeBytes(byteArrayOf(2))
        File(dir, "keep-me.txt").writeBytes(byteArrayOf(3))
        val r = Release("0.21", "", s.baseUrl + "/a.apk", sha)
        val result = Updates.download(r, dir)
        assertFalse(File(dir, "Homeport-update-0.19.apk").exists())
        assertFalse(File(dir, "Homeport-update.part").exists())
        assertTrue(File(dir, "keep-me.txt").exists())
        assertEquals("Homeport-update-0.21.apk", result.name)
    }

    @Test
    fun `download reports progress as it goes`() {
        val apk = ByteArray(600 * 1024) { it.toByte() }
        val sha = sha256(apk)
        val s = startServer(200, apk)
        val dir = tempDir("dlprog")
        val r = Release("0.21", "", s.baseUrl + "/a.apk", sha)
        val calls = mutableListOf<Pair<Long, Long>>()
        Updates.download(r, dir) { done, total -> calls.add(done to total) }
        assertTrue("expected at least one progress callback", calls.isNotEmpty())
        // The last callback reports the whole file.
        assertEquals(apk.size.toLong() to apk.size.toLong(), calls.last())
        // At least one callback happened before the download was complete.
        assertTrue("expected an in-flight progress callback", calls.any { it.first < apk.size.toLong() })
    }

    @Test
    fun `download replaces a damaged file already under the right name`() {
        val apk = ByteArray(1000) { it.toByte() }
        val sha = sha256(apk)
        val s = startServer(200, apk)
        val dir = tempDir("dldamaged")
        // A damaged file already sits under the exact name this release wants.
        val dest = File(dir, "Homeport-update-0.21.apk")
        dest.writeBytes(ByteArray(1000) { 9 })
        val r = Release("0.21", "", s.baseUrl + "/a.apk", sha)
        val result = Updates.download(r, dir)
        // It must not be reused; the good apk is fetched and its checksum matches.
        assertEquals("Homeport-update-0.21.apk", result.name)
        org.junit.Assert.assertArrayEquals(apk, result.readBytes())
        assertTrue(Updates.isReady(result, r))
        assertEquals("the network really should have been used", 1, s.requests)
    }

    @Test
    fun `download refuses an apk whose declared size is over the 300 MB cap`() {
        // The server declares a Content-Length over MAX_APK but sends almost no body.
        // download must refuse from the header before reading any of it.
        val tiny = ByteArray(16) { it.toByte() }
        val overCap = 300L * 1024 * 1024 + 1
        val s = startServer(200, tiny, overCap)
        val dir = tempDir("dlbig")
        val r = Release("0.21", "", s.baseUrl + "/a.apk", "0".repeat(64))
        try {
            Updates.download(r, dir)
            fail("expected an IOException for an apk over the size cap")
        } catch (e: IOException) {
            assertTrue(e.message!!.contains("unexpectedly large"))
        }
        // Nothing was kept behind.
        assertFalse(File(dir, "Homeport-update-0.21.apk").exists())
        assertFalse(File(dir, "Homeport-update.part").exists())
    }
}