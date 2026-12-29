@file:JvmName("PluginConfigDsl")

package io.github.jrobhoward.rustbridge.kotlin

import io.github.jrobhoward.rustbridge.LogLevel
import io.github.jrobhoward.rustbridge.PluginConfig
import tools.jackson.databind.DeserializationFeature
import kotlin.time.Duration
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/**
 * DSL marker for plugin configuration builders.
 */
@DslMarker
annotation class PluginConfigDslMarker

/**
 * Create a [PluginConfig] using a Kotlin DSL builder.
 *
 * ```kotlin
 * val config = pluginConfig {
 *     workerThreads = 4
 *     logLevel = LogLevel.DEBUG
 *     maxConcurrentOps = 500
 *     shutdownTimeout = 10.seconds
 *
 *     data {
 *         "database_url" to "postgres://localhost/mydb"
 *         "pool_size" to 10
 *     }
 *
 *     initParams {
 *         "run_migrations" to true
 *         "seed_data" to false
 *     }
 * }
 * ```
 *
 * @param block the configuration builder block
 * @return the configured [PluginConfig]
 */
fun pluginConfig(block: PluginConfigBuilder.() -> Unit): PluginConfig {
    return PluginConfigBuilder().apply(block).build()
}

/**
 * Builder class for creating [PluginConfig] instances with Kotlin DSL syntax.
 */
@PluginConfigDslMarker
class PluginConfigBuilder {
    /**
     * Number of worker threads for the plugin's async runtime.
     */
    var workerThreads: Int? = null

    /**
     * Log level for the plugin.
     */
    var logLevel: LogLevel = LogLevel.INFO

    /**
     * Maximum concurrent operations (0 = unlimited).
     */
    var maxConcurrentOps: Int = 1000

    /**
     * Shutdown timeout as a [Duration].
     */
    var shutdownTimeout: Duration = 5.seconds

    private val dataMap = mutableMapOf<String, Any?>()
    private val initParamsMap = mutableMapOf<String, Any?>()

    /**
     * Configure custom data values using a DSL block.
     *
     * ```kotlin
     * data {
     *     "key1" to "value1"
     *     "key2" to 42
     * }
     * ```
     */
    fun data(block: DataBuilder.() -> Unit) {
        DataBuilder(dataMap).apply(block)
    }

    /**
     * Configure initialization parameters using a DSL block.
     *
     * ```kotlin
     * initParams {
     *     "run_migrations" to true
     *     "seed_data" to listOf("users", "products")
     * }
     * ```
     */
    fun initParams(block: DataBuilder.() -> Unit) {
        DataBuilder(initParamsMap).apply(block)
    }

    /**
     * Set a custom data value directly.
     */
    operator fun set(key: String, value: Any?) {
        dataMap[key] = value
    }

    /**
     * Build the [PluginConfig] from this builder's state.
     */
    fun build(): PluginConfig {
        val config = PluginConfig.defaults()
            .logLevel(logLevel)
            .maxConcurrentOps(maxConcurrentOps)
            .shutdownTimeoutMs(shutdownTimeout.inWholeMilliseconds)

        workerThreads?.let { config.workerThreads(it) }

        dataMap.forEach { (k, v) -> config.set(k, v) }
        initParamsMap.forEach { (k, v) -> config.initParam(k, v) }

        return config
    }

    /**
     * Helper class for building key-value maps with DSL syntax.
     */
    @PluginConfigDslMarker
    class DataBuilder(private val map: MutableMap<String, Any?>) {
        /**
         * Add a key-value pair using infix notation.
         *
         * ```kotlin
         * "key" to "value"
         * ```
         */
        infix fun String.to(value: Any?) {
            map[this] = value
        }

        /**
         * Add a key-value pair using operator syntax.
         *
         * ```kotlin
         * this["key"] = "value"
         * ```
         */
        operator fun set(key: String, value: Any?) {
            map[key] = value
        }
    }
}

/**
 * Extension property to convert milliseconds to a shutdown timeout.
 */
val Int.ms: Duration get() = this.milliseconds

/**
 * Extension property to convert seconds to a shutdown timeout.
 */
val Int.sec: Duration get() = this.seconds

/**
 * Create a default [PluginConfig].
 *
 * Equivalent to `PluginConfig.defaults()` but more idiomatic in Kotlin.
 */
fun defaultPluginConfig(): PluginConfig = PluginConfig.defaults()

/**
 * Extension function to convert a [PluginConfig] into a new one with modifications.
 *
 * Note: This creates a new config and copies settings; it does not modify the original.
 * The [block] starts from the settings of the original. Its `data` and `initParams` add to
 * the original's values, and replace those with the same key.
 *
 * ```kotlin
 * val base = pluginConfig { workerThreads = 4 }
 * val modified = base.copy { logLevel = LogLevel.DEBUG }
 * ```
 *
 * @throws IllegalArgumentException if the original's log level was set to a string that is not
 * the name of a [LogLevel]
 */
fun PluginConfig.copy(block: PluginConfigBuilder.() -> Unit): PluginConfig {
    // PluginConfig has no getters, so read the settings from the JSON that plugins receive.
    // USE_BIG_DECIMAL_FOR_FLOATS keeps every digit
    val settings = objectMapper.reader()
        .with(DeserializationFeature.USE_BIG_DECIMAL_FOR_FLOATS)
        .readTree(toJsonBytes())
    return pluginConfig {
        workerThreads = settings["worker_threads"]?.intValue()
        logLevel = LogLevel.valueOf(settings["log_level"].stringValue().uppercase())
        maxConcurrentOps = settings["max_concurrent_ops"].intValue()
        shutdownTimeout = settings["shutdown_timeout_ms"].longValue().milliseconds
        settings["data"].properties().forEach { (key, value) -> this[key] = value }
        initParams {
            settings["init_params"]?.properties()?.forEach { (key, value) -> this[key] = value }
        }
        block()
    }
}
