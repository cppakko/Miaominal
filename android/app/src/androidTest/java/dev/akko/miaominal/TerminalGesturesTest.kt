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
import dev.akko.miaominal.data.TerminalCommandBlockModel
import dev.akko.miaominal.data.TerminalCommandMarkerModel
import dev.akko.miaominal.data.TerminalCommandStatus
import dev.akko.miaominal.data.TerminalSelectionKind
import dev.akko.miaominal.ui.components.TerminalSurfaceView
import dev.akko.miaominal.ui.model.ModifierLatch
import dev.akko.miaominal.ui.model.TerminalModifierState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import java.nio.charset.StandardCharsets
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

    @Test
    fun doubleTapSelectsWordTripleTapSelectsLineAndHandleDragExtendsRange() = onMain {
        val fake = FakeTerminalSession(5, "select", columns = 40, lines = 12, phase = SessionPhase.Ready).apply {
            grid.add("alpha beta gamma")
            grid.add("second line")
        }
        val view = createView(fake)
        val cellWidth = TerminalSurfaceView::class.java.getDeclaredField("cellWidth")
            .apply { isAccessible = true }.getFloat(view)
        val cellHeight = TerminalSurfaceView::class.java.getDeclaredField("cellHeight")
            .apply { isAccessible = true }.getFloat(view)
        val density = view.resources.displayMetrics.density

        val tapX = view.paddingLeft + cellWidth * 1.5f
        val tapY = view.paddingTop + cellHeight * 0.5f
        fun tap(timeOffsetMs: Long) {
            val t = SystemClock.uptimeMillis() + timeOffsetMs
            val down = MotionEvent.obtain(t, t, MotionEvent.ACTION_DOWN, tapX, tapY, 0)
            val up = MotionEvent.obtain(t, t + 10, MotionEvent.ACTION_UP, tapX, tapY, 0)
            view.onTouchEvent(down)
            view.onTouchEvent(up)
            down.recycle()
            up.recycle()
        }

        // First tap clears selection, second selects word, third selects full line.
        tap(0)
        tap(40)
        assertEquals(TerminalSelectionKind.SEMANTIC, fake.lastSelectionKind)
        assertEquals("alpha", fake.selectionText())

        tap(80)
        assertEquals(TerminalSelectionKind.LINES, fake.lastSelectionKind)
        assertEquals("alpha beta gamma", fake.selectionText())

        // Drag the end selection handle to extend "alpha" to "alpha beta".
        fake.startSelection(0, 0, 0, TerminalSelectionKind.SEMANTIC)
        view.applyFrame(fake.renderFrame(0))
        val endHandleX = view.paddingLeft + cellWidth * 5f
        val endHandleY = view.paddingTop + cellHeight + 10f * density
        val targetX = view.paddingLeft + cellWidth * 9.5f
        val targetY = view.paddingTop + cellHeight * 0.5f
        val t = SystemClock.uptimeMillis() + 200
        val down = MotionEvent.obtain(t, t, MotionEvent.ACTION_DOWN, endHandleX, endHandleY, 0)
        val move = MotionEvent.obtain(t, t + 20, MotionEvent.ACTION_MOVE, targetX, targetY, 0)
        val up = MotionEvent.obtain(t, t + 40, MotionEvent.ACTION_UP, targetX, targetY, 0)
        view.onTouchEvent(down)
        view.onTouchEvent(move)
        view.onTouchEvent(up)
        down.recycle()
        move.recycle()
        up.recycle()

        assertEquals("alpha beta", fake.selectionText())
    }

    @Test
    fun hardwareShortcutsControlSearchFontSizeAndScrollback() = onMain {
        val fake = FakeTerminalSession(6, "kbd", columns = 40, lines = 10, phase = SessionPhase.Ready)
        val view = createView(fake)
        var searchToggles = 0
        var fontDelta = 0f
        var resets = 0
        view.onToggleSearch = { searchToggles += 1 }
        view.onAdjustFontSize = { fontDelta += it }
        view.onResetFontSize = { resets += 1 }

        fun sendKeyEvent(keyCode: Int, meta: Int) {
            val now = SystemClock.uptimeMillis()
            val event = KeyEvent(now, now, KeyEvent.ACTION_DOWN, keyCode, 0, meta)
            assertTrue(view.handleHardwareKey(event, phase = 0))
        }

        val ctrlShift = KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON
        sendKeyEvent(KeyEvent.KEYCODE_F, ctrlShift)
        assertEquals(1, searchToggles)

        sendKeyEvent(KeyEvent.KEYCODE_EQUALS, KeyEvent.META_CTRL_ON)
        sendKeyEvent(KeyEvent.KEYCODE_MINUS, KeyEvent.META_CTRL_ON)
        sendKeyEvent(KeyEvent.KEYCODE_MINUS, KeyEvent.META_CTRL_ON)
        assertEquals(-1f, fontDelta, 0.001f)

        sendKeyEvent(KeyEvent.KEYCODE_0, KeyEvent.META_CTRL_ON)
        assertEquals(1, resets)

        sendKeyEvent(KeyEvent.KEYCODE_PAGE_UP, KeyEvent.META_SHIFT_ON)
        assertTrue("Shift+PgUp must scroll history up", fake.renderFrame(0).displayOffset > 0)
        sendKeyEvent(KeyEvent.KEYCODE_PAGE_DOWN, KeyEvent.META_SHIFT_ON)
        assertEquals(0, fake.renderFrame(0).displayOffset)
    }

    @Test
    fun osc133GutterTapAndCtrlShiftArrowsNavigateCommandBlocks() = onMain {
        val fake = FakeTerminalSession(7, "osc133", columns = 40, lines = 10, phase = SessionPhase.Ready).apply {
            grid.add("$ echo ok")
            grid.add("ok")
            grid.add("$ false")
            grid.add("boom")
            commandBlocks.add(
                TerminalCommandBlockModel(1L, "echo ok", "ok", TerminalCommandStatus.Finished, 0, "/srv/app")
            )
            commandBlocks.add(
                TerminalCommandBlockModel(2L, "false", "boom", TerminalCommandStatus.Finished, 1, "/srv/app")
            )
            commandMarkers = listOf(
                TerminalCommandMarkerModel(1L, 0, 0, 1, TerminalCommandStatus.Finished, 0, true, "echo ok"),
                TerminalCommandMarkerModel(2L, 2, 2, 3, TerminalCommandStatus.Finished, 1, true, "false")
            )
        }
        val view = createView(fake)
        val cellHeight = TerminalSurfaceView::class.java.getDeclaredField("cellHeight")
            .apply { isAccessible = true }.getFloat(view)
        var picked: TerminalCommandBlockModel? = null
        view.onCommandBlockSelected = { picked = it }

        val ctrlShift = KeyEvent.META_CTRL_ON or KeyEvent.META_SHIFT_ON
        val now = SystemClock.uptimeMillis()
        assertTrue(view.handleHardwareKey(KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_UP, 0, ctrlShift), 0))
        assertEquals(2L, fake.focusedCommandId)
        assertTrue(view.handleHardwareKey(KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_UP, 0, ctrlShift), 0))
        assertEquals(1L, fake.focusedCommandId)
        assertTrue(view.handleHardwareKey(KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_DOWN, 0, ctrlShift), 0))
        assertEquals(2L, fake.focusedCommandId)

        // Tap left gutter on row 0 -> opens command block 1.
        val tapX = view.paddingLeft * 0.5f
        val tapY = view.paddingTop + cellHeight * 0.5f
        val t = SystemClock.uptimeMillis() + 50
        val down = MotionEvent.obtain(t, t, MotionEvent.ACTION_DOWN, tapX, tapY, 0)
        val up = MotionEvent.obtain(t, t + 10, MotionEvent.ACTION_UP, tapX, tapY, 0)
        view.onTouchEvent(down)
        view.onTouchEvent(up)
        down.recycle()
        up.recycle()
        assertEquals(1L, picked?.id)
        assertEquals("ok", picked?.output)
    }

    @Test
    fun imeEnterCtrlSpaceCtrlTabPassthroughAndMultilinePasteGuardWork() {
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            scenario.onActivity { activity ->
                val fake = FakeTerminalSession(8, "ime", columns = 40, lines = 10, phase = SessionPhase.Ready)
                val view = TerminalSurfaceView(activity).apply {
                    setTextSizePx(16f)
                    layout(0, 0, 480, 800)
                    session = fake
                    inputEnabled = true
                    applyFrame(fake.renderFrame(0))
                }

                // IME commitText("\n") maps to enter key.
                val ic = view.onCreateInputConnection(EditorInfo())
                ic.commitText("\n", 1)
                assertTrue("commitText newline must send enter", "enter" in fake.handledKeys)

                // Ctrl+Space sends space key.
                val now = SystemClock.uptimeMillis()
                assertTrue(
                    view.handleHardwareKey(
                        KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_SPACE, 0, KeyEvent.META_CTRL_ON),
                        0
                    )
                )
                assertTrue("Ctrl+Space must send space", "space" in fake.handledKeys)

                // Ctrl+Tab passes through when callback returns false, consumes when true.
                fake.handledKeys.clear()
                view.onSwitchSessionDelta = { false }
                assertTrue(
                    view.handleHardwareKey(
                        KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_TAB, 0, KeyEvent.META_CTRL_ON),
                        0
                    )
                )
                assertEquals(listOf("tab"), fake.handledKeys)

                fake.handledKeys.clear()
                var switchedDelta = 0
                view.onSwitchSessionDelta = { delta -> switchedDelta = delta; true }
                assertTrue(
                    view.handleHardwareKey(
                        KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_TAB, 0, KeyEvent.META_CTRL_ON),
                        0
                    )
                )
                assertEquals(1, switchedDelta)
                assertTrue("handled Ctrl+Tab must not forward tab", fake.handledKeys.isEmpty())

                // Multi-line paste triggers confirmation callback instead of writing immediately.
                var pendingPaste: String? = null
                view.onRequestPasteConfirmation = { pendingPaste = it }
                val clipboard = activity.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                clipboard.setPrimaryClip(android.content.ClipData.newPlainText("test", "echo one\necho two"))
                fake.writtenBytes.clear()
                view.pasteFromClipboard()
                assertEquals("echo one\necho two", pendingPaste)
                assertTrue("multiline paste must wait for confirmation", fake.writtenBytes.isEmpty())

                view.pasteText(pendingPaste!!)
                val written = fake.writtenBytes.joinToString("") { String(it, StandardCharsets.UTF_8) }
                assertEquals("echo one\necho two", written)
            }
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
