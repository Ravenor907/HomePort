package app.homeport

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FrameGateTest {
    @Test
    fun `full pictures always go to the decoder`() {
        val gate = FrameGate()
        assertTrue(gate.accept(keyframe = true))
        gate.lost()
        assertTrue(gate.accept(keyframe = true))
        assertFalse(gate.waiting)
    }

    @Test
    fun `after a loss only full pictures are fed until one arrives`() {
        val gate = FrameGate()
        assertTrue(gate.accept(keyframe = false))
        // The frame is lost: everything after it is broken until a full picture.
        assertTrue(gate.lost())
        assertFalse(gate.accept(keyframe = false))
        assertFalse(gate.accept(keyframe = false))
        // The full picture ends the wait and goes to the decoder.
        assertTrue(gate.accept(keyframe = true))
        assertFalse(gate.waiting)
        assertTrue(gate.accept(keyframe = false))
    }

    @Test
    fun `a loss is reported once, not per frame`() {
        val gate = FrameGate()
        assertTrue(gate.lost())
        assertFalse(gate.lost())
        assertFalse(gate.lost())
        // A full picture ends the wait; the next loss reports again.
        gate.accept(keyframe = true)
        assertTrue(gate.lost())
    }

    @Test
    fun `the PC is asked for a full picture at most once every 2 s`() {
        val gate = FrameGate()
        gate.lost()
        // The first ask is due right away.
        assertTrue(gate.askDue(nowMs = 10_000))
        gate.asked(10_000)
        assertFalse(gate.askDue(nowMs = 11_000))
        assertFalse(gate.askDue(nowMs = 11_999))
        assertTrue(gate.askDue(nowMs = 12_000))
        gate.asked(12_000)
        assertFalse(gate.askDue(nowMs = 13_000))
        // No asking while nothing is lost.
        val fresh = FrameGate()
        assertFalse(fresh.askDue(nowMs = 99_000))
    }

    @Test
    fun `reset forgets the wait and the last ask`() {
        val gate = FrameGate()
        gate.lost()
        gate.asked(5_000)
        gate.reset()
        assertFalse(gate.waiting)
        assertFalse(gate.askDue(nowMs = 5_000))
        assertTrue(gate.accept(keyframe = false))
    }
}
