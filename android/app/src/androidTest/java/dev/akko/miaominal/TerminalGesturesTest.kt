package dev.akko.miaominal

import android.content.ClipboardManager
import android.content.Context
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.inputmethod.EditorInfo
import androidx.activity.ComponentActivity
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import dev.akko.miaominal.data.AndroidPlatformHost
import dev.akko.miaominal.data.FakeTerminalSession
import dev.akko.miaominal.data.SessionPhase
import dev.akko.miaominal.ui.components.TerminalSurfaceView
import dev.akko.miaominal.ui.model.ModifierLatch
import dev.akko.miaominal.ui.model.TerminalModifierState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TerminalGesturesTest {
    private fun createView(session: FakeTerminalSession): TerminalSurfaceView {
        val view = TerminalSurfaceView(InstrumentationRegistry.getInstrumentation().targetContext).apply {
            setTextSizePx(16f)
            layout(0, 0, 480, 800)
            this.session = session
            inputEnabled = true
            applyFrame(session.renderFrame(0))
        }
        return view
    }

    private fun swipeVertical(view: TerminalSurfaceView, startY: Float, endY: Float, steps: Int = 6) {
        val downTime = SystemClock.uptimeMillis()
        val down = MotionEvent.obtain(downTime, downTime, MotionEvent.ACTION_DOWN, 120f, startY, 0)
        view.onTouchEvent(down)
        down.recycle()
        for (step in 1..steps) {
            val y = startY + (endY - startY) * (step.toFloat() / steps)
            val move = MotionEvent.obtain(downTime, downTime + step * 16L, MotionEvent.ACTION_MOVE, 120f, y, 0)
            view.onTouchEvent(move)
            move.recycle()
        }
        val up = MotionEvent.obtain(downTime, downTime + (steps + 1) * 16L, MotionEvent.ACTION_UP, 120f, endY, 0)
        view.onTouchEvent(up)
        up.recycle()
    }

    @Test
    fun stickyCtrlAppliesToImeCommitAndHardwareKeys() = onMain {
        val fake = FakeTerminalSession(1, "host", columns = 40, lines = 20, phase = SessionPhase.Ready)
        val view = createView(fake)
        var currentMods = TerminalModifierState(ctrl = ModifierLatch.OneShot)
        var consumes = 0
        view.modifierState = currentMods
        view.onConsumeOneShotModifiers = {
            consumes += 1
            currentMods = currentMods.consumeOneShot()
            view.modifierState = currentMods
        }

        val ic = view.onCreateInputConnection(EditorInfo())
        ic.commitText("c", 1)
        assertTrue(fake.handledKeys.contains("c"))
        assertTrue(fake.grid.any { it.contains("^C") })
        assertEquals(1, consumes)
        assertEquals(ModifierLatch.Off, currentMods.ctrl)

        // Locked Ctrl remains active across multiple keys.
        currentMods = TerminalModifierState(ctrl = ModifierLatch.Locked)
        view.modifierState = currentMods
        ic.commitText("c", 1)
        view.handleKeyDownOrUp(KeyEvent.KEYCODE_C)
        assertEquals(3, consumes)
        assertEquals(ModifierLatch.Locked, currentMods.ctrl)
        assertEquals(3, fake.handledKeys.count { it == "c" })
    }

    @Test
    fun alternateScreenSwipeSendsArrowKeysInsteadOfScrollback() = onMain {
        val fake = FakeTerminalSession(2, "alt", columns = 40, lines = 20, phase = SessionPhase.Ready).apply {
            alternateScreen = true
        }
        val view = createView(fake)
        swipeVertical(view, startY = 300f, endY = 460f)
        assertTrue("downward drag in alt-screen must send 'up'", fake.handledKeys.contains("up"))
        assertEquals(0, fake.renderFrame(0).displayOffset)

        fake.handledKeys.clear()
        swipeVertical(view, startY = 460f, endY = 300f)
        assertTrue("upward drag in alt-screen must send 'down'", fake.handledKeys.contains("down"))
    }

    @Test
    fun mouseProtocolReceivesWheelScrollAndTapClicks() = onMain {
        val fake = FakeTerminalSession(3, "mouse", columns = 40, lines = 20, phase = SessionPhase.Ready).apply {
            mouseProtocol = 1000
        }
        val view = createView(fake)

        // Downward drag sends wheel up (button 64)
        swipeVertical(view, startY = 200f, endY = 360f)
        assertTrue(fake.mouseEvents.any { it.startsWith("64:") })

        // Clean tap sends press & release button 0
        fake.mouseEvents.clear()
        val t = SystemClock.uptimeMillis()
        val down = MotionEvent.obtain(t, t, MotionEvent.ACTION_DOWN, 60f, 60f, 0)
        val up = MotionEvent.obtain(t, t + 40, MotionEvent.ACTION_UP, 60f, 60f, 0)
        view.onTouchEvent(down)
        view.onTouchEvent(up)
        down.recycle()
        up.recycle()

        assertTrue(fake.mouseEvents.any { it.contains(":true:false") && it.startsWith("0:") })
        assertTrue(fake.mouseEvents.any { it.contains(":false:false") && it.startsWith("0:") })
    }

    @Test
    fun detectsHyperlinkAndOpensLinkWhenTriggered() = onMain {
        val fake = FakeTerminalSession(4, "links", columns = 60, lines = 20, phase = SessionPhase.Ready).apply {
            grid.add("visit https://example.com/guide now")
        }
        val view = createView(fake)
        val detected = fake.linkAt(0, 10)
        assertNotNull(detected)
        assertEquals("https://example.com/guide", detected!!.uri)

        val opened = mutableListOf<String>()
        view.onOpenLink = { opened += it }
        view.onOpenLink?.invoke(detected.uri)
        assertEquals(listOf("https://example.com/guide"), opened)
    }

    @Test
    fun osc52StoreClipboardWorksFromBackgroundThread() {
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            var focused = false
            val deadline = SystemClock.uptimeMillis() + 5_000L
            while (!focused && SystemClock.uptimeMillis() < deadline) {
                scenario.onActivity { focused = it.window.decorView.hasWindowFocus() }
                if (!focused) Thread.sleep(50)
            }
            lateinit var host: AndroidPlatformHost
            lateinit var clipboard: ClipboardManager
            scenario.onActivity { activity ->
                host = AndroidPlatformHost(activity)
                clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            }
            val worker = Thread { host.storeClipboard("osc52-payload") }
            worker.start()
            worker.join(3_000)
            var actual: String? = null
            val clipDeadline = SystemClock.uptimeMillis() + 3_000L
            while (actual != "osc52-payload" && SystemClock.uptimeMillis() < clipDeadline) {
                onMain { actual = clipboard.primaryClip?.getItemAt(0)?.text?.toString() }
                if (actual != "osc52-payload") Thread.sleep(50)
            }
            assertEquals("osc52-payload", actual)
        }
    }

    private fun TerminalSurfaceView.handleKeyDownOrUp(keyCode: Int) {
        val event = KeyEvent(KeyEvent.ACTION_DOWN, keyCode)
        handleHardwareKey(event, phase = 0)
    }

    private fun onMain(block: () -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }
}
