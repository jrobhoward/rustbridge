package io.github.jrobhoward.rustbridge;

import tools.jackson.databind.DeserializationFeature;
import tools.jackson.databind.ObjectMapper;

/**
 * Centralized ObjectMapper configuration for rustbridge.
 * <p>
 * Provides a singleton ObjectMapper instance configured with rustbridge defaults.
 * Using a shared instance avoids the overhead of creating multiple ObjectMapper
 * instances and ensures consistent JSON serialization behavior across the library.
 */
public final class JsonMapper {
    // Jackson 3 has other defaults, which would change the JSON that plugins receive
    private static final ObjectMapper INSTANCE = tools.jackson.databind.json.JsonMapper.builderWithJackson2Defaults()
            .configure(DeserializationFeature.FAIL_ON_UNKNOWN_PROPERTIES, false)
            .build();

    private JsonMapper() {
        // Utility class, no instantiation
    }

    /**
     * Get the shared ObjectMapper instance.
     * <p>
     * This instance is thread-safe for concurrent use. It is configured to:
     * <ul>
     *   <li>Ignore unknown properties during deserialization</li>
     * </ul>
     *
     * @return the shared ObjectMapper instance
     */
    public static ObjectMapper getInstance() {
        return INSTANCE;
    }
}
