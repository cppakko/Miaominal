package dev.akko.miaominal.ui.screens

import androidx.annotation.StringRes
import dev.akko.miaominal.R
import dev.akko.miaominal.data.DefaultTerminalQuickKeys

internal data class TerminalKey(
    val label: String,
    val value: String,
    @param:StringRes val description: Int
)

internal val AllTerminalKeys = listOf(
    TerminalKey("Esc", "ESC", R.string.term_key_escape),
    TerminalKey("Tab", "TAB", R.string.term_key_tab),
    TerminalKey("Ctrl", "CTRL", R.string.term_key_ctrl),
    TerminalKey("Alt", "ALT", R.string.term_key_alt),
    TerminalKey("^C", "INTERRUPT", R.string.term_key_interrupt),
    TerminalKey("←", "LEFT", R.string.term_key_left),
    TerminalKey("↑", "UP", R.string.term_key_history_previous),
    TerminalKey("↓", "DOWN", R.string.term_key_history_next),
    TerminalKey("→", "RIGHT", R.string.term_key_right),
    TerminalKey("Del", "DEL", R.string.term_key_delete),
    TerminalKey("Paste", "PASTE", R.string.term_key_paste),
    TerminalKey("Home", "HOME", R.string.term_key_home),
    TerminalKey("End", "END", R.string.term_key_end),
    TerminalKey("PgUp", "PAGEUP", R.string.term_key_page_up),
    TerminalKey("PgDn", "PAGEDOWN", R.string.term_key_page_down),
    TerminalKey("^U", "ERASE", R.string.term_key_erase),
    TerminalKey("^L", "CLEAR", R.string.term_key_clear),
    TerminalKey("^D", "EOF", R.string.term_key_eof),
    TerminalKey("^Z", "SUSP", R.string.term_key_suspend),
    TerminalKey("^R", "HIST", R.string.term_key_search_history),
    TerminalKey("Copy", "COPY", R.string.term_key_copy),
    TerminalKey("Find", "SEARCH", R.string.term_key_find),
    TerminalKey("Cmd↑", "CMD_PREV", R.string.term_key_prev_command),
    TerminalKey("Cmd↓", "CMD_NEXT", R.string.term_key_next_command),
    TerminalKey("/", "/", R.string.term_key_slash),
    TerminalKey("|", "|", R.string.term_key_pipe),
    TerminalKey("~", "~", R.string.term_key_tilde),
    TerminalKey("-", "-", R.string.term_key_dash),
    TerminalKey("*", "*", R.string.term_key_star),
    TerminalKey("!", "!", R.string.term_key_bang),
    TerminalKey(":", ":", R.string.term_key_colon),
    TerminalKey("\\", "\\", R.string.term_key_backslash),
    TerminalKey("F1", "F1", R.string.term_key_f1),
    TerminalKey("F2", "F2", R.string.term_key_f2),
    TerminalKey("F3", "F3", R.string.term_key_f3),
    TerminalKey("F4", "F4", R.string.term_key_f4),
    TerminalKey("F5", "F5", R.string.term_key_f5),
    TerminalKey("F6", "F6", R.string.term_key_f6),
    TerminalKey("F7", "F7", R.string.term_key_f7),
    TerminalKey("F8", "F8", R.string.term_key_f8),
    TerminalKey("F9", "F9", R.string.term_key_f9),
    TerminalKey("F10", "F10", R.string.term_key_f10),
    TerminalKey("F11", "F11", R.string.term_key_f11),
    TerminalKey("F12", "F12", R.string.term_key_f12),
    TerminalKey("A−", "SMALLER", R.string.term_font_smaller),
    TerminalKey("A+", "LARGER", R.string.term_font_larger)
)

internal fun normalizeTerminalQuickKeys(values: List<String>): List<String> {
    val supported = AllTerminalKeys.mapTo(mutableSetOf(), TerminalKey::value)
    return values.filter { it in supported }.distinct().ifEmpty { DefaultTerminalQuickKeys }
}

