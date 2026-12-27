package app.homeport

/**
 * What to feed the decoder, what to skip, and when to ask the PC for a full
 * picture.
 *
 * When a frame cannot be fed to the decoder it is lost, and every frame after
 * it until the next full picture builds on the missing one: the phone would
 * show grey garbage. The last good picture stays on screen instead, so: feed
 * nothing but full pictures while waiting, and ask the PC for one at most once
 * every 2 s until it is there.
 *
 * Plain logic without MediaCodec, so it can be unit tested.
 */
class FrameGate {
    /** True while a frame is lost and the next full picture is waited for. */
    var waiting = false
        private set

    private var lastAsk = 0L

    /** Whether this frame goes to the decoder. A full picture always does (and
     * ends the wait); other frames are skipped while waiting. */
    fun accept(keyframe: Boolean): Boolean {
        if (keyframe) {
            waiting = false
            return true
        }
        return !waiting
    }

    /** A frame could not be fed and is lost. Returns true only the first time,
     * so the app logs one line per loss, not one per frame. */
    fun lost(): Boolean {
        val first = !waiting
        waiting = true
        return first
    }

    /** Whether to ask the PC for a full picture now: while waiting, at most
     * once every [ASK_EVERY_MS]. */
    fun askDue(nowMs: Long): Boolean = waiting && nowMs - lastAsk >= ASK_EVERY_MS

    /** Records that a picture was asked for at [nowMs]. */
    fun asked(nowMs: Long) {
        lastAsk = nowMs
    }

    /** Forgets everything (a new session or a new decoder). */
    fun reset() {
        waiting = false
        lastAsk = 0L
    }

    companion object {
        const val ASK_EVERY_MS = 2_000L
    }
}
