package dev.akko.miaominal.ui.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TerminalModifierStateTest {
    @Test
    fun togglesCycleOffOneShotLockedOffForCtrlAndAlt() {
        var state = TerminalModifierState()
        assertFalse(state.anyActive)

        state = state.toggleCtrl()
        assertEquals(ModifierLatch.OneShot, state.ctrl)
        assertTrue(state.ctrlActive)
        assertFalse(state.altActive)

        state = state.toggleCtrl()
        assertEquals(ModifierLatch.Locked, state.ctrl)
        assertTrue(state.ctrlActive)

        state = state.toggleCtrl()
        assertEquals(ModifierLatch.Off, state.ctrl)
        assertFalse(state.ctrlActive)

        state = state.toggleAlt().toggleCtrl()
        assertEquals(ModifierLatch.OneShot, state.alt)
        assertEquals(ModifierLatch.OneShot, state.ctrl)
        assertTrue(state.ctrlActive && state.altActive)

        state = state.toggleAlt().toggleAlt()
        assertEquals(ModifierLatch.Off, state.alt)
        assertEquals(ModifierLatch.OneShot, state.ctrl)
    }

    @Test
    fun consumeOneShotClearsOneShotAndPreservesLocked() {
        val state = TerminalModifierState(
            ctrl = ModifierLatch.OneShot,
            alt = ModifierLatch.Locked
        )
        val afterFirst = state.consumeOneShot()
        assertEquals(ModifierLatch.Off, afterFirst.ctrl)
        assertEquals(ModifierLatch.Locked, afterFirst.alt)
        assertTrue(afterFirst.altActive)

        val lockedBoth = TerminalModifierState(
            ctrl = ModifierLatch.Locked,
            alt = ModifierLatch.OneShot
        ).consumeOneShot()
        assertEquals(ModifierLatch.Locked, lockedBoth.ctrl)
        assertEquals(ModifierLatch.Off, lockedBoth.alt)
        assertFalse(lockedBoth.clear().anyActive)
    }
}
