package dev.akko.miaominal

import androidx.annotation.StringRes
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.platform.app.InstrumentationRegistry
import dev.akko.miaominal.data.BusinessSettings
import dev.akko.miaominal.data.InMemoryMiaominalRepository
import dev.akko.miaominal.data.MiaominalRepository
import dev.akko.miaominal.data.SyncConfigEdit
import dev.akko.miaominal.data.SyncConflictModel
import dev.akko.miaominal.data.SyncPhaseModel
import dev.akko.miaominal.data.SyncProviderModel
import dev.akko.miaominal.data.SyncStateModel
import dev.akko.miaominal.data.SyncStatusModel
import dev.akko.miaominal.ui.MiaominalApp
import dev.akko.miaominal.ui.theme.DEFAULT_THEME_SEED
import dev.akko.miaominal.ui.theme.MiaominalTheme
import dev.akko.miaominal.ui.theme.ThemeMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

/**
 * UI acceptance against the injected test repository: provider editing,
 * automatic-sync wiring, conflict resolution, and the typed status rows.
 */
class SyncUiTest {
    @get:Rule
    val compose = createComposeRule()

    private val repository = InMemoryMiaominalRepository(
        hosts = TestFixtures.hosts(),
        statuses = TestFixtures.hostStatus(),
        settings = BusinessSettings(onboardingCompleted = true)
    )
    private var injectedRepository: MiaominalRepository = repository

    private fun setContent() {
        compose.setContent {
            MiaominalTheme {
                MiaominalApp(
                    repository = injectedRepository,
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
    }

    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private fun string(@StringRes id: Int): String = context.getString(id)

    private fun openSyncSettings() {
        compose.onNodeWithText(string(R.string.nav_settings)).performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("settings-list").performScrollToNode(hasText(string(R.string.setting_sync)))
        compose.onNodeWithText(string(R.string.setting_sync)).performClick()
        compose.waitForIdle()
    }

    @Test
    fun syncUploadButtonPushesConfiguredSyncAndShowsFeedback() {
        repository.seedSync(
            SyncStateModel(
                phase = SyncPhaseModel.Idle,
                config = repository.sync.value.config.copy(
                    provider = SyncProviderModel.Gist,
                    hasGithubToken = true,
                    hasPassphrase = true
                )
            )
        )
        setContent()
        openSyncSettings()
        compose.onNodeWithTag("sync-upload").performClick()
        compose.waitUntil { repository.sync.value.status is SyncStatusModel.Pushed }
        compose.onNodeWithTag("sync-overview-title").assertTextContains(string(R.string.sync_mobile_uploaded))
    }

    @Test
    fun syncSetupOpensConnectionEditorWhenUnconfigured() {
        setContent()
        openSyncSettings()
        compose.onNodeWithTag("sync-overview-title").assertTextContains(string(R.string.sync_mobile_setup_title))
        compose.onNodeWithTag("sync-setup").performClick()
        compose.onNodeWithTag("sync-connection-editor").assertIsDisplayed()
        assertEquals(SyncStatusModel.Idle, repository.sync.value.status)
    }

    @Test
    fun syncActionsAreHiddenAndCancelableDuringPush() {
        repository.seedSync(
            SyncStateModel(
                phase = SyncPhaseModel.Pushing,
                config = repository.sync.value.config.copy(
                    provider = SyncProviderModel.Gist,
                    hasGithubToken = true,
                    hasPassphrase = true
                )
            )
        )
        setContent()
        openSyncSettings()
        compose.onNodeWithTag("sync-upload").assertDoesNotExist()
        compose.onNodeWithText(string(R.string.action_cancel)).assertIsDisplayed()
    }

    @Test
    fun syncPageEditsProviderAndEnablesAutoSync() {
        repository.seedSync(SyncStateModel(config = repository.sync.value.config.copy(hasPassphrase = true)))
        setContent()
        openSyncSettings()

        compose.onNodeWithTag("sync-overview").performScrollToNode(hasTestTag("sync-edit-connection"))
        compose.onNodeWithTag("sync-edit-connection").performClick()
        compose.onNodeWithTag("sync-connection-list").performScrollToNode(hasText(string(R.string.settings_sync_webdav)))
        compose.onNodeWithText(string(R.string.settings_sync_webdav)).performClick()
        compose.waitForIdle()
        assertEquals(SyncProviderModel.None, repository.sync.value.config.provider)

        compose.onNodeWithTag("sync-connection-list").performScrollToNode(hasTestTag("sync-webdav-url"))
        compose.onNodeWithTag("sync-webdav-url")
            .performTextInput("https://dav.example.com/sync.json")
        compose.onNodeWithTag("sync-connection-list").performScrollToNode(hasTestTag("sync-credential"))
        compose.onNodeWithTag("sync-credential").performTextInput("app-password")
        assertEquals("", repository.sync.value.config.webdavUrl)
        compose.onNodeWithTag("sync-save-connection").performClick()
        compose.waitUntil { repository.sync.value.config.provider == SyncProviderModel.WebDav }
        assertTrue(
            repository.sync.value.config.webdavUrl.contains("dav.example.com")
        )

        compose.onNodeWithTag("sync-overview").performScrollToNode(hasTestTag("sync-advanced"))
        compose.onNodeWithTag("sync-auto").assertIsEnabled().performClick()
        compose.waitUntil(timeoutMillis = 5_000) { repository.sync.value.config.autoSyncEnabled }
        assertTrue(repository.sync.value.config.autoSyncEnabled)
    }

    @Test
    fun conflictDialogKeepsRemoteOnlyAfterAnExplicitChoice() {
        repository.seedSync(
            SyncStateModel(
                phase = SyncPhaseModel.Conflict,
                config = repository.sync.value.config.copy(
                    provider = SyncProviderModel.WebDav,
                    autoSyncEnabled = true
                ),
                pendingConflict = SyncConflictModel(
                    remoteAtMillis = 1_700_000_000_000L,
                    reason = "BOTH_SIDES_CHANGED"
                )
            )
        )
        setContent()
        openSyncSettings()

        compose.onNodeWithText(string(R.string.ui_both_local_and_remote_content_changed), substring = true).assertIsDisplayed()
        compose.onNodeWithTag("sync-overview").performScrollToNode(hasText(string(R.string.ui_keep_remote_overwrite_local)))
        compose.onNodeWithText(string(R.string.ui_keep_remote_overwrite_local)).performClick()
        compose.onNodeWithText(string(R.string.ui_overwrite_local_configuration)).assertIsDisplayed()
        assertTrue(repository.sync.value.pendingConflict != null)
        compose.onNodeWithText(string(R.string.action_cancel)).performClick()
        assertTrue(repository.sync.value.pendingConflict != null)
        compose.onNodeWithText(string(R.string.ui_keep_remote_overwrite_local)).performClick()
        compose.onNodeWithText(string(R.string.action_confirm)).performClick()
        compose.waitForIdle()

        assertEquals(null, repository.sync.value.pendingConflict)
        assertTrue(repository.sync.value.phase == SyncPhaseModel.Idle)
    }

    @Test
    fun syncStatusRowsShowPhaseAndCapability() {
        repository.seedSync(
            SyncStateModel(
                phase = SyncPhaseModel.PausedVaultLocked,
                config = repository.sync.value.config.copy(
                    provider = SyncProviderModel.Gist,
                    hasGithubToken = true,
                    hasPassphrase = true,
                    capabilityProbed = true
                ),
                capability = dev.akko.miaominal.data.SyncCapabilityModel(state = "UNCHECKED"),
                vaultLocked = true
            )
        )
        setContent()
        openSyncSettings()

        compose.onNodeWithText(string(R.string.ui_paused_vault_locked)).assertIsDisplayed()
        compose.onNodeWithText(string(R.string.ui_vault_locked_automatic_sync_is_paused_until_you_unlock_it)).assertIsDisplayed()
        compose.onNodeWithTag("sync-overview").performScrollToNode(hasTestTag("sync-advanced"))
        compose.onNodeWithTag("sync-advanced").performClick()
        compose.onNodeWithTag("sync-overview").performScrollToNode(hasText(string(R.string.ui_not_checked)))
        compose.onNodeWithText(string(R.string.ui_not_checked)).assertIsDisplayed()
    }

    @Test fun connectionDraftCanBeKeptOrDiscardedWithoutWritingToTheBackend() {
        repository.seedSync(SyncStateModel(phase = SyncPhaseModel.Idle, config = repository.sync.value.config.copy(
            provider = SyncProviderModel.Gist, gistId = "abcdef", hasGithubToken = true, hasPassphrase = true)))
        val saved = repository.sync.value.config
        setContent()
        openSyncSettings()
        compose.onNodeWithTag("sync-overview").performScrollToNode(hasTestTag("sync-edit-connection"))
        compose.onNodeWithTag("sync-edit-connection").performClick()
        compose.onNodeWithTag("sync-connection-list").performScrollToNode(hasTestTag("sync-gist-id"))
        compose.onNodeWithTag("sync-gist-id").performTextReplacement("abcdef12")
        assertEquals(saved, repository.sync.value.config)
        compose.onNodeWithTag("sync-editor-back").performClick()
        compose.onNodeWithText(string(R.string.sync_mobile_discard_title)).assertIsDisplayed()
        compose.onNodeWithText(string(R.string.action_cancel)).performClick()
        compose.onNodeWithTag("sync-gist-id").assertTextContains("abcdef12")
        compose.onNodeWithTag("sync-editor-back").performClick()
        compose.onNodeWithText(string(R.string.action_confirm)).performClick()
        compose.onNodeWithTag("sync-connection-editor").assertDoesNotExist()
        assertEquals(saved, repository.sync.value.config)
    }

    @Test fun failedConnectionSaveKeepsTheDraftAndShowsTheFailure() {
        repository.seedSync(SyncStateModel(phase = SyncPhaseModel.Idle, config = repository.sync.value.config.copy(
            provider = SyncProviderModel.Gist, gistId = "abcdef", hasGithubToken = true)))
        injectedRepository = object : MiaominalRepository by repository {
            override suspend fun updateSyncConfig(edit: SyncConfigEdit): Result<Unit> =
                Result.failure(IllegalStateException("测试：保存失败"))
        }
        setContent()
        openSyncSettings()
        compose.onNodeWithTag("sync-overview").performScrollToNode(hasTestTag("sync-edit-connection"))
        compose.onNodeWithTag("sync-edit-connection").performClick()
        compose.onNodeWithTag("sync-connection-list").performScrollToNode(hasTestTag("sync-gist-id"))
        compose.onNodeWithTag("sync-gist-id").performTextReplacement("abcdef12")
        compose.onNodeWithTag("sync-save-connection").performClick()
        compose.waitUntil { compose.onAllNodesWithText("测试：保存失败").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("测试：保存失败").assertIsDisplayed()
        compose.onNodeWithTag("sync-connection-list").performScrollToNode(hasTestTag("sync-gist-id"))
        compose.onNodeWithTag("sync-gist-id").assertTextContains("abcdef12")
        assertEquals("abcdef", repository.sync.value.config.gistId)
    }

    @Test fun remoteDownloadOnlyRunsAfterAnExplicitOverwriteConfirmation() {
        repository.seedSync(SyncStateModel(phase = SyncPhaseModel.Disabled, config = repository.sync.value.config.copy(
            provider = SyncProviderModel.Gist, gistId = "abcdef", hasGithubToken = true, hasPassphrase = true)))
        injectedRepository = object : MiaominalRepository by repository {
            override suspend fun syncPull(force: Boolean): Result<Unit> {
                val result = repository.syncPull(force)
                // Match the native backend's resting phase with automatic sync off.
                repository.seedSync(repository.sync.value.copy(phase = SyncPhaseModel.Disabled))
                return result
            }
        }
        setContent()
        openSyncSettings()
        compose.onNodeWithTag("sync-overview-title").assertTextContains(string(R.string.sync_mobile_ready))
        compose.onNodeWithTag("sync-auto-summary").assertTextContains(string(R.string.sync_mobile_auto_off))
        compose.onNodeWithTag("sync-download").assertIsEnabled()
        compose.onNodeWithTag("sync-download").performClick()
        compose.onNodeWithText(string(R.string.sync_mobile_download_title)).assertIsDisplayed()
        assertEquals(SyncStatusModel.Idle, repository.sync.value.status)
        compose.onNodeWithText(string(R.string.action_cancel)).performClick()
        assertEquals(SyncStatusModel.Idle, repository.sync.value.status)
        compose.onNodeWithTag("sync-download").performClick()
        compose.onNodeWithText(string(R.string.action_confirm)).performClick()
        compose.waitUntil { repository.sync.value.status is SyncStatusModel.Pulled }
        compose.onNodeWithTag("sync-overview-title").assertTextContains(string(R.string.sync_mobile_downloaded))
    }
}
