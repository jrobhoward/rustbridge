package io.github.jrobhoward.rustbridge.kotlin

import io.github.jrobhoward.rustbridge.LifecycleState
import io.github.jrobhoward.rustbridge.LogLevel
import io.github.jrobhoward.rustbridge.Plugin
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.assertThrows

/** Typed calls whose response does not match the type. */
class TypedCallErrorsTest {

    data class Response(val message: String)

    /** A plugin that answers every call with the same JSON. */
    private class FixedPlugin(private val response: String) : Plugin {
        override fun getState() = LifecycleState.ACTIVE
        override fun call(typeTag: String, request: String) = response
        override fun setLogLevel(level: LogLevel) {}
        override fun getRejectedRequestCount() = 0L
        override fun close() {}
    }

    @Test
    fun `call___response of another type___throws RuntimeException`() {
        val plugin = FixedPlugin("[1]")

        val error = assertThrows<RuntimeException> { plugin.callAs<Response>("tag", "{}") }

        assertEquals("Failed to deserialize response", error.message)
    }

    @Test
    fun `call___null response for a non-null type___throws RuntimeException`() {
        val plugin = FixedPlugin("null")

        val error = assertThrows<RuntimeException> { plugin.callAs<Response>("tag", "{}") }

        assertEquals("Failed to deserialize response", error.message)
    }

    @Test
    fun `call___null response for a nullable type___returns null`() {
        val plugin = FixedPlugin("null")

        val response = plugin.callAs<Response?>("tag", "{}")

        assertNull(response)
    }

    @Test
    fun `call___generic type___keeps the element type`() {
        val plugin = FixedPlugin("""[{"message": "hi"}]""")

        val response = plugin.callAs<List<Response>>("tag", "{}")

        assertEquals(listOf(Response("hi")), response)
    }
}
