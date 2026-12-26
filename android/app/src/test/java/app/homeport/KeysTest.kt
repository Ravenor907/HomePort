package app.homeport

import android.view.KeyEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class KeysTest {
    // ---- Keys.forChar: evdev code for a character, for shortcuts like Ctrl+C ----

    @Test
    fun `forChar maps lowercase letters, digits, space, enter and tab to their evdev codes`() {
        assertEquals(16, Keys.forChar('q'))
        assertEquals(30, Keys.forChar('a'))
        assertEquals(44, Keys.forChar('z'))
        assertEquals(50, Keys.forChar('m'))
        assertEquals(2, Keys.forChar('1'))
        assertEquals(11, Keys.forChar('0'))
        assertEquals(Keys.SPACE, Keys.forChar(' '))
        assertEquals(Keys.ENTER, Keys.forChar('\n'))
        assertEquals(Keys.TAB, Keys.forChar('\t'))
    }

    @Test
    fun `forChar lowercases before looking up so uppercase letters give the same code`() {
        assertEquals(Keys.forChar('a'), Keys.forChar('A'))
        assertEquals(Keys.forChar('z'), Keys.forChar('Z'))
        assertEquals(16, Keys.forChar('Q'))
        assertEquals(44, Keys.forChar('Z'))
        assertEquals(30, Keys.forChar('A'))
    }

    @Test
    fun `forChar returns null for characters with no evdev code`() {
        assertNull(Keys.forChar('!'))
        assertNull(Keys.forChar('.'))
        assertNull(Keys.forChar('é'))
        assertNull(Keys.forChar('中'))
    }

    @Test
    fun `forChar gives every letter and digit its exact evdev code`() {
        // The whole QWERTY block and number row, pinned to the standard Linux evdev codes.
        // One wrong or missing number in the app's table would fail here.
        val expected = mapOf(
            'q' to 16, 'w' to 17, 'e' to 18, 'r' to 19, 't' to 20, 'y' to 21, 'u' to 22, 'i' to 23, 'o' to 24, 'p' to 25,
            'a' to 30, 's' to 31, 'd' to 32, 'f' to 33, 'g' to 34, 'h' to 35, 'j' to 36, 'k' to 37, 'l' to 38,
            'z' to 44, 'x' to 45, 'c' to 46, 'v' to 47, 'b' to 48, 'n' to 49, 'm' to 50,
            '1' to 2, '2' to 3, '3' to 4, '4' to 5, '5' to 6, '6' to 7, '7' to 8, '8' to 9, '9' to 10, '0' to 11,
        )
        for ((c, code) in expected) {
            assertEquals("forChar('$c')", code, Keys.forChar(c))
            // Uppercase resolves to the same code.
            assertEquals("forChar('${c.uppercaseChar()}')", code, Keys.forChar(c.uppercaseChar()))
        }
        // Every letter a-z and every digit 0-9 is covered, with no extras.
        val all = ('a'..'z').toList() + ('0'..'9').toList()
        assertEquals(36, expected.size)
        for (c in all) assertTrue("no mapping for '$c'", expected.containsKey(c))
    }

    @Test
    fun `the key constants are the standard Linux evdev codes`() {
        // These numbers go to the PC verbatim; a wrong one would press the wrong key.
        assertEquals(1, Keys.ESC)
        assertEquals(14, Keys.BACKSPACE)
        assertEquals(15, Keys.TAB)
        assertEquals(28, Keys.ENTER)
        assertEquals(29, Keys.LEFTCTRL)
        assertEquals(56, Keys.LEFTALT)
        assertEquals(57, Keys.SPACE)
        assertEquals(102, Keys.HOME)
        assertEquals(103, Keys.UP)
        assertEquals(104, Keys.PAGEUP)
        assertEquals(105, Keys.LEFT)
        assertEquals(106, Keys.RIGHT)
        assertEquals(107, Keys.END)
        assertEquals(108, Keys.DOWN)
        assertEquals(109, Keys.PAGEDOWN)
        assertEquals(111, Keys.DELETE)
        assertEquals(125, Keys.LEFTMETA)
        // F1..F10 are 59..68; F11 and F12 are 87 and 88 in evdev.
        assertEquals(listOf(59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88), Keys.F.toList())
    }

    // ---- Keys.forAndroid: evdev code for an Android key code from the on-screen keyboard ----

    @Test
    fun `forAndroid maps the android keys the app knows to evdev codes`() {
        assertEquals(Keys.BACKSPACE, Keys.forAndroid(KeyEvent.KEYCODE_DEL))
        assertEquals(Keys.DELETE, Keys.forAndroid(KeyEvent.KEYCODE_FORWARD_DEL))
        assertEquals(Keys.ENTER, Keys.forAndroid(KeyEvent.KEYCODE_ENTER))
        assertEquals(Keys.ENTER, Keys.forAndroid(KeyEvent.KEYCODE_NUMPAD_ENTER))
        assertEquals(Keys.TAB, Keys.forAndroid(KeyEvent.KEYCODE_TAB))
        assertEquals(Keys.SPACE, Keys.forAndroid(KeyEvent.KEYCODE_SPACE))
        assertEquals(Keys.ESC, Keys.forAndroid(KeyEvent.KEYCODE_ESCAPE))
        assertEquals(Keys.LEFT, Keys.forAndroid(KeyEvent.KEYCODE_DPAD_LEFT))
        assertEquals(Keys.RIGHT, Keys.forAndroid(KeyEvent.KEYCODE_DPAD_RIGHT))
        assertEquals(Keys.UP, Keys.forAndroid(KeyEvent.KEYCODE_DPAD_UP))
        assertEquals(Keys.DOWN, Keys.forAndroid(KeyEvent.KEYCODE_DPAD_DOWN))
        assertEquals(Keys.HOME, Keys.forAndroid(KeyEvent.KEYCODE_MOVE_HOME))
        assertEquals(Keys.END, Keys.forAndroid(KeyEvent.KEYCODE_MOVE_END))
        assertEquals(Keys.PAGEUP, Keys.forAndroid(KeyEvent.KEYCODE_PAGE_UP))
        assertEquals(Keys.PAGEDOWN, Keys.forAndroid(KeyEvent.KEYCODE_PAGE_DOWN))
    }

    @Test
    fun `forAndroid returns null for a key it does not handle`() {
        assertNull(Keys.forAndroid(KeyEvent.KEYCODE_A))
        assertNull(Keys.forAndroid(KeyEvent.KEYCODE_VOLUME_UP))
        assertNull(Keys.forAndroid(0))
    }

    // ---- Keys.composingDiff: (backspaces in code points, new suffix to type) ----

    @Test
    fun `composingDiff on equal texts asks for nothing`() {
        assertEquals(0 to "", Keys.composingDiff("abc", "abc"))
        assertEquals(0 to "", Keys.composingDiff("", ""))
    }

    @Test
    fun `composingDiff types the whole new text when the old one is empty`() {
        assertEquals(0 to "abc", Keys.composingDiff("", "abc"))
    }

    @Test
    fun `composingDiff backspaces the whole old text when the new one is empty`() {
        assertEquals(3 to "", Keys.composingDiff("abc", ""))
    }

    @Test
    fun `composingDiff keeps the common prefix and only changes the tail`() {
        // "abc" -> "abx": one backspace, then type "x".
        assertEquals(1 to "x", Keys.composingDiff("abc", "abx"))
        // "hello" -> "help": two backspaces (lo), then type "p".
        assertEquals(2 to "p", Keys.composingDiff("hello", "help"))
        // "hel" -> "hello": nothing to delete, type "lo".
        assertEquals(0 to "lo", Keys.composingDiff("hel", "hello"))
    }

    @Test
    fun `composingDiff never splits a surrogate pair`() {
        // Both share the high surrogate of an emoji but differ in the low one.
        // Without the guard the diff would cut between the surrogates and send a lone half.
        val o = "a\uD83D\uDE00" // a + grinning face
        val n = "a\uD83D\uDE01" // a + slightly smiling face
        val (backspaces, add) = Keys.composingDiff(o, n)
        // The whole old emoji is deleted (one code point) and the new emoji typed intact.
        assertEquals(1, backspaces)
        assertEquals("\uD83D\uDE01", add)
        // The suffix must be a whole number of code points, never a lone surrogate.
        assertNoLoneSurrogate(add)
    }

    @Test
    fun `composingDiff counts code points not chars when deleting emoji`() {
        // Old has one emoji (two chars, one code point); new is empty: one backspace.
        assertEquals(1 to "", Keys.composingDiff("\uD83D\uDE00", ""))
        // Three emoji = three code points even though six chars.
        assertEquals(3 to "", Keys.composingDiff("\uD83D\uDE00\uD83D\uDE01\uD83D\uDE02", ""))
    }

    private fun assertNoLoneSurrogate(s: String) {
        var i = 0
        while (i < s.length) {
            val c = s[i]
            if (Character.isHighSurrogate(c)) {
                // Must be followed by a low surrogate.
                assert(i + 1 < s.length && Character.isLowSurrogate(s[i + 1])) { "high surrogate not paired at $i" }
                i += 2
            } else {
                assert(!Character.isLowSurrogate(c)) { "lone low surrogate at $i" }
                i += 1
            }
        }
    }

    // ---- qualityLabel from Shared.kt ----

    @Test
    fun `qualityLabel drops the decimal when the megabit value is whole`() {
        assertEquals("25 Mbit/s · 60 fps", qualityLabel(25000, 60))
        assertEquals("12 Mbit/s · 60 fps", qualityLabel(12000, 60))
        assertEquals("4 Mbit/s · 30 fps", qualityLabel(4000, 30))
        assertEquals("1 Mbit/s · 60 fps", qualityLabel(1000, 60))
    }

    @Test
    fun `qualityLabel keeps the decimal when the megabit value is fractional`() {
        assertEquals("1.5 Mbit/s · 30 fps", qualityLabel(1500, 30))
        assertEquals("2.5 Mbit/s · 60 fps", qualityLabel(2500, 60))
        assertEquals("0.5 Mbit/s · 30 fps", qualityLabel(500, 30))
    }
}