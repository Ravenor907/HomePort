package app.homeport

/**
 * Who is working for which PC: one sender and one fetcher per PC, files added along
 * the way go to the same worker, and a worker steps down only when its PC has nothing
 * left and nobody new has asked. Kept apart from the service so the tests can drive
 * it without a phone.
 */
class TransferQueue<T> {
    private val pending = HashMap<String, MutableList<T>>()
    private val sending = HashSet<String>()
    private val fetching = HashSet<String>()
    /** PCs whose files were asked for while a fetch worker was winding down. */
    private val asked = HashSet<String>()

    /** A file was added for this PC. True when a send worker must be started. */
    fun sendAdded(pcId: String, items: List<T>): Boolean = synchronized(this) {
        pending.getOrPut(pcId) { mutableListOf() }.addAll(items)
        sending.add(pcId)
    }

    /** The next file for this PC, or null when none waits. */
    fun sendNext(pcId: String): T? = synchronized(this) {
        val q = pending[pcId]
        if (q.isNullOrEmpty()) {
            pending.remove(pcId)
            null
        } else q.removeAt(0)
    }

    /** How many files wait for their turn, for all PCs together. */
    fun waiting(): Int = synchronized(this) { pending.values.sumOf { it.size } }

    /** The files still waiting for an unreachable PC, emptied out. */
    fun sendDrop(pcId: String): List<T> = synchronized(this) {
        pending.remove(pcId).orEmpty()
    }

    /**
     * The send worker for this PC is done. True when files arrived meanwhile and a
     * fresh one must take them; the caller starts it.
     */
    fun sendDone(pcId: String): Boolean = synchronized(this) {
        sending.remove(pcId)
        if (!pending[pcId].isNullOrEmpty()) {
            sending.add(pcId)
            true
        } else {
            pending.remove(pcId)
            false
        }
    }

    /** Files were asked for on this PC. True when a fetch worker must be started. */
    fun fetchAdded(pcId: String): Boolean = synchronized(this) {
        if (fetching.add(pcId)) true else {
            asked.add(pcId)
            false
        }
    }

    /** The fetch worker for this PC is done. True when more files were asked for meanwhile. */
    fun fetchDone(pcId: String): Boolean = synchronized(this) {
        fetching.remove(pcId)
        if (asked.remove(pcId)) {
            // The fresh worker the caller starts takes the seat again, so a fetch
            // arriving in between cannot start a second one.
            fetching.add(pcId)
            true
        } else false
    }

    /** Nothing is working and nothing waits. */
    fun idle(): Boolean = synchronized(this) {
        sending.isEmpty() && fetching.isEmpty() && asked.isEmpty() && pending.isEmpty()
    }
}
