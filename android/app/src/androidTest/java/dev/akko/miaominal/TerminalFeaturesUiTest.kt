package dev.akko.miaominal

import androidx.annotation.StringRes
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.test.platform.app.InstrumentationRegistry
import dev.akko.miaominal.data.BusinessSettings
import dev.akko.miaominal.data.FakeTerminalSession
import dev.akko.miaominal.data.InMemoryMiaominalRepository
import dev.akko.miaominal.data.MonitorFailureKindModel
import dev.akko.miaominal.data.SessionPhase
import dev.akko.miaominal.data.SnippetRecord
import dev.akko.miaominal.data.TerminalCommandBlockModel
import dev.akko.miaominal.data.TerminalCommandMarkerModel
import dev.akko.miaominal.data.TerminalCommandStatus
import dev.akko.miaominal.ui.MiaominalApp
import dev.akko.miaominal.ui.theme.DEFAULT_THEME_SEED
import dev.akko.miaominal.ui.theme.MiaominalTheme
import dev.akko.miaominal.ui.theme.ThemeMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.nio.charset.StandardCharsets

class TerminalFeaturesUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    private fun label(@StringRes id: Int): String = context.getString(id)
    private fun label(@StringRes id: Int, vararg args: Any): String = context.getString(id, *args)

    private fun launchTerminal(repository: InMemoryMiaominalRepository): FakeTerminalSession {
        compose.setContent {
            MiaominalTheme {
                MiaominalApp(
                    repository = repository,
                    themeMode = ThemeMode.Light,
                    darkTheme = false,
                    dynamicColor = false,
                    seedColor = DEFAULT_THEME_SEED,
                    onThemeModeChange = {},
                    onDynamicColorChange = {},
                    onSeedColorChange = {}
                )
            }
        }
        compose.waitForIdle()
        compose.onNodeWithText(TestFixtures.PRIMARY_HOST_NAME).performClick()
        compose.waitUntil(timeoutMillis = 15_000) {
            compose.onAllNodesWithTag("terminal-surface").fetchSemanticsNodes().isNotEmpty()
        }
        return repository.sessionHandle(repository.sessions.value.single().connectionId) as FakeTerminalSession
    }

    private fun openTopAction(@StringRes actionRes: Int) {
        val direct = compose.onAllNodesWithContentDescription(label(actionRes)).fetchSemanticsNodes()
        if (direct.isNotEmpty()) {
            compose.onNodeWithContentDescription(label(actionRes)).performClick()
        } else {
            compose.onNodeWithContentDescription(label(R.string.fm_more_actions)).performClick()
            compose.waitForIdle()
            compose.onNodeWithText(label(actionRes)).performClick()
        }
        compose.waitForIdle()
    }

    @Test
    fun searchBarSearchesEscapedOrRegexAndClearsOnClose() {
        val repository = InMemoryMiaominalRepository(
            hosts = TestFixtures.hosts(),
            statuses = TestFixtures.hostStatus(),
            settings = BusinessSettings(onboardingCompleted = true)
        )
        val session = launchTerminal(repository)
        session.emit("hello world")

        openTopAction(R.string.terminal_search)
        compose.onNodeWithTag("terminal-search-bar").assertIsDisplayed()

        compose.onNodeWithTag("terminal-search-input").performTextInput("hello.world")
        compose.waitUntil(timeoutMillis = 5_000) { session.searchPattern == Regex.escape("hello.world") }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("1/1").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("terminal-search-count").assertIsDisplayed()

        // Enable regex mode and enter an invalid pattern.
        compose.onNodeWithTag("terminal-search-regex").performClick()
        compose.onNodeWithTag("terminal-search-input").performTextClearance()
        compose.onNodeWithTag("terminal-search-input").performTextInput("[unclosed")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText(label(R.string.terminal_search_regex_invalid))
                .fetchSemanticsNodes().isNotEmpty()
        }

        // Closing clears active session search.
        compose.onNodeWithContentDescription(label(R.string.terminal_search_close)).performClick()
        compose.waitForIdle()
        assertEquals(null, session.searchPattern)
    }

    @Test
    fun savedSnippetsSubstituteVariablesAndSendCommand() {
        val snippets = listOf(
            SnippetRecord(
                id = "s-restart",
                description = "Restart Service",
                packageName = "Ops",
                language = "bash",
                script = "systemctl restart {{service:nginx}}"
            )
        )
        val repository = InMemoryMiaominalRepository(
            hosts = TestFixtures.hosts(),
            statuses = TestFixtures.hostStatus(),
            snippets = snippets,
            settings = BusinessSettings(onboardingCompleted = true)
        )
        val session = launchTerminal(repository)

        openTopAction(R.string.terminal_snippets)
        compose.onNodeWithTag("terminal-snippets-sheet").assertIsDisplayed()
        compose.onNodeWithText("Restart Service").performClick()
        compose.waitForIdle()

        compose.onNodeWithText(label(R.string.terminal_snippets_variables_title)).assertIsDisplayed()
        compose.onNodeWithTag("snippet-var-service").performTextClearance()
        compose.onNodeWithTag("snippet-var-service").performTextInput("caddy")
        compose.onNodeWithText(label(R.string.terminal_snippets_insert)).performClick()
        compose.waitForIdle()

        val written = session.writtenBytes.joinToString("") { String(it, StandardCharsets.UTF_8) }
        assertTrue("expected substituted command, got: $written", written.contains("systemctl restart caddy"))
    }

    @Test
    fun monitorSheetDisplaysMetricsTogglesFailuresAndPausesOnClose() {
        val repository = InMemoryMiaominalRepository(
            hosts = TestFixtures.hosts(),
            statuses = TestFixtures.hostStatus(),
            settings = BusinessSettings(onboardingCompleted = true)
        )
        val session = launchTerminal(repository)
        session.terminalTitle = "vim notes"
        session.currentDirectory = "/srv/app"
        session.emit("")

        // Identity dialog exposes terminal title and CWD.
        compose.onNodeWithText(TestFixtures.PRIMARY_HOST_NAME).performClick()
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText(label(R.string.terminal_identity_title, "vim notes"))
                .fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText(label(R.string.terminal_identity_title, "vim notes")).assertIsDisplayed()
        compose.onNodeWithText(label(R.string.terminal_identity_cwd, "/srv/app")).assertIsDisplayed()
        compose.onNodeWithText(label(android.R.string.ok)).performClick()
        compose.waitForIdle()

        // Monitor sheet enables sampling, shows metrics and typed errors, and pauses on dismiss.
        compose.onNodeWithContentDescription(label(R.string.monitor_open)).performClick()
        compose.waitUntil(timeoutMillis = 5_000) { session.monitoringEnabled }
        session.emitMonitor(cpuPercent = 37.5)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText("37.5%", substring = true).fetchSemanticsNodes().isNotEmpty()
        }

        session.failMonitor(MonitorFailureKindModel.UnsupportedPlatform, "no /proc")
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText(label(R.string.monitor_failed_unsupported))
                .fetchSemanticsNodes().isNotEmpty()
        }

        compose.onNodeWithTag("terminal-monitor-close").performClick()
        compose.waitUntil(timeoutMillis = 5_000) { !session.monitoringEnabled }

        // Closed session shows Reconnect action.
        session.transitionTo(SessionPhase.Closed)
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithText(label(R.string.terminal_reconnect)).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test
    fun tappingHyperlinkShowsFloatingBannerAndDismisses() {
        val repository = InMemoryMiaominalRepository(
            hosts = TestFixtures.hosts(),
            statuses = TestFixtures.hostStatus(),
            settings = BusinessSettings(onboardingCompleted = true)
        )
        val session = launchTerminal(repository)
        val beforeCalls = session.renderCalls
        session.emit("https://example.com/docs")
        compose.waitUntil(timeoutMillis = 5_000) { session.renderCalls > beforeCalls }
        compose.waitForIdle()

        compose.onNodeWithTag("terminal-surface").performTouchInput {
            click(Offset(x = 80f, y = 24f))
        }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("terminal-link-banner").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("terminal-link-open").assertIsDisplayed()
        compose.onNodeWithContentDescription(label(R.string.profile_close)).performClick()
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("terminal-link-banner").fetchSemanticsNodes().isEmpty()
        }
    }

    @Test
    fun commandBlockSheetDisplaysOutputAndRerunsCommand() {
        val repository = InMemoryMiaominalRepository(
            hosts = TestFixtures.hosts(),
            statuses = TestFixtures.hostStatus(),
            settings = BusinessSettings(onboardingCompleted = true)
        )
        val session = launchTerminal(repository)
        val beforeCalls = session.renderCalls
        session.commandBlocks.add(
            TerminalCommandBlockModel(
                id = 1L,
                command = "uname -a",
                output = "Linux miaominal 6.8",
                status = TerminalCommandStatus.Finished,
                exitCode = 0,
                cwd = "/srv/app"
            )
        )
        session.commandMarkers = listOf(
            TerminalCommandMarkerModel(
                id = 1L,
                viewportLine = 0,
                visibleStartLine = 0,
                visibleEndLine = 1,
                status = TerminalCommandStatus.Finished,
                exitCode = 0,
                hasOutput = true,
                command = "uname -a"
            )
        )
        session.emit("$ uname -a\nLinux miaominal 6.8")
        compose.waitUntil(timeoutMillis = 5_000) { session.renderCalls > beforeCalls }
        compose.waitForIdle()

        // Tap inside the left gutter of row 0 to open the command block sheet.
        compose.onNodeWithTag("terminal-surface").performTouchInput {
            click(Offset(x = 6f, y = 24f))
        }
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("terminal-command-block-sheet").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("uname -a").assertIsDisplayed()
        compose.onNodeWithText("Linux miaominal 6.8").assertIsDisplayed()
        compose.onNodeWithTag("terminal-command-rerun").performClick()
        compose.waitUntil(timeoutMillis = 5_000) {
            compose.onAllNodesWithTag("terminal-command-block-sheet").fetchSemanticsNodes().isEmpty()
        }
        val written = session.writtenBytes.joinToString("") { String(it, StandardCharsets.UTF_8) }
        assertTrue("expected rerun command, got: $written", written.contains("uname -a\r"))
    }
}
