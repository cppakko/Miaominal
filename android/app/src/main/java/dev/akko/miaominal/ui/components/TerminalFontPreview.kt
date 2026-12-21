package dev.akko.miaominal.ui.components

import android.graphics.Typeface
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.Remove
import dev.akko.miaominal.ui.components.HintIcon as Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.akko.miaominal.R
import dev.akko.miaominal.ui.fonts.resolveTerminalTypeface
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.round

internal data class TerminalColorSchemeOption(
    val id: String,
    @param:StringRes val labelRes: Int,
    val bgColor: Color?,
    val fgColor: Color?,
    val accentColor: Color?
)

internal val TerminalColorSchemes = listOf(
    TerminalColorSchemeOption("theme_default", R.string.terminal_scheme_theme_default, null, null, null),
    TerminalColorSchemeOption("dracula", R.string.terminal_scheme_dracula, Color(0xFF282A36), Color(0xFFF8F8F2), Color(0xFFBD93F9)),
    TerminalColorSchemeOption("nord", R.string.terminal_scheme_nord, Color(0xFF2E3440), Color(0xFFD8DEE9), Color(0xFF88C0D0)),
    TerminalColorSchemeOption("catppuccin_mocha", R.string.terminal_scheme_catppuccin_mocha, Color(0xFF1E1E2E), Color(0xFFCDD6F4), Color(0xFF89B4FA)),
    TerminalColorSchemeOption("catppuccin_latte", R.string.terminal_scheme_catppuccin_latte, Color(0xFFEFF1F5), Color(0xFF4C4F69), Color(0xFF1E66F5)),
    TerminalColorSchemeOption("solarized_dark", R.string.terminal_scheme_solarized_dark, Color(0xFF002B36), Color(0xFF839496), Color(0xFF268BD2)),
    TerminalColorSchemeOption("solarized_light", R.string.terminal_scheme_solarized_light, Color(0xFFFDF6E3), Color(0xFF657B83), Color(0xFF268BD2)),
    TerminalColorSchemeOption("tokyo_night", R.string.terminal_scheme_tokyo_night, Color(0xFF1A1B26), Color(0xFFC0CAF5), Color(0xFF7AA2F7)),
    TerminalColorSchemeOption("one_dark", R.string.terminal_scheme_one_dark, Color(0xFF282C34), Color(0xFFABB2BF), Color(0xFF61AFEF))
)

internal data class TerminalCursorStyleOption(
    val id: String,
    @param:StringRes val labelRes: Int
)

internal val TerminalCursorStyles = listOf(
    TerminalCursorStyleOption("block", R.string.terminal_cursor_block),
    TerminalCursorStyleOption("beam", R.string.terminal_cursor_beam),
    TerminalCursorStyleOption("underline", R.string.terminal_cursor_underline)
)

@Composable
internal fun FontMetricControl(
    value: Float,
    label: String,
    range: ClosedFloatingPointRange<Float>,
    onCommit: (Float) -> Unit,
    onDraftChange: (Float) -> Unit = {}
) {
    var draft by remember(value) { mutableFloatStateOf(value) }
    val decrease = stringResource(R.string.font_decrease, label)
    val increase = stringResource(R.string.font_increase, label)
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("$label: $draft", modifier = Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
            IconButton(enabled = draft > range.start, onClick = {
                draft = (draft - 0.5f).coerceIn(range); onDraftChange(draft); onCommit(draft)
            }) { Icon(Icons.Outlined.Remove, decrease) }
            IconButton(enabled = draft < range.endInclusive, onClick = {
                draft = (draft + 0.5f).coerceIn(range); onDraftChange(draft); onCommit(draft)
            }) { Icon(Icons.Outlined.Add, increase) }
        }
        Slider(
            value = draft,
            onValueChange = { draft = (round(it * 2) / 2).coerceIn(range); onDraftChange(draft) },
            onValueChangeFinished = { onCommit(draft) },
            valueRange = range,
            modifier = Modifier.semantics { contentDescription = label }
        )
    }
}

@Composable
internal fun TerminalFontPreview(
    primary: String,
    fallback: String,
    size: Float,
    lineHeight: Float,
    colorScheme: String = "theme_default",
    cursorStyle: String = "block"
) {
    val typeface by produceState(Typeface.MONOSPACE, primary, fallback) {
        value = withContext(Dispatchers.Default) {
            resolveTerminalTypeface(primary, fallback)
        }
    }
    val scheme = TerminalColorSchemes.firstOrNull { it.id == colorScheme } ?: TerminalColorSchemes.first()
    val containerBg = scheme.bgColor ?: MaterialTheme.colorScheme.surfaceContainerHighest
    val contentFg = scheme.fgColor ?: MaterialTheme.colorScheme.onSurface
    val cursorColor = scheme.accentColor ?: MaterialTheme.colorScheme.primary
    val textStyle = MaterialTheme.typography.bodyMedium.copy(
        fontFamily = FontFamily(typeface),
        fontSize = size.sp,
        lineHeight = lineHeight.sp,
        color = contentFg
    )
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.font_preview), style = MaterialTheme.typography.labelLarge)
        Surface(color = containerBg, contentColor = contentFg, shape = MaterialTheme.shapes.medium) {
            Column(modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(text = "user@host:~$ ls -la", style = textStyle)
                    Spacer(Modifier.width(2.dp))
                    val cursorHeight = lineHeight.coerceIn(12f, 32f).dp
                    when (cursorStyle) {
                        "beam" -> Box(Modifier.width(2.dp).height(cursorHeight).background(cursorColor))
                        "underline" -> Box(Modifier.width(9.dp).height(cursorHeight)) {
                            Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(2.dp).background(cursorColor))
                        }
                        else -> Box(Modifier.width(9.dp).height(cursorHeight).background(cursorColor.copy(alpha = 0.85f)))
                    }
                }
                Text(
                    text = "Hello, 世界 · 日本語 · 한국어\n0123456789  {} [] <> / | ~",
                    style = textStyle
                )
            }
        }
    }
}
