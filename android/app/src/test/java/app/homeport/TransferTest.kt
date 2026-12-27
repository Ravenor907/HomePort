package app.homeport

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The board and the words, without a phone. */
class TransferTest {

    // ------------------------------------------------------------- the words --

    @Test
    fun `the words a person hears name the file and the PC`() {
        assertEquals("Sent photo.jpg to Work PC.", TransferWords.sent(listOf("photo.jpg"), "Work PC"))
        assertEquals("Sent 2 files to Work PC.", TransferWords.sent(listOf("a", "b"), "Work PC"))
        assertEquals("Saved photo.jpg in Downloads/Homeport.", TransferWords.saved(listOf("photo.jpg"), "Downloads/Homeport"))
        assertEquals("Saved 3 files in Downloads/Homeport.", TransferWords.saved(listOf("a", "b", "c"), "Downloads/Homeport"))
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

    // -------------------------------------------------------------- the board --

    private fun item(id: Int, session: Long = 7L) = BoardItem("Work PC", "photo.jpg", false, 0, 100, session, id)
    private fun ids() = TransferBoard.list().map { it.id }

    @Test
    fun `the board holds what is on its way and updates it`() {
        TransferBoard.put(item(1))
        TransferBoard.put(item(2))
        TransferBoard.put(item(1).copy(done = 40))
        assertEquals("the same file moves on, it is not a new one", listOf(1, 2), ids())
        assertEquals(40, TransferBoard.list()[0].percent)
        TransferBoard.remove(7L, 1)
        assertEquals(listOf(2), ids())
        TransferBoard.remove(7L, 2)
        assertTrue(TransferBoard.list().isEmpty())
    }

    @Test
    fun `whoever watches the board gets told when it changes`() {
        var told = 0
        val watch: () -> Unit = { told++ }
        TransferBoard.observe(watch)
        TransferBoard.put(item(1))
        TransferBoard.put(item(1).copy(done = 10))
        TransferBoard.remove(7L, 1)
        TransferBoard.stopObserving(watch)
        TransferBoard.put(item(2))
        assertEquals("only the three changes while watching", 3, told)
        TransferBoard.remove(7L, 2)
    }

    @Test
    fun `a connection that closes takes its files off the board, and only those`() {
        TransferBoard.put(item(1))
        TransferBoard.put(item(1, session = 8L))
        TransferBoard.remove(7L)
        assertEquals(listOf(8L), TransferBoard.list().map { it.session })
        TransferBoard.cancel(7L, 1)   // gone from the board: does nothing, and never reaches a closed connection
        TransferBoard.remove(8L)
        assertTrue(TransferBoard.list().isEmpty())
    }
}
