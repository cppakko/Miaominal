package dev.akko.miaominal.ui.components

import org.junit.Assert.assertEquals
import org.junit.Test

class TerminalSnippetVariablesTest {
    @Test
    fun extractsUniqueVariablesAndDefaultsInFirstSeenOrder() {
        val vars = extractSnippetVariables(
            "systemctl restart {{ service : nginx }} && journalctl -u {{service}} -n {{ lines:50 }} {{host}}"
        )
        assertEquals(
            listOf(
                SnippetVariable("service", "nginx"),
                SnippetVariable("lines", "50"),
                SnippetVariable("host", null)
            ),
            vars
        )
    }

    @Test
    fun rendersValuesWithDefaultsAndLeavesUnclosedBracesLiteral() {
        val rendered = renderSnippetScript(
            script = "echo {{greeting:hello}} {{user}} {{missing}} {{unclosed",
            values = mapOf("user" to "alice", "greeting" to "")
        )
        assertEquals("echo hello alice {{missing}} {{unclosed", rendered)
    }
}
