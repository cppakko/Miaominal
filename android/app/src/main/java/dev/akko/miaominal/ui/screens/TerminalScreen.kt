package dev.akko.miaominal.ui.screens

import dev.akko.miaominal.ui.components.ConnectionErrorActions
import dev.akko.miaominal.ui.theme.LocalUiPreferences
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.foundation.text.selection.SelectionContainer

import android.graphics.Typeface
import android.os.SystemClock
import dev.akko.miaominal.ui.LocalMiaominalRepository
import dev.akko.miaominal.ui.fonts.resolveTerminalTypeface
import dev.akko.miaominal.ui.components.WorkspaceBackHandler as BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import dev.akko.miaominal.ui.components.HintIcon as Icon
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import androidx.compose.ui.viewinterop.AndroidView
import dev.akko.miaominal.R
import dev.akko.miaominal.data.SessionPhase
import dev.akko.miaominal.data.TerminalCommandBlockModel
import dev.akko.miaominal.data.TerminalSessionHandle
import dev.akko.miaominal.ui.components.OpenedLinkKind
import dev.akko.miaominal.ui.components.OpenedLinkStatus
import dev.akko.miaominal.ui.components.OpenedLinkUi
import dev.akko.miaominal.ui.components.OpenedLinksDrawer
import dev.akko.miaominal.ui.components.SessionDrawer
import dev.akko.miaominal.ui.components.SessionIdentity
import dev.akko.miaominal.ui.components.SessionTopBarHeight
import dev.akko.miaominal.ui.components.SessionTopBarCapsule
import dev.akko.miaominal.ui.components.TerminalCommandBlockSheet
import dev.akko.miaominal.ui.components.TerminalMonitorSheet
import dev.akko.miaominal.ui.components.TerminalSearchBar
import dev.akko.miaominal.ui.components.TerminalSnippetsSheet
import dev.akko.miaominal.ui.components.TerminalSurfaceView
import dev.akko.miaominal.ui.components.TerminalTextExplosionDialog
import dev.akko.miaominal.ui.components.TerminalTextExplosionViewModel
import dev.akko.miaominal.ui.model.HostProfileUi
import dev.akko.miaominal.ui.model.ModifierLatch
import dev.akko.miaominal.ui.model.TerminalModifierState
import dev.akko.miaominal.ui.model.TerminalResizeQueue
import dev.akko.miaominal.ui.model.pumpTerminalFrames
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.withContext


/** One entry in the multi-session drawer. */
data class TerminalSessionTab(
    val id: Long,
    val title: String,
    val subtitle: String,
    val active: Boolean,
    val waiting: Boolean
)

/** Keys that keep sending while held down. */
private val RepeatableKeys = setOf("LEFT", "UP", "DOWN", "RIGHT", "PAGEUP", "PAGEDOWN")

/** Hold delay before a repeatable key starts repeating. */
private const val KeyRepeatStartDelayMs = 350L

/** Interval between repeats while a key stays held. */
private const val KeyRepeatIntervalMs = 80L

/** Gesture poll interval; also the resolution of the hold timer. */
private const val KeyRepeatPollMs = 50L

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TerminalScreen(
    profile: HostProfileUi,
    session: TerminalSessionHandle?,
    sessionTabs: List<TerminalSessionTab>,
    onSwitchSession: (Long) -> Unit,
    onCloseSession: (Long) -> Unit,
    onNewSession: (() -> Unit)? = null,
    onDismiss: () -> Unit,
    onOpenSftp: () -> Unit,
    onOpenSftpAt: ((String?) -> Unit)? = null,
    onOpenAgent: (() -> Unit)? = null,
    onReconnect: () -> Unit = {},
    onEditProfile: () -> Unit = {},
    sftpLinks: List<OpenedLinkUi> = emptyList(),
    agentLinks: List<OpenedLinkUi> = emptyList(),
    onSelectAgent: () -> Unit = {},
    onCloseAgent: () -> Unit = {},
    onSelectSftpLink: (Long) -> Unit = {},
    onCloseSftpLink: (Long) -> Unit = {},
    quickKeyValues: List<String> = dev.akko.miaominal.data.DefaultTerminalQuickKeys,
    modifier: Modifier = Modifier
) {
    val sessionLinks = sessionTabs.map { tab ->
        OpenedLinkUi(
            id = "ssh:${tab.id}",
            connectionId = tab.id,
            title = tab.title,
            subtitle = tab.subtitle,
            kind = OpenedLinkKind.Ssh,
            status = when {
                tab.waiting -> OpenedLinkStatus.Idle
                tab.active -> OpenedLinkStatus.Active
                else -> OpenedLinkStatus.Connected
            }
        )
    } + sftpLinks + agentLinks
    val repository = LocalMiaominalRepository.current
    val screenContext = androidx.compose.ui.platform.LocalContext.current
    val settings by repository.settings.collectAsState()
    val devicePreferences by repository.devicePreferences.collectAsState()
    val currentSessionTabs by rememberUpdatedState(sessionTabs)
    val currentOnSwitchSession by rememberUpdatedState(onSwitchSession)
    var expanded by rememberSaveable { mutableStateOf(false) }
    var fontSize by rememberSaveable(settings.terminalFontSize) {
        mutableFloatStateOf(settings.terminalFontSize.coerceIn(8f, 32f))
    }
    var fontHudVisible by remember { mutableStateOf(false) }
    var fontHudTick by remember { mutableIntStateOf(0) }
    LaunchedEffect(fontHudTick) {
        if (fontHudTick > 0) {
            fontHudVisible = true
            delay(1100L)
            fontHudVisible = false
        }
    }
    fun updateFontSize(next: Float) {
        fontSize = next.coerceIn(8f, 32f)
        fontHudTick += 1
    }
    var terminalBgColor by remember(session?.connectionId) { mutableIntStateOf(0) }
    var showSnippets by remember { mutableStateOf(false) }
    var showMonitor by remember { mutableStateOf(false) }
    var showIdentity by remember { mutableStateOf(false) }
    var moreActions by remember { mutableStateOf(false) }
    var searchOpen by remember(session?.connectionId) { mutableStateOf(false) }
    var searchTotal by remember(session?.connectionId) { mutableIntStateOf(0) }
    var searchCurrent by remember(session?.connectionId) { mutableStateOf<Int?>(null) }
    var detectedLink by remember(session?.connectionId) { mutableStateOf<String?>(null) }
    var pendingMultilinePaste by remember(session?.connectionId) { mutableStateOf<String?>(null) }
    var selectedCommandBlock by remember(session?.connectionId) { mutableStateOf<TerminalCommandBlockModel?>(null) }
    var autoMonitorEnabledForConnection by remember { mutableStateOf<Long?>(null) }
    var modifiers by remember(session?.connectionId) { mutableStateOf(TerminalModifierState()) }
    val explosion: TerminalTextExplosionViewModel = androidx.lifecycle.viewmodel.compose.viewModel(
        key = "terminal-explosion-${session?.connectionId}")
    var snapshot by remember(session?.connectionId) {
        mutableStateOf(session?.snapshot())
    }
    var showingHistory by remember(session?.connectionId) { mutableStateOf(false) }
    var surfaceView by remember { mutableStateOf<TerminalSurfaceView?>(null) }
    val resizeQueue = remember(session) { TerminalResizeQueue() }
    var drawerOpen by rememberSaveable { mutableStateOf(false) }
    val density = LocalDensity.current
    val followSystemFont = LocalUiPreferences.current?.followTerminalFontScale ?: false
    val narrow = dev.akko.miaominal.ui.components.LocalWorkspaceWidth.current < 400 || density.fontScale > 1.3f
    val activeConnectionId = session?.connectionId ?: sessionTabs.firstOrNull()?.id
    val normalizedQuickKeys = remember(quickKeyValues) { normalizeTerminalQuickKeys(quickKeyValues) }
    val quickKeys = remember(normalizedQuickKeys) {
        normalizedQuickKeys.mapNotNull { value -> AllTerminalKeys.firstOrNull { it.value == value } }
    }
    val moreKeys = remember(normalizedQuickKeys) {
        val selected = normalizedQuickKeys.toSet()
        AllTerminalKeys.filterNot { it.value in selected }
    }

    DisposableEffect(resizeQueue) {
        onDispose { resizeQueue.close() }
    }
    LaunchedEffect(resizeQueue, session) {
        val current = session ?: return@LaunchedEffect
        withContext(Dispatchers.Default) {
            resizeQueue.consume { columns, rows -> current.resize(columns, rows) }
        }
    }

    // Long-poll while idle and coalesce live output at the display refresh rate.
    LaunchedEffect(session, surfaceView) {
        val current = session ?: return@LaunchedEffect
        val view = surfaceView ?: return@LaunchedEffect
        pumpTerminalFrames(current,
            awaitDisplayFrame = { withFrameNanos { } },
            onFrame = { frame ->
                if (view.session === current) {
                    view.applyFrame(frame)
                    if (frame.defaultBg != 0) terminalBgColor = frame.defaultBg
                    // The button needs a boolean, not a recomposition per scrolled row.
                    showingHistory = frame.displayOffset > 0
                    searchTotal = frame.searchTotal
                    searchCurrent = frame.searchCurrent
                }
            },
            onSnapshot = { state ->
                val prev = snapshot
                if (view.session === current && (
                        state.phase != prev?.phase ||
                            state.failure != prev.failure ||
                            state.exitCode != prev.exitCode ||
                            state.exitSignal != prev.exitSignal ||
                            state.terminalTitle != prev.terminalTitle ||
                            state.currentDirectory != prev.currentDirectory
                        )
                ) {
                    snapshot = state
                }
            })
    }

    DisposableEffect(session?.connectionId) {
        val current = session
        current?.focused = true
        surfaceView?.apply {
            this.session = current
            inputEnabled = snapshot?.phase == SessionPhase.Ready
            // The new session gets its current grid through its own resize queue.
            notifyGeometry()
        }
        onDispose { current?.focused = false }
    }

    val typeface by produceState(Typeface.MONOSPACE, settings.terminalFont, settings.cjkFallbackFont) {
        value = withContext(Dispatchers.Default) {
            resolveTerminalTypeface(settings.terminalFont, settings.cjkFallbackFont)
        }
    }
    val baseFontSize = settings.terminalFontSize.coerceAtLeast(8f)
    val effectiveLineHeight = (settings.terminalLineHeight * (fontSize / baseFontSize)).coerceIn(10f, 48f)
    LaunchedEffect(surfaceView, typeface, fontSize, effectiveLineHeight, density, followSystemFont) {
        val scale = density.density * dev.akko.miaominal.ui.theme.terminalFontScale(followSystemFont, density.fontScale)
        surfaceView?.setTypography(typeface, fontSize * scale, effectiveLineHeight * scale)
    }

    val phase = snapshot?.phase ?: SessionPhase.Closed
    val connected = phase == SessionPhase.Ready
    LaunchedEffect(surfaceView, connected) {
        surfaceView?.inputEnabled = connected
        if (connected) surfaceView?.notifyGeometry()
        if (!connected) {
            modifiers = modifiers.clear()
            detectedLink = null
            pendingMultilinePaste = null
            selectedCommandBlock = null
            showingHistory = false
            if (searchOpen) {
                searchOpen = false
                runCatching { session?.search(null) }
            }
        }
    }
    fun closeSearch() {
        searchOpen = false
        runCatching { session?.search(null) }
        surfaceView?.requestFocus()
    }
    fun toggleSearch() {
        if (searchOpen) {
            closeSearch()
        } else if (connected) {
            surfaceView?.clearFocus()
            searchOpen = true
        }
    }
    fun bindSurface(view: TerminalSurfaceView) {
        view.session = session
        view.inputEnabled = connected
        view.keepScreenOn = connected && devicePreferences.terminalKeepScreenOn
        view.bellHapticEnabled = devicePreferences.terminalBellHaptic
        view.visualBellEnabled = devicePreferences.terminalVisualBell
        view.onRequestPasteConfirmation = if (devicePreferences.terminalConfirmMultilinePaste) {
            { text -> pendingMultilinePaste = text }
        } else {
            null
        }
        view.onGeometryChanged = { columns, rows -> resizeQueue.request(columns, rows) }
        view.onExplodeSelection = explosion::open
        view.modifierState = modifiers
        view.onConsumeOneShotModifiers = { modifiers = modifiers.consumeOneShot() }
        view.onScaleFontSize = { factor -> updateFontSize(fontSize * factor) }
        view.onToggleSearch = { toggleSearch() }
        view.onAdjustFontSize = { delta -> updateFontSize(fontSize + delta) }
        view.onResetFontSize = { updateFontSize(settings.terminalFontSize) }
        view.onLinkDetected = { detectedLink = it }
        view.onCommandBlockSelected = { selectedCommandBlock = it }
        view.onSwitchSessionDelta = { delta ->
            val tabs = currentSessionTabs
            if (tabs.size > 1) {
                val idx = tabs.indexOfFirst { it.active }.takeIf { it >= 0 } ?: 0
                val next = (idx + delta).mod(tabs.size)
                currentOnSwitchSession(tabs[next].id)
                true
            } else {
                false
            }
        }
    }
    LaunchedEffect(activeConnectionId, connected, settings.autoMonitoring) {
        val id = activeConnectionId ?: return@LaunchedEffect
        val current = session ?: return@LaunchedEffect
        if (connected && settings.autoMonitoring && autoMonitorEnabledForConnection != id) {
            autoMonitorEnabledForConnection = id
            runCatching { current.setMonitoring(true) }
        }
    }
    val keyboardVisible = WindowInsets.ime.getBottom(density) > 0

    BackHandler {
        when {
            selectedCommandBlock != null -> selectedCommandBlock = null
            showMonitor -> showMonitor = false
            showSnippets -> showSnippets = false
            drawerOpen -> drawerOpen = false
            searchOpen -> closeSearch()
            keyboardVisible -> surfaceView?.clearFocus()
            expanded -> expanded = false
            else -> onDismiss()
        }
    }

    SessionDrawer(
        open = drawerOpen,
        onClose = { drawerOpen = false },
        modifier = modifier,
        drawerContent = {
            OpenedLinksDrawer(
                links = sessionLinks,
                selectedLinkId = activeConnectionId?.let { "ssh:$it" },
                onClose = { drawerOpen = false },
                onSelect = { link ->
                    drawerOpen = false
                    when (link.kind) {
                        OpenedLinkKind.Agent -> onSelectAgent()
                        OpenedLinkKind.Ssh -> onSwitchSession(link.connectionId)
                        OpenedLinkKind.Sftp -> onSelectSftpLink(link.connectionId)
                    }
                },
                onCloseLink = { link ->
                    drawerOpen = false
                    when (link.kind) {
                        OpenedLinkKind.Agent -> onCloseAgent()
                        OpenedLinkKind.Ssh -> onCloseSession(link.connectionId)
                        OpenedLinkKind.Sftp -> onCloseSftpLink(link.connectionId)
                    }
                },
                headerAction = onNewSession?.let { create ->
                    {
                        IconButton(onClick = { drawerOpen = false; create() }) {
                            Icon(Icons.Outlined.Add, stringResource(R.string.terminal_new_session))
                        }
                    }
                }
            )
        }
    ) {
        val surfaceBackground = if (terminalBgColor != 0) Color(terminalBgColor) else MaterialTheme.colorScheme.surface
        Box(
            Modifier.fillMaxSize()
                .background(surfaceBackground)
                .navigationBarsPadding()
                .imePadding()
        ) {
        Column(
            Modifier.fillMaxSize()
                .statusBarsPadding()
                .padding(top = SessionTopBarHeight)
        ) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
                AndroidView(
                    modifier = Modifier.fillMaxSize().testTag("terminal-surface"),
                    factory = { context ->
                        TerminalSurfaceView(context).also { view ->
                            bindSurface(view)
                            surfaceView = view
                        }
                    },
                    update = ::bindSurface
                )
                androidx.compose.animation.AnimatedVisibility(
                    visible = fontHudVisible,
                    enter = fadeIn(),
                    exit = fadeOut(),
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .padding(top = 12.dp)
                ) {
                    Surface(
                        shape = androidx.compose.foundation.shape.CircleShape,
                        color = MaterialTheme.colorScheme.inverseSurface.copy(alpha = 0.88f),
                        contentColor = MaterialTheme.colorScheme.inverseOnSurface,
                        tonalElevation = 2.dp,
                        modifier = Modifier.testTag("terminal-font-hud")
                    ) {
                        Text(
                            text = stringResource(R.string.terminal_font_size_hud, fontSize.roundToInt()),
                            style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)
                        )
                    }
                }
                val showLinkBanner = detectedLink?.takeIf { connected }
                if (showLinkBanner != null || showingHistory) {
                    val linkContext = androidx.compose.ui.platform.LocalContext.current
                    Row(
                        modifier = Modifier
                            .align(Alignment.BottomCenter)
                            .fillMaxWidth()
                            .padding(12.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.Bottom
                    ) {
                        Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.BottomStart) {
                            showLinkBanner?.let { uri ->
                                Surface(
                                    modifier = Modifier
                                        .widthIn(max = 320.dp)
                                        .testTag("terminal-link-banner"),
                                    shape = MaterialTheme.shapes.large,
                                    color = MaterialTheme.colorScheme.secondaryContainer,
                                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                                    tonalElevation = 2.dp
                                ) {
                                    Row(
                                        modifier = Modifier.padding(start = 12.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(4.dp)
                                    ) {
                                        Text(
                                            text = uri,
                                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                            maxLines = 1,
                                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f, fill = false)
                                        )
                                        TextButton(
                                            onClick = {
                                                detectedLink = null
                                                val parsed = runCatching { android.net.Uri.parse(uri) }.getOrNull()
                                                val scheme = parsed?.scheme?.lowercase()
                                                if (parsed != null && (scheme == "http" || scheme == "https")) {
                                                    val policy = dev.akko.miaominal.data.BackgroundPolicy.from(linkContext)
                                                    policy?.beginExternalFlow()
                                                    runCatching {
                                                        linkContext.startActivity(
                                                            android.content.Intent(android.content.Intent.ACTION_VIEW, parsed).apply {
                                                                if (linkContext !is android.app.Activity) {
                                                                    addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
                                                                }
                                                            }
                                                        )
                                                    }.onFailure { policy?.endExternalFlow() }
                                                }
                                            },
                                            modifier = Modifier.testTag("terminal-link-open")
                                        ) {
                                            Text(stringResource(R.string.terminal_open_link))
                                        }
                                        IconButton(
                                            onClick = {
                                                val clipboard = linkContext.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as? android.content.ClipboardManager
                                                clipboard?.setPrimaryClip(android.content.ClipData.newPlainText("terminal-link", uri))
                                                android.widget.Toast.makeText(
                                                    linkContext,
                                                    R.string.terminal_link_copied,
                                                    android.widget.Toast.LENGTH_SHORT
                                                ).show()
                                                detectedLink = null
                                            },
                                            modifier = Modifier.testTag("terminal-link-copy")
                                        ) {
                                            Icon(Icons.Outlined.ContentCopy, stringResource(R.string.terminal_copy_link))
                                        }
                                        IconButton(onClick = { detectedLink = null }) {
                                            Icon(Icons.Outlined.Close, stringResource(R.string.profile_close))
                                        }
                                    }
                                }
                            }
                        }
                        if (showingHistory) {
                            FilledTonalButton(onClick = { session?.scrollTo(0) }) {
                                Icon(Icons.Outlined.ArrowDownward, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.term_scroll_bottom))
                            }
                        }
                    }
                }
            }
            if (connected) {
                TerminalKeyDock(expanded, fontSize, modifiers, quickKeys, moreKeys,
                    onKey = { key ->
                        detectedLink = null
                        when (key) {
                            "SMALLER" -> updateFontSize(fontSize - 1f)
                            "LARGER" -> updateFontSize(fontSize + 1f)
                            "CTRL" -> modifiers = modifiers.toggleCtrl()
                            "ALT" -> modifiers = modifiers.toggleAlt()
                            "PASTE" -> surfaceView?.pasteFromClipboard()
                            "COPY" -> {
                                val text = surfaceView?.copySelection()
                                if (!text.isNullOrEmpty()) {
                                    val clipboard = screenContext.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as? android.content.ClipboardManager
                                    clipboard?.setPrimaryClip(android.content.ClipData.newPlainText("terminal", text))
                                    runCatching { session?.clearSelection() }
                                }
                            }
                            "SEARCH" -> toggleSearch()
                            "CMD_PREV" -> { runCatching { session?.jumpPreviousCommand() } }
                            "CMD_NEXT" -> { runCatching { session?.jumpNextCommand() } }
                            else -> {
                                sendDockKey(session, key, modifiers.ctrlActive, modifiers.altActive)
                                if (modifiers.anyActive) modifiers = modifiers.consumeOneShot()
                            }
                        }
                    },
                    onExpand = { expanded = !expanded }
                )
            } else {
                val endedMessage = when (phase) {
                    SessionPhase.Failed -> snapshot?.failure
                        ?: stringResource(R.string.connection_failed)
                    SessionPhase.Closing, SessionPhase.Closed -> when {
                        snapshot?.exitSignal != null ->
                            stringResource(R.string.terminal_session_exit_signal, snapshot!!.exitSignal!!)
                        snapshot?.exitCode != null ->
                            stringResource(R.string.terminal_session_exit_code, snapshot!!.exitCode!!)
                        else -> stringResource(R.string.terminal_session_ended)
                    }
                    else -> stringResource(R.string.connection_waiting_auth)
                }
                Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainer)
                    .padding(horizontal = 16.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        endedMessage,
                        color = if (phase == SessionPhase.Failed) MaterialTheme.colorScheme.error
                        else MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodySmall
                    )
                    if (phase == SessionPhase.Closed) {
                        TextButton(onClick = onReconnect) {
                            Text(stringResource(R.string.terminal_reconnect))
                        }
                    }
                    TextButton(onClick = { activeConnectionId?.let(onCloseSession) }) {
                        Text(stringResource(R.string.terminal_close_session))
                    }
                }
                if (phase == SessionPhase.Failed) {
                    ConnectionErrorActions(snapshot?.failure.orEmpty(), onReconnect, onEditProfile)
                }
            }
        }
        // Drawn after the terminal surface: interop views are composited above
        // the Compose content that precedes them, so a top bar composed before
        // the AndroidView would be covered by it.
        Column(
            Modifier
                .fillMaxWidth()
                .align(Alignment.TopCenter)
                .statusBarsPadding()
        ) {
            SessionTopBarCapsule {
                IconButton(onClick = { surfaceView?.clearFocus(); drawerOpen = true }) {
                    Icon(Icons.Outlined.Menu, stringResource(R.string.links_sidebar_toggle),
                        tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                val headerSubtitle = if (connected) {
                    snapshot?.terminalTitle?.takeIf { it.isNotBlank() }
                        ?: snapshot?.currentDirectory?.takeIf { it.isNotBlank() }
                } else {
                    null
                }
                SessionIdentity(
                    profile,
                    connected,
                    Modifier.weight(1f).clickable { showIdentity = true },
                    subtitleOverride = headerSubtitle
                )
                if (!narrow) {
                    IconButton(
                        onClick = { toggleSearch() },
                        enabled = connected
                    ) {
                        Icon(
                            Icons.Outlined.Search,
                            stringResource(R.string.terminal_search),
                            tint = when {
                                !connected -> MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                                searchOpen -> MaterialTheme.colorScheme.primary
                                else -> MaterialTheme.colorScheme.onSurfaceVariant
                            }
                        )
                    }
                }
                IconButton(
                    onClick = { surfaceView?.clearFocus(); showMonitor = true },
                    enabled = connected
                ) {
                    Icon(
                        Icons.Outlined.MonitorHeart,
                        stringResource(R.string.monitor_open),
                        tint = if (connected) MaterialTheme.colorScheme.onSurfaceVariant
                        else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
                    )
                }
                if (!narrow) onOpenAgent?.let { openAgent ->
                    IconButton(onClick = { surfaceView?.clearFocus(); openAgent() }) {
                        Icon(Icons.Outlined.SmartToy, stringResource(R.string.terminal_open_agent),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                if (!narrow) IconButton(onClick = { surfaceView?.clearFocus(); showSnippets = true }, enabled = connected) {
                    Icon(Icons.Outlined.Code, stringResource(R.string.terminal_snippets),
                        tint = if (connected) MaterialTheme.colorScheme.onSurfaceVariant
                        else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f))
                }
                if (narrow) Box {
                    IconButton(onClick = { surfaceView?.clearFocus(); moreActions = true }) {
                        Icon(Icons.Outlined.MoreVert, stringResource(R.string.fm_more_actions))
                    }
                    DropdownMenu(moreActions, { moreActions = false }) {
                        DropdownMenuItem(
                            text = { Text(stringResource(R.string.terminal_search)) },
                            enabled = connected,
                            onClick = {
                                moreActions = false
                                toggleSearch()
                            }
                        )
                        onOpenAgent?.let { open -> DropdownMenuItem(text = { Text(stringResource(R.string.terminal_open_agent)) },
                            onClick = { moreActions = false; open() }) }
                        DropdownMenuItem(text = { Text(stringResource(R.string.terminal_snippets)) }, enabled = connected,
                            onClick = { moreActions = false; showSnippets = true })
                        if (connected && runCatching { session?.hasCommandBlocks() }.getOrNull() == true) {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.terminal_latest_command_block)) },
                                onClick = {
                                    moreActions = false
                                    selectedCommandBlock = runCatching { session?.latestCommandBlock() }.getOrNull()
                                }
                            )
                        }
                        onNewSession?.let { create ->
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.terminal_new_session)) },
                                onClick = { moreActions = false; create() }
                            )
                        }
                    }
                }
                IconButton(onClick = { surfaceView?.clearFocus(); onOpenSftpAt?.invoke(snapshot?.currentDirectory) ?: onOpenSftp() }) {
                    Icon(Icons.Outlined.FolderOpen, stringResource(R.string.terminal_open_sftp),
                        tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            AnimatedVisibility(visible = searchOpen && connected) {
                TerminalSearchBar(
                    total = searchTotal,
                    current = searchCurrent,
                    onSearch = { pattern -> runCatching { session?.search(pattern) } },
                    onPrevious = { runCatching { session?.prevMatch() } },
                    onNext = { runCatching { session?.nextMatch() } },
                    onClose = { closeSearch() }
                )
            }
        }
        }
    }
    if (showIdentity) AlertDialog(onDismissRequest = { showIdentity = false },
        title = { Text(profile.name) },
        text = {
            SelectionContainer {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("${profile.username}@${profile.address}:${profile.port}")
                    snapshot?.terminalTitle?.takeIf { it.isNotBlank() }?.let { title ->
                        Text(
                            text = stringResource(R.string.terminal_identity_title, title),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                    snapshot?.currentDirectory?.takeIf { it.isNotBlank() }?.let { cwd ->
                        Text(
                            text = stringResource(R.string.terminal_identity_cwd, cwd),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = { showIdentity = false }) { Text(stringResource(android.R.string.ok)) } })
    if (showSnippets) TerminalSnippetsSheet(
        onDismiss = { showSnippets = false },
        onCommit = { script, execute ->
            surfaceView?.typeText(if (execute) "$script\r" else script)
            showSnippets = false
        }
    )
    if (showMonitor && session != null) TerminalMonitorSheet(
        session = session,
        keepMonitoringOnClose = settings.autoMonitoring,
        onDismiss = { showMonitor = false }
    )
    selectedCommandBlock?.let { block ->
        TerminalCommandBlockSheet(
            block = block,
            canExecute = connected,
            onRerun = { cmd -> surfaceView?.typeText("$cmd\r") },
            onExplodeOutput = explosion::open,
            onDismiss = { selectedCommandBlock = null }
        )
    }
    pendingMultilinePaste?.let { text ->
        val lineCount = text.replace("\r\n", "\n").replace('\r', '\n').count { it == '\n' } + 1
        val preview = if (text.length > 400) "${text.take(400)}…" else text
        AlertDialog(
            onDismissRequest = { pendingMultilinePaste = null },
            title = { Text(stringResource(R.string.terminal_paste_multiline_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(stringResource(R.string.terminal_paste_multiline_body, lineCount))
                    Surface(
                        color = MaterialTheme.colorScheme.surfaceContainerHighest,
                        shape = MaterialTheme.shapes.small,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Text(
                            text = preview,
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                            modifier = Modifier.padding(8.dp)
                        )
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    surfaceView?.pasteText(text)
                    pendingMultilinePaste = null
                }) {
                    Text(stringResource(R.string.terminal_paste_confirm))
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingMultilinePaste = null }) {
                    Text(stringResource(R.string.tool_action_cancel))
                }
            }
        )
    }
    if (explosion.source != null) TerminalTextExplosionDialog(explosion.document, onDismiss = explosion::close)
}


private fun sendDockKey(
    session: TerminalSessionHandle?,
    key: String,
    ctrl: Boolean = false,
    alt: Boolean = false
) {
    if (session == null) return
    // A disconnect can race the dock: never let a rejected write crash the app.
    runCatching {
        when (key) {
            "ESC" -> session.handleKey("escape", null, ctrl, alt, false)
            "TAB" -> session.handleKey("tab", null, ctrl, alt, false)
            "INTERRUPT" -> session.handleKey("c", null, true, alt, false)
            "UP" -> session.handleKey("up", null, ctrl, alt, false)
            "DOWN" -> session.handleKey("down", null, ctrl, alt, false)
            "LEFT" -> session.handleKey("left", null, ctrl, alt, false)
            "RIGHT" -> session.handleKey("right", null, ctrl, alt, false)
            "DEL" -> session.handleKey("delete", null, ctrl, alt, false)
            "HOME" -> session.handleKey("home", null, ctrl, alt, false)
            "END" -> session.handleKey("end", null, ctrl, alt, false)
            "PAGEUP" -> session.handleKey("pageup", null, ctrl, alt, false)
            "PAGEDOWN" -> session.handleKey("pagedown", null, ctrl, alt, false)
            "ERASE" -> session.handleKey("u", null, true, alt, false)
            "CLEAR" -> session.handleKey("l", null, true, alt, false)
            "EOF" -> session.handleKey("d", null, true, alt, false)
            "SUSP" -> session.handleKey("z", null, true, alt, false)
            "HIST" -> session.handleKey("r", null, true, alt, false)
            "F1", "F2", "F3", "F4", "F5", "F6",
            "F7", "F8", "F9", "F10", "F11", "F12" -> session.handleKey(key.lowercase(), null, ctrl, alt, false)
            // Symbols go straight to the PTY when unmodified; popping the IME for one character
            // is disruptive when a hardware keyboard is attached.
            "/", "|", "~", "-", "*", "!", ":", "\\" -> if (ctrl || alt) {
                val handled = session.handleKey(key, key, ctrl, alt, false)
                if (!handled && alt && !ctrl) {
                    session.writeBytes(byteArrayOf(0x1b) + key.toByteArray())
                }
            } else {
                session.writeBytes(key.toByteArray())
            }
        }
    }
}

@Composable
private fun TerminalKeyDock(
    expanded: Boolean,
    fontSize: Float,
    modifiers: TerminalModifierState,
    quickKeys: List<TerminalKey>,
    moreKeys: List<TerminalKey>,
    onKey: (String) -> Unit,
    onExpand: () -> Unit
) {
    Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainer)) {
        AnimatedVisibility(expanded) {
            Column(Modifier.padding(top = 4.dp)) {
                moreKeys.chunked(8).forEach { keys ->
                    TerminalKeyRow(keys, fontSize, modifiers, onKey)
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            TerminalKeyRow(quickKeys, fontSize, modifiers, onKey, Modifier.weight(1f))
            if (moreKeys.isNotEmpty()) {
                IconButton(onClick = onExpand) {
                    Icon(if (expanded) Icons.Outlined.ExpandMore else Icons.Outlined.ExpandLess,
                        stringResource(if (expanded) R.string.term_keys_less else R.string.term_keys_more),
                        tint = if (expanded) MaterialTheme.colorScheme.primary
                        else MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

@Composable
private fun TerminalKeyRow(
    keys: List<TerminalKey>,
    fontSize: Float,
    modifiers: TerminalModifierState,
    onKey: (String) -> Unit,
    modifier: Modifier = Modifier
) {
    LazyRow(
        modifier = modifier.padding(horizontal = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp)
    ) {
        items(keys, key = { it.value }) { key ->
            val repeat: (() -> Unit)? =
                if (key.value in RepeatableKeys) ({ onKey(key.value) }) else null
            val latch = when (key.value) {
                "CTRL" -> modifiers.ctrl
                "ALT" -> modifiers.alt
                else -> ModifierLatch.Off
            }
            TerminalKeyButton(
                key = key,
                latch = latch,
                enabled = when (key.value) {
                    "SMALLER" -> fontSize > 8f
                    "LARGER" -> fontSize < 32f
                    else -> true
                },
                onRepeat = repeat,
                onClick = { onKey(key.value) }
            )
        }
    }
}

@Composable
private fun TerminalKeyButton(
    key: TerminalKey,
    latch: ModifierLatch = ModifierLatch.Off,
    enabled: Boolean = true,
    onRepeat: (() -> Unit)? = null,
    onClick: () -> Unit
) {
    val description = when {
        key.value == "CTRL" && latch == ModifierLatch.OneShot -> stringResource(R.string.term_key_ctrl_oneshot)
        key.value == "CTRL" && latch == ModifierLatch.Locked -> stringResource(R.string.term_key_ctrl_locked)
        key.value == "ALT" && latch == ModifierLatch.OneShot -> stringResource(R.string.term_key_alt_oneshot)
        key.value == "ALT" && latch == ModifierLatch.Locked -> stringResource(R.string.term_key_alt_locked)
        else -> stringResource(key.description)
    }
    val labelText = if (latch == ModifierLatch.Locked) "${key.label}·" else key.label
    val containerColor = when (latch) {
        ModifierLatch.Off -> MaterialTheme.colorScheme.surfaceContainerHighest
        ModifierLatch.OneShot -> MaterialTheme.colorScheme.secondaryContainer
        ModifierLatch.Locked -> MaterialTheme.colorScheme.primaryContainer
    }
    val contentColor = when {
        !enabled -> MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f)
        latch == ModifierLatch.OneShot -> MaterialTheme.colorScheme.onSecondaryContainer
        latch == ModifierLatch.Locked -> MaterialTheme.colorScheme.onPrimaryContainer
        else -> MaterialTheme.colorScheme.onSurface
    }
    val interactionSource = remember { MutableInteractionSource() }
    val scope = rememberCoroutineScope()
    // The gesture below only restarts when `enabled`/`onRepeat` change, so the
    // latest handlers stay reachable without restarting it.
    val currentClick by rememberUpdatedState(onClick)
    val currentRepeat by rememberUpdatedState(onRepeat)
    Surface(
        modifier = Modifier
            .size(48.dp)
            .semantics {
                role = Role.Button
                contentDescription = description
                if (enabled) {
                    this.onClick { currentClick(); true }
                } else {
                    disabled()
                }
            }
            .indication(interactionSource, LocalIndication.current)
            .pointerInput(enabled, onRepeat != null) {
                if (!enabled) return@pointerInput
                awaitEachGesture {
                    val down = awaitFirstDown()
                    val press = PressInteraction.Press(down.position)
                    // The pointer scope is a restricted suspend scope, so the
                    // ripple interactions are emitted from the composition scope.
                    scope.launch { interactionSource.emit(press) }
                    // Send on press so the key reacts immediately; hold-to-repeat
                    // keys keep sending until the finger lifts or drags away
                    // (a drag scrolls the key row instead of repeating).
                    currentClick()
                    val startMs = SystemClock.uptimeMillis()
                    var nextRepeatMs = KeyRepeatStartDelayMs
                    var canceled = false
                    while (true) {
                        val event = withTimeoutOrNull(KeyRepeatPollMs) { awaitPointerEvent() }
                        if (event != null) {
                            val change = event.changes.firstOrNull { it.id == down.id }
                            if (change == null || !change.pressed) break
                            if ((change.position - down.position).getDistance() > viewConfiguration.touchSlop) {
                                canceled = true
                                break
                            }
                        }
                        val repeat = currentRepeat ?: continue
                        val heldMs = SystemClock.uptimeMillis() - startMs
                        if (heldMs >= nextRepeatMs) {
                            repeat()
                            nextRepeatMs = heldMs + KeyRepeatIntervalMs
                        }
                    }
                    scope.launch {
                        interactionSource.emit(
                            if (canceled) PressInteraction.Cancel(press)
                            else PressInteraction.Release(press)
                        )
                    }
                }
            }
            .padding(vertical = 5.dp),
        color = containerColor,
        contentColor = contentColor,
        shape = RoundedCornerShape(6.dp)
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(labelText, fontFamily = FontFamily.Monospace, fontSize = 12.sp)
        }
    }
}
