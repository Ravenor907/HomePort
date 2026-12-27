package app.homeport

import android.content.Context
import android.view.MotionEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class GesturesTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    // Recorded output events.
    private sealed class Ev
    private data class Mv(val dx: Float, val dy: Float) : Ev()
    private data class MvTo(val x: Float, val y: Float) : Ev()
    private data class Btn(val code: Int, val down: Boolean) : Ev()
    private data class Sc(val dx: Float, val dy: Float) : Ev()
    private data class Zm(val factor: Float, val fx: Float, val fy: Float, val px: Float, val py: Float) : Ev()
    private data class Lp(val start: Boolean) : Ev()
    private object Td : Ev()
    private data class Tu(val wasDrag: Boolean) : Ev()

    private class RecOut(private var zoomed: Boolean = false) : Gestures.Output {
        val events = mutableListOf<Ev>()
        override fun move(dx: Float, dy: Float) { events.add(Mv(dx, dy)) }
        override fun moveTo(viewX: Float, viewY: Float) { events.add(MvTo(viewX, viewY)) }
        override fun button(code: Int, pressed: Boolean) { events.add(Btn(code, pressed)) }
        override fun scroll(dx: Float, dy: Float) { events.add(Sc(dx, dy)) }
        override fun zoom(factor: Float, focusX: Float, focusY: Float, panX: Float, panY: Float) {
            events.add(Zm(factor, focusX, focusY, panX, panY))
        }
        override fun isZoomed(): Boolean = zoomed
        fun setZoomed(z: Boolean) { zoomed = z }
        /** False: enlarged, but no taller than the phone's screen (upright, filled). */
        var roomUpDown = true
        override fun canMoveUpDown(): Boolean = zoomed && roomUpDown
        override fun longPressTimer(start: Boolean) { events.add(Lp(start)) }
        override fun touchDown() { events.add(Td) }
        override fun touchesUp(wasDrag: Boolean) { events.add(Tu(wasDrag)) }
    }

    private val T0 = 1000L

    /** Builds a MotionEvent with the given pointers; pointer i sits at pts[i]. */
    private fun ev(downTime: Long, eventTime: Long, action: Int, vararg pts: Pair<Float, Float>): MotionEvent {
        val count = pts.size
        val props = Array(count) { i ->
            MotionEvent.PointerProperties().apply { id = i; toolType = MotionEvent.TOOL_TYPE_FINGER }
        }
        val coords = Array(count) { i ->
            MotionEvent.PointerCoords().apply { x = pts[i].first; y = pts[i].second }
        }
        val actionIndex = if (action == MotionEvent.ACTION_POINTER_DOWN || action == MotionEvent.ACTION_POINTER_UP) count - 1 else 0
        return MotionEvent.obtain(downTime, eventTime, action, count, props, coords, 0, 0, 1f, 1f, 0, 0, 0, actionIndex)
    }

    private fun List<Ev>.buttons() = filterIsInstance<Btn>()
    private fun List<Ev>.moves() = filterIsInstance<Mv>()
    private fun List<Ev>.moveTos() = filterIsInstance<MvTo>()
    private fun List<Ev>.scrolls() = filterIsInstance<Sc>()
    private fun List<Ev>.zooms() = filterIsInstance<Zm>()

    private fun trackpad(out: RecOut = RecOut()) = Gestures(context, out).also { it.touchMode = false }
    private fun touch(out: RecOut) = Gestures(context, out).also { it.touchMode = true }

    // ================= Trackpad mode =================

    @Test
    fun `trackpad tap is a left click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))
        assertTrue(out.events.contains(Td))
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
        assertTrue("a tap must not move the pointer", out.events.moves().isEmpty())
        assertTrue(out.events.contains(Tu(false)))
    }

    @Test
    fun `trackpad slow press does not click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // Held well past the 220 ms tap timeout, then released without moving.
        g.onTouch(ev(T0, T0 + 400, MotionEvent.ACTION_UP, 100f to 100f))
        assertTrue("a slow press must not click", out.events.buttons().isEmpty())
        assertTrue(out.events.contains(Tu(false)))
    }

    @Test
    fun `trackpad tap one millisecond under the timeout still clicks`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 219 ms is still under the 220 ms tap timeout, so this is a tap.
        g.onTouch(ev(T0, T0 + 219, MotionEvent.ACTION_UP, 100f to 100f))
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
    }

    @Test
    fun `trackpad tap one millisecond over the timeout does not click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 220 ms is not under the 220 ms tap timeout, so this is no longer a tap.
        g.onTouch(ev(T0, T0 + 220, MotionEvent.ACTION_UP, 100f to 100f))
        assertTrue("a press of 220 ms must not click", out.events.buttons().isEmpty())
    }

    @Test
    fun `trackpad small wobble during a tap still clicks`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 5 px of travel is under the 8 px young-move threshold, so it is still a tap.
        g.onTouch(ev(T0, T0 + 40, MotionEvent.ACTION_MOVE, 105f to 100f))
        g.onTouch(ev(T0, T0 + 80, MotionEvent.ACTION_UP, 105f to 100f))
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
        assertTrue("a wobble below the threshold must not move the pointer", out.events.moves().isEmpty())
    }

    @Test
    fun `trackpad wobble of exactly the young-move threshold still clicks`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // Exactly 8 px of travel: the check is "over the threshold", so this is still a tap.
        g.onTouch(ev(T0, T0 + 40, MotionEvent.ACTION_MOVE, 108f to 100f))
        g.onTouch(ev(T0, T0 + 80, MotionEvent.ACTION_UP, 108f to 100f))
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
        assertTrue("8 px of travel must not move the pointer", out.events.moves().isEmpty())
    }

    @Test
    fun `trackpad wobble one pixel over the young-move threshold moves instead of clicking`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 9 px of travel is over the 8 px threshold, so the pointer moves and it is no longer a tap.
        g.onTouch(ev(T0, T0 + 40, MotionEvent.ACTION_MOVE, 109f to 100f))
        g.onTouch(ev(T0, T0 + 80, MotionEvent.ACTION_UP, 109f to 100f))
        assertTrue("9 px of travel must move the pointer", out.events.moves().isNotEmpty())
        assertTrue("a wobble over the threshold must not click", out.events.buttons().isEmpty())
    }

    @Test
    fun `trackpad slide moves the pointer and does not click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 30 px of travel is over the 8 px threshold, so the pointer moves.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 130f to 100f))
        g.onTouch(ev(T0, T0 + 120, MotionEvent.ACTION_UP, 130f to 100f))
        assertTrue("a slide must move the pointer", out.events.moves().isNotEmpty())
        assertTrue("the move should be to the right", out.events.moves().first().dx > 0f)
        assertTrue("a slide must not click", out.events.buttons().isEmpty())
        assertTrue(out.events.contains(Tu(false)))
    }

    @Test
    fun `trackpad an old touch moves on even a small slide`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // First move arrives after the tap timeout, so the 2 px old-move threshold applies.
        g.onTouch(ev(T0, T0 + 300, MotionEvent.ACTION_MOVE, 106f to 100f))
        g.onTouch(ev(T0, T0 + 360, MotionEvent.ACTION_UP, 106f to 100f))
        assertTrue("an old touch should move on a small slide", out.events.moves().isNotEmpty())
        assertTrue(out.events.buttons().isEmpty())
    }

    @Test
    fun `trackpad an old touch with no travel does not move or click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // An old touch (past the tap timeout) that never moves: no pointer move, and no click
        // because the press is too slow to be a tap.
        g.onTouch(ev(T0, T0 + 300, MotionEvent.ACTION_MOVE, 100f to 100f))
        g.onTouch(ev(T0, T0 + 360, MotionEvent.ACTION_UP, 100f to 100f))
        assertTrue("an unmoved old touch must not move the pointer", out.events.moves().isEmpty())
        assertTrue("a slow unmoved press must not click", out.events.buttons().isEmpty())
    }

    @Test
    fun `trackpad double tap and drag drags with the left button`() {
        val out = RecOut()
        val g = trackpad(out)
        // First tap.
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))
        // Second tap lands within the 300 ms double-tap window at the same spot, then drags.
        g.onTouch(ev(T0, T0 + 150, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 200, MotionEvent.ACTION_MOVE, 140f to 100f))
        g.onTouch(ev(T0, T0 + 260, MotionEvent.ACTION_UP, 140f to 100f))
        // The first tap clicked; the drag presses then releases the left button.
        val b = out.events.buttons()
        assertEquals(Btn(Core.BTN_LEFT, true), b[0])
        assertEquals(Btn(Core.BTN_LEFT, false), b[1])
        assertEquals(Btn(Core.BTN_LEFT, true), b[2])
        assertEquals(Btn(Core.BTN_LEFT, false), b[3])
        assertEquals(4, b.size)
        assertTrue("the drag should move the pointer", out.events.moves().isNotEmpty())
        assertTrue(out.events.contains(Tu(true)))
    }

    @Test
    fun `trackpad double tap and drag starts one millisecond inside the window`() {
        val out = RecOut()
        val g = trackpad(out)
        // First tap.
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))
        // Second tap lands 299 ms after the first tap lifted, just inside the 300 ms window.
        g.onTouch(ev(T0, T0 + 349, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 389, MotionEvent.ACTION_MOVE, 140f to 100f))
        g.onTouch(ev(T0, T0 + 449, MotionEvent.ACTION_UP, 140f to 100f))
        // The first tap clicked; the drag presses then releases the left button.
        val b = out.events.buttons()
        assertEquals(Btn(Core.BTN_LEFT, true), b[0])
        assertEquals(Btn(Core.BTN_LEFT, false), b[1])
        assertEquals(Btn(Core.BTN_LEFT, true), b[2])
        assertEquals(Btn(Core.BTN_LEFT, false), b[3])
        assertEquals(4, b.size)
    }

    @Test
    fun `trackpad double tap and drag does not start one millisecond outside the window`() {
        val out = RecOut()
        val g = trackpad(out)
        // First tap.
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))
        // Second tap lands 300 ms after the first tap lifted, just outside the 300 ms window.
        g.onTouch(ev(T0, T0 + 350, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 390, MotionEvent.ACTION_MOVE, 140f to 100f))
        g.onTouch(ev(T0, T0 + 450, MotionEvent.ACTION_UP, 140f to 100f))
        // Only the first tap clicked; the second press is too old to be a drag-tap and too slow to tap.
        val b = out.events.buttons()
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), b)
        assertTrue("the pointer should still move", out.events.moves().isNotEmpty())
    }

    // KDE takes a press within 400 ms of a click for a double click: a title bar then goes full screen
    // instead of moving, and a file opens instead of being dragged (measured on 2026-12-26).
    @Test
    fun `trackpad a drag presses only when the PC no longer takes it for a double click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))   // the click
        val t1 = T0 + 150
        g.onTouch(ev(t1, t1, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(t1, t1 + 60, MotionEvent.ACTION_MOVE, 130f to 100f))
        g.onTouch(ev(t1, t1 + 200, MotionEvent.ACTION_MOVE, 160f to 100f))
        assertEquals("only the click so far", listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
        assertTrue("the pointer waits where the drag will start", out.events.moves().isEmpty())
        g.onTouch(ev(t1, T0 + 50 + 450, MotionEvent.ACTION_MOVE, 190f to 100f))
        assertEquals("now it is held", Btn(Core.BTN_LEFT, true), out.events.buttons().last())
        assertTrue("pressed first, then moved", out.events.indexOfFirst { it is Mv } > out.events.indexOfLast { it is Btn })
        g.onTouch(ev(t1, t1 + 500, MotionEvent.ACTION_UP, 190f to 100f))
        assertEquals("let go at the end", Btn(Core.BTN_LEFT, false), out.events.buttons().last())
        assertEquals(Tu(true), out.events.last())
    }

    @Test
    fun `trackpad a drag catches up with what the finger did while it waited`() {
        fun total(firstMove: Long): Float {
            val out = RecOut()
            val g = trackpad(out)
            g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
            g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))
            val t1 = T0 + 150
            g.onTouch(ev(t1, t1, MotionEvent.ACTION_DOWN, 100f to 100f))
            for (i in 0..5) g.onTouch(ev(t1, firstMove + i * 100, MotionEvent.ACTION_MOVE, 130f + i * 20f to 100f))
            g.onTouch(ev(t1, firstMove + 600, MotionEvent.ACTION_UP, 230f to 100f))
            return out.events.moves().map { it.dx }.sum()
        }
        assertEquals("the same way, whether it had to wait or not", total(T0 + 600), total(T0 + 210), 0.01f)
    }

    @Test
    fun `trackpad a second finger during the wait leaves no button held`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 100f to 100f))
        val t1 = T0 + 150
        g.onTouch(ev(t1, t1, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(t1, t1 + 60, MotionEvent.ACTION_MOVE, 130f to 100f))
        g.onTouch(ev(t1, t1 + 90, MotionEvent.ACTION_POINTER_DOWN, 130f to 100f, 300f to 100f))
        g.onTouch(ev(t1, t1 + 700, MotionEvent.ACTION_POINTER_UP, 130f to 100f, 300f to 100f))
        g.onTouch(ev(t1, t1 + 710, MotionEvent.ACTION_UP, 130f to 100f))
        assertEquals("nothing but the first click", listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
    }

    @Test
    fun `trackpad two-finger tap is a right click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_POINTER_UP, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 100, MotionEvent.ACTION_UP, 100f to 100f))
        assertEquals(listOf(Btn(Core.BTN_RIGHT, true), Btn(Core.BTN_RIGHT, false)), out.events.buttons())
    }

    @Test
    fun `trackpad two-finger tap may take twice as long and still right-clicks one ms under the doubled timeout`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 200, MotionEvent.ACTION_POINTER_UP, 100f to 100f, 200f to 100f))
        // 439 ms is under twice the 220 ms tap timeout, so a two-finger tap may be this slow.
        g.onTouch(ev(T0, T0 + 439, MotionEvent.ACTION_UP, 100f to 100f))
        assertEquals(listOf(Btn(Core.BTN_RIGHT, true), Btn(Core.BTN_RIGHT, false)), out.events.buttons())
    }

    @Test
    fun `trackpad two-finger tap one ms over the doubled timeout does not right-click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 200, MotionEvent.ACTION_POINTER_UP, 100f to 100f, 200f to 100f))
        // 440 ms is not under twice the 220 ms tap timeout, so this is no longer a two-finger tap.
        g.onTouch(ev(T0, T0 + 440, MotionEvent.ACTION_UP, 100f to 100f))
        assertTrue("a two-finger tap of 440 ms must not right-click", out.events.buttons().isEmpty())
    }

    @Test
    fun `trackpad three-finger tap is a middle click`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 40, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f, 150f to 200f))
        g.onTouch(ev(T0, T0 + 80, MotionEvent.ACTION_POINTER_UP, 100f to 100f, 200f to 100f, 150f to 200f))
        g.onTouch(ev(T0, T0 + 100, MotionEvent.ACTION_POINTER_UP, 100f to 100f, 200f to 100f, 150f to 200f))
        g.onTouch(ev(T0, T0 + 140, MotionEvent.ACTION_UP, 100f to 100f))
        assertEquals(listOf(Btn(Core.BTN_MIDDLE, true), Btn(Core.BTN_MIDDLE, false)), out.events.buttons())
    }

    @Test
    fun `trackpad two-finger scroll down moves the page like a mouse wheel`() {
        val out = RecOut()
        val g = trackpad(out)
        g.scrollInverted = true // default
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Both fingers slide down 40 px: travel 40 > slop 16, so this scrolls.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 100f to 140f, 200f to 140f))
        val s = out.events.scrolls()
        assertTrue("two-finger slide should scroll", s.isNotEmpty())
        // scrollInverted on: fingers down (panY +) scrolls +y, like a mouse wheel.
        assertTrue("scroll should be downward", s.first().dy > 0f)
        assertEquals(0f, s.first().dx, 0.001f)
    }

    @Test
    fun `trackpad two-finger scroll up goes the other way`() {
        val out = RecOut()
        val g = trackpad(out)
        g.scrollInverted = true
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 140f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 140f, 200f to 140f))
        // Both fingers slide up 40 px.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 100f to 100f, 200f to 100f))
        val s = out.events.scrolls()
        assertTrue(s.isNotEmpty())
        assertTrue("scroll should be upward", s.first().dy < 0f)
    }

    @Test
    fun `two-finger scroll honours the speed settings`() {
        val out = RecOut()
        val g = trackpad(out)
        g.scrollInverted = true
        g.scrollScale = 2f
        g.scrollSpeed = 3f
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Fingers down 40 px: panY = 40, scaled by 2 * 3 = 6 -> 240.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 100f to 140f, 200f to 140f))
        val s = out.events.scrolls().first()
        assertEquals(240f, s.dy, 0.001f)
    }

    @Test
    fun `scrollInverted off flips the vertical scroll`() {
        val out = RecOut()
        val g = trackpad(out)
        g.scrollInverted = false
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Fingers down 40 px, but inverted off means the opposite sign.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 100f to 140f, 200f to 140f))
        val s = out.events.scrolls().first()
        assertTrue("inverted off should flip the sign", s.dy < 0f)
    }

    @Test
    fun `trackpad pinch zooms`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Fingers spread from 100 px apart to 200 px apart: a clear pinch (zoom).
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 50f to 100f, 250f to 100f))
        val z = out.events.zooms()
        assertTrue("a pinch should zoom", z.isNotEmpty())
        assertTrue("spreading fingers should zoom in (factor > 1)", z.first().factor > 1f)
        // A pinch is a multi-move, so lifting must not right-click.
        g.onTouch(ev(T0, T0 + 100, MotionEvent.ACTION_POINTER_UP, 50f to 100f, 250f to 100f))
        g.onTouch(ev(T0, T0 + 140, MotionEvent.ACTION_UP, 50f to 100f))
        assertTrue("a pinch must not right-click", out.events.buttons().isEmpty())
    }

    @Test
    fun `two fingers that neither pinch nor slide past the slop decide nothing yet`() {
        val out = RecOut()
        val g = trackpad(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Both fingers shift 5 px together: the distance is unchanged (no pinch) and the
        // travel is under the slop, so neither a zoom nor a scroll is decided yet.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 105f to 100f, 205f to 100f))
        assertTrue("a small two-finger shift should not zoom", out.events.zooms().isEmpty())
        assertTrue("a small two-finger shift should not scroll", out.events.scrolls().isEmpty())
    }

    @Test
    fun `trackpad move honours the pointer speed multiplier`() {
        // The same 30 px slide at two speeds: the faster one must move exactly twice as far.
        fun slideFor(speed: Float): Float {
            val out = RecOut()
            val g = trackpad(out)
            g.speed = speed
            g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
            g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 130f to 100f))
            return out.events.moves().first().dx
        }
        val slow = slideFor(1f)
        val fast = slideFor(2f)
        assertTrue("a slide must move the pointer", slow > 0f)
        assertEquals("the pointer speed should scale the move", fast, slow * 2f, 0.001f)
    }

    @Test
    fun `trackpad acceleration gain is capped for a very large step`() {
        val out = RecOut()
        val g = trackpad(out)
        g.speed = 1f
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // One huge 1000 px step: the acceleration gain saturates, so the move is 1000 * 2.5.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 1100f to 100f))
        val dx = out.events.moves().first().dx
        assertEquals("the gain cap should limit a huge step", 1000f * 2.5f, dx, 0.5f)
    }

    // ================= Touch mode =================

    @Test
    fun `touch tap moves the cursor there and clicks`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 120f to 80f))
        g.onTouch(ev(T0, T0 + 50, MotionEvent.ACTION_UP, 120f to 80f))
        assertTrue(out.events.contains(Td))
        assertTrue("a touch tap should moveTo the touch point", out.events.moveTos().isNotEmpty())
        assertEquals(MvTo(120f, 80f), out.events.moveTos().first())
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
    }

    @Test
    fun `touch drag presses the button and follows the finger`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 30 px of travel is over the touch-mode slop of 16, so it becomes a drag.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 130f to 100f))
        g.onTouch(ev(T0, T0 + 120, MotionEvent.ACTION_UP, 130f to 100f))
        assertEquals(Btn(Core.BTN_LEFT, true), out.events.buttons().first())
        assertEquals(Btn(Core.BTN_LEFT, false), out.events.buttons().last())
        assertTrue("a touch drag should moveTo", out.events.moveTos().isNotEmpty())
        assertTrue(out.events.contains(Tu(true)))
    }

    @Test
    fun `touch long press is a right click`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // The view's long-press timer fires while the finger has not moved.
        g.onLongPress()
        g.onTouch(ev(T0, T0 + 500, MotionEvent.ACTION_UP, 100f to 100f))
        assertEquals(listOf(Btn(Core.BTN_RIGHT, true), Btn(Core.BTN_RIGHT, false)), out.events.buttons())
        assertTrue(out.events.contains(Tu(false)))
    }

    @Test
    fun `touch slow tap still clicks`() {
        // People press a small target slowly. Until the long press fires, letting go is a click.
        for (held in listOf(220L, 260L, 350L, 399L)) {
            val out = RecOut()
            val g = touch(out)
            g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
            g.onTouch(ev(T0, T0 + held, MotionEvent.ACTION_UP, 100f to 100f))
            assertEquals("a tap of $held ms", listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
        }
    }

    @Test
    fun `touch slow tap with a wobble still clicks`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 250, MotionEvent.ACTION_MOVE, 110f to 100f))
        g.onTouch(ev(T0, T0 + 350, MotionEvent.ACTION_UP, 110f to 100f))
        assertEquals(listOf(Btn(Core.BTN_LEFT, true), Btn(Core.BTN_LEFT, false)), out.events.buttons())
    }

    @Test
    fun `touch one finger of a slow two-finger touch does not click`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 600, MotionEvent.ACTION_POINTER_UP, 100f to 100f, 200f to 100f))
        g.onTouch(ev(T0, T0 + 620, MotionEvent.ACTION_UP, 100f to 100f))
        assertTrue("a slow two-finger touch must not click", out.events.buttons().isEmpty())
    }

    @Test
    fun `touch long press that fires after the finger moved does not click`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        // 30 px of travel is over the touch-mode slop, so this is a drag, not a tap.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 130f to 100f))
        // The long-press timer fires late, after the finger has already moved.
        g.onLongPress()
        g.onTouch(ev(T0, T0 + 500, MotionEvent.ACTION_UP, 130f to 100f))
        assertTrue("a long press after a move must not right-click", out.events.buttons().none { it.code == Core.BTN_RIGHT })
    }

    @Test
    fun `touch two fingers while not zoomed scroll`() {
        val out = RecOut()
        val g = touch(out)
        out.setZoomed(false)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Fingers slide down 40 px while not zoomed: this scrolls at 1x.
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 100f to 140f, 200f to 140f))
        assertTrue("two fingers at 1x should scroll", out.events.scrolls().isNotEmpty())
        assertTrue(out.events.zooms().isEmpty())
    }

    @Test
    fun `touch two fingers while zoomed pan the picture`() {
        val out = RecOut()
        val g = touch(out)
        out.setZoomed(true)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 100f to 100f, 200f to 100f))
        // Fingers slide down 40 px while zoomed: the picture follows (a pan, factor 1).
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 100f to 140f, 200f to 140f))
        val z = out.events.zooms()
        assertTrue("two fingers while zoomed should pan", z.isNotEmpty())
        assertEquals(1f, z.first().factor, 0.001f)
        assertTrue("a pan while zoomed should not scroll", out.events.scrolls().isEmpty())
    }

    /** Two fingers in Touch mode, upright: the picture fills the screen from top to bottom and is wider than it. */
    private fun filledSlide(vararg to: Pair<Float, Float>): RecOut {
        val out = RecOut(zoomed = true).apply { roomUpDown = false }
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 300f to 300f))
        g.onTouch(ev(T0, T0 + 20, MotionEvent.ACTION_POINTER_DOWN, 300f to 300f, 400f to 300f))
        to.forEachIndexed { i, (x, y) -> g.onTouch(ev(T0, T0 + 40 + i * 20, MotionEvent.ACTION_MOVE, x to y, x + 100f to y)) }
        return out
    }

    @Test
    fun `touch two fingers up or down scroll the PC when the picture has nowhere to go`() {
        val out = filledSlide(302f to 250f, 330f to 200f, 360f to 150f)
        assertEquals("every step scrolls, also when the fingers drift aside", 3, out.events.scrolls().size)
        assertTrue("the picture stays where it is", out.events.zooms().isEmpty())
    }

    @Test
    fun `touch two fingers sideways still move a picture that is wider than the screen`() {
        val out = filledSlide(250f to 302f, 200f to 330f, 150f to 360f)
        assertEquals("every step moves the picture, also when the fingers drift down", 3, out.events.zooms().size)
        assertTrue("moving the picture must not scroll", out.events.scrolls().isEmpty())
    }

    // ================= Cancel and stray fingers =================

    @Test
    fun `cancel releases a held drag button`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 130f to 100f)) // starts a drag
        g.onTouch(ev(T0, T0 + 90, MotionEvent.ACTION_CANCEL, 130f to 100f))
        val b = out.events.buttons()
        assertEquals(Btn(Core.BTN_LEFT, true), b.first())
        assertEquals("cancel must release the button", Btn(Core.BTN_LEFT, false), b.last())
        assertEquals(2, b.size)
        assertTrue(out.events.contains(Tu(true)))
    }

    @Test
    fun `a second finger landing during a drag ends the drag`() {
        val out = RecOut()
        val g = touch(out)
        g.onTouch(ev(T0, T0, MotionEvent.ACTION_DOWN, 100f to 100f))
        g.onTouch(ev(T0, T0 + 60, MotionEvent.ACTION_MOVE, 130f to 100f)) // drag starts, button down
        assertEquals(Btn(Core.BTN_LEFT, true), out.events.buttons().first())
        // A second finger lands: the held drag button must be released at once.
        g.onTouch(ev(T0, T0 + 90, MotionEvent.ACTION_POINTER_DOWN, 130f to 100f, 200f to 100f))
        val b = out.events.buttons()
        assertEquals(Btn(Core.BTN_LEFT, false), b.last())
        assertEquals("down then up", 2, b.size)
    }
}