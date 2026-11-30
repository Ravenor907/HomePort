package app.homeport

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import kotlin.math.min

/** Linux evdev key codes used by the keys bar and the phone keyboard. */
object Keys {
    const val ESC = 1; const val BACKSPACE = 14; const val TAB = 15; const val ENTER = 28
    const val LEFTCTRL = 29; const val LEFTSHIFT = 42; const val LEFTALT = 56; const val SPACE = 57
    const val HOME = 102; const val UP = 103; const val PAGEUP = 104; const val LEFT = 105
    const val RIGHT = 106; const val END = 107; const val DOWN = 108; const val PAGEDOWN = 109
    const val DELETE = 111; const val LEFTMETA = 125
    val F = intArrayOf(59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88)

    private val letters = mapOf(
        'q' to 16, 'w' to 17, 'e' to 18, 'r' to 19, 't' to 20, 'y' to 21, 'u' to 22, 'i' to 23, 'o' to 24, 'p' to 25,
        'a' to 30, 's' to 31, 'd' to 32, 'f' to 33, 'g' to 34, 'h' to 35, 'j' to 36, 'k' to 37, 'l' to 38,
        'z' to 44, 'x' to 45, 'c' to 46, 'v' to 47, 'b' to 48, 'n' to 49, 'm' to 50,
        '1' to 2, '2' to 3, '3' to 4, '4' to 5, '5' to 6, '6' to 7, '7' to 8, '8' to 9, '9' to 10, '0' to 11,
        ' ' to SPACE, '\n' to ENTER, '\t' to TAB,
    )

    /** evdev code for a character, for shortcuts like Ctrl+C. */
    fun forChar(c: Char): Int? = letters[c.lowercaseChar()]

    /** evdev code for an Android key code from the on-screen keyboard. */
    fun forAndroid(code: Int): Int? = when (code) {
        KeyEvent.KEYCODE_DEL -> BACKSPACE
        KeyEvent.KEYCODE_FORWARD_DEL -> DELETE
        KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> ENTER
        KeyEvent.KEYCODE_TAB -> TAB
        KeyEvent.KEYCODE_SPACE -> SPACE
        KeyEvent.KEYCODE_ESCAPE -> ESC
        KeyEvent.KEYCODE_DPAD_LEFT -> LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> RIGHT
        KeyEvent.KEYCODE_DPAD_UP -> UP
        KeyEvent.KEYCODE_DPAD_DOWN -> DOWN
        KeyEvent.KEYCODE_MOVE_HOME -> HOME
        KeyEvent.KEYCODE_MOVE_END -> END
        KeyEvent.KEYCODE_PAGE_UP -> PAGEUP
        KeyEvent.KEYCODE_PAGE_DOWN -> PAGEDOWN
        else -> null
    }

    /**
     * Difference between two composing strings: (backspaces in Unicode code points, new suffix to type).
     * Never splits a surrogate pair so multi-byte characters and spoken symbols stay intact.
     */
    fun composingDiff(old: String, new: String): Pair<Int, String> {
        val lim = min(old.length, new.length)
        var common = 0
        while (common < lim && old[common] == new[common]) common++
        if (common > 0 && old[common - 1].isHighSurrogate()) common--
        val backspaces = Character.codePointCount(old, common, old.length)
        return backspaces to new.substring(common)
    }
}

/**
 * An invisible view that receives the phone keyboard's typing (including voice
 * dictation and word composition) and sends it to the PC. Suggestions are off,
 * without marking the box as a password field, so the keyboard keeps its voice
 * microphone button.
 */
class KeyInput(context: Context, private val sink: Sink) : View(context) {
    interface Sink {
        fun typed(text: String)
        fun key(code: Int)
    }

    init {
        isFocusable = true
        isFocusableInTouchMode = true
    }

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        info.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_FLAG_MULTI_LINE
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN or
            EditorInfo.IME_ACTION_NONE
        return object : BaseInputConnection(this, false) {
            // Keyboards and voice dictation send in-progress words as composing text and may
            // revise earlier words; only the difference in code points is sent to the PC.
            private var composing = ""

            private fun update(new: String) {
                val (backspaces, add) = Keys.composingDiff(composing, new)
                repeat(backspaces) { sink.key(Keys.BACKSPACE) }
                if (add.isNotEmpty()) sink.typed(add)
                composing = new
            }

            override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean {
                update(text.toString())
                composing = ""
                return true
            }

            override fun setComposingText(text: CharSequence, newCursorPosition: Int): Boolean {
                update(text.toString())
                return true
            }

            override fun finishComposingText(): Boolean {
                composing = ""
                return true
            }

            override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
                composing = ""
                repeat(beforeLength.coerceIn(0, 64)) { sink.key(Keys.BACKSPACE) }
                repeat(afterLength.coerceIn(0, 64)) { sink.key(Keys.DELETE) }
                return true
            }

            override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int): Boolean {
                composing = ""
                repeat(beforeLength.coerceIn(0, 64)) { sink.key(Keys.BACKSPACE) }
                repeat(afterLength.coerceIn(0, 64)) { sink.key(Keys.DELETE) }
                return true
            }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (event.action == KeyEvent.ACTION_DOWN) {
                    val code = Keys.forAndroid(event.keyCode)
                    if (code != null) sink.key(code)
                    else if (event.unicodeChar != 0) sink.typed(event.unicodeChar.toChar().toString())
                }
                return true
            }

            override fun performEditorAction(actionCode: Int): Boolean {
                sink.key(Keys.ENTER)
                return true
            }
        }
    }

    fun show() {
        requestFocus()
        (context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager)
            .showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
    }

    fun hide() {
        (context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager)
            .hideSoftInputFromWindow(windowToken, 0)
    }
}
