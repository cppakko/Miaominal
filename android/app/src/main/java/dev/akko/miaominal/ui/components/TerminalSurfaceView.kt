package dev.akko.miaominal.ui.components

import androidx.core.graphics.ColorUtils
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsAnimationCompat
import androidx.core.view.WindowInsetsCompat
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import dev.akko.miaominal.ui.model.terminalRowText

import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RenderNode
import android.graphics.Typeface
import android.net.Uri
import android.text.InputType
import android.util.AttributeSet
import android.view.ActionMode
import android.view.KeyEvent
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.CursorAnchorInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.Magnifier
import android.widget.OverScroller
import dev.akko.miaominal.R
import dev.akko.miaominal.data.BackgroundPolicy
import dev.akko.miaominal.data.TerminalCellFlags
import dev.akko.miaominal.data.TerminalCellModel
import dev.akko.miaominal.data.TerminalCommandBlockModel
import dev.akko.miaominal.data.TerminalCommandMarkerModel
import dev.akko.miaominal.data.TerminalCommandStatus
import dev.akko.miaominal.data.TerminalFrameModel
import dev.akko.miaominal.data.TerminalModesModel
import dev.akko.miaominal.data.TerminalRowModel
import dev.akko.miaominal.data.TerminalCursorShape
import dev.akko.miaominal.data.TerminalSelectionKind
import dev.akko.miaominal.data.TerminalSelectionModel
import dev.akko.miaominal.data.TerminalSessionHandle
import dev.akko.miaominal.ui.model.TerminalGeometryPolicy
import dev.akko.miaominal.ui.model.TerminalGridSize
import dev.akko.miaominal.ui.model.TerminalModifierState
import dev.akko.miaominal.ui.model.TerminalScrollAccumulator
import dev.akko.miaominal.ui.model.terminalViewport
import java.nio.charset.StandardCharsets
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.roundToInt

/**
 * Grid renderer plus terminal input for one session.
 *
 * The view receives sparse render frames (full or changed rows), paints the
 * cell grid with monospace metrics, reports geometry changes so the session can
 * resize the remote PTY, and forwards IME/hardware input. Text is never turned
 * into a log list: only the current grid is stored.
 */
class TerminalSurfaceView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {

    var session: TerminalSessionHandle? = null
        set(value) {
            if (field === value) return
            field = value
            abortFling()
            stopEdgeScroll()
            dismissMagnifier()
            draggingHandle = DragHandle.None
            activeLinkUri = null
            onLinkDetected?.invoke(null)
            geometryPolicy.resetSession()
            rows.clear()
            rowNodes.clear()
            columns = 0
            lines = 0
            historySize = 0
            commandMarkers = emptyList()
            focusedCommandId = null
            composingText = null
            cursorShape = TerminalCursorShape.Block
            cursorColor = 0xFFE8EAED.toInt()
            cursorBlinking = true
            lastBellSequence = -1L
            bellFlashStartMs = 0L
            lastScrollActivityMs = 0L
            removeCallbacks(bellFlashRunnable)
            removeCallbacks(scrollbarFadeRunnable)
            resetCursorBlink()
            invalidate()
        }

    /**
     * Input is only forwarded while the session is writable. The flag is
     * updated by the screen from the session phase, and every send is wrapped
     * defensively so a disconnect racing the UI cannot crash the app.
     */
    var inputEnabled: Boolean = true
        set(value) {
            if (field == value) return
            field = value
            if (!value) {
                composingText = null
                invalidate()
            }
        }

    /** Called when the layout/font metrics imply a new terminal size. */
    var onGeometryChanged: ((columns: Int, rows: Int) -> Unit)? = null

    /** Called with the selected text when the user picks "explode" in the selection menu. */
    var onExplodeSelection: ((String) -> Unit)? = null

    /** Sticky Ctrl/Alt modifier state shared with the bottom key dock. */
    var modifierState: TerminalModifierState = TerminalModifierState()

    /** Called once a one-shot sticky modifier has been consumed by a keypress or IME commit. */
    var onConsumeOneShotModifiers: (() -> Unit)? = null

    /** Called during pinch-to-zoom gestures with the incremental scale factor. */
    var onScaleFontSize: ((Float) -> Unit)? = null

    /** Optional hook to open detected HTTP/HTTPS terminal hyperlinks; defaults to ACTION_VIEW. */
    var onOpenLink: ((String) -> Unit)? = null

    /** Called when hardware Ctrl+Shift+F requests toggling the scrollback search bar. */
    var onToggleSearch: (() -> Unit)? = null

    /** Called when hardware Ctrl+= / Ctrl+- requests adjusting font size by [deltaSp]. */
    var onAdjustFontSize: ((Float) -> Unit)? = null

    /** Called when hardware Ctrl+0 requests resetting font size to settings default. */
    var onResetFontSize: (() -> Unit)? = null

    /** Called when a clean tap detects or clears a hyperlink URI under the touched cell. */
    var onLinkDetected: ((String?) -> Unit)? = null

    /** Called when hardware Ctrl+Tab / Ctrl+Shift+Tab requests switching sessions; return true when handled. */
    var onSwitchSessionDelta: ((Int) -> Boolean)? = null

    /** Whether terminal BEL triggers haptic feedback. */
    var bellHapticEnabled: Boolean = true

    /** Whether terminal BEL triggers a brief visual flash overlay. */
    var visualBellEnabled: Boolean = true

    /** Optional hook invoked before pasting multi-line clipboard content. */
    var onRequestPasteConfirmation: ((String) -> Unit)? = null

    /** Called when tapping an OSC 133 command gutter marker to inspect the command block. */
    var onCommandBlockSelected: ((TerminalCommandBlockModel) -> Unit)? = null

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.MONOSPACE
        textSize = 14f * resources.displayMetrics.scaledDensity
    }
    private val backgroundPaint = Paint()
    private val cursorPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val geometryPolicy = TerminalGeometryPolicy()
    private var configuredLineHeightPx = 0f
    internal var cursorFocusedOverride: Boolean? = null
    private val imeAnimations = mutableSetOf<WindowInsetsAnimationCompat>()

    private val terminalAccessibility by lazy { TerminalAccessibility(this) }
    private var accessibilityNotificationPending = false
    private var lastAccessibilityNotification = 0L
    private val notifyAccessibleContent = Runnable {
        accessibilityNotificationPending = false
        lastAccessibilityNotification = SystemClock.uptimeMillis()
        terminalAccessibility.invalidateRoot()
    }

    init {
        ViewCompat.setAccessibilityDelegate(this, terminalAccessibility)
        // Focus is required for both input paths: hardware key events are
        // dispatched to the focused view, and the IME attaches to the focused
        // text editor. Without these flags `requestFocus()` is a no-op.
        isFocusable = true
        isFocusableInTouchMode = true

        // Inset the grid from the view edges so text never touches the screen
        // border. `onDraw` still fills the whole view with the terminal
        // background, so the padding area stays seamless.
        val inset = (8f * resources.displayMetrics.density).toInt()
        setPadding(inset, inset, inset, inset)
        ViewCompat.setWindowInsetsAnimationCallback(this,
            object : WindowInsetsAnimationCompat.Callback(DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
                override fun onPrepare(animation: WindowInsetsAnimationCompat) {
                    if (animation.typeMask and WindowInsetsCompat.Type.ime() != 0 && imeAnimations.add(animation)) {
                        geometryPolicy.beginImeAnimation()
                        removeCallbacks(settleGeometry)
                    }
                }

                override fun onProgress(insets: WindowInsetsCompat,
                    runningAnimations: MutableList<WindowInsetsAnimationCompat>): WindowInsetsCompat = insets

                override fun onEnd(animation: WindowInsetsAnimationCompat) {
                    if (!imeAnimations.remove(animation)) return
                    geometryPolicy.endImeAnimation()
                    if (!geometryPolicy.animating) {
                        removeCallbacks(settleGeometry)
                        // Compose's imePadding must finish laying out before measuring.
                        postOnAnimation(settleGeometry)
                    }
                }
            })
    }

    private var cellWidth = 1f
    private var cellHeight = 1f
    private var baseline = 0f

    private fun viewport() = terminalViewport(lines, cellHeight,
        (height - paddingTop - paddingBottom).toFloat(), cursorLine, displayOffset, modes.alternateScreen)

    private fun visibleRowCount(): Int =
        minOf(lines, floor((height - paddingTop - paddingBottom) / cellHeight).toInt())
            .coerceAtLeast(0)

    /**
     * Fallback for layouts without IME animation callbacks (manual window resize,
     * font changes). An initial grid is immediate; subsequent changes settle first.
     */
    private val settleGeometry = Runnable {
        reportGeometryIfChanged()
    }

    private var columns = 0
    private var lines = 0
    private var rows: MutableList<TerminalRowModel?> = mutableListOf()
    /** Recorded in row-local coordinates, so height animation only translates them. */
    private val rowNodes = mutableListOf<RenderNode?>()
    private var defaultFg = Color.WHITE
    private var defaultBg = Color.BLACK
    private var cursorVisible = false
    private var cursorLine = 0
    private var cursorColumn = 0
    private var cursorShape = TerminalCursorShape.Block
    private var cursorColor = 0xFFE8EAED.toInt()
    private var cursorBlinking = true
    private var cursorBlinkVisible = true
    private var lastBellSequence = -1L
    private var lastBellHapticMs = 0L
    private var bellFlashStartMs = 0L
    private val bellFlashPaint = Paint()
    private val bellFlashRunnable = Runnable { invalidate() }
    private var historySize = 0
    private var commandMarkers: List<TerminalCommandMarkerModel> = emptyList()
    private var focusedCommandId: Long? = null
    private val commandGutterPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private var lastScrollActivityMs = 0L
    private val scrollbarPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val scrollbarFadeRunnable = Runnable { invalidate() }
    private val inputMethodManager by lazy {
        context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
    }
    private var cursorAnchorMonitoring = false
    private val cursorAnchorMatrix = Matrix()
    private val screenLocation = IntArray(2)
    private var magnifier: Magnifier? = null
    private var lastSelectionCell: Pair<Int, Int>? = null
    private var selection: TerminalSelectionModel? = null
    private var displayOffset = 0
    private var modes = TerminalModesModel(
        bracketedPaste = false,
        appCursor = false,
        appKeypad = false,
        focusEvents = false,
        mouseProtocol = 0,
        mouseEncoding = 0,
        alternateScreen = false
    )
    private var composingText: String? = null

    private var selectionAnchor: Pair<Int, Int>? = null
    private var selecting = false
    /** Bumped whenever a new selection starts, so a stale ActionMode cannot clear it. */
    private var selectionGeneration = 0
    private var activeActionMode: ActionMode? = null
    private var downX = 0f
    private var downY = 0f
    private var lastDragY = 0f
    private val scrollMotion = TerminalScrollAccumulator()
    private var longPressScheduled = false
    private val scroller = OverScroller(context)
    private var velocityTracker: VelocityTracker? = null
    private var lastFlingY = 0
    private var pinching = false
    private var lastTouchX = 0f
    private var lastTouchY = 0f
    private var activeLinkUri: String? = null
    private enum class DragHandle { None, Start, End }
    private var draggingHandle = DragHandle.None
    private var activeDragX = 0f
    private var activeDragY = 0f
    private var edgeScrollActive = false
    private var lastTapUptimeMs = 0L
    private var lastTapX = 0f
    private var lastTapY = 0f
    private var consecutiveTaps = 0
    private val handlePaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val selectionEdgeScrollRunnable = object : Runnable {
        override fun run() {
            if ((!selecting && draggingHandle == DragHandle.None) || modes.alternateScreen || modes.mouseProtocol != 0) {
                edgeScrollActive = false
                return
            }
            val session = session ?: run {
                edgeScrollActive = false
                return
            }
            val threshold = cellHeight * 1.5f
            val scrollLines = when {
                activeDragY < paddingTop + threshold -> 1
                activeDragY > height - paddingBottom - threshold -> -1
                else -> 0
            }
            if (scrollLines != 0) {
                runCatching { session.scroll(scrollLines) }
                val (row, col) = cellAt(activeDragX, activeDragY)
                val side = if (draggingHandle == DragHandle.Start) SIDE_LEFT else SIDE_RIGHT
                runCatching { session.updateSelection(row, col, side) }
                invalidate()
                postDelayed(this, EDGE_SCROLL_INTERVAL_MS)
            } else {
                edgeScrollActive = false
            }
        }
    }

    private fun updateEdgeScroll(x: Float, y: Float) {
        activeDragX = x
        activeDragY = y
        if (modes.alternateScreen || modes.mouseProtocol != 0) {
            stopEdgeScroll()
            return
        }
        val threshold = cellHeight * 1.5f
        val nearEdge = y < paddingTop + threshold || y > height - paddingBottom - threshold
        if (nearEdge && !edgeScrollActive) {
            edgeScrollActive = true
            postDelayed(selectionEdgeScrollRunnable, EDGE_SCROLL_INTERVAL_MS)
        } else if (!nearEdge && edgeScrollActive) {
            stopEdgeScroll()
        }
    }

    private fun stopEdgeScroll() {
        edgeScrollActive = false
        removeCallbacks(selectionEdgeScrollRunnable)
    }
    private val scaleDetector = ScaleGestureDetector(
        context,
        object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
                if (onScaleFontSize == null) return false
                pinching = true
                longPressScheduled = false
                removeCallbacks(longPress)
                abortFling()
                return true
            }

            override fun onScale(detector: ScaleGestureDetector): Boolean {
                val factor = detector.scaleFactor
                if (factor.isFinite() && factor > 0f && abs(factor - 1f) > 0.002f) {
                    onScaleFontSize?.invoke(factor)
                }
                return true
            }
        }
    )

    private val flingRunnable = object : Runnable {
        override fun run() {
            if (!scroller.computeScrollOffset()) return
            val currentY = scroller.currY
            val deltaY = (currentY - lastFlingY).toFloat()
            lastFlingY = currentY
            val lineDelta = scrollMotion.move(deltaY, cellHeight)
            if (lineDelta != 0) dispatchScrollLines(lineDelta, lastTouchX, lastTouchY)
            if (!scroller.isFinished) postOnAnimation(this)
        }
    }

    private fun abortFling() {
        removeCallbacks(flingRunnable)
        scroller.forceFinished(true)
    }

    private val toggleCursorBlink = object : Runnable {
        override fun run() {
            if (!shouldBlinkCursor()) {
                cursorBlinkVisible = true
                return
            }
            cursorBlinkVisible = !cursorBlinkVisible
            invalidate()
            postDelayed(this, CURSOR_BLINK_MILLIS)
        }
    }

    private fun effectiveHasFocus(): Boolean = cursorFocusedOverride ?: hasFocus()

    private fun shouldBlinkCursor(): Boolean =
        isAttachedToWindow &&
            windowVisibility == VISIBLE &&
            effectiveHasFocus() &&
            cursorVisible &&
            cursorBlinking &&
            cursorShape != TerminalCursorShape.Hidden

    private fun updateCursorBlink() {
        if (!shouldBlinkCursor()) {
            removeCallbacks(toggleCursorBlink)
            cursorBlinkVisible = true
        } else {
            removeCallbacks(toggleCursorBlink)
            postDelayed(toggleCursorBlink, CURSOR_BLINK_MILLIS)
        }
    }

    private fun resetCursorBlink() {
        cursorBlinkVisible = true
        updateCursorBlink()
    }

    private val longPress = Runnable {
        if (!longPressScheduled) return@Runnable
        val anchor = selectionAnchor ?: return@Runnable
        selecting = true
        lastSelectionCell = anchor
        selectionGeneration += 1
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
        // Select the word under the finger: a plain point would leave the
        // selection empty (invisible) until the user drags, and the backend
        // collapses selections that start outside the grid.
        session?.startSelection(anchor.first, anchor.second, SIDE_LEFT, TerminalSelectionKind.SEMANTIC)
        showMagnifier(lastTouchX, lastTouchY)
        invalidate()
    }

    private fun showMagnifier(x: Float, y: Float) {
        if (!isAttachedToWindow || width <= 0 || height <= 0) return
        val clampedX = x.coerceIn(paddingLeft.toFloat(), (width - paddingRight).toFloat().coerceAtLeast(paddingLeft.toFloat()))
        val clampedY = y.coerceIn(paddingTop.toFloat(), (height - paddingBottom).toFloat().coerceAtLeast(paddingTop.toFloat()))
        val active = magnifier ?: runCatching { Magnifier.Builder(this).build() }.getOrNull()?.also {
            magnifier = it
        } ?: return
        runCatching { active.show(clampedX, clampedY) }
    }

    private fun dismissMagnifier() {
        magnifier?.let { runCatching { it.dismiss() } }
        lastSelectionCell = null
    }

    private fun pushCursorAnchorInfo() {
        if (!cursorAnchorMonitoring || !isAttachedToWindow || !hasFocus()) return
        if (!cursorVisible || lines <= 0 || cellHeight <= 1f) return
        val viewport = viewport()
        if (cursorLine !in viewport.firstRow until viewport.endRowExclusive) return
        getLocationOnScreen(screenLocation)
        cursorAnchorMatrix.reset()
        cursorAnchorMatrix.postTranslate(screenLocation[0].toFloat(), screenLocation[1].toFloat())
        val left = paddingLeft + cursorColumn * cellWidth
        val top = paddingTop + viewport.rowTop(cursorLine)
        val bottom = top + cellHeight
        val baselineY = top + baseline
        val builder = CursorAnchorInfo.Builder()
            .setMatrix(cursorAnchorMatrix)
            .setInsertionMarkerLocation(
                left,
                top,
                baselineY,
                bottom,
                CursorAnchorInfo.FLAG_HAS_VISIBLE_REGION
            )
        val composing = composingText
        if (!composing.isNullOrEmpty()) {
            builder.setComposingText(0, composing)
        }
        inputMethodManager?.updateCursorAnchorInfo(this, builder.build())
    }

    fun applyFrame(frame: TerminalFrameModel) {
        val backgroundChanged = defaultBg != frame.defaultBg
        val geometryChanged = columns != frame.columns || rows.size != frame.lines
        // Scroll frames change row positions, but most cell runs are unchanged.
        // Retain only recordings from the previous grid, including duplicate rows.
        val reusable = if (!backgroundChanged && !geometryChanged &&
            (frame.full || displayOffset != frame.displayOffset || frame.rows.size > rows.size / 2)) {
            buildMap<List<TerminalCellModel>, RenderNode> {
                rows.forEachIndexed { index, row ->
                    val node = rowNodes.getOrNull(index)
                    if (row != null && node != null && node.hasDisplayList()) put(row.cells, node)
                }
            }
        } else null
        val prevCursorLine = cursorLine
        val prevCursorColumn = cursorColumn
        val prevCursorVisible = cursorVisible
        val prevCursorShape = cursorShape
        val prevCursorBlinking = cursorBlinking
        val prevDisplayOffset = displayOffset
        columns = frame.columns
        lines = frame.lines
        historySize = frame.historySize
        defaultFg = frame.defaultFg
        defaultBg = frame.defaultBg
        cursorVisible = frame.cursorVisible
        cursorLine = frame.cursorLine
        cursorColumn = frame.cursorColumn
        cursorShape = frame.cursorShape
        cursorColor = frame.cursorColor
        cursorBlinking = frame.cursorBlinking
        selection = frame.selection
        displayOffset = frame.displayOffset
        modes = frame.modes
        commandMarkers = frame.commandMarkers
        focusedCommandId = frame.focusedCommandId
        if (displayOffset != prevDisplayOffset && historySize > 0 && !modes.alternateScreen) {
            lastScrollActivityMs = SystemClock.uptimeMillis()
        }
        if (lastBellSequence < 0L) {
            lastBellSequence = frame.bellSequence
        } else if (frame.bellSequence > lastBellSequence) {
            lastBellSequence = frame.bellSequence
            val now = SystemClock.uptimeMillis()
            if (now - lastBellHapticMs >= BELL_HAPTIC_THROTTLE_MS) {
                lastBellHapticMs = now
                if (bellHapticEnabled) {
                    performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                }
                if (visualBellEnabled) {
                    bellFlashStartMs = now
                    removeCallbacks(bellFlashRunnable)
                    postOnAnimation(bellFlashRunnable)
                }
            }
        }
        if (frame.full || geometryChanged) {
            rows = MutableList(frame.lines) { null }
            rowNodes.clear()
            repeat(frame.lines) { rowNodes.add(null) }
        } else if (backgroundChanged) {
            clearRowRecordings()
        }
        frame.rows.forEach { row ->
            if (row.row in rows.indices && rows[row.row] != row) {
                rows[row.row] = row
                rowNodes[row.row] = reusable?.get(row.cells)
            }
        }
        if (!accessibilityNotificationPending && frame.rows.isNotEmpty() &&
            (context.getSystemService(Context.ACCESSIBILITY_SERVICE) as android.view.accessibility.AccessibilityManager).isEnabled) {
            accessibilityNotificationPending = true
            postDelayed(notifyAccessibleContent, (1000L - (SystemClock.uptimeMillis() - lastAccessibilityNotification)).coerceAtLeast(0L))
        }
        if (cursorLine != prevCursorLine || cursorColumn != prevCursorColumn ||
            cursorVisible != prevCursorVisible || cursorShape != prevCursorShape ||
            cursorBlinking != prevCursorBlinking
        ) {
            resetCursorBlink()
        } else {
            updateCursorBlink()
        }
        if (cursorAnchorMonitoring && (
                cursorLine != prevCursorLine ||
                    cursorColumn != prevCursorColumn ||
                    cursorVisible != prevCursorVisible ||
                    displayOffset != prevDisplayOffset ||
                    geometryChanged
                )
        ) {
            pushCursorAnchorInfo()
        }
        invalidate()
    }

    internal fun accessibleRows(): List<Int> {
        val viewport = viewport()
        return (viewport.firstRow until viewport.endRowExclusive).filter { rows.getOrNull(it) != null }
    }
    internal fun accessibleRowText(id: Int): String = rows.getOrNull(id)?.let(::terminalRowText).orEmpty()
    internal fun accessibleRowBounds(id: Int): Rect {
        val top = paddingTop + viewport().rowTop(id)
        return Rect(paddingLeft, floor(top).toInt().coerceAtLeast(paddingTop), width - paddingRight,
            ceil(top + cellHeight).toInt().coerceAtMost(height - paddingBottom))
    }
    internal fun copyAccessibleRow(id: Int) {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
        clipboard.setPrimaryClip(android.content.ClipData.newPlainText("terminal", accessibleRowText(id)))
    }
    internal fun accessibleScroll(previous: Boolean) { session?.scroll(if (previous) visibleRowCount() else -visibleRowCount()) }
    override fun dispatchHoverEvent(event: android.view.MotionEvent): Boolean =
        terminalAccessibility.dispatchHoverEvent(event) || super.dispatchHoverEvent(event)

    /** Re-report the grid implied by the current layout (after switching sessions). */
    fun notifyGeometry() {
        reportGeometryIfChanged(force = true)
    }

    /** Reports the current grid unless the backend already knows it. */
    private fun reportGeometryIfChanged(force: Boolean = false) {
        if (width <= 0 || height <= 0) return
        val callback = onGeometryChanged ?: return
        val (columns, lines) = terminalSize()
        val size = geometryPolicy.takeReport(TerminalGridSize(columns, lines), force) ?: return
        callback(size.columns, size.rows)
    }

    private fun sendBytes(bytes: ByteArray) {
        val session = if (inputEnabled) session else return
        runCatching { session?.writeBytes(bytes) }
    }

    private fun sendKey(
        key: String,
        keyChar: String?,
        control: Boolean,
        alt: Boolean,
        shift: Boolean,
        phase: Int
    ): Boolean {
        val session = if (inputEnabled) session else return false
        return runCatching { session?.handleKey(key, keyChar, control, alt, shift, phase) }
            .getOrNull() ?: false
    }

    private fun sendPaste(text: String) {
        val session = if (inputEnabled) session else return
        runCatching { session?.paste(text) }
    }

    fun setTextSizePx(sizePx: Float) {
        setTypography(paint.typeface ?: Typeface.MONOSPACE, sizePx, configuredLineHeightPx)
    }

    fun setTypography(typeface: Typeface, textSizePx: Float, lineHeightPx: Float) {
        val clampedSize = textSizePx.coerceAtLeast(1f)
        val clampedLineHeight = lineHeightPx.coerceAtLeast(0f)
        val typefaceChanged = paint.typeface != typeface
        val sizeChanged = abs(paint.textSize - clampedSize) >= 0.5f
        val lineHeightChanged = abs(configuredLineHeightPx - clampedLineHeight) >= 0.5f
        if (!typefaceChanged && !sizeChanged && !lineHeightChanged) return
        paint.typeface = typeface
        paint.textSize = clampedSize
        configuredLineHeightPx = clampedLineHeight
        updateMetrics()
        clearRowRecordings()
        if (cursorAnchorMonitoring) pushCursorAnchorInfo()
        invalidate()
        // A different cell size changes how many columns and lines fit, and the
        // view keeps its pixel size, so onSizeChanged never fires: report the new
        // grid explicitly or the backend keeps resizing to the old one.
        scheduleGeometry()
    }

    private fun updateMetrics() {
        cellWidth = ceil(paint.measureText("M")).coerceAtLeast(1f)
        val metrics = paint.fontMetrics
        val naturalHeight = ceil(metrics.descent - metrics.ascent).coerceAtLeast(1f)
        cellHeight = maxOf(naturalHeight, ceil(configuredLineHeightPx)).coerceAtLeast(1f)
        baseline = -metrics.ascent + (cellHeight - naturalHeight) / 2f
    }

    private fun terminalSize(): Pair<Int, Int> {
        if (cellWidth <= 1f || cellHeight <= 1f) updateMetrics()
        val visibleColumns = floor((width - paddingLeft - paddingRight) / cellWidth).toInt()
        val visibleLines = floor((height - paddingTop - paddingBottom) / cellHeight).toInt()
        return visibleColumns.coerceAtLeast(2) to visibleLines.coerceAtLeast(1)
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (geometryPolicy.needsInitialReport) reportGeometryIfChanged()
        if (cursorAnchorMonitoring) post { pushCursorAnchorInfo() }
        scheduleGeometry()
    }

    private fun scheduleGeometry() {
        removeCallbacks(settleGeometry)
        if (!geometryPolicy.animating) postDelayed(settleGeometry, GEOMETRY_SETTLE_MILLIS)
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        clearRowRecordings()
        invalidate()
        scheduleGeometry()
        updateCursorBlink()
    }

    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        if (visibility == VISIBLE) {
            // Android can release hardware recordings while the window is hidden.
            // Restore from the retained grid on the first draw, even for an idle session.
            clearRowRecordings()
            invalidate()
        }
        updateCursorBlink()
    }

    override fun onDetachedFromWindow() {
        removeCallbacks(notifyAccessibleContent)
        accessibilityNotificationPending = false
        removeCallbacks(settleGeometry)
        removeCallbacks(toggleCursorBlink)
        bellFlashStartMs = 0L
        removeCallbacks(bellFlashRunnable)
        removeCallbacks(scrollbarFadeRunnable)
        cursorAnchorMonitoring = false
        dismissMagnifier()
        magnifier = null
        abortFling()
        stopEdgeScroll()
        velocityTracker?.recycle()
        velocityTracker = null
        imeAnimations.clear()
        geometryPolicy.detach()
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        canvas.drawColor(defaultBg)
        if (cellHeight <= 1f) updateMetrics()
        val viewport = viewport()
        val gridSave = canvas.save()
        canvas.clipRect(paddingLeft, paddingTop, width - paddingRight, height - paddingBottom)
        for (rowIndex in viewport.firstRow until viewport.endRowExclusive) {
            val row = rows.getOrNull(rowIndex) ?: continue
            val top = paddingTop + viewport.rowTop(rowIndex)
            val save = canvas.save()
            canvas.translate(paddingLeft.toFloat(), top)
            if (canvas.isHardwareAccelerated) {
                val node = rowNodes[rowIndex]?.takeIf { it.hasDisplayList() } ?: RenderNode("terminal-row").also {
                    it.setPosition(0, 0, ceil(row.cells.size * cellWidth).toInt(), ceil(cellHeight).toInt())
                    it.setClipToBounds(false)
                    val recording = it.beginRecording()
                    try { drawRow(recording, row) } finally { it.endRecording() }
                    rowNodes[rowIndex] = it
                }
                canvas.drawRenderNode(node)
            } else {
                // Bitmap screenshots / software canvases cannot draw RenderNodes.
                drawRow(canvas, row)
            }
            canvas.restoreToCount(save)
        }
        drawCursor(canvas)
        drawComposing(canvas)
        drawSelectionHandles(canvas)
        canvas.restoreToCount(gridSave)
        drawCommandMarkers(canvas)
        drawScrollIndicator(canvas)
        if (bellFlashStartMs > 0L) {
            val elapsed = SystemClock.uptimeMillis() - bellFlashStartMs
            if (elapsed in 0 until BELL_FLASH_DURATION_MS) {
                val alpha = ((1f - elapsed.toFloat() / BELL_FLASH_DURATION_MS) * 44f).roundToInt().coerceIn(0, 255)
                bellFlashPaint.color = ColorUtils.setAlphaComponent(cursorColor, alpha)
                canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), bellFlashPaint)
                postOnAnimation(bellFlashRunnable)
            } else {
                bellFlashStartMs = 0L
            }
        }
    }

    private fun drawCommandMarkers(canvas: Canvas) {
        if (modes.alternateScreen || commandMarkers.isEmpty()) return
        val viewport = viewport()
        if (viewport.endRowExclusive <= viewport.firstRow) return
        val density = resources.displayMetrics.density
        val barWidth = 3f * density
        val barLeft = 2.5f * density
        val barRight = barLeft + barWidth
        val radius = barWidth / 2f
        for (marker in commandMarkers) {
            val startRow = marker.visibleStartLine.coerceAtLeast(viewport.firstRow)
            val endRow = marker.visibleEndLine.coerceAtMost(viewport.endRowExclusive - 1)
            if (startRow > endRow) continue
            val baseColor = when (marker.status) {
                TerminalCommandStatus.Running -> COMMAND_RUNNING_COLOR
                TerminalCommandStatus.Finished ->
                    if ((marker.exitCode ?: 0) == 0) COMMAND_SUCCESS_COLOR else COMMAND_ERROR_COLOR
                TerminalCommandStatus.FinishedUnknown ->
                    if (ColorUtils.calculateLuminance(defaultBg) > 0.5) 0xFF5F6368.toInt() else 0xFF9AA0A6.toInt()
            }
            val isFocused = focusedCommandId != null && marker.id == focusedCommandId
            val top = (paddingTop + viewport.rowTop(startRow) + 2f * density).coerceAtLeast(paddingTop.toFloat())
            val bottom = (paddingTop + viewport.rowTop(endRow + 1) - 2f * density)
                .coerceAtMost((height - paddingBottom).toFloat())
            if (bottom <= top) continue
            if (isFocused) {
                commandGutterPaint.style = Paint.Style.FILL
                commandGutterPaint.color = ColorUtils.setAlphaComponent(baseColor, 28)
                canvas.drawRect(
                    paddingLeft.toFloat(),
                    paddingTop + viewport.rowTop(startRow),
                    (width - paddingRight).toFloat(),
                    paddingTop + viewport.rowTop(endRow + 1),
                    commandGutterPaint
                )
            }
            commandGutterPaint.style = Paint.Style.FILL
            commandGutterPaint.color = ColorUtils.setAlphaComponent(baseColor, if (isFocused) 245 else 185)
            canvas.drawRoundRect(barLeft, top, barRight, bottom, radius, radius, commandGutterPaint)
            if (marker.viewportLine in viewport.firstRow until viewport.endRowExclusive) {
                val dotCy = paddingTop + viewport.rowTop(marker.viewportLine) + cellHeight * 0.5f
                val dotRadius = if (isFocused) 3.4f * density else 2.6f * density
                commandGutterPaint.color = baseColor
                canvas.drawCircle(barLeft + barWidth * 0.5f, dotCy, dotRadius, commandGutterPaint)
            }
        }
    }

    private fun drawScrollIndicator(canvas: Canvas) {
        if (modes.alternateScreen || historySize <= 0 || lines <= 0) return
        val elapsed = SystemClock.uptimeMillis() - lastScrollActivityMs
        val shouldShow = displayOffset > 0 || elapsed in 0 until SCROLLBAR_VISIBLE_MS
        if (!shouldShow) return
        val alphaFactor = if (displayOffset > 0 || elapsed < SCROLLBAR_VISIBLE_MS - SCROLLBAR_FADE_MS) {
            1f
        } else {
            (1f - (elapsed - (SCROLLBAR_VISIBLE_MS - SCROLLBAR_FADE_MS)).toFloat() / SCROLLBAR_FADE_MS)
                .coerceIn(0f, 1f)
        }
        val density = resources.displayMetrics.density
        val trackTop = paddingTop.toFloat() + 4f * density
        val trackBottom = (height - paddingBottom).toFloat() - 4f * density
        val trackHeight = (trackBottom - trackTop).coerceAtLeast(1f)
        val totalLines = (historySize + lines).toFloat()
        val minThumbHeight = 24f * density
        val thumbHeight = (trackHeight * (lines.toFloat() / totalLines))
            .coerceIn(minThumbHeight.coerceAtMost(trackHeight), trackHeight)
        val scrollFraction = ((historySize - displayOffset).toFloat() / historySize.toFloat()).coerceIn(0f, 1f)
        val thumbTop = trackTop + (trackHeight - thumbHeight) * scrollFraction
        val thumbWidth = 3f * density
        val thumbRight = width - 3f * density
        val thumbLeft = thumbRight - thumbWidth
        val radius = thumbWidth / 2f
        val baseColor = if (ColorUtils.calculateLuminance(defaultBg) > 0.5) 0xFF1A1C1E.toInt() else 0xFFE8EAED.toInt()
        scrollbarPaint.color = ColorUtils.setAlphaComponent(baseColor, (alphaFactor * 110f).roundToInt().coerceIn(0, 255))
        canvas.drawRoundRect(thumbLeft, thumbTop, thumbRight, thumbTop + thumbHeight, radius, radius, scrollbarPaint)
        if (displayOffset == 0 && elapsed in 0 until SCROLLBAR_VISIBLE_MS) {
            removeCallbacks(scrollbarFadeRunnable)
            val delayMs = if (elapsed < SCROLLBAR_VISIBLE_MS - SCROLLBAR_FADE_MS) {
                (SCROLLBAR_VISIBLE_MS - SCROLLBAR_FADE_MS - elapsed).coerceAtLeast(16L)
            } else {
                16L
            }
            postDelayed(scrollbarFadeRunnable, delayMs)
        }
    }

    private fun handleCenter(range: TerminalSelectionModel, handle: DragHandle): Pair<Float, Float>? {
        val viewport = viewport()
        val line = if (handle == DragHandle.Start) range.startLine else range.endLine
        if (line !in viewport.firstRow until viewport.endRowExclusive) return null
        val density = resources.displayMetrics.density
        val radius = 10f * density
        val x = if (handle == DragHandle.Start) {
            paddingLeft + range.startColumn * cellWidth
        } else {
            paddingLeft + (range.endColumn + 1) * cellWidth
        }
        val y = paddingTop + viewport.rowTop(line + 1) + radius
        return x to y
    }

    private fun drawSelectionHandles(canvas: Canvas) {
        val range = selection ?: return
        val density = resources.displayMetrics.density
        val radius = 10f * density
        handlePaint.color = cursorColor
        handlePaint.style = Paint.Style.FILL
        listOf(DragHandle.Start, DragHandle.End).forEach { handle ->
            val (cx, cy) = handleCenter(range, handle) ?: return@forEach
            canvas.drawCircle(cx, cy, radius, handlePaint)
            // Small stem pointing up to the selection edge.
            val topY = cy - radius
            val half = radius * 0.5f
            if (handle == DragHandle.Start) {
                canvas.drawRect(cx - half * 0.6f, topY - 4f * density, cx + radius * 0.8f, topY + 2f * density, handlePaint)
            } else {
                canvas.drawRect(cx - radius * 0.8f, topY - 4f * density, cx + half * 0.6f, topY + 2f * density, handlePaint)
            }
        }
    }

    private fun hitTestSelectionHandle(x: Float, y: Float): DragHandle {
        val range = selection ?: return DragHandle.None
        val hitRadius = 28f * resources.displayMetrics.density
        var bestHandle = DragHandle.None
        var bestDistSq = hitRadius * hitRadius
        listOf(DragHandle.Start, DragHandle.End).forEach { handle ->
            val (cx, cy) = handleCenter(range, handle) ?: return@forEach
            val dx = x - cx
            val dy = y - cy
            val distSq = dx * dx + dy * dy
            if (distSq <= bestDistSq) {
                bestDistSq = distSq
                bestHandle = handle
            }
        }
        return bestHandle
    }

    private fun clearRowRecordings() {
        rowNodes.indices.forEach { rowNodes[it] = null }
    }

    private fun effectiveCellBg(cell: TerminalCellModel): Int = when {
        cell.flags and TerminalCellFlags.SEARCH_CURRENT != 0 -> SEARCH_CURRENT_BG
        cell.flags and TerminalCellFlags.SEARCH_MATCH != 0 ->
            ColorUtils.blendARGB(cell.bg, SEARCH_MATCH_BG, 0.55f)
        else -> cell.bg
    }

    private fun drawRow(canvas: Canvas, row: TerminalRowModel) {
        // Background runs first so glyphs sit on top; spacer cells share the
        // background run so wide characters never leave half-cell gaps.
        var column = 0
        while (column < row.cells.size) {
            val cell = row.cells[column]
            val bg = effectiveCellBg(cell)
            val hasSearchHighlight = cell.flags and
                (TerminalCellFlags.SEARCH_MATCH or TerminalCellFlags.SEARCH_CURRENT) != 0
            if (bg == defaultBg && !hasSearchHighlight) {
                column++
                continue
            }
            var span = 1
            while (column + span < row.cells.size && effectiveCellBg(row.cells[column + span]) == bg) {
                span++
            }
            backgroundPaint.color = bg
            canvas.drawRect(
                column * cellWidth,
                0f,
                (column + span) * cellWidth,
                cellHeight,
                backgroundPaint
            )
            column += span
        }
        for ((columnIndex, cell) in row.cells.withIndex()) {
            if (cell.flags and TerminalCellFlags.SPACER != 0) continue
            val decorated = cell.flags and (TerminalCellFlags.UNDERLINE or TerminalCellFlags.STRIKETHROUGH) != 0
            if (cell.text.isBlank() && !decorated) continue
            val bg = effectiveCellBg(cell)
            paint.color = when {
                cell.flags and TerminalCellFlags.SEARCH_CURRENT != 0 -> SEARCH_CURRENT_FG
                cell.flags and TerminalCellFlags.SEARCH_MATCH != 0 ->
                    if (ColorUtils.calculateContrast(cell.fg, bg) >= 3.0) cell.fg
                    else if (ColorUtils.calculateLuminance(bg) > 0.5) SEARCH_CURRENT_FG
                    else Color.WHITE
                else -> cell.fg
            }
            paint.isFakeBoldText = cell.flags and TerminalCellFlags.BOLD != 0
            paint.textSkewX = if (cell.flags and TerminalCellFlags.ITALIC != 0) -0.25f else 0f
            paint.alpha = if (cell.flags and TerminalCellFlags.DIM != 0) 160 else 255
            val x = columnIndex * cellWidth
            val spanWidth = if (cell.flags and TerminalCellFlags.WIDE != 0) cellWidth * 2f else cellWidth
            if (!cell.text.isBlank()) canvas.drawText(cell.text, x, baseline, paint)
            if (cell.flags and TerminalCellFlags.UNDERLINE != 0) {
                val underlineTop = (baseline + 2f).coerceAtMost((cellHeight - 2f).coerceAtLeast(0f))
                canvas.drawRect(x, underlineTop, x + spanWidth, (underlineTop + 2f).coerceAtMost(cellHeight), paint)
            }
            if (cell.flags and TerminalCellFlags.STRIKETHROUGH != 0) {
                val strikeTop = (baseline - cellHeight / 3f).coerceIn(0f, (cellHeight - 2f).coerceAtLeast(0f))
                canvas.drawRect(x, strikeTop, x + spanWidth, (strikeTop + 2f).coerceAtMost(cellHeight), paint)
            }
            paint.alpha = 255
            paint.isFakeBoldText = false
            paint.textSkewX = 0f
        }
    }

    private fun drawCursor(canvas: Canvas) {
        if (!cursorVisible || cursorShape == TerminalCursorShape.Hidden) return
        val viewport = viewport()
        if (cursorLine !in viewport.firstRow until viewport.endRowExclusive) return
        val row = rows.getOrNull(cursorLine)
        val cell = row?.cells?.getOrNull(cursorColumn)
        val cursorWidth = if (cell != null && cell.flags and TerminalCellFlags.WIDE != 0) {
            cellWidth * 2f
        } else {
            cellWidth
        }
        val left = paddingLeft + cursorColumn * cellWidth
        val top = paddingTop + viewport.rowTop(cursorLine)
        val right = left + cursorWidth
        val bottom = top + cellHeight
        val density = resources.displayMetrics.density

        if (!effectiveHasFocus()) {
            cursorPaint.style = Paint.Style.STROKE
            cursorPaint.strokeWidth = maxOf(1.5f, 1.5f * density)
            cursorPaint.color = cursorColor
            val halfStroke = cursorPaint.strokeWidth / 2f
            canvas.drawRect(
                left + halfStroke,
                top + halfStroke,
                right - halfStroke,
                bottom - halfStroke,
                cursorPaint
            )
            return
        }

        if (cursorBlinking && !cursorBlinkVisible) return

        cursorPaint.style = Paint.Style.FILL
        cursorPaint.color = cursorColor
        when (cursorShape) {
            TerminalCursorShape.Block -> {
                canvas.drawRect(left, top, right, bottom, cursorPaint)
                if (cell != null && !cell.text.isBlank()) {
                    paint.color = defaultBg
                    paint.isFakeBoldText = cell.flags and TerminalCellFlags.BOLD != 0
                    paint.textSkewX = if (cell.flags and TerminalCellFlags.ITALIC != 0) -0.25f else 0f
                    paint.alpha = 255
                    canvas.drawText(cell.text, left, top + baseline, paint)
                    paint.isFakeBoldText = false
                    paint.textSkewX = 0f
                }
            }
            TerminalCursorShape.Beam -> {
                val beamWidth = maxOf(2f, 2f * density).coerceAtMost(cursorWidth)
                canvas.drawRect(left, top, left + beamWidth, bottom, cursorPaint)
            }
            TerminalCursorShape.Underline -> {
                val barHeight = maxOf(2f, 2.5f * density).coerceAtMost(cellHeight)
                canvas.drawRect(left, bottom - barHeight, right, bottom, cursorPaint)
            }
            TerminalCursorShape.Hidden -> Unit
        }
    }

    private fun drawComposing(canvas: Canvas) {
        val composing = composingText ?: return
        if (composing.isEmpty()) return
        val viewport = viewport()
        if (cursorLine !in viewport.firstRow until viewport.endRowExclusive) return
        val left = paddingLeft + cursorColumn * cellWidth
        val top = paddingTop + viewport.rowTop(cursorLine)
        val width = paint.measureText(composing).coerceAtLeast(cellWidth)
        backgroundPaint.color = ColorUtils.setAlphaComponent(defaultBg, 235)
        canvas.drawRect(left, top, left + width, top + cellHeight, backgroundPaint)
        paint.color = defaultFg
        paint.alpha = 255
        canvas.drawText(composing, left, top + baseline, paint)
        val underlineTop = (top + cellHeight - 2f).coerceAtLeast(top)
        canvas.drawRect(left, underlineTop, left + width, top + cellHeight, paint)
    }

    // ------------------------------------------------------------------
    // Input
    // ------------------------------------------------------------------

    private fun cellAt(x: Float, y: Float): Pair<Int, Int> {
        val frameRow = viewport().rowAt(y - paddingTop)
        val column = floor((x - paddingLeft) / cellWidth).toInt().coerceAtLeast(0)
        // Touch positions are view rows and the backend expects buffer lines
        // (negative values are scrollback), so shift by the row drawn at the top
        // and by the current scroll offset. Everything is clamped to the grid the
        // backend actually has: a stale grid (font change, keyboard animation)
        // can be shorter than the view, and a line outside the grid makes the
        // selection collapse to nothing.
        val line = frameRow - displayOffset
        return line to column.coerceIn(0, (columns - 1).coerceAtLeast(0))
    }

    /** Selection bounds in view coordinates, used to anchor the floating toolbar. */
    private fun selectionBoundsInView(): Rect? {
        val range = selection ?: return null
        val viewport = viewport()
        if (viewport.endRowExclusive <= viewport.firstRow) return null
        val topRow = range.startLine.coerceIn(viewport.firstRow, viewport.endRowExclusive - 1)
        val bottomRow = range.endLine.coerceIn(viewport.firstRow, viewport.endRowExclusive - 1)
        return Rect(
            (paddingLeft + range.startColumn * cellWidth).toInt(),
            (paddingTop + viewport.rowTop(topRow)).toInt().coerceAtLeast(paddingTop),
            (paddingLeft + (range.endColumn + 1) * cellWidth).toInt(),
            (paddingTop + viewport.rowTop(bottomRow + 1)).toInt().coerceAtMost(height - paddingBottom)
        )
    }

    private fun viewportCellAt(x: Float, y: Float): Pair<Int, Int> {
        val row = viewport().rowAt(y - paddingTop).coerceIn(0, (lines - 1).coerceAtLeast(0))
        val column = floor((x - paddingLeft) / cellWidth).toInt().coerceIn(0, (columns - 1).coerceAtLeast(0))
        return row to column
    }

    private fun dispatchScrollLines(lineDelta: Int, anchorX: Float, anchorY: Float) {
        val session = session ?: return
        if (lineDelta == 0) return
        if (modes.mouseProtocol != 0) {
            if (!inputEnabled || columns <= 0 || lines <= 0) return
            val (viewportRow, col) = viewportCellAt(anchorX, anchorY)
            val button = if (lineDelta > 0) 64 else 65
            val repeats = abs(lineDelta).coerceAtMost(12)
            repeat(repeats) {
                runCatching {
                    session.sendMouse(
                        button = button,
                        column = col,
                        line = viewportRow,
                        pressed = true,
                        motion = false,
                        shift = false,
                        alt = modifierState.altActive,
                        control = modifierState.ctrlActive
                    )
                }
            }
            return
        }
        if (modes.alternateScreen) {
            if (!inputEnabled) return
            val key = if (lineDelta > 0) "up" else "down"
            val repeats = abs(lineDelta).coerceAtMost(12)
            repeat(repeats) {
                sendKey(key, null, false, false, false, 0)
            }
            return
        }
        runCatching { session.scroll(lineDelta) }
    }

    private fun openExternalLink(uriText: String) {
        val parsed = runCatching { Uri.parse(uriText) }.getOrNull() ?: return
        val scheme = parsed.scheme?.lowercase() ?: return
        if (scheme != "http" && scheme != "https") return
        val policy = BackgroundPolicy.from(context)
        policy?.beginExternalFlow()
        runCatching {
            val intent = Intent(Intent.ACTION_VIEW, parsed).apply {
                if (context !is android.app.Activity) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(intent)
        }.onFailure {
            policy?.endExternalFlow()
        }
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_SCROLL && session != null) {
            val vScroll = event.getAxisValue(MotionEvent.AXIS_VSCROLL)
            if (vScroll != 0f) {
                val lines = (vScroll * 3f).roundToInt().let {
                    if (it == 0) {
                        if (vScroll > 0f) 1 else -1
                    } else {
                        it
                    }
                }
                dispatchScrollLines(lines, event.x, event.y)
                return true
            }
        }
        return super.onGenericMotionEvent(event)
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val session = session ?: return false
        lastTouchX = event.x
        lastTouchY = event.y
        if (onScaleFontSize != null) {
            scaleDetector.onTouchEvent(event)
            if (scaleDetector.isInProgress || event.pointerCount > 1) {
                pinching = true
                longPressScheduled = false
                removeCallbacks(longPress)
                abortFling()
                if (event.actionMasked == MotionEvent.ACTION_UP || event.actionMasked == MotionEvent.ACTION_CANCEL) {
                    velocityTracker?.recycle()
                    velocityTracker = null
                    pinching = false
                    selecting = false
                }
                return true
            }
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pinching = false
                abortFling()
                stopEdgeScroll()
                val hitHandle = hitTestSelectionHandle(event.x, event.y)
                val range = selection
                if (hitHandle != DragHandle.None && range != null) {
                    draggingHandle = hitHandle
                    selecting = false
                    longPressScheduled = false
                    removeCallbacks(longPress)
                    val anchorLine = if (hitHandle == DragHandle.Start) range.endLine - displayOffset else range.startLine - displayOffset
                    val anchorCol = if (hitHandle == DragHandle.Start) range.endColumn else range.startColumn
                    val anchorSide = if (hitHandle == DragHandle.Start) SIDE_RIGHT else SIDE_LEFT
                    selectionGeneration += 1
                    lastSelectionCell = cellAt(event.x, event.y)
                    activeActionMode?.finish()
                    performHapticFeedback(HapticFeedbackConstants.TEXT_HANDLE_MOVE)
                    runCatching { session.startSelection(anchorLine, anchorCol, anchorSide, TerminalSelectionKind.SIMPLE) }
                    onLinkDetected?.invoke(null)
                    showMagnifier(event.x, event.y)
                    invalidate()
                    return true
                }
                velocityTracker?.recycle()
                velocityTracker = VelocityTracker.obtain().also { it.addMovement(event) }
                downX = event.x
                downY = event.y
                lastDragY = event.y
                scrollMotion.reset()
                selectionAnchor = cellAt(event.x, event.y)
                selecting = false
                longPressScheduled = true
                postDelayed(longPress, 450)
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                if (pinching) return true
                velocityTracker?.addMovement(event)
                if (draggingHandle != DragHandle.None) {
                    val cell = cellAt(event.x, event.y)
                    if (cell != lastSelectionCell) {
                        lastSelectionCell = cell
                        performHapticFeedback(HapticFeedbackConstants.TEXT_HANDLE_MOVE)
                    }
                    val side = if (draggingHandle == DragHandle.Start) SIDE_LEFT else SIDE_RIGHT
                    runCatching { session.updateSelection(cell.first, cell.second, side) }
                    showMagnifier(event.x, event.y)
                    updateEdgeScroll(event.x, event.y)
                    invalidate()
                } else if (selecting) {
                    val cell = cellAt(event.x, event.y)
                    if (cell != lastSelectionCell) {
                        lastSelectionCell = cell
                        performHapticFeedback(HapticFeedbackConstants.TEXT_HANDLE_MOVE)
                    }
                    session.updateSelection(cell.first, cell.second, SIDE_RIGHT)
                    showMagnifier(event.x, event.y)
                    updateEdgeScroll(event.x, event.y)
                    invalidate()
                } else {
                    val totalDelta = event.y - downY
                    if (abs(totalDelta) > cellHeight) {
                        longPressScheduled = false
                        removeCallbacks(longPress)
                    }
                    val deltaY = event.y - lastDragY
                    val lineDelta = scrollMotion.move(deltaY, cellHeight)
                    lastDragY = event.y
                    if (lineDelta != 0) {
                        dispatchScrollLines(lineDelta, event.x, event.y)
                    }
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                longPressScheduled = false
                removeCallbacks(longPress)
                stopEdgeScroll()
                dismissMagnifier()
                val tracker = velocityTracker
                tracker?.addMovement(event)
                tracker?.computeCurrentVelocity(1000)
                if (draggingHandle != DragHandle.None) {
                    draggingHandle = DragHandle.None
                    startSelectionActionMode(event.x, event.y)
                } else if (!pinching) {
                    if (selecting) {
                        startSelectionActionMode(downX, downY)
                    } else if (abs(event.x - downX) < cellWidth && abs(event.y - downY) < cellHeight) {
                        val now = SystemClock.uptimeMillis()
                        val tapSlop = ViewConfiguration.get(context).scaledTouchSlop * 2f
                        val isMultiTap = modes.mouseProtocol == 0 &&
                            (now - lastTapUptimeMs) <= ViewConfiguration.getDoubleTapTimeout() &&
                            abs(event.x - lastTapX) <= tapSlop &&
                            abs(event.y - lastTapY) <= tapSlop
                        consecutiveTaps = if (isMultiTap) (consecutiveTaps % 3) + 1 else 1
                        lastTapUptimeMs = now
                        lastTapX = event.x
                        lastTapY = event.y
                        when (consecutiveTaps) {
                            2 -> {
                                val (row, col) = cellAt(event.x, event.y)
                                selectionGeneration += 1
                                activeActionMode?.finish()
                                runCatching { session.startSelection(row, col, SIDE_LEFT, TerminalSelectionKind.SEMANTIC) }
                                onLinkDetected?.invoke(null)
                                startSelectionActionMode(event.x, event.y)
                                invalidate()
                            }
                            3 -> {
                                val (row, col) = cellAt(event.x, event.y)
                                selectionGeneration += 1
                                activeActionMode?.finish()
                                runCatching { session.startSelection(row, col, SIDE_LEFT, TerminalSelectionKind.LINES) }
                                onLinkDetected?.invoke(null)
                                startSelectionActionMode(event.x, event.y)
                                invalidate()
                            }
                            else -> {
                                session.clearSelection()
                                // The selection is gone: dismiss the floating toolbar too.
                                activeActionMode?.finish()
                                if (modes.mouseProtocol != 0 && inputEnabled && columns > 0 && lines > 0) {
                                    val (row, col) = viewportCellAt(event.x, event.y)
                                    runCatching {
                                        session.sendMouse(
                                            button = 0,
                                            column = col,
                                            line = row,
                                            pressed = true,
                                            motion = false,
                                            shift = false,
                                            alt = modifierState.altActive,
                                            control = modifierState.ctrlActive
                                        )
                                        session.sendMouse(
                                            button = 0,
                                            column = col,
                                            line = row,
                                            pressed = false,
                                            motion = false,
                                            shift = false,
                                            alt = modifierState.altActive,
                                            control = modifierState.ctrlActive
                                        )
                                    }
                                    onLinkDetected?.invoke(null)
                                } else {
                                    val (linkRow, linkCol) = viewportCellAt(event.x, event.y)
                                    val gutterTapped = !modes.alternateScreen &&
                                        commandMarkers.isNotEmpty() &&
                                        event.x <= paddingLeft + cellWidth * 1.25f
                                    val tappedMarker = if (gutterTapped) {
                                        commandMarkers.firstOrNull {
                                            linkRow in it.visibleStartLine..it.visibleEndLine
                                        }
                                    } else {
                                        null
                                    }
                                    val tappedBlock = tappedMarker?.let { marker ->
                                        runCatching {
                                            session.commandBlockById(marker.id) ?: session.commandBlockAt(linkRow)
                                        }.getOrNull()
                                    }
                                    if (tappedBlock != null && onCommandBlockSelected != null) {
                                        performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                                        onLinkDetected?.invoke(null)
                                        onCommandBlockSelected?.invoke(tappedBlock)
                                        requestFocus()
                                    } else {
                                        val link = runCatching { session.linkAt(linkRow, linkCol) }.getOrNull()
                                        if (link != null && (event.metaState and KeyEvent.META_CTRL_ON) != 0) {
                                            onOpenLink?.invoke(link.uri) ?: openExternalLink(link.uri)
                                        } else {
                                            onLinkDetected?.invoke(link?.uri)
                                        }
                                        requestFocus()
                                        if (link == null) showSoftInput()
                                    }
                                }
                                if (modes.mouseProtocol != 0) {
                                    requestFocus()
                                    showSoftInput()
                                }
                            }
                        }
                    } else if (!modes.alternateScreen && modes.mouseProtocol == 0 && tracker != null) {
                        consecutiveTaps = 0
                        val vy = tracker.yVelocity
                        val minVelocity = ViewConfiguration.get(context).scaledMinimumFlingVelocity.toFloat()
                        if (abs(vy) >= minVelocity) {
                            lastFlingY = 0
                            scroller.fling(0, 0, 0, vy.roundToInt(), 0, 0, -50_000, 50_000)
                            removeCallbacks(flingRunnable)
                            postOnAnimation(flingRunnable)
                        }
                    }
                }
                tracker?.recycle()
                velocityTracker = null
                pinching = false
                selecting = false
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                longPressScheduled = false
                removeCallbacks(longPress)
                stopEdgeScroll()
                dismissMagnifier()
                velocityTracker?.recycle()
                velocityTracker = null
                if (draggingHandle != DragHandle.None) {
                    draggingHandle = DragHandle.None
                    startSelectionActionMode(event.x, event.y)
                } else if (!pinching && selecting) {
                    startSelectionActionMode(downX, downY)
                }
                pinching = false
                selecting = false
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    private fun showSoftInput() {
        val manager = context.getSystemService(Context.INPUT_METHOD_SERVICE) as? android.view.inputmethod.InputMethodManager
        manager?.showSoftInput(this, android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT)
    }
    override fun onCheckIsTextEditor(): Boolean = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS or
            InputType.TYPE_TEXT_FLAG_MULTI_LINE
        outAttrs.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN
        return TerminalInputConnection()
    }

    override fun onFocusChanged(gainFocus: Boolean, direction: Int, previouslyFocusedRect: android.graphics.Rect?) {
        super.onFocusChanged(gainFocus, direction, previouslyFocusedRect)
        session?.focused = gainFocus
        if (!gainFocus) {
            cursorAnchorMonitoring = false
        } else if (cursorAnchorMonitoring) {
            pushCursorAnchorInfo()
        }
        resetCursorBlink()
        invalidate()
    }

    /** Type text without pressing Enter; used for snippets. */
    fun typeText(text: String) {
        if (text.isEmpty() || !inputEnabled) return
        requestFocus()
        showSoftInput()
        sendBytes(text.toByteArray(StandardCharsets.UTF_8))
    }

    fun copySelection(): String? = runCatching { session?.selectionText() }.getOrNull()

    private fun copyTextToClipboard(label: String, text: String) {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        clipboard.setPrimaryClip(android.content.ClipData.newPlainText(label, text))
    }

    private fun copySelectionToClipboard(): Boolean {
        val text = copySelection()?.takeIf { it.isNotEmpty() } ?: return false
        copyTextToClipboard("terminal", text)
        return true
    }

    fun pasteText(text: String) {
        if (text.isNotEmpty()) sendPaste(text)
    }

    fun pasteFromClipboard() {
        val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        val text = clipboard.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString() ?: return
        if (text.isEmpty()) return
        if (onRequestPasteConfirmation != null && (text.contains('\n') || text.contains('\r'))) {
            onRequestPasteConfirmation?.invoke(text)
        } else {
            sendPaste(text)
        }
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (handleHardwareKey(event, phase = 0)) return true
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (handleHardwareKey(event, phase = 2)) return true
        return super.onKeyUp(keyCode, event)
    }

    /** Returns true when the event was encoded and sent to the remote. */
    fun handleHardwareKey(event: KeyEvent, phase: Int): Boolean {
        if (session == null || !inputEnabled) return false
        if (phase == 0) resetCursorBlink()
        if (KeyEvent.isModifierKey(event.keyCode)) return false
        val control = event.isCtrlPressed || modifierState.ctrlActive
        val alt = event.isAltPressed || modifierState.altActive
        val shift = event.isShiftPressed
        if (phase == 0) {
            if (control && event.keyCode == KeyEvent.KEYCODE_TAB &&
                onSwitchSessionDelta?.invoke(if (shift) -1 else 1) == true
            ) {
                if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                return true
            }
            if (control && !alt && event.keyCode == KeyEvent.KEYCODE_INSERT) {
                copySelectionToClipboard()
                if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                return true
            }
            if (shift && !control && !alt && event.keyCode == KeyEvent.KEYCODE_INSERT) {
                pasteFromClipboard()
                return true
            }
            if (control && shift) {
                when (event.keyCode) {
                    KeyEvent.KEYCODE_C -> {
                        copySelectionToClipboard()
                        if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                        return true
                    }
                    KeyEvent.KEYCODE_V -> {
                        pasteFromClipboard()
                        if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                        return true
                    }
                    KeyEvent.KEYCODE_F -> {
                        onToggleSearch?.invoke()
                        if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                        return true
                    }
                    KeyEvent.KEYCODE_DPAD_UP -> {
                        if (runCatching { session?.jumpPreviousCommand() }.getOrNull() == true) {
                            if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                            return true
                        }
                    }
                    KeyEvent.KEYCODE_DPAD_DOWN -> {
                        if (runCatching { session?.jumpNextCommand() }.getOrNull() == true) {
                            if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                            return true
                        }
                    }
                }
            }
            if (control && !alt) {
                when (event.keyCode) {
                    KeyEvent.KEYCODE_EQUALS, KeyEvent.KEYCODE_PLUS, KeyEvent.KEYCODE_NUMPAD_ADD -> {
                        onAdjustFontSize?.invoke(1f)
                        if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                        return true
                    }
                    KeyEvent.KEYCODE_MINUS, KeyEvent.KEYCODE_NUMPAD_SUBTRACT -> {
                        onAdjustFontSize?.invoke(-1f)
                        if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                        return true
                    }
                    KeyEvent.KEYCODE_0, KeyEvent.KEYCODE_NUMPAD_0 -> {
                        onResetFontSize?.invoke()
                        if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
                        return true
                    }
                }
            }
            if (shift && !control && !alt && !modes.alternateScreen) {
                when (event.keyCode) {
                    KeyEvent.KEYCODE_PAGE_UP -> {
                        runCatching { session?.scroll(visibleRowCount().coerceAtLeast(1)) }
                        return true
                    }
                    KeyEvent.KEYCODE_PAGE_DOWN -> {
                        runCatching { session?.scroll(-visibleRowCount().coerceAtLeast(1)) }
                        return true
                    }
                }
            }
            onLinkDetected?.invoke(null)
            if (focusedCommandId != null) {
                runCatching { session?.clearFocusedCommand() }
            }
        }
        val named = namedKeyFor(event.keyCode, control || alt)
        val keyChar = if (!control && !alt && event.unicodeChar != 0) {
            String(Character.toChars(event.unicodeChar))
        } else {
            null
        }
        if (named != null) {
            val sent = sendKey(named, keyChar, control, alt, shift, phase)
            if (sent && phase == 0 && modifierState.anyActive) {
                onConsumeOneShotModifiers?.invoke()
            }
            return sent
        }
        if (phase == 2) return false
        if (!keyChar.isNullOrEmpty() && !keyChar[0].isISOControl()) {
            val bytes = keyChar.toByteArray(StandardCharsets.UTF_8)
            sendBytes(if (alt) byteArrayOf(0x1b) + bytes else bytes)
            if (modifierState.anyActive) onConsumeOneShotModifiers?.invoke()
            return true
        }
        return false
    }

    private fun namedKeyFor(keyCode: Int, hasCtrlOrAlt: Boolean): String? = when (keyCode) {
        KeyEvent.KEYCODE_DPAD_UP -> "up"
        KeyEvent.KEYCODE_DPAD_DOWN -> "down"
        KeyEvent.KEYCODE_DPAD_LEFT -> "left"
        KeyEvent.KEYCODE_DPAD_RIGHT -> "right"
        KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> "enter"
        KeyEvent.KEYCODE_TAB -> "tab"
        KeyEvent.KEYCODE_ESCAPE -> "escape"
        KeyEvent.KEYCODE_DEL -> "backspace"
        KeyEvent.KEYCODE_FORWARD_DEL -> "delete"
        KeyEvent.KEYCODE_INSERT -> "insert"
        KeyEvent.KEYCODE_MOVE_HOME -> "home"
        KeyEvent.KEYCODE_MOVE_END -> "end"
        KeyEvent.KEYCODE_PAGE_UP -> "pageup"
        KeyEvent.KEYCODE_PAGE_DOWN -> "pagedown"
        KeyEvent.KEYCODE_F1 -> "f1"
        KeyEvent.KEYCODE_F2 -> "f2"
        KeyEvent.KEYCODE_F3 -> "f3"
        KeyEvent.KEYCODE_F4 -> "f4"
        KeyEvent.KEYCODE_F5 -> "f5"
        KeyEvent.KEYCODE_F6 -> "f6"
        KeyEvent.KEYCODE_F7 -> "f7"
        KeyEvent.KEYCODE_F8 -> "f8"
        KeyEvent.KEYCODE_F9 -> "f9"
        KeyEvent.KEYCODE_F10 -> "f10"
        KeyEvent.KEYCODE_F11 -> "f11"
        KeyEvent.KEYCODE_F12 -> "f12"
        else -> when {
            hasCtrlOrAlt && keyCode == KeyEvent.KEYCODE_SPACE -> "space"
            hasCtrlOrAlt && keyCode == KeyEvent.KEYCODE_LEFT_BRACKET -> "["
            hasCtrlOrAlt && keyCode == KeyEvent.KEYCODE_RIGHT_BRACKET -> "]"
            hasCtrlOrAlt && keyCode == KeyEvent.KEYCODE_BACKSLASH -> "\\"
            hasCtrlOrAlt && keyCode == KeyEvent.KEYCODE_SLASH -> "/"
            // Ctrl/Alt combinations need the logical key name even for letters.
            eventKeyIsCharacter(keyCode) -> (eventKeyChar(keyCode) ?: return null).toString()
            else -> null
        }
    }

    private fun eventKeyIsCharacter(keyCode: Int): Boolean =
        keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z ||
            keyCode in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9

    private fun eventKeyChar(keyCode: Int): Char? = when {
        keyCode in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> ('a' + (keyCode - KeyEvent.KEYCODE_A))
        keyCode in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> ('0' + (keyCode - KeyEvent.KEYCODE_0))
        else -> null
    }

    private fun startSelectionActionMode(anchorX: Float = lastTouchX, anchorY: Float = lastTouchY) {
        // A window only has one action mode: starting a new one finishes the
        // previous one, and its onDestroyActionMode runs *after* the new
        // selection was started. Remember which selection this mode owns so the
        // stale callback cannot clear it.
        val generation = selectionGeneration
        val (linkRow, linkCol) = viewportCellAt(anchorX, anchorY)
        val link = runCatching { session?.linkAt(linkRow, linkCol) }.getOrNull()
        val commandBlock = if (!modes.alternateScreen) {
            runCatching { session?.commandBlockAt(linkRow) }.getOrNull()
        } else {
            null
        }
        activeLinkUri = link?.uri
        val callback = object : ActionMode.Callback2() {
            override fun onCreateActionMode(mode: ActionMode?, menu: Menu?): Boolean {
                val hasSelection = !copySelection().isNullOrBlank()
                if (hasSelection) {
                    menu?.add(Menu.NONE, MENU_COPY, 1, android.R.string.copy)
                }
                menu?.add(Menu.NONE, MENU_PASTE, 2, android.R.string.paste)
                if (hasSelection) {
                    menu?.add(Menu.NONE, MENU_EXPLODE, 3, context.getString(R.string.terminal_explosion_action))
                }
                if (link != null) {
                    menu?.add(Menu.NONE, MENU_OPEN_LINK, 4, context.getString(R.string.terminal_open_link))
                    menu?.add(Menu.NONE, MENU_COPY_LINK, 5, context.getString(R.string.terminal_copy_link))
                }
                if (hasSelection) {
                    menu?.add(Menu.NONE, MENU_SEARCH_WEB, 6, context.getString(R.string.terminal_action_web_search))
                    menu?.add(Menu.NONE, MENU_SHARE, 7, context.getString(R.string.terminal_action_share))
                }
                if (commandBlock != null && commandBlock.output.isNotBlank()) {
                    menu?.add(
                        Menu.NONE,
                        MENU_COPY_COMMAND_OUTPUT,
                        8,
                        context.getString(R.string.terminal_copy_command_output)
                    )
                }
                return true
            }

            override fun onPrepareActionMode(mode: ActionMode?, menu: Menu?): Boolean = false

            /**
             * Anchors the floating toolbar at the selection. Without this the
             * platform default reports the whole view as the content rect, which
             * is why the copy/paste popup showed up in the wrong place.
             */
            override fun onGetContentRect(mode: ActionMode?, view: View?, outRect: Rect?) {
                val rect = outRect ?: return
                val bounds = selectionBoundsInView() ?: run {
                    val maxW = (view?.width ?: width).coerceAtLeast(1)
                    val maxH = (view?.height ?: height).coerceAtLeast(1)
                    val cx = lastTouchX.toInt().coerceIn(0, maxW - 1)
                    val cy = lastTouchY.toInt().coerceIn(0, maxH - 1)
                    val halfW = (cellWidth / 2f).toInt().coerceAtLeast(1)
                    val halfH = (cellHeight / 2f).toInt().coerceAtLeast(1)
                    Rect(
                        (cx - halfW).coerceAtLeast(0),
                        (cy - halfH).coerceAtLeast(0),
                        (cx + halfW).coerceAtMost(maxW),
                        (cy + halfH).coerceAtMost(maxH)
                    )
                }
                rect.set(bounds)
            }

            override fun onActionItemClicked(mode: ActionMode?, item: MenuItem?): Boolean {
                when (item?.itemId) {
                    MENU_COPY -> copySelectionToClipboard()
                    MENU_PASTE -> pasteFromClipboard()
                    MENU_EXPLODE -> copySelection()?.takeIf { it.isNotBlank() }?.let { text ->
                        onExplodeSelection?.invoke(text)
                    }
                    MENU_OPEN_LINK -> activeLinkUri?.let { uri ->
                        onOpenLink?.invoke(uri) ?: openExternalLink(uri)
                    }
                    MENU_COPY_LINK -> activeLinkUri?.let { uri ->
                        copyTextToClipboard("terminal-link", uri)
                        android.widget.Toast.makeText(
                            context,
                            R.string.terminal_link_copied,
                            android.widget.Toast.LENGTH_SHORT
                        ).show()
                    }
                    MENU_SEARCH_WEB -> copySelection()?.takeIf { it.isNotBlank() }?.let { text ->
                        searchTerminalText(context, text)
                    }
                    MENU_SHARE -> copySelection()?.takeIf { it.isNotBlank() }?.let { text ->
                        shareTerminalText(context, text)
                    }
                    MENU_COPY_COMMAND_OUTPUT -> commandBlock?.output?.takeIf { it.isNotBlank() }?.let { output ->
                        copyTextToClipboard("terminal-command-output", output)
                        android.widget.Toast.makeText(
                            context,
                            R.string.terminal_command_output_copied,
                            android.widget.Toast.LENGTH_SHORT
                        ).show()
                    }
                    else -> return false
                }
                mode?.finish()
                return true
            }

            override fun onDestroyActionMode(mode: ActionMode?) {
                if (activeActionMode === mode) {
                    activeActionMode = null
                }
                activeLinkUri = null
                // Only clear the selection this mode was created for: a newer
                // long press may already have started another one.
                if (selectionGeneration == generation) {
                    runCatching { session?.clearSelection() }
                }
                invalidate()
            }
        }
        activeActionMode = startActionMode(callback, ActionMode.TYPE_FLOATING)
    }

    private inner class TerminalInputConnection :
        BaseInputConnection(this@TerminalSurfaceView, true) {

        override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
            composingText = null
            resetCursorBlink()
            onLinkDetected?.invoke(null)
            if (focusedCommandId != null) {
                runCatching { session?.clearFocusedCommand() }
            }
            val value = text?.toString().orEmpty()
            if (value.isNotEmpty()) {
                val mods = modifierState
                if (value == "\n" || value == "\r") {
                    sendKey("enter", null, mods.ctrlActive, mods.altActive, false, 0)
                    if (mods.anyActive) onConsumeOneShotModifiers?.invoke()
                } else if (mods.anyActive) {
                    val first = value[0]
                    val keyName = if (first == ' ') "space" else first.lowercaseChar().toString()
                    val handled = sendKey(
                        key = keyName,
                        keyChar = value.take(1),
                        control = mods.ctrlActive,
                        alt = mods.altActive,
                        shift = first.isUpperCase(),
                        phase = 0
                    )
                    if (!handled && mods.altActive && !mods.ctrlActive) {
                        val firstBytes = first.toString().toByteArray(StandardCharsets.UTF_8)
                        sendBytes(byteArrayOf(0x1b) + firstBytes)
                    } else if (!handled) {
                        sendBytes(first.toString().toByteArray(StandardCharsets.UTF_8))
                    }
                    if (value.length > 1) {
                        val rest = value.substring(1).replace("\r\n", "\r").replace('\n', '\r')
                        sendBytes(rest.toByteArray(StandardCharsets.UTF_8))
                    }
                    onConsumeOneShotModifiers?.invoke()
                } else {
                    val normalized = value.replace("\r\n", "\r").replace('\n', '\r')
                    sendBytes(normalized.toByteArray(StandardCharsets.UTF_8))
                }
            }
            if (cursorAnchorMonitoring) pushCursorAnchorInfo()
            invalidate()
            return true
        }

        override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
            composingText = text?.toString()
            resetCursorBlink()
            if (cursorAnchorMonitoring) pushCursorAnchorInfo()
            invalidate()
            return true
        }

        override fun finishComposingText(): Boolean {
            composingText = null
            if (cursorAnchorMonitoring) pushCursorAnchorInfo()
            invalidate()
            return true
        }

        override fun requestCursorUpdates(cursorUpdateMode: Int): Boolean {
            cursorAnchorMonitoring = (cursorUpdateMode and InputConnection.CURSOR_UPDATE_MONITOR) != 0
            if ((cursorUpdateMode and InputConnection.CURSOR_UPDATE_IMMEDIATE) != 0) {
                pushCursorAnchorInfo()
            }
            return true
        }

        override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
            if (!inputEnabled) return true
            resetCursorBlink()
            repeat(beforeLength.coerceAtLeast(0).coerceAtMost(64)) {
                sendKey("backspace", null, false, false, false, 0)
            }
            repeat(afterLength.coerceAtLeast(0).coerceAtMost(64)) {
                sendKey("delete", null, false, false, false, 0)
            }
            return true
        }

        override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int): Boolean =
            deleteSurroundingText(beforeLength, afterLength)

        override fun sendKeyEvent(event: KeyEvent): Boolean {
            return handleHardwareKey(event, if (event.action == KeyEvent.ACTION_UP) 2 else 0)
        }
    }

    companion object {
        private const val SIDE_LEFT = 0
        private const val SIDE_RIGHT = 1
        private const val MENU_COPY = 1
        private const val MENU_PASTE = 2
        private const val MENU_EXPLODE = 3
        private const val MENU_OPEN_LINK = 4
        private const val MENU_COPY_LINK = 5
        private const val MENU_SEARCH_WEB = 6
        private const val MENU_SHARE = 7
        private const val MENU_COPY_COMMAND_OUTPUT = 8

        /** How long the size must stay unchanged before the grid is reported again. */
        private const val GEOMETRY_SETTLE_MILLIS = 160L
        private const val CURSOR_BLINK_MILLIS = 530L
        private const val BELL_HAPTIC_THROTTLE_MS = 150L
        private const val BELL_FLASH_DURATION_MS = 150L
        private const val SCROLLBAR_VISIBLE_MS = 1200L
        private const val SCROLLBAR_FADE_MS = 300L
        private const val EDGE_SCROLL_INTERVAL_MS = 90L
        private const val COMMAND_SUCCESS_COLOR = 0xFF4CAF50.toInt()
        private const val COMMAND_ERROR_COLOR = 0xFFEF5350.toInt()
        private const val COMMAND_RUNNING_COLOR = 0xFFFFB74D.toInt()
        private const val SEARCH_CURRENT_BG = 0xFFFFB74D.toInt()
        private const val SEARCH_CURRENT_FG = 0xFF1A1C1E.toInt()
        private const val SEARCH_MATCH_BG = 0xFFFFD54F.toInt()
    }
}
