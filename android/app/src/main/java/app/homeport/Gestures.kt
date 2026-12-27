package app.homeport

import android.view.MotionEvent
import android.view.ViewConfiguration
import android.content.Context
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.sqrt

/**
 * Turns touches into mouse actions, Google-Remote-Desktop style.
 *
 * Trackpad mode (default): slide = move cursor, tap = left click,
 * double-tap-and-drag = drag, two-finger tap = right click,
 * three-finger tap = middle click, two-finger slide = scroll, pinch = zoom
 * (while zoomed in, the picture follows the cursor to keep it in the middle).
 *
 * Touch mode: tap = click where you tap, drag = drag there, long press =
 * right click, two fingers = scroll, or move the picture when it is zoomed in
 * and can move that way.
 */
class Gestures(context: Context, private val out: Output) {
    interface Output {
        fun move(dx: Float, dy: Float)
        /** Absolute position in view pixels. */
        fun moveTo(viewX: Float, viewY: Float)
        fun button(code: Int, pressed: Boolean)
        fun scroll(dx: Float, dy: Float)
        /** Pinch: zoom by factor around a view point; pan by dx/dy. */
        fun zoom(factor: Float, focusX: Float, focusY: Float, panX: Float, panY: Float)
        fun isZoomed(): Boolean
        /** The enlarged picture is taller than its room on the screen, so it can be moved up and down. */
        fun canMoveUpDown(): Boolean = isZoomed()
        fun longPressTimer(start: Boolean)
        /** The first finger just touched the screen. */
        fun touchDown() {}
        /** All fingers are up; [wasDrag] is true when the gesture that just ended held the button while moving. */
        fun touchesUp(wasDrag: Boolean) {}
    }

    var touchMode = false
    /** View pixels → PC pixels for trackpad movement. */
    var speed = 1f
    /** View pixels → PC pixels for scrolling, without the pointer-speed multiplier. */
    var scrollScale = 1f
    /** Scroll speed multiplier for two-finger scrolling. */
    var scrollSpeed = 1f
    /** Vertical scroll direction; on (the standard) moves the page like a mouse wheel. */
    var scrollInverted = true

    private val slop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()
    private val dp = context.resources.displayMetrics.density
    /** A young touch (could still be a tap) moves the pointer after this much travel; a wobbly tap stays a tap. */
    private val youngMove = minOf(slop, 8f * dp)
    /** A touch older than a tap can no longer click, so even a small slide moves the pointer at once. */
    private val oldMove = 2f * dp
    private val tapTimeout = 220L
    private val doubleTapWindow = 300L
    /**
     * A drag's press waits until this long after the tap that began it. Sooner, the PC would take the two for
     * a double click (KDE: within 400 ms): a window goes full screen instead of moving, a file opens instead
     * of being dragged. Clicks themselves are never held up.
     */
    private val notADoubleClick = 450L

    private var downTime = 0L
    private var downX = 0f
    private var downY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var maxPointers = 0
    private var moved = false
    private var multiMoved = false
    private var lastTapUpTime = 0L
    private var lastTapX = 0f
    private var lastTapY = 0f
    private var dragging = false
    private var maybeDrag = false
    /** A drag has begun but the button isn't down yet; what the finger did meanwhile is kept in heldX/heldY. */
    private var dragWaits = false
    private var heldX = 0f
    private var heldY = 0f
    private var twoStartDist = 0f
    private var twoLastDist = 0f
    private var twoLastCx = 0f
    private var twoLastCy = 0f
    private var twoMode = TwoMode.UNDECIDED
    private var longPressFired = false

    private enum class TwoMode { UNDECIDED, SCROLL, PAN, ZOOM }

    // Set via adb in debug builds to trace every touch event:
    //   adb shell setprop log.tag.HPGEST DEBUG
    companion object {
        val DEBUG_TRACE = android.util.Log.isLoggable("HPGEST", android.util.Log.INFO)
    }

    fun onTouch(e: MotionEvent): Boolean {
        if (DEBUG_TRACE) android.util.Log.i("HPGEST", "touch action=${e.actionMasked} ptrs=${e.pointerCount} x0=${e.getX(0)} y0=${e.getY(0)}" +
            if (e.pointerCount > 1) " x1=${e.getX(1)} y1=${e.getY(1)}" else "")
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downTime = e.eventTime
                downX = e.x; downY = e.y; lastX = e.x; lastY = e.y
                maxPointers = 1; moved = false; multiMoved = false; longPressFired = false
                twoMode = TwoMode.UNDECIDED
                val nearLastTap = hypot(e.x - lastTapX, e.y - lastTapY) < slop * 4
                maybeDrag = !touchMode && e.eventTime - lastTapUpTime < doubleTapWindow && nearLastTap
                out.touchDown()
                if (touchMode) {
                    out.moveTo(e.x, e.y)
                    out.longPressTimer(true)
                }
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                maxPointers = max(maxPointers, e.pointerCount)
                out.longPressTimer(false)
                endDrag()
                if (e.pointerCount == 2) {
                    twoStartDist = dist(e); twoLastDist = twoStartDist
                    twoLastCx = cx(e); twoLastCy = cy(e)
                    twoMode = TwoMode.UNDECIDED
                }
            }
            MotionEvent.ACTION_MOVE -> {
                if (e.pointerCount >= 2) {
                    onTwoFingerMove(e)
                } else if (maxPointers == 1) {
                    val dx = e.x - lastX
                    val dy = e.y - lastY
                    val threshold = if (touchMode || e.eventTime - downTime < tapTimeout) (if (touchMode) slop else youngMove) else oldMove
                    if (!moved && hypot(e.x - downX, e.y - downY) > threshold) {
                        moved = true
                        out.longPressTimer(false)
                        if (maybeDrag || touchMode) {
                            dragging = true
                            dragWaits = true
                            heldX = 0f; heldY = 0f
                        }
                    }
                    if (dragWaits && (touchMode || e.eventTime - lastTapUpTime >= notADoubleClick)) pressDrag()
                    if (moved) {
                        if (touchMode) out.moveTo(e.x, e.y)
                        else if (dragWaits) { heldX += accel(dx); heldY += accel(dy) }
                        else out.move(accel(dx), accel(dy))
                    }
                    lastX = e.x; lastY = e.y
                }
            }
            MotionEvent.ACTION_POINTER_UP -> {
                if (e.pointerCount == 2) twoMode = TwoMode.UNDECIDED
            }
            MotionEvent.ACTION_UP -> {
                out.longPressTimer(false)
                // In Touch mode one finger clicks until the long press takes over: people press a small target
                // slowly, and a click that silently doesn't happen looks broken. In Trackpad mode a finger that
                // rests is only steering, so there a click stays short.
                val quick = (touchMode && maxPointers == 1) ||
                    e.eventTime - downTime < tapTimeout * (if (maxPointers > 1) 2 else 1)
                val wasDrag = dragging
                if (dragging) {
                    if (dragWaits) pressDrag()   // a very short one: still a drag, only quick
                    endDrag()
                } else if (longPressFired) {
                    // Right click already sent.
                } else if (maxPointers == 1 && !moved && quick) {
                    out.button(Core.BTN_LEFT, true); out.button(Core.BTN_LEFT, false)
                    lastTapUpTime = e.eventTime; lastTapX = e.x; lastTapY = e.y
                } else if (maxPointers == 2 && !multiMoved && quick) {
                    out.button(Core.BTN_RIGHT, true); out.button(Core.BTN_RIGHT, false)
                } else if (maxPointers == 3 && !multiMoved && quick) {
                    out.button(Core.BTN_MIDDLE, true); out.button(Core.BTN_MIDDLE, false)
                }
                maybeDrag = false
                out.touchesUp(wasDrag)
            }
            MotionEvent.ACTION_CANCEL -> {
                out.longPressTimer(false)
                val wasDrag = dragging
                endDrag()
                out.touchesUp(wasDrag)
            }
        }
        return true
    }

    /** Presses the button where the drag began, then catches up with the finger. */
    private fun pressDrag() {
        dragWaits = false
        out.button(Core.BTN_LEFT, true)
        if (heldX != 0f || heldY != 0f) out.move(heldX, heldY)
    }

    private fun endDrag() {
        if (dragging && !dragWaits) out.button(Core.BTN_LEFT, false)
        dragging = false
        dragWaits = false
    }

    /** Called by the view when the long-press timer fires in touch mode. */
    fun onLongPress() {
        if (!moved && maxPointers == 1) {
            longPressFired = true
            out.button(Core.BTN_RIGHT, true); out.button(Core.BTN_RIGHT, false)
        }
    }

    private fun onTwoFingerMove(e: MotionEvent) {
        val d = dist(e)
        val x = cx(e)
        val y = cy(e)
        val panX = x - twoLastCx
        val panY = y - twoLastCy
        if (twoMode == TwoMode.UNDECIDED) {
            val pinch = abs(d - twoStartDist)
            val travel = hypot(x - twoLastCx, y - twoLastCy)
            if (pinch > slop * 2) { twoMode = TwoMode.ZOOM; multiMoved = true }
            else if (travel > slop) {
                // In Touch mode one finger clicks on the PC, so two fingers move an enlarged picture. Up or down
                // that needs a picture taller than the screen; upright it often just fills it, and then they scroll.
                // Decided once per slide, so fingers that drift aside don't do both. In Trackpad mode one finger
                // moves the pointer and the picture follows, so two fingers always scroll.
                val pan = touchMode && out.isZoomed() && (out.canMoveUpDown() || abs(panX) > abs(panY))
                twoMode = if (pan) TwoMode.PAN else TwoMode.SCROLL
                multiMoved = true
            }
            else return
        }
        if (twoMode == TwoMode.ZOOM) {
            out.zoom(if (twoLastDist > 0) d / twoLastDist else 1f, x, y, panX, panY)
        } else if (twoMode == TwoMode.PAN) {
            out.zoom(1f, x, y, panX, panY)
        } else {
            val sx = -panX
            val sy = if (scrollInverted) panY else -panY
            val fx = sx * scrollScale * scrollSpeed
            val fy = sy * scrollScale * scrollSpeed
            if (DEBUG_TRACE) android.util.Log.i("HPGEST", "EMIT fx=$fx fy=$fy speed=$scrollSpeed")
            out.scroll(fx, fy)
        }
        twoLastDist = d; twoLastCx = x; twoLastCy = y
    }

    /** Gentle pointer acceleration: slow moves are precise, fast moves go far. */
    private fun accel(d: Float): Float {
        val a = abs(d)
        val gain = 1f + (a / 25f).pow(1.3f).coerceAtMost(1.5f)
        return d * speed * gain
    }

    private fun dist(e: MotionEvent): Float {
        val dx = e.getX(0) - e.getX(1)
        val dy = e.getY(0) - e.getY(1)
        return sqrt(dx * dx + dy * dy)
    }

    private fun cx(e: MotionEvent) = (e.getX(0) + e.getX(1)) / 2
    private fun cy(e: MotionEvent) = (e.getY(0) + e.getY(1)) / 2
}
