package app.homeport

import android.content.Context
import android.text.InputType
import android.view.KeyEvent
import android.view.inputmethod.EditorInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class KeyInputTest {
    private val context: Context = RuntimeEnvironment.getApplication()

    /** Records what the input connection sends to the PC, in order. */
    private class RecordingSink : KeyInput.Sink {
        val events = mutableListOf<String>()
        override fun typed(text: String) { events.add("typed:$text") }
        override fun key(code: Int) { events.add("key:$code") }
    }

    private fun connection(sink: RecordingSink): android.view.inputmethod.InputConnection {
        val view = KeyInput(context, sink)
        return view.onCreateInputConnection(EditorInfo())
    }

    /**
     * A KeyEvent whose [getUnicodeChar] returns a fixed char. The char-based KeyEvent constructor
     * was removed from recent Android and the value is otherwise derived from the device key map,
     * which Robolectric does not give us, so we pin it here.
     */
    private class CharKeyEvent(action: Int, code: Int, private val ch: Int) : KeyEvent(action, code) {
        override fun getUnicodeChar(): Int = ch
    }

    // ---- The editor info the connection asks for ----

    @Test
    fun `the connection asks for plain multi-line text with no suggestions`() {
        val view = KeyInput(context, RecordingSink())
        val info = EditorInfo()
        view.onCreateInputConnection(info)
        assertEquals(InputType.TYPE_CLASS_TEXT, info.inputType and InputType.TYPE_CLASS_TEXT)
        assertTrue("no-suggestions flag must be set", info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
        assertTrue("multi-line flag must be set", info.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0)
        assertTrue("extract UI must be off", info.imeOptions and EditorInfo.IME_FLAG_NO_EXTRACT_UI != 0)
        assertTrue("fullscreen must be off", info.imeOptions and EditorInfo.IME_FLAG_NO_FULLSCREEN != 0)
        assertEquals(EditorInfo.IME_ACTION_NONE, info.imeOptions and EditorInfo.IME_MASK_ACTION)
    }

    // ---- Composing text that gets revised ----

    @Test
    fun `setComposingText types the new text`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.setComposingText("abc", 1)
        assertEquals(listOf("typed:abc"), sink.events)
    }

    @Test
    fun `revising composing text sends only the difference`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.setComposingText("abc", 1)
        conn.setComposingText("abx", 1)
        // "abc" typed, then one backspace for the "c", then "x" typed.
        assertEquals(listOf("typed:abc", "key:${Keys.BACKSPACE}", "typed:x"), sink.events)
    }

    @Test
    fun `revising composing text to a shorter word backspaces the tail`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.setComposingText("hello", 1)
        conn.setComposingText("he", 1)
        // "hello" typed, then three backspaces for "llo".
        assertEquals(listOf("typed:hello", "key:${Keys.BACKSPACE}", "key:${Keys.BACKSPACE}", "key:${Keys.BACKSPACE}"), sink.events)
    }

    // ---- Commit ----

    @Test
    fun `commitText sends the text and clears the composing state`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.commitText("hello", 1)
        // A second commit of different text is sent whole, because composing was reset to empty.
        conn.commitText("world", 1)
        assertEquals(listOf("typed:hello", "typed:world"), sink.events)
    }

    @Test
    fun `commitText after composing sends only the new tail`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.setComposingText("abc", 1)
        conn.commitText("abcd", 1)
        // "abc" typed while composing, then only "d" on commit.
        assertEquals(listOf("typed:abc", "typed:d"), sink.events)
    }

    // ---- Finish ----

    @Test
    fun `finishComposingText sends nothing and resets the composing state`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.setComposingText("abc", 1)
        conn.finishComposingText()
        // Re-typing the same text after finish sends it all again, proving the state was cleared.
        conn.setComposingText("abc", 1)
        assertEquals(listOf("typed:abc", "typed:abc"), sink.events)
    }

    // ---- Delete before and after, with its limits ----

    @Test
    fun `deleteSurroundingText sends backspaces then deletes`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.deleteSurroundingText(2, 1)
        assertEquals(
            listOf("key:${Keys.BACKSPACE}", "key:${Keys.BACKSPACE}", "key:${Keys.DELETE}"),
            sink.events,
        )
    }

    @Test
    fun `deleteSurroundingText caps each side at 64`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.deleteSurroundingTextInCodePoints(100, 100)
        assertEquals(128, sink.events.size)
        assertEquals(List(64) { "key:${Keys.BACKSPACE}" }, sink.events.take(64))
        assertEquals(List(64) { "key:${Keys.DELETE}" }, sink.events.drop(64))
    }

    @Test
    fun `deleteSurroundingText with zero lengths sends nothing`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.deleteSurroundingText(0, 0)
        assertEquals(emptyList<String>(), sink.events)
    }

    @Test
    fun `deleteSurroundingText with negative lengths sends nothing`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        // The lengths are clamped into 0..64, so a negative count deletes nothing.
        conn.deleteSurroundingText(-5, -5)
        assertEquals(emptyList<String>(), sink.events)
    }

    // ---- Key events ----

    @Test
    fun `sendKeyEvent forwards a known key on down and ignores up`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER))
        conn.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER))
        assertEquals(listOf("key:${Keys.ENTER}"), sink.events)
    }

    @Test
    fun `sendKeyEvent types the unicode char when the key has no evdev code`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.sendKeyEvent(CharKeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_A, 'x'.code))
        assertEquals(listOf("typed:x"), sink.events)
    }

    @Test
    fun `sendKeyEvent ignores an up event even with a unicode char`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.sendKeyEvent(CharKeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_A, 'x'.code))
        assertEquals(emptyList<String>(), sink.events)
    }

    @Test
    fun `sendKeyEvent does nothing for a down event with no evdev code and no unicode char`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        // KEYCODE_A has no evdev code, and the unicode char is pinned to 0, so nothing is sent.
        conn.sendKeyEvent(CharKeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_A, 0))
        assertEquals(emptyList<String>(), sink.events)
    }

    // ---- Editor action ----

    @Test
    fun `performEditorAction sends enter`() {
        val sink = RecordingSink()
        val conn = connection(sink)
        conn.performEditorAction(EditorInfo.IME_ACTION_DONE)
        assertEquals(listOf("key:${Keys.ENTER}"), sink.events)
    }
}