package dev.akko.miaominal.ui.components

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.akko.miaominal.R
import dev.akko.miaominal.data.TerminalCommandBlockModel
import dev.akko.miaominal.data.TerminalCommandStatus
import dev.akko.miaominal.ui.components.HintIcon as Icon

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun TerminalCommandBlockSheet(
    block: TerminalCommandBlockModel,
    canExecute: Boolean,
    onRerun: (String) -> Unit,
    onExplodeOutput: (String) -> Unit,
    onDismiss: () -> Unit
) {
    val context = LocalContext.current
    val statusText = when (block.status) {
        TerminalCommandStatus.Running -> stringResource(R.string.terminal_command_status_running)
        TerminalCommandStatus.Finished -> {
            val code = block.exitCode ?: 0
            if (code == 0) stringResource(R.string.terminal_command_status_ok)
            else stringResource(R.string.terminal_command_status_exit, code)
        }
        TerminalCommandStatus.FinishedUnknown -> stringResource(R.string.terminal_command_status_done)
    }
    val statusContainer = when {
        block.status == TerminalCommandStatus.Running -> MaterialTheme.colorScheme.secondaryContainer
        block.status == TerminalCommandStatus.Finished && (block.exitCode ?: 0) != 0 ->
            MaterialTheme.colorScheme.errorContainer
        block.status == TerminalCommandStatus.Finished -> MaterialTheme.colorScheme.tertiaryContainer
        else -> MaterialTheme.colorScheme.surfaceContainerHighest
    }
    val statusContent = when {
        block.status == TerminalCommandStatus.Running -> MaterialTheme.colorScheme.onSecondaryContainer
        block.status == TerminalCommandStatus.Finished && (block.exitCode ?: 0) != 0 ->
            MaterialTheme.colorScheme.onErrorContainer
        block.status == TerminalCommandStatus.Finished -> MaterialTheme.colorScheme.onTertiaryContainer
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }

    fun copyToClipboard(label: String, text: String, toastRes: Int) {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        clipboard?.setPrimaryClip(ClipData.newPlainText(label, text))
        Toast.makeText(context, toastRes, Toast.LENGTH_SHORT).show()
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainer
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 24.dp, end = 24.dp, bottom = 24.dp)
                .testTag("terminal-command-block-sheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = stringResource(R.string.terminal_command_block_title),
                        style = MaterialTheme.typography.titleLarge,
                        color = MaterialTheme.colorScheme.onSurface
                    )
                    Surface(
                        shape = MaterialTheme.shapes.small,
                        color = statusContainer,
                        contentColor = statusContent
                    ) {
                        Text(
                            text = statusText,
                            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp)
                        )
                    }
                }
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier.testTag("terminal-command-block-close")
                ) {
                    Icon(Icons.Outlined.Close, stringResource(R.string.profile_close))
                }
            }

            if (block.command.isNotBlank()) {
                Surface(
                    shape = MaterialTheme.shapes.medium,
                    color = MaterialTheme.colorScheme.surfaceContainerHighest,
                    modifier = Modifier.fillMaxWidth()
                ) {
                    SelectionContainer {
                        Text(
                            text = block.command,
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            color = MaterialTheme.colorScheme.onSurface,
                            modifier = Modifier.padding(12.dp)
                        )
                    }
                }
            }

            block.cwd?.takeIf { it.isNotBlank() }?.let { cwd ->
                Text(
                    text = stringResource(R.string.terminal_identity_cwd, cwd),
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                FilledTonalButton(
                    onClick = {
                        copyToClipboard(
                            "terminal-command-output",
                            block.output,
                            R.string.terminal_command_output_copied
                        )
                        onDismiss()
                    },
                    enabled = block.output.isNotBlank(),
                    modifier = Modifier.testTag("terminal-command-copy-output")
                ) {
                    Text(stringResource(R.string.terminal_copy_command_output))
                }
                OutlinedButton(
                    onClick = {
                        copyToClipboard(
                            "terminal-command",
                            block.command,
                            R.string.terminal_command_copied
                        )
                        onDismiss()
                    },
                    enabled = block.command.isNotBlank(),
                    modifier = Modifier.testTag("terminal-command-copy-cmd")
                ) {
                    Text(stringResource(R.string.terminal_copy_command))
                }
                OutlinedButton(
                    onClick = {
                        onRerun(block.command)
                        onDismiss()
                    },
                    enabled = canExecute && block.command.isNotBlank(),
                    modifier = Modifier.testTag("terminal-command-rerun")
                ) {
                    Text(stringResource(R.string.terminal_rerun_command))
                }
                OutlinedButton(
                    onClick = {
                        val output = block.output
                        onDismiss()
                        onExplodeOutput(output)
                    },
                    enabled = block.output.isNotBlank(),
                    modifier = Modifier.testTag("terminal-command-explode")
                ) {
                    Text(stringResource(R.string.terminal_explosion_action))
                }
            }

            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(max = 260.dp)
            ) {
                if (block.output.isBlank()) {
                    Text(
                        text = stringResource(R.string.terminal_command_no_output),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(12.dp)
                    )
                } else {
                    val preview = if (block.output.length > 8_000) {
                        "${block.output.take(8_000)}…"
                    } else {
                        block.output
                    }
                    SelectionContainer {
                        Text(
                            text = preview,
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                            color = MaterialTheme.colorScheme.onSurface,
                            modifier = Modifier
                                .verticalScroll(rememberScrollState())
                                .padding(12.dp)
                        )
                    }
                }
            }
        }
    }
}
