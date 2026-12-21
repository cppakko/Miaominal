package dev.akko.miaominal.ui.model

/** Sticky modifier latch state for touch-first Ctrl/Alt shortcuts. */
enum class ModifierLatch {
    Off,
    OneShot,
    Locked;

    val isActive: Boolean get() = this != Off

    fun next(): ModifierLatch = when (this) {
        Off -> OneShot
        OneShot -> Locked
        Locked -> Off
    }

    fun consume(): ModifierLatch = when (this) {
        OneShot -> Off
        Locked, Off -> this
    }
}

/** Combined sticky Ctrl and Alt modifier state for software and hardware terminal input. */
data class TerminalModifierState(
    val ctrl: ModifierLatch = ModifierLatch.Off,
    val alt: ModifierLatch = ModifierLatch.Off
) {
    val ctrlActive: Boolean get() = ctrl.isActive
    val altActive: Boolean get() = alt.isActive
    val anyActive: Boolean get() = ctrlActive || altActive

    fun toggleCtrl(): TerminalModifierState = copy(ctrl = ctrl.next())
    fun toggleAlt(): TerminalModifierState = copy(alt = alt.next())
    fun consumeOneShot(): TerminalModifierState = copy(ctrl = ctrl.consume(), alt = alt.consume())
    fun clear(): TerminalModifierState = TerminalModifierState()
}
