package app.homeport

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The queue's bookkeeping, the board and the words, all without a phone. */
class TransferTest {

    // ------------------------------------------------------------- the words --

    @Test
    fun `the words a person hears are the ones the rules ask for`() {
        assertEquals("Sent photo.jpg to PC.", TransferWords.sent("photo.jpg"))
        assertEquals("Saved photo.jpg in Downloads/Homeport.", TransferWords.saved("photo.jpg"))
        assertEquals("Cancelled photo.jpg.", TransferWords.cancelled("photo.jpg"))
        assertEquals("There isn't enough space on the phone for photo.jpg.", TransferWords.noSpace("photo.jpg"))
        assertEquals("Couldn't send photo.jpg: the connection to PC was lost.", TransferWords.lostSend("photo.jpg"))
        assertEquals("Couldn't save photo.jpg: the connection to PC was lost.", TransferWords.lostFetch("photo.jpg"))
    }

    @Test
    fun `a failure is said in the words that fit it`() {
        assertEquals("Cancelled big.zip.", TransferWords.failure("big.zip", false, "Cancelled by user"))
        assertEquals("There isn't enough space on the phone for big.zip.",
            TransferWords.failure("big.zip", false, "No space left on device (os error 28)"))
        assertEquals("Couldn't send big.zip: the connection to PC was lost.",
            TransferWords.failure("big.zip", false, "the connection was reset by the peer"))
        assertEquals("Couldn't save big.zip: the connection to PC was lost.",
            TransferWords.failure("big.zip", true, "connection lost"))
        // Anything else keeps the core's plain words, prefixed by what was meant.
        assertEquals("Couldn't send big.zip: the file was refused on the PC.",
            TransferWords.failure("big.zip", false, "the file was refused on the PC."))
        assertEquals("Couldn't save big.zip: the file was refused on the PC.",
            TransferWords.failure("big.zip", true, "the file was refused on the PC."))
    }

    // ------------------------------------------------------------- the queue --

    @Test
    fun `one send worker per PC, however many files arrive`() {
        val q = TransferQueue<String>()
        assertTrue(q.sendAdded("pc1", listOf("a")))
        assertFalse("a second file must not start a second worker", q.sendAdded("pc1", listOf("b")))
        assertEquals("a", q.sendNext("pc1"))
        assertEquals("b", q.sendNext("pc1"))
        assertNull(q.sendNext("pc1"))
        assertFalse(q.sendDone("pc1"))
        assertTrue(q.idle())
    }

    @Test
    fun `files that arrive while a worker winds down get a fresh one`() {
        val q = TransferQueue<String>()
        assertTrue(q.sendAdded("pc1", listOf("a")))
        assertEquals("a", q.sendNext("pc1"))
        assertNull("the worker sees nothing left", q.sendNext("pc1"))
        // The file lands after the last take but before the worker is done: the worker
        // is still on its seat, so no second one starts; the seat passes on when it is done.
        assertFalse(q.sendAdded("pc1", listOf("b")))
        assertTrue("a fresh worker must take over", q.sendDone("pc1"))
        assertEquals("b", q.sendNext("pc1"))
        assertFalse(q.sendDone("pc1"))
        assertTrue(q.idle())
    }

    @Test
    fun `a file arriving after the worker is done starts its own worker`() {
        val q = TransferQueue<String>()
        assertTrue(q.sendAdded("pc1", listOf("a")))
        assertEquals("a", q.sendNext("pc1"))
        assertFalse(q.sendDone("pc1"))
        assertTrue(q.idle())
        assertTrue(q.sendAdded("pc1", listOf("b")))
        assertEquals("b", q.sendNext("pc1"))
        assertFalse(q.sendDone("pc1"))
        assertTrue(q.idle())
    }

    @Test
    fun `PCs do not get in each other's way`() {
        val q = TransferQueue<String>()
        assertTrue(q.sendAdded("pc1", listOf("a")))
        assertTrue("another PC gets its own worker", q.sendAdded("pc2", listOf("b")))
        assertFalse(q.idle())
        assertEquals("a", q.sendNext("pc1"))
        assertEquals("b", q.sendNext("pc2"))
        q.sendDone("pc1")
        assertFalse("pc2's worker is still on its seat", q.idle())
        q.sendDone("pc2")
        assertTrue(q.idle())
    }

    @Test
    fun `an unreachable PC gives its waiting files back`() {
        val q = TransferQueue<String>()
        q.sendAdded("pc1", listOf("a", "b", "c"))
        assertEquals("a", q.sendNext("pc1"))
        assertEquals(listOf("b", "c"), q.sendDrop("pc1"))
        assertFalse(q.sendDone("pc1"))
        assertTrue(q.idle())
    }

    @Test
    fun `one fetch worker per PC, and files asked for meanwhile get a round`() {
        val q = TransferQueue<String>()
        assertTrue(q.fetchAdded("pc1"))
        assertFalse("a second ask must not start a second worker", q.fetchAdded("pc1"))
        assertTrue("the ask that landed mid-round must be answered", q.fetchDone("pc1"))
        assertFalse("the fresh worker is still on its seat", q.idle())
        assertFalse(q.fetchDone("pc1"))
        assertTrue(q.idle())
    }

    @Test
    fun `a fetch arriving while a fetch worker winds down gets a round of its own`() {
        val q = TransferQueue<String>()
        assertTrue(q.fetchAdded("pc1"))        // worker up
        assertFalse(q.fetchAdded("pc1"))       // asked: the worker is up, no second one
        assertTrue(q.fetchDone("pc1"))         // the ask gets a fresh worker
        assertFalse("the fresh worker holds the seat", q.fetchAdded("pc1"))
        assertTrue(q.fetchDone("pc1"))         // that ask gets a fresh worker too
        assertFalse(q.fetchDone("pc1"))
        assertTrue(q.idle())
    }

    // -------------------------------------------------------------- the board --

    private fun item(key: String, done: Long = 0, total: Long = 100) =
        BoardItem(key, "pc1", "Work PC", "photo.jpg", false, done, total, 7L, key.hashCode())

    @Test
    fun `the board holds what is on its way and updates it`() {
        TransferBoard.put(item("k1", 0, 100))
        TransferBoard.put(item("k2", 0, 50))
        assertEquals(2, TransferBoard.list().size)
        TransferBoard.progress("k1", 40, 100)
        assertEquals(40L, TransferBoard.get("k1")!!.done)
        TransferBoard.remove("k1")
        assertNull(TransferBoard.get("k1"))
        assertEquals(1, TransferBoard.list().size)
        TransferBoard.remove("k2")
        assertTrue(TransferBoard.list().isEmpty())
    }

    @Test
    fun `whoever watches the board gets told when it changes`() {
        var told = 0
        val watch: () -> Unit = { told++ }
        TransferBoard.observe(watch)
        TransferBoard.put(item("w1"))
        TransferBoard.progress("w1", 10, 100)
        TransferBoard.remove("w1")
        TransferBoard.stopObserving(watch)
        TransferBoard.put(item("w2"))
        assertEquals("only the three changes while watching", 3, told)
        TransferBoard.remove("w2")
    }

    @Test
    fun `finished files are remembered for a screen that stayed open, and never grow without end`() {
        TransferBoard.takeFinished()   // start clean
        TransferBoard.noteFinished("Sent a to PC.", true)
        TransferBoard.noteFinished("Couldn't send b: the PC could not be reached.", false)
        val got = TransferBoard.takeFinished()
        assertEquals(2, got.size)
        assertEquals("Sent a to PC." to true, got[0])
        assertEquals("Couldn't send b: the PC could not be reached." to false, got[1])
        assertTrue("taking empties it", TransferBoard.takeFinished().isEmpty())
        repeat(80) { TransferBoard.noteFinished("x", true) }
        assertEquals("capped", 50, TransferBoard.takeFinished().size)
    }
}