package dev.akko.miaominal.ui.components

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.PlayArrow
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.akko.miaominal.R
import dev.akko.miaominal.ui.LocalMiaominalRepository
import dev.akko.miaominal.ui.components.HintIcon as Icon

internal data class SnippetVariable(val name: String, val defaultValue: String?)

/** Extract unique `{{var}}` / `{{var:default}}` placeholders in order of first appearance. */
internal fun extractSnippetVariables(script: String): List<SnippetVariable> {
    val vars = mutableListOf<SnippetVariable>()
    val seen = HashSet<String>()
    var index = 0
    while (index < script.length) {
        val start = script.indexOf("{{", index)
        if (start < 0) break
        val afterOpen = start + 2
        val endOffset = script.indexOf("}}", afterOpen)
        if (endOffset < 0) break
        val token = script.substring(afterOpen, endOffset).trim()
        if (token.isNotEmpty() && '\n' !in token && "{{" !in token) {
            val colon = token.indexOf(':')
            val name: String
            val defaultValue: String?
            if (colon >= 0) {
                name = token.substring(0, colon).trim()
                defaultValue = token.substring(colon + 1).trim()
            } else {
                name = token
                defaultValue = null
            }
            if (name.isNotEmpty() && seen.add(name)) {
                vars += SnippetVariable(name, defaultValue)
            }
        }
        index = endOffset + 2
    }
    return vars
}

/** Substitute `{{var}}` and `{{var:default}}` placeholders using [values]. */
internal fun renderSnippetScript(script: String, values: Map<String, String>): String {
    val out = StringBuilder(script.length)
    var index = 0
    while (index < script.length) {
        val start = script.indexOf("{{", index)
        if (start < 0) {
            out.append(script, index, script.length)
            break
        }
        out.append(script, index, start)
        val afterOpen = start + 2
        val end = script.indexOf("}}", afterOpen)
        if (end < 0) {
            out.append(script, start, script.length)
            break
        }
        val token = script.substring(afterOpen, end).trim()
        val raw = script.substring(start, end + 2)
        if (token.isNotEmpty() && '\n' !in token && "{{" !in token) {
            val colon = token.indexOf(':')
            val name: String
            val defaultValue: String?
            if (colon >= 0) {
                name = token.substring(0, colon).trim()
                defaultValue = token.substring(colon + 1).trim()
            } else {
                name = token
                defaultValue = null
            }
            if (name.isNotEmpty()) {
                val chosen = values[name]?.takeIf { it.isNotEmpty() } ?: defaultValue ?: raw
                out.append(chosen)
                index = end + 2
                continue
            }
        }
        out.append(raw)
        index = end + 2
    }
    return out.toString()
}

private data class FallbackSnippet(@param:StringRes val labelRes: Int, val command: String)

private val FallbackSnippets = listOf(
    FallbackSnippet(R.string.terminal_snippet_list_files, "ls -la"),
    FallbackSnippet(R.string.terminal_snippet_uptime, "uptime"),
    FallbackSnippet(R.string.terminal_snippet_git_status, "git status"),
    FallbackSnippet(R.string.terminal_snippet_docker_ps, "docker ps")
)

private data class PendingVariablePrompt(
    val title: String,
    val script: String,
    val variables: List<SnippetVariable>,
    val execute: Boolean
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun TerminalSnippetsSheet(
    onDismiss: () -> Unit,
    onCommit: (script: String, execute: Boolean) -> Unit
) {
    val repository = LocalMiaominalRepository.current
    val savedSnippets by repository.snippets.collectAsState()
    var filter by rememberSaveable { mutableStateOf("") }
    var prompt by remember { mutableStateOf<PendingVariablePrompt?>(null) }

    fun trigger(title: String, script: String, execute: Boolean) {
        val vars = extractSnippetVariables(script)
        if (vars.isEmpty()) {
            onCommit(script, execute)
        } else {
            prompt = PendingVariablePrompt(title, script, vars, execute)
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainer
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 16.dp)
                .testTag("terminal-snippets-sheet")
        ) {
            Text(
                text = stringResource(R.string.terminal_snippets_title),
                modifier = Modifier.padding(horizontal = 24.dp),
                style = MaterialTheme.typography.titleLarge,
                color = MaterialTheme.colorScheme.onSurface
            )
            Text(
                text = stringResource(R.string.terminal_snippets_subtitle),
                modifier = Modifier.padding(start = 24.dp, top = 4.dp, end = 24.dp, bottom = 10.dp),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
            OutlinedTextField(
                value = filter,
                onValueChange = { filter = it },
                label = { Text(stringResource(R.string.terminal_snippets_search)) },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp, vertical = 4.dp)
                    .testTag("terminal-snippets-search")
            )
            val normalizedFilter = filter.trim().lowercase()
            if (savedSnippets.isEmpty()) {
                Text(
                    text = stringResource(R.string.terminal_snippets_empty),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp)
                )
                val fallbackLabels = FallbackSnippets.associate { it to stringResource(it.labelRes) }
                val filteredFallback = if (normalizedFilter.isEmpty()) {
                    FallbackSnippets
                } else {
                    FallbackSnippets.filter { item ->
                        fallbackLabels[item].orEmpty().lowercase().contains(normalizedFilter) ||
                            item.command.lowercase().contains(normalizedFilter)
                    }
                }
                if (filteredFallback.isEmpty()) {
                    Text(
                        text = stringResource(R.string.terminal_snippets_no_match),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 24.dp, vertical = 16.dp)
                    )
                } else {
                    LazyColumn(modifier = Modifier.heightIn(max = 360.dp)) {
                        itemsIndexed(filteredFallback, key = { _, item -> item.command }) { index, snippet ->
                            val label = fallbackLabels.getValue(snippet)
                            SnippetRow(
                                title = label,
                                script = snippet.command,
                                packageName = "",
                                language = "",
                                onInsert = { trigger(label, snippet.command, execute = false) },
                                onRun = { trigger(label, snippet.command, execute = true) }
                            )
                            if (index != filteredFallback.lastIndex) {
                                HorizontalDivider(
                                    modifier = Modifier.padding(start = 72.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant
                                )
                            }
                        }
                    }
                }
            } else {
                val filtered = remember(savedSnippets, normalizedFilter) {
                    if (normalizedFilter.isEmpty()) {
                        savedSnippets
                    } else {
                        savedSnippets.filter { item ->
                            item.description.lowercase().contains(normalizedFilter) ||
                                item.packageName.lowercase().contains(normalizedFilter) ||
                                item.language.lowercase().contains(normalizedFilter) ||
                                item.script.lowercase().contains(normalizedFilter)
                        }
                    }
                }
                if (filtered.isEmpty()) {
                    Text(
                        text = stringResource(R.string.terminal_snippets_no_match),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(horizontal = 24.dp, vertical = 16.dp)
                    )
                } else {
                    LazyColumn(modifier = Modifier.heightIn(max = 380.dp)) {
                        itemsIndexed(filtered, key = { _, item -> item.id }) { index, snippet ->
                            val title = snippet.description.ifBlank {
                                snippet.script.lineSequence().firstOrNull().orEmpty()
                            }
                            SnippetRow(
                                title = title,
                                script = snippet.script,
                                packageName = snippet.packageName,
                                language = snippet.language,
                                onInsert = { trigger(title, snippet.script, execute = false) },
                                onRun = { trigger(title, snippet.script, execute = true) }
                            )
                            if (index != filtered.lastIndex) {
                                HorizontalDivider(
                                    modifier = Modifier.padding(start = 72.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    prompt?.let { pending ->
        val values = remember(pending) {
            mutableStateMapOf<String, String>().apply {
                pending.variables.forEach { v -> put(v.name, v.defaultValue.orEmpty()) }
            }
        }
        AlertDialog(
            onDismissRequest = { prompt = null },
            title = { Text(stringResource(R.string.terminal_snippets_variables_title)) },
            text = {
                Column(
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = pending.title,
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                    pending.variables.forEach { variable ->
                        OutlinedTextField(
                            value = values[variable.name].orEmpty(),
                            onValueChange = { values[variable.name] = it },
                            label = { Text(variable.name) },
                            placeholder = variable.defaultValue?.let { def -> { Text(def) } },
                            singleLine = true,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("snippet-var-${variable.name}")
                        )
                    }
                }
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    TextButton(onClick = {
                        val rendered = renderSnippetScript(pending.script, values)
                        prompt = null
                        onCommit(rendered, false)
                    }) {
                        Text(stringResource(R.string.terminal_snippets_insert))
                    }
                    TextButton(onClick = {
                        val rendered = renderSnippetScript(pending.script, values)
                        prompt = null
                        onCommit(rendered, true)
                    }) {
                        Text(stringResource(R.string.terminal_snippets_run))
                    }
                }
            },
            dismissButton = {
                TextButton(onClick = { prompt = null }) {
                    Text(stringResource(R.string.tool_action_cancel))
                }
            }
        )
    }
}

@Composable
private fun SnippetRow(
    title: String,
    script: String,
    packageName: String,
    language: String,
    onInsert: () -> Unit,
    onRun: () -> Unit
) {
    ListItem(
        headlineContent = {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = title,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false)
                )
                if (packageName.isNotBlank()) {
                    Badge(
                        containerColor = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer
                    ) {
                        Text(
                            text = packageName,
                            modifier = Modifier.padding(horizontal = 4.dp)
                        )
                    }
                }
                if (language.isNotBlank()) {
                    Badge(
                        containerColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                        contentColor = MaterialTheme.colorScheme.onSurfaceVariant
                    ) {
                        Text(
                            text = language,
                            modifier = Modifier.padding(horizontal = 4.dp)
                        )
                    }
                }
            }
        },
        supportingContent = {
            Text(
                text = script.replace('\n', ' ').trim(),
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace)
            )
        },
        leadingContent = {
            Icon(Icons.Outlined.Terminal, contentDescription = null)
        },
        trailingContent = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Spacer(Modifier.width(4.dp))
                IconButton(onClick = onRun) {
                    Icon(
                        imageVector = Icons.Outlined.PlayArrow,
                        contentDescription = stringResource(R.string.terminal_snippets_run)
                    )
                }
            }
        },
        modifier = Modifier.clickable(onClick = onInsert),
        colors = ListItemDefaults.colors(
            containerColor = Color.Transparent,
            headlineColor = MaterialTheme.colorScheme.onSurface,
            supportingColor = MaterialTheme.colorScheme.onSurfaceVariant,
            leadingIconColor = MaterialTheme.colorScheme.primary
        )
    )
}
