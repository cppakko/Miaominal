package dev.akko.miaominal.ui.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.akko.miaominal.R
import dev.akko.miaominal.ui.components.HintIcon as Icon
import dev.akko.miaominal.data.MonitorFailureKindModel
import dev.akko.miaominal.data.MonitorSnapshotModel
import dev.akko.miaominal.data.MonitorStatusModel
import dev.akko.miaominal.data.TerminalSessionHandle
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import java.util.Locale

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun TerminalMonitorSheet(
    session: TerminalSessionHandle,
    keepMonitoringOnClose: Boolean,
    onDismiss: () -> Unit
) {
    var snapshot by remember(session) {
        mutableStateOf<MonitorSnapshotModel?>(runCatching { session.monitorSnapshot() }.getOrNull())
    }
    var lastSampleSeq by remember(session) { mutableLongStateOf(0L) }
    val cpuHistory = remember(session) { mutableStateListOf<Float>() }
    val memHistory = remember(session) { mutableStateListOf<Float>() }
    val netHistory = remember(session) { mutableStateListOf<Float>() }

    fun recordSample(next: MonitorSnapshotModel?) {
        val metrics = next?.metrics ?: return
        if (next.sampleSequence <= lastSampleSeq) return
        lastSampleSeq = next.sampleSequence
        cpuHistory.add((metrics.cpuPercent / 100.0).toFloat().coerceIn(0f, 1f))
        memHistory.add((metrics.memoryPercent / 100.0).toFloat().coerceIn(0f, 1f))
        netHistory.add((metrics.networkRxKbps + metrics.networkTxKbps).toFloat().coerceAtLeast(0f))
        if (cpuHistory.size > MAX_HISTORY_SAMPLES) cpuHistory.removeAt(0)
        if (memHistory.size > MAX_HISTORY_SAMPLES) memHistory.removeAt(0)
        if (netHistory.size > MAX_HISTORY_SAMPLES) netHistory.removeAt(0)
    }

    DisposableEffect(session) {
        if (snapshot?.enabled != true) {
            runCatching { session.setMonitoring(true) }
            snapshot = runCatching { session.monitorSnapshot() }.getOrNull()
        }
        onDispose {
            if (!keepMonitoringOnClose) {
                runCatching { session.setMonitoring(false) }
            }
        }
    }

    LaunchedEffect(session) {
        recordSample(snapshot)
        while (isActive) {
            val next = runCatching { session.monitorSnapshot() }.getOrNull()
            snapshot = next
            recordSample(next)
            delay(500L)
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = MaterialTheme.colorScheme.surfaceContainer
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = 24.dp, end = 24.dp, bottom = 24.dp)
                .testTag("terminal-monitor-sheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            val current = snapshot
            val enabled = current?.enabled == true
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text(
                    text = stringResource(R.string.monitor_title),
                    style = MaterialTheme.typography.titleLarge,
                    color = MaterialTheme.colorScheme.onSurface
                )
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (enabled) {
                        OutlinedButton(onClick = {
                            session.setMonitoring(false)
                            snapshot = runCatching { session.monitorSnapshot() }.getOrNull()
                        }) {
                            Text(stringResource(R.string.monitor_disable))
                        }
                    } else {
                        FilledTonalButton(
                            onClick = {
                                session.setMonitoring(true)
                                snapshot = runCatching { session.monitorSnapshot() }.getOrNull()
                            },
                            colors = ButtonDefaults.filledTonalButtonColors()
                        ) {
                            Text(stringResource(R.string.monitor_enable))
                        }
                    }
                    IconButton(
                        onClick = onDismiss,
                        modifier = Modifier.testTag("terminal-monitor-close")
                    ) {
                        Icon(Icons.Outlined.Close, stringResource(R.string.profile_close))
                    }
                }
            }

            when {
                current == null || (!current.enabled && current.metrics == null) -> {
                    Text(
                        text = stringResource(R.string.monitor_disabled),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                }
                current.status == MonitorStatusModel.Failed -> {
                    val failureText = when (current.failureKind) {
                        MonitorFailureKindModel.UnsupportedPlatform ->
                            stringResource(R.string.monitor_failed_unsupported)
                        MonitorFailureKindModel.CommandFailed ->
                            stringResource(R.string.monitor_failed_command)
                        MonitorFailureKindModel.Transport ->
                            stringResource(R.string.monitor_failed_transport)
                        MonitorFailureKindModel.Other, MonitorFailureKindModel.None ->
                            stringResource(R.string.monitor_failed_other)
                    }
                    Text(
                        text = failureText,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.error
                    )
                    current.failure?.takeIf { it.isNotBlank() }?.let { raw ->
                        Text(
                            text = raw,
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                }
                current.metrics == null -> {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                    Text(
                        text = stringResource(R.string.monitor_waiting),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                }
            }

            current?.metrics?.let { metrics ->
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                val hostLine = listOfNotNull(
                    metrics.hostname?.takeIf { it.isNotBlank() },
                    metrics.platform.takeIf { it.isNotBlank() }
                ).joinToString(" · ").ifEmpty { "-" }
                MonitorKeyValueRow(stringResource(R.string.monitor_host), hostLine)
                metrics.uptimeSeconds?.let { seconds ->
                    MonitorKeyValueRow(stringResource(R.string.monitor_uptime), formatUptime(seconds))
                }

                val cpuSummary = buildString {
                    append(String.format(Locale.US, "%.1f%%", metrics.cpuPercent))
                    metrics.logicalCpuCount?.let { count ->
                        append(" · ")
                        append(stringResource(R.string.monitor_cores, count))
                    }
                }
                MonitorMetricBar(
                    label = stringResource(R.string.monitor_cpu),
                    valueText = cpuSummary,
                    fraction = (metrics.cpuPercent / 100.0).toFloat().coerceIn(0f, 1f)
                )
                if (cpuHistory.size >= 2) {
                    MonitorSparkline(
                        samples = cpuHistory,
                        maxValue = 1f,
                        color = MaterialTheme.colorScheme.primary
                    )
                }

                val memSummary = "${formatByteSize(metrics.memoryUsedBytes)} / ${formatByteSize(metrics.memoryTotalBytes)} (${String.format(Locale.US, "%.1f%%", metrics.memoryPercent)})"
                MonitorMetricBar(
                    label = stringResource(R.string.monitor_memory),
                    valueText = memSummary,
                    fraction = (metrics.memoryPercent / 100.0).toFloat().coerceIn(0f, 1f)
                )
                if (memHistory.size >= 2) {
                    MonitorSparkline(
                        samples = memHistory,
                        maxValue = 1f,
                        color = MaterialTheme.colorScheme.tertiary
                    )
                }

                if (metrics.swapTotalBytes > 0L) {
                    val swapSummary = "${formatByteSize(metrics.swapUsedBytes)} / ${formatByteSize(metrics.swapTotalBytes)} (${String.format(Locale.US, "%.1f%%", metrics.swapPercent)})"
                    MonitorMetricBar(
                        label = stringResource(R.string.monitor_swap),
                        valueText = swapSummary,
                        fraction = (metrics.swapPercent / 100.0).toFloat().coerceIn(0f, 1f)
                    )
                }

                val diskSummary = if (metrics.diskUsedBytes != null && metrics.diskTotalBytes != null) {
                    "${formatByteSize(metrics.diskUsedBytes)} / ${formatByteSize(metrics.diskTotalBytes)} (${String.format(Locale.US, "%.1f%%", metrics.diskPercent)})"
                } else {
                    String.format(Locale.US, "%.1f%%", metrics.diskPercent)
                }
                MonitorMetricBar(
                    label = stringResource(R.string.monitor_disk),
                    valueText = diskSummary,
                    fraction = (metrics.diskPercent / 100.0).toFloat().coerceIn(0f, 1f)
                )

                val networkSummary = "RX ${formatRate(metrics.networkRxKbps)} · TX ${formatRate(metrics.networkTxKbps)}"
                MonitorKeyValueRow(stringResource(R.string.monitor_network), networkSummary)
                if (netHistory.size >= 2) {
                    MonitorSparkline(
                        samples = netHistory,
                        maxValue = maxOf(1f, netHistory.maxOrNull() ?: 1f),
                        color = MaterialTheme.colorScheme.secondary
                    )
                }
                MonitorKeyValueRow(
                    stringResource(R.string.monitor_load),
                    String.format(Locale.US, "%.2f", metrics.load)
                )
            }

            if (current != null && current.sampleSequence > 0L) {
                Text(
                    text = stringResource(R.string.monitor_updated, current.sampleSequence),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        }
    }
}

@Composable
private fun MonitorKeyValueRow(label: String, value: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            color = MaterialTheme.colorScheme.onSurface
        )
    }
}

@Composable
private fun MonitorMetricBar(label: String, valueText: String, fraction: Float) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        MonitorKeyValueRow(label, valueText)
        LinearProgressIndicator(
            progress = { fraction },
            modifier = Modifier.fillMaxWidth()
        )
    }
}

@Composable
private fun formatUptime(seconds: Long): String {
    val totalMinutes = seconds / 60L
    val days = totalMinutes / (24L * 60L)
    val hours = (totalMinutes % (24L * 60L)) / 60L
    val minutes = totalMinutes % 60L
    return when {
        days > 0L -> stringResource(R.string.monitor_uptime_dhm, days.toInt(), hours.toInt(), minutes.toInt())
        hours > 0L -> stringResource(R.string.monitor_uptime_hm, hours.toInt(), minutes.toInt())
        else -> stringResource(R.string.monitor_uptime_seconds, seconds.toInt().coerceAtLeast(0))
    }
}

private fun formatByteSize(bytes: Long): String {
    val gb = 1024.0 * 1024.0 * 1024.0
    val mb = 1024.0 * 1024.0
    val kb = 1024.0
    return when {
        bytes >= gb -> String.format(Locale.US, "%.1f GB", bytes / gb)
        bytes >= mb -> String.format(Locale.US, "%.1f MB", bytes / mb)
        bytes >= kb -> String.format(Locale.US, "%.0f KB", bytes / kb)
        else -> "$bytes B"
    }
}

private fun formatRate(kbps: Double): String =
    if (kbps >= 1024.0) String.format(Locale.US, "%.1f MB/s", kbps / 1024.0)
    else String.format(Locale.US, "%.1f KB/s", kbps)

private const val MAX_HISTORY_SAMPLES = 30

@Composable
private fun MonitorSparkline(
    samples: List<Float>,
    maxValue: Float,
    color: Color,
    modifier: Modifier = Modifier
) {
    val ceiling = maxValue.coerceAtLeast(1e-3f)
    Canvas(modifier = modifier.fillMaxWidth().height(28.dp)) {
        if (samples.size < 2) return@Canvas
        val stepX = size.width / (samples.size - 1).coerceAtLeast(1)
        val topPad = 2.dp.toPx()
        val usableHeight = (size.height - topPad * 2f).coerceAtLeast(1f)
        val linePath = Path()
        val fillPath = Path()
        samples.forEachIndexed { index, raw ->
            val x = index * stepX
            val fraction = (raw / ceiling).coerceIn(0f, 1f)
            val y = topPad + (1f - fraction) * usableHeight
            if (index == 0) {
                linePath.moveTo(x, y)
                fillPath.moveTo(x, size.height)
                fillPath.lineTo(x, y)
            } else {
                linePath.lineTo(x, y)
                fillPath.lineTo(x, y)
            }
        }
        fillPath.lineTo((samples.size - 1) * stepX, size.height)
        fillPath.close()
        drawPath(fillPath, color = color.copy(alpha = 0.16f))
        drawPath(
            linePath,
            color = color,
            style = Stroke(width = 1.75.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
        )
    }
}
