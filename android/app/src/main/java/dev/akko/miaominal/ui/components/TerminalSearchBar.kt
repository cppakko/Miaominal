package dev.akko.miaominal.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowUp
import androidx.compose.material3.FilterChip
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import dev.akko.miaominal.R
import dev.akko.miaominal.ui.components.HintIcon as Icon
import kotlinx.coroutines.delay
import java.util.regex.PatternSyntaxException

@Composable
internal fun TerminalSearchBar(
    total: Int,
    current: Int?,
    onSearch: (String?) -> Unit,
    onPrevious: () -> Unit,
    onNext: () -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier
) {
    var query by rememberSaveable { mutableStateOf("") }
    var regexMode by rememberSaveable { mutableStateOf(false) }
    var invalidRegex by remember { mutableStateOf(false) }
    val focusRequester = remember { FocusRequester() }

    LaunchedEffect(Unit) {
        runCatching { focusRequester.requestFocus() }
    }

    LaunchedEffect(query, regexMode) {
        if (query.isEmpty()) {
            invalidRegex = false
            onSearch(null)
            return@LaunchedEffect
        }
        delay(120L)
        if (regexMode) {
            try {
                Regex(query)
                invalidRegex = false
                onSearch(query)
            } catch (_: PatternSyntaxException) {
                invalidRegex = true
                onSearch(null)
            } catch (_: IllegalArgumentException) {
                invalidRegex = true
                onSearch(null)
            }
        } else {
            invalidRegex = false
            onSearch(Regex.escape(query))
        }
    }

    val badge = if (total > 0) "${(current ?: 0) + 1}/$total" else "0/0"

    Surface(
        modifier = modifier
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .widthIn(max = 720.dp)
            .fillMaxWidth()
            .testTag("terminal-search-bar"),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = MaterialTheme.shapes.large,
        tonalElevation = 2.dp
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = { Text(stringResource(R.string.terminal_search_hint)) },
                    singleLine = true,
                    isError = invalidRegex,
                    trailingIcon = if (query.isNotEmpty()) {
                        {
                            IconButton(
                                onClick = { query = "" },
                                modifier = Modifier.testTag("terminal-search-clear")
                            ) {
                                Icon(Icons.Outlined.Close, stringResource(R.string.terminal_search_clear))
                            }
                        }
                    } else {
                        null
                    },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { if (total > 0) onNext() }),
                    modifier = Modifier
                        .weight(1f)
                        .focusRequester(focusRequester)
                        .onPreviewKeyEvent { event ->
                            if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                            when (event.key) {
                                Key.Escape -> {
                                    onClose()
                                    true
                                }
                                Key.Enter, Key.NumPadEnter -> {
                                    if (total > 0) {
                                        if (event.isShiftPressed) onPrevious() else onNext()
                                    }
                                    true
                                }
                                else -> false
                            }
                        }
                        .testTag("terminal-search-input")
                )
                FilterChip(
                    selected = regexMode,
                    onClick = { regexMode = !regexMode },
                    label = { Text(".*", fontFamily = FontFamily.Monospace) },
                    modifier = Modifier.testTag("terminal-search-regex")
                )
                Text(
                    text = badge,
                    style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier
                        .padding(horizontal = 4.dp)
                        .testTag("terminal-search-count")
                )
                IconButton(onClick = onPrevious, enabled = total > 0) {
                    Icon(Icons.Outlined.KeyboardArrowUp, stringResource(R.string.terminal_search_prev))
                }
                IconButton(onClick = onNext, enabled = total > 0) {
                    Icon(Icons.Outlined.KeyboardArrowDown, stringResource(R.string.terminal_search_next))
                }
                IconButton(onClick = onClose) {
                    Icon(Icons.Outlined.Close, stringResource(R.string.terminal_search_close))
                }
            }
            if (invalidRegex) {
                Text(
                    text = stringResource(R.string.terminal_search_regex_invalid),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(start = 4.dp, bottom = 2.dp)
                )
            }
        }
    }
}
