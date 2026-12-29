package io.github.jrobhoward.rustbridge.kotlin

import io.github.jrobhoward.rustbridge.LogLevel
import io.github.jrobhoward.rustbridge.PluginConfig
import org.junit.jupiter.api.*
import org.junit.jupiter.api.Assertions.*
import java.math.BigDecimal
import java.util.concurrent.TimeUnit
import kotlin.time.Duration.Companion.seconds

/**
 * Tests for Kotlin PluginConfig DSL.
 */
@TestMethodOrder(MethodOrderer.OrderAnnotation::class)
@Timeout(value = 30, unit = TimeUnit.SECONDS)
class PluginConfigDslTest {

    @Test
    @Order(1)
    @DisplayName("pluginConfig___default_values___creates_valid_config")
    fun pluginConfig___default_values___creates_valid_config() {
        val config = pluginConfig { }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"log_level\""))
        assertTrue(json.contains("\"max_concurrent_ops\""))
        assertTrue(json.contains("\"shutdown_timeout_ms\""))
    }

    @Test
    @Order(2)
    @DisplayName("pluginConfig___worker_threads___sets_value")
    fun pluginConfig___worker_threads___sets_value() {
        val config = pluginConfig {
            workerThreads = 8
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"worker_threads\":8"))
    }

    @Test
    @Order(3)
    @DisplayName("pluginConfig___log_level___sets_value")
    fun pluginConfig___log_level___sets_value() {
        val config = pluginConfig {
            logLevel = LogLevel.DEBUG
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"log_level\":\"debug\""))
    }

    @Test
    @Order(4)
    @DisplayName("pluginConfig___max_concurrent_ops___sets_value")
    fun pluginConfig___max_concurrent_ops___sets_value() {
        val config = pluginConfig {
            maxConcurrentOps = 500
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"max_concurrent_ops\":500"))
    }

    @Test
    @Order(5)
    @DisplayName("pluginConfig___shutdown_timeout_duration___sets_value")
    fun pluginConfig___shutdown_timeout_duration___sets_value() {
        val config = pluginConfig {
            shutdownTimeout = 15.seconds
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"shutdown_timeout_ms\":15000"))
    }

    @Test
    @Order(10)
    @DisplayName("pluginConfig___data_block___sets_custom_values")
    fun pluginConfig___data_block___sets_custom_values() {
        val config = pluginConfig {
            data {
                "database_url" to "postgres://localhost/test"
                "pool_size" to 10
                "debug_mode" to true
            }
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"database_url\""))
        assertTrue(json.contains("postgres://localhost/test"))
        assertTrue(json.contains("\"pool_size\""))
        assertTrue(json.contains("\"debug_mode\""))
    }

    @Test
    @Order(11)
    @DisplayName("pluginConfig___init_params_block___sets_init_values")
    fun pluginConfig___init_params_block___sets_init_values() {
        val config = pluginConfig {
            initParams {
                "run_migrations" to true
                "seed_tables" to listOf("users", "products")
            }
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"init_params\""))
        assertTrue(json.contains("\"run_migrations\""))
        assertTrue(json.contains("\"seed_tables\""))
    }

    @Test
    @Order(20)
    @DisplayName("pluginConfig___full_configuration___all_values_set")
    fun pluginConfig___full_configuration___all_values_set() {
        val config = pluginConfig {
            workerThreads = 4
            logLevel = LogLevel.WARN
            maxConcurrentOps = 100
            shutdownTimeout = 30.seconds

            data {
                "app_name" to "test-app"
                "version" to "1.0.0"
            }

            initParams {
                "migrate" to true
            }
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"worker_threads\":4"))
        assertTrue(json.contains("\"log_level\":\"warn\""))
        assertTrue(json.contains("\"max_concurrent_ops\":100"))
        assertTrue(json.contains("\"shutdown_timeout_ms\":30000"))
        assertTrue(json.contains("\"app_name\""))
        assertTrue(json.contains("\"init_params\""))
    }

    @Test
    @Order(30)
    @DisplayName("defaultPluginConfig___creates_default_config")
    fun defaultPluginConfig___creates_default_config() {
        val config = defaultPluginConfig()

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"log_level\":\"info\""))
        assertTrue(json.contains("\"max_concurrent_ops\":1000"))
    }

    @Test
    @Order(31)
    @DisplayName("ms_extension___converts_to_duration")
    fun ms_extension___converts_to_duration() {
        val config = pluginConfig {
            shutdownTimeout = 5000.ms
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"shutdown_timeout_ms\":5000"))
    }

    @Test
    @Order(32)
    @DisplayName("sec_extension___converts_to_duration")
    fun sec_extension___converts_to_duration() {
        val config = pluginConfig {
            shutdownTimeout = 10.sec
        }

        val json = String(config.toJsonBytes())

        assertTrue(json.contains("\"shutdown_timeout_ms\":10000"))
    }

    @Test
    @Order(40)
    @DisplayName("copy___empty_block___keeps_every_setting")
    fun copy___empty_block___keeps_every_setting() {
        val base = pluginConfig {
            workerThreads = 4
            logLevel = LogLevel.WARN
            maxConcurrentOps = 7
            shutdownTimeout = 90.seconds
            data {
                "url" to "postgres://localhost"
                "nothing" to null
                "sizes" to listOf(1, 5_000_000_000, 0.1f, BigDecimal("12345678901234567890.123456789"))
                "nested" to mapOf(Pair("on", true))
            }
            initParams { "migrate" to true }
        }

        val copied = base.copy { }

        assertEquals(String(base.toJsonBytes()), String(copied.toJsonBytes()))
    }

    @Test
    @Order(41)
    @DisplayName("copy___default_config___keeps_defaults")
    fun copy___default_config___keeps_defaults() {
        val copied = defaultPluginConfig().copy { }

        assertEquals(String(defaultPluginConfig().toJsonBytes()), String(copied.toJsonBytes()))
    }

    @Test
    @Order(42)
    @DisplayName("copy___block_changes_settings___changes_only_those_of_the_copy")
    fun copy___block_changes_settings___changes_only_those_of_the_copy() {
        val base = pluginConfig {
            workerThreads = 4
            data {
                "kept" to 1
                "changed" to 1
            }
        }
        val before = String(base.toJsonBytes())

        val copied = base.copy {
            workerThreads = workerThreads?.times(2)
            logLevel = LogLevel.DEBUG
            data { "changed" to 2 }
        }

        val expected = pluginConfig {
            workerThreads = 8
            logLevel = LogLevel.DEBUG
            data {
                "kept" to 1
                "changed" to 2
            }
        }
        assertEquals(String(expected.toJsonBytes()), String(copied.toJsonBytes()))
        assertEquals(before, String(base.toJsonBytes()))
    }

    @Test
    @Order(43)
    @DisplayName("copy___unknown_log_level___throws")
    fun copy___unknown_log_level___throws() {
        val base = PluginConfig.defaults().logLevel("verbose")

        assertThrows(IllegalArgumentException::class.java) { base.copy { } }
    }
}
