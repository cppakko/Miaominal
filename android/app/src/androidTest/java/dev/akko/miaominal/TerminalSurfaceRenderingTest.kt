package dev.akko.miaominal

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.RenderNode
import android.graphics.Typeface
import android.view.View
import androidx.test.platform.app.InstrumentationRegistry
import dev.akko.miaominal.data.FakeTerminalSession
import dev.akko.miaominal.data.TerminalCellFlags
import dev.akko.miaominal.data.TerminalCellModel
import dev.akko.miaominal.data.TerminalCursorShape
import dev.akko.miaominal.data.TerminalFrameModel
import dev.akko.miaominal.ui.components.TerminalSurfaceView
import org.junit.Assert.*
import org.junit.Test

/** Compile-only until a designated test device is approved. */
class TerminalSurfaceRenderingTest {
    @Test fun fittingPromptStaysVisibleAndStationaryDuringKeyboardHeightChanges() = onMain {
        val view = surface()
        val original = FakeTerminalSession(1, "test", columns = 20, lines = 44).apply {
            repeat(16) { grid.add("greeting line $it") }
        }.renderFrame(0)
        view.applyFrame(original)
        record(view)
        val top = view.accessibleRowBounds(0).top
        val promptTop = view.accessibleRowBounds(15).top
        val firstNode = nodes(view)[0]
        (800 downTo 400 step 5).forEach { height ->
            view.layout(0, 0, 480, height)
            record(view)
            assertTrue(view.accessibleRows().contains(0))
            assertTrue(view.accessibleRows().contains(15))
            assertEquals(top, view.accessibleRowBounds(0).top)
            assertEquals(promptTop, view.accessibleRowBounds(15).top)
            assertSame(firstNode, nodes(view)[0])
        }
    }

    @Test fun heightChangesReuseRowsWhileSparseFramesReplaceOnlyChangedRows() = onMain {
        val view = surface()
        val original = frame()
        view.applyFrame(original)
        record(view)
        val before = nodes(view)
        assertNotNull(before[0])
        assertNotNull(before[1])

        view.layout(0, 0, 480, 600)
        record(view)
        assertSame(before[0], nodes(view)[0])
        assertSame(before[1], nodes(view)[1])

        val changed = original.rows[0].copy(cells = original.rows[0].cells.mapIndexed { index, cell ->
            if (index == 0) cell.copy(text = "B", fg = 0xFFFF0000.toInt()) else cell
        })
        view.applyFrame(original.copy(full = false, rows = listOf(changed)))
        record(view)
        assertNotSame(before[0], nodes(view)[0])
        assertSame(before[1], nodes(view)[1])
    }

    @Test fun fontBackgroundAndSessionChangesInvalidateRecordingsButIdenticalFullFramesReuseThem() = onMain {
        val view = surface()
        val original = frame()
        view.applyFrame(original)
        record(view)
        var before = nodes(view)[0]
        view.setTextSizePx(20f)
        record(view)
        assertNotSame(before, nodes(view)[0])

        before = nodes(view)[0]
        view.applyFrame(original.copy(full = false, rows = emptyList(), defaultBg = 0xFF304050.toInt()))
        record(view)
        assertNotSame(before, nodes(view)[0])

        before = nodes(view)[0]
        val changedBackground = original.copy(defaultBg = 0xFF304050.toInt())
        view.applyFrame(changedBackground)
        record(view)
        assertSame(before, nodes(view)[0])
        view.session = FakeTerminalSession(99, "new-session")
        assertTrue(nodes(view).isEmpty())
        assertTrue(view.accessibleRows().isEmpty())
    }

    @Test fun scrollingAndOutputReuseMovedRowRecordingsAcrossSparseAndFullFrames() = onMain {
        val view = surface()
        val original = frame()
        view.applyFrame(original)
        record(view)
        val first = nodes(view)[0]
        val second = nodes(view)[1]
        val moved = original.rows.toMutableList().apply {
            set(0, original.rows[1].copy(row = 0))
            set(1, original.rows[0].copy(row = 1))
        }
        view.applyFrame(original.copy(full = false, rows = moved, displayOffset = 1))
        record(view)
        assertSame(second, nodes(view)[0])
        assertSame(first, nodes(view)[1])
        view.applyFrame(original.copy(full = true, displayOffset = 0))
        record(view)
        assertSame(first, nodes(view)[0])
        assertSame(second, nodes(view)[1])
    }

    @Test fun discardedRowRecordingIsRestoredWithoutAnotherTerminalFrame() = onMain {
        val view = surface()
        view.applyFrame(frame())
        record(view)
        val before = nodes(view)
        val text = view.accessibleRows().associateWith(view::accessibleRowText)
        before[0]!!.discardDisplayList()
        assertFalse(before[0]!!.hasDisplayList())

        record(view)

        assertNotSame(before[0], nodes(view)[0])
        assertTrue(nodes(view)[0]!!.hasDisplayList())
        assertSame(before[1], nodes(view)[1])
        assertEquals(text, view.accessibleRows().associateWith(view::accessibleRowText))
    }

    @Test fun fullFrameDoesNotReuseDiscardedRecordings() = onMain {
        val view = surface()
        val original = frame()
        view.applyFrame(original)
        record(view)
        val before = nodes(view)
        before[0]!!.discardDisplayList()

        view.applyFrame(original)

        assertNull(nodes(view)[0])
        assertSame(before[1], nodes(view)[1])
        record(view)
        assertTrue(nodes(view)[0]!!.hasDisplayList())
    }

    @Test fun returningToVisibleWindowRestoresIdleGridWithoutAnotherTerminalFrame() = onMain {
        val view = surface()
        view.applyFrame(frame())
        record(view)
        val before = nodes(view)
        val text = view.accessibleRows().associateWith(view::accessibleRowText)

        view.dispatchWindowVisibilityChanged(View.INVISIBLE)
        assertSame(before[0], nodes(view)[0])
        view.dispatchWindowVisibilityChanged(View.VISIBLE)
        assertTrue(nodes(view).all { it == null })
        assertEquals(text, view.accessibleRows().associateWith(view::accessibleRowText))

        record(view)

        view.accessibleRows().forEach { row ->
            assertNotSame(before[row], nodes(view)[row])
            assertTrue(nodes(view)[row]!!.hasDisplayList())
        }
        assertEquals(text, view.accessibleRows().associateWith(view::accessibleRowText))
    }

    @Test fun softwareCanvasStillDrawsBackgroundsAndSparseUpdates() = onMain {
        val view = surface()
        val original = frame()
        view.applyFrame(original)
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        try {
            view.draw(Canvas(bitmap))
            assertEquals(original.defaultBg, bitmap.getPixel(0, 0))
            view.applyFrame(original.copy(full = false, rows = emptyList(), defaultBg = 0xFF304050.toInt()))
            view.draw(Canvas(bitmap))
            assertEquals(0xFF304050.toInt(), bitmap.getPixel(0, 0))
        } finally { bitmap.recycle() }
    }

    @Test fun wideSpacerBackgroundAndSearchHighlightsRenderAcrossCells() = onMain {
        val view = surface()
        val base = frame()
        val highlightBg = 0xFF225588.toInt()
        val cells = base.rows[0].cells.toMutableList()
        cells[0] = TerminalCellModel("中", 0xFFFFFFFF.toInt(), highlightBg, TerminalCellFlags.WIDE)
        cells[1] = TerminalCellModel(" ", 0xFFFFFFFF.toInt(), highlightBg, TerminalCellFlags.SPACER)
        cells[2] = TerminalCellModel("x", 0xFFFFFFFF.toInt(), base.defaultBg, TerminalCellFlags.SEARCH_CURRENT)
        cells[3] = TerminalCellModel("y", 0xFFFFFFFF.toInt(), base.defaultBg, TerminalCellFlags.SEARCH_MATCH)
        val updatedRow = base.rows[0].copy(cells = cells)
        view.applyFrame(base.copy(rows = listOf(updatedRow) + base.rows.drop(1)))

        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        try {
            view.draw(Canvas(bitmap))
            val cellWidth = TerminalSurfaceView::class.java.getDeclaredField("cellWidth")
                .apply { isAccessible = true }.getFloat(view)
            val bgSampleY = view.paddingTop.coerceIn(0, view.height - 1)
            val spacerX = (view.paddingLeft + cellWidth * 1.75f).toInt().coerceIn(0, view.width - 1)
            val currentSearchX = (view.paddingLeft + cellWidth * 2.5f).toInt().coerceIn(0, view.width - 1)
            val matchSearchX = (view.paddingLeft + cellWidth * 3.5f).toInt().coerceIn(0, view.width - 1)
            assertEquals(highlightBg, bitmap.getPixel(spacerX, bgSampleY))
            assertEquals(0xFFFFB74D.toInt(), bitmap.getPixel(currentSearchX, bgSampleY))
            assertNotEquals(base.defaultBg, bitmap.getPixel(matchSearchX, bgSampleY))
        } finally { bitmap.recycle() }
    }

    @Test fun cursorShapesUnfocusedOutlineAndTypographyLineHeightRenderCorrectly() = onMain {
        val view = surface()
        val cellHeightField = TerminalSurfaceView::class.java.getDeclaredField("cellHeight")
            .apply { isAccessible = true }
        view.setTypography(Typeface.MONOSPACE, 14f, 30f)
        val configuredHeight = cellHeightField.getFloat(view)
        assertTrue("line height 30px must expand cellHeight ($configuredHeight)", configuredHeight >= 30f)

        val base = frame().copy(
            cursorVisible = true,
            cursorLine = 1,
            cursorColumn = 0,
            cursorColor = 0xFF00E676.toInt(),
            cursorBlinking = false
        )
        view.cursorFocusedOverride = true
        view.applyFrame(base.copy(cursorShape = TerminalCursorShape.Block))
        record(view)
        val beforeNodes = nodes(view)
        assertNotNull(beforeNodes[1])

        // Beam cursor renders a vertical bar on the left edge without invalidating rowNodes.
        view.applyFrame(base.copy(cursorShape = TerminalCursorShape.Beam))
        val beamBitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        try {
            view.draw(Canvas(beamBitmap))
            val cellWidth = TerminalSurfaceView::class.java.getDeclaredField("cellWidth")
                .apply { isAccessible = true }.getFloat(view)
            val row1Top = view.accessibleRowBounds(1).top
            assertEquals(0xFF00E676.toInt(), beamBitmap.getPixel(view.paddingLeft + 1, row1Top + 4))
            assertEquals(
                base.defaultBg,
                beamBitmap.getPixel((view.paddingLeft + cellWidth - 1).toInt(), row1Top + 4)
            )
        } finally { beamBitmap.recycle() }

        // Unfocused cursor draws a hollow outline.
        view.cursorFocusedOverride = false
        val unfocusedBitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        try {
            view.draw(Canvas(unfocusedBitmap))
            val row1Bounds = view.accessibleRowBounds(1)
            assertEquals(0xFF00E676.toInt(), unfocusedBitmap.getPixel(view.paddingLeft + 1, row1Bounds.top + 1))
        } finally { unfocusedBitmap.recycle() }

        // Typography changes invalidate row recordings.
        view.setTypography(Typeface.MONOSPACE, 18f, 36f)
        assertTrue(nodes(view).all { it == null })
    }

    private fun surface() = TerminalSurfaceView(InstrumentationRegistry.getInstrumentation().targetContext).apply {
        setTextSizePx(14f)
        layout(0, 0, 480, 800)
    }

    private fun frame(): TerminalFrameModel = FakeTerminalSession(1, "test", columns = 20, lines = 4).apply {
        grid.add("A wide 中 text")
        grid.add("second row")
    }.renderFrame(0)

    private fun record(view: TerminalSurfaceView) {
        val target = RenderNode("terminal-test")
        val canvas = target.beginRecording(view.width, view.height)
        try {
            assertTrue(canvas.isHardwareAccelerated)
            view.draw(canvas)
        } finally {
            target.endRecording()
            target.discardDisplayList()
        }
    }

    @Suppress("UNCHECKED_CAST")
    private fun nodes(view: TerminalSurfaceView): List<RenderNode?> =
        (TerminalSurfaceView::class.java.getDeclaredField("rowNodes").apply { isAccessible = true }
            .get(view) as List<RenderNode?>).toList()

    private fun onMain(block: () -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync(block)
    }
}
