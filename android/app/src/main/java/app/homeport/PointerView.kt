package app.homeport

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.view.View

/**
 * The PC's mouse pointer, drawn by the phone above the picture. PCs from 0.4 on leave the
 * pointer out of the video and send its shape and position instead, so it can be drawn
 * right away, wherever the phone wants it, without waiting for the next video frame.
 * It never takes touches.
 */
class PointerView(context: Context) : View(context) {
    private var bitmap: Bitmap? = null
    private var hotX = 0f
    private var hotY = 0f
    private var tipX = 0f
    private var tipY = 0f
    private var scale = 1f
    private var shown = false
    private val m = Matrix()
    private val paint = Paint(Paint.FILTER_BITMAP_FLAG)

    /** True once a shape has arrived (the PC draws its pointer itself until then). */
    val hasShape get() = bitmap != null

    fun setShape(b: Bitmap, hotX: Int, hotY: Int) {
        bitmap?.recycle()
        bitmap = b
        this.hotX = hotX.toFloat(); this.hotY = hotY.toFloat()
        invalidate()
    }

    /** Puts the pointer's tip at (x, y) in this view, `scale` view pixels per pointer pixel. */
    fun place(x: Float, y: Float, scale: Float, visible: Boolean) {
        if (x == tipX && y == tipY && scale == this.scale && visible == shown) return
        tipX = x; tipY = y; this.scale = scale; shown = visible
        invalidate()
    }

    fun clear() {
        bitmap?.recycle()
        bitmap = null
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val b = bitmap ?: return
        if (!shown) return
        m.setScale(scale, scale)
        m.postTranslate(tipX - hotX * scale, tipY - hotY * scale)
        canvas.drawBitmap(b, m, paint)
    }
}
