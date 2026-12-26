package app.homeport

import android.content.Context
import android.util.Base64
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class StoreTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    @Test
    fun `pairing a PC again renames it and keeps what was learned about it`() {
        val store = Store(context)
        store.savePc(Pc("a", "Old name"))
        store.setMacs("a", "00:11:22:33:44:55")
        store.savePc(Pc("a", "New name"))
        assertEquals(listOf(Pc("a", "New name", macs = "00:11:22:33:44:55")), store.pcs())
    }

    @Test
    fun `a fresh store has no PCs and no helpers`() {
        val store = Store(context)
        assertEquals(emptyList<Pc>(), store.pcs())
        assertEquals(emptyList<Helper>(), store.helpers())
    }

    @Test
    fun `saving PCs keeps the order they were added in`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        store.savePc(Pc("b", "Beta"))
        store.savePc(Pc("c", "Gamma"))
        assertEquals(listOf("a", "b", "c"), store.pcs().map { it.id })
    }

    @Test
    fun `a saved PC round-trips with its defaults`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        assertEquals(listOf(Pc("a", "Alpha", lastUsed = 0, macs = "", lastOnline = 0, addrs = "")), store.pcs())
    }

    @Test
    fun `renamePc changes the name and keeps everything else`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha", macs = "mac", addrs = "addr", lastUsed = 5))
        store.renamePc("a", "Renamed")
        assertEquals(listOf(Pc("a", "Renamed", lastUsed = 5, macs = "mac", addrs = "addr")), store.pcs())
    }

    @Test
    fun `removePc drops only that PC and keeps the order of the rest`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        store.savePc(Pc("b", "Beta"))
        store.savePc(Pc("c", "Gamma"))
        store.removePc("b")
        assertEquals(listOf("a", "c"), store.pcs().map { it.id })
    }

    @Test
    fun `removing or renaming an unknown PC changes nothing`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        store.removePc("nope")
        store.renamePc("nope", "Ghost")
        assertEquals(listOf(Pc("a", "Alpha")), store.pcs())
    }

    @Test
    fun `setMacs remembers the cards but ignores blank, unknown and unchanged values`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        store.setMacs("a", "00:11:22:33:44:55")
        assertEquals("00:11:22:33:44:55", store.pcs().single().macs)
        // Blank is ignored.
        store.setMacs("a", "   ")
        assertEquals("00:11:22:33:44:55", store.pcs().single().macs)
        // An unknown PC is not created.
        store.setMacs("ghost", "ff:ee")
        assertEquals(1, store.pcs().size)
        // Setting the same value again is fine.
        store.setMacs("a", "00:11:22:33:44:55")
        assertEquals("00:11:22:33:44:55", store.pcs().single().macs)
    }

    @Test
    fun `setAddrs remembers the addresses but ignores blank and unknown`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        store.setAddrs("a", "192.168.1.5:22")
        assertEquals("192.168.1.5:22", store.pcs().single().addrs)
        store.setAddrs("a", "")
        assertEquals("192.168.1.5:22", store.pcs().single().addrs)
        store.setAddrs("ghost", "10.0.0.1:22")
        assertEquals(1, store.pcs().size)
    }

    @Test
    fun `markUsed stamps both lastUsed and lastOnline with about now`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha"))
        val before = System.currentTimeMillis()
        store.markUsed("a")
        val after = System.currentTimeMillis()
        val pc = store.pcs().single()
        assertTrue("lastUsed $pc not in [$before, $after]", pc.lastUsed in before..after)
        assertTrue("lastOnline $pc not in [$before, $after]", pc.lastOnline in before..after)
    }

    @Test
    fun `setOnline stamps lastOnline and leaves lastUsed alone`() {
        val store = Store(context)
        store.savePc(Pc("a", "Alpha", lastUsed = 7))
        store.setOnline("a", 123456789L)
        val pc = store.pcs().single()
        assertEquals(123456789L, pc.lastOnline)
        assertEquals(7, pc.lastUsed)
    }

    @Test
    fun `setOnline without a time stamps lastOnline with about now`() {
        // The app calls setOnline(id) with no time, so the default must be "now".
        val store = Store(context)
        store.savePc(Pc("a", "Alpha", lastUsed = 7))
        val before = System.currentTimeMillis()
        store.setOnline("a")
        val after = System.currentTimeMillis()
        val pc = store.pcs().single()
        assertTrue("lastOnline $pc not in [$before, $after]", pc.lastOnline in before..after)
        assertEquals(7, pc.lastUsed)
    }

    @Test
    fun `secretKey returns the stored key without generating a new one`() {
        // With a key already in prefs, secretKey must decode and return it (never reaching the
        // native key generator). This pins the "stored key" branch.
        val store = Store(context)
        val expected = ByteArray(32) { (it + 1).toByte() }
        store.prefs.edit().putString("key", Base64.encodeToString(expected, Base64.NO_WRAP)).apply()
        assertArrayEquals(expected, store.secretKey())
    }

    @Test
    fun `wake helpers are added, replaced on re-save and removed`() {
        val store = Store(context)
        store.saveHelper(Helper("h1", "Living room TV"))
        store.saveHelper(Helper("h2", "Office box"))
        assertEquals(listOf(Helper("h1", "Living room TV"), Helper("h2", "Office box")), store.helpers())
        // Re-saving the same id replaces it.
        store.saveHelper(Helper("h1", "Big TV"))
        assertEquals(listOf(Helper("h1", "Big TV"), Helper("h2", "Office box")), store.helpers())
        store.removeHelper("h1")
        assertEquals(listOf(Helper("h2", "Office box")), store.helpers())
        // Removing an unknown helper changes nothing.
        store.removeHelper("ghost")
        assertEquals(listOf(Helper("h2", "Office box")), store.helpers())
    }

    @Test
    fun `settings start at their documented defaults`() {
        val store = Store(context)
        assertEquals(12000, store.kbps)
        assertEquals(60, store.fps)
        assertEquals(false, store.touchMode)
        assertEquals(0.875f, store.pointerSpeed, 0f)
        assertEquals(0.4f, store.scrollSpeed, 0f)
        assertEquals(true, store.scrollInverted)
        assertEquals(false, store.fixedCursor)
        assertEquals(true, store.confirmWake)
        assertEquals(false, store.appLock)
        assertEquals(false, store.gestureHelpSeen)
        assertEquals(0L, store.clipSyncedAt)
        assertEquals(true, store.mutePc)
        assertEquals(true, store.autoUpdate)
        assertEquals(0L, store.lastUpdateCheck)
        assertEquals(true, store.showLatency)
        assertEquals(true, store.autoKeyboard)
        assertEquals(true, store.autoMic)
        assertEquals(0.5f, store.handleYFraction, 0f)
    }

    @Test
    fun `a changed setting is read back by a new Store on the same context`() {
        val store = Store(context)
        store.kbps = 4000
        store.fps = 30
        store.touchMode = true
        store.pointerSpeed = 1.5f
        store.scrollInverted = false
        store.handleYFraction = 0.25f
        store.clipSyncedAt = 999L
        // A second Store sees the same prefs.
        val again = Store(context)
        assertEquals(4000, again.kbps)
        assertEquals(30, again.fps)
        assertEquals(true, again.touchMode)
        assertEquals(1.5f, again.pointerSpeed, 0f)
        assertEquals(false, again.scrollInverted)
        assertEquals(0.25f, again.handleYFraction, 0f)
        assertEquals(999L, again.clipSyncedAt)
    }
}