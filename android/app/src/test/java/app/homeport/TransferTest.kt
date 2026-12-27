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
    fun `the words a person hears name the file and the PC`() {
        assertEquals("Sent photo.jpg to Work PC.", TransferWords.sent("photo.jpg", "Work PC"))
        assertEquals("Sent 12 files to Work PC.", TransferWords.sent(12, "Work PC"))
        assertEquals("Saved photo.jpg in Downloads/Homeport.", TransferWords.saved("photo.jpg", "Downloads/Homeport"))
        assertEquals("Saved 3 files in Downloads/Homeport.", TransferWords.saved(3, "Downloads/Homeport"))
        assertEquals("Cancelled photo.jpg.", TransferWords.cancelled("photo.jpg"))
        assertEquals("Cancelled. 1 of 50 files were sent.", TransferWords.cancelled(1, 50))
    }

    @Test
    fun `a failure is said in the words that fit it`() {
        fun out(detail: String) = TransferWords.failure("big.zip", false, detail, "Work PC")
        fun into(detail: String) = TransferWords.failure("big.zip", true, detail, "Work PC")
        assertEquals("Cancelled big.zip.", out("Cancelled on the PC"))
        // It is the receiving side that is full.
        assertEquals("There isn't enough space on the phone for big.zip.", into("No space left on device (os error 28)"))
        assertEquals("There isn't enough space on the phone for big.zip.", into("write failed: ENOSPC (No space left on device)"))
        assertEquals("There isn't enough space on Work PC for big.zip.", out("No space left on device (os error 28)"))
        assertEquals("Couldn't send big.zip: the connection to Work PC was lost.", out("connection lost: timed out"))
        assertEquals("Couldn't save big.zip: the connection to Work PC was lost.", into("The connection to the PC was lost."))
        assertEquals("Couldn't send big.zip: Work PC can't be reached. Is it on, and is Homeport running?",
            out("couldn't reach the PC (is it on, and is Homeport running?): deadline has elapsed"))
        // Anything else keeps the core's plain words, after what was meant.
        assertEquals("Couldn't send big.zip: the file was refused on the PC.", out("the file was refused on the PC."))
        assertEquals("Couldn't save big.zip: the file was refused on the PC.", into("the file was refused on the PC."))
    }

    @Test
    fun `only a broken connection counts as lost, so one bad file never costs the next one its connection`() {
        assertTrue(TransferWords.isLost("The connection to the PC was lost."))
        assertTrue(TransferWords.isLost("connection lost: timed out"))
        assertFalse(TransferWords.isLost("Cancelled on the PC"))
        assertFalse(TransferWords.isLost("No space left on device (os error 28)"))
        assertFalse(TransferWords.isLost("the PC refused the connection"))
    }

    // ------------------------------------------------------------- the batch --

    @Test
    fun `a batch is over when every file had its turn, sent or not`() {
        val b = Batch(5)
        b.sent("a"); b.failed("Couldn't send b."); b.skipped()
        assertFalse(b.over)
        assertEquals(3, b.finished)
        b.failed("Couldn't send 2 files.", 2)
        assertTrue(b.over)
        assertEquals(1, b.sent)
        assertEquals(listOf("Couldn't send b.", "Couldn't send 2 files."), b.failures)
        assertEquals("a", b.onlyName)
        assertNull("two went: no single name", Batch(2).apply { sent("a"); sent("b") }.onlyName)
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
        assertEquals(2, q.waiting())
        assertEquals(listOf("b", "c"), q.sendDrop("pc1"))
        assertEquals(0, q.waiting())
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
        BoardItem(key, "Work PC", "photo.jpg", false, done, total, 7L, key.hashCode())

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
    fun `a connection that closes takes its files off the board, and only those`() {
        TransferBoard.put(item("c1"))
        TransferBoard.put(item("c2").copy(session = 8L))
        TransferBoard.removeAll(7L)
        assertEquals(listOf("c2"), TransferBoard.list().map { it.key })
        TransferBoard.cancel("c1")   // gone from the board: does nothing, and never reaches a closed connection
        TransferBoard.removeAll(8L)
        assertTrue(TransferBoard.list().isEmpty())
    }
}
