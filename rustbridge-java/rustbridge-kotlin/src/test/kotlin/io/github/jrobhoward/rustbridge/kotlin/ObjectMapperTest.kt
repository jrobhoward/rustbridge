package io.github.jrobhoward.rustbridge.kotlin

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class ObjectMapperTest {

    enum class Color {
        RED;

        override fun toString() = "a red color"
    }

    @Test
    fun `objectMapper___enum with toString___serializes name`() {
        val json = objectMapper.writeValueAsString(Color.RED)

        assertEquals("\"RED\"", json)
    }
}
