package io.github.jrobhoward.rustbridge;

import tools.jackson.core.JacksonException;
import tools.jackson.databind.ObjectMapper;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class JsonMapperTest {

    @Test
    void getInstance___returns_same_instance() {
        ObjectMapper first = JsonMapper.getInstance();
        ObjectMapper second = JsonMapper.getInstance();

        assertSame(first, second);
    }

    @Test
    void getInstance___returns_non_null() {
        ObjectMapper mapper = JsonMapper.getInstance();

        assertNotNull(mapper);
    }

    @Test
    void getInstance___ignores_unknown_properties() throws JacksonException {
        ObjectMapper mapper = JsonMapper.getInstance();
        String json = "{\"known\":\"value\",\"unknown\":\"ignored\"}";

        TestClass result = mapper.readValue(json, TestClass.class);

        assertEquals("value", result.known);
    }

    @Test
    void getInstance___serializes_objects() throws JacksonException {
        ObjectMapper mapper = JsonMapper.getInstance();
        TestClass obj = new TestClass();
        obj.known = "test";

        String json = mapper.writeValueAsString(obj);

        assertTrue(json.contains("\"known\":\"test\""));
    }

    @Test
    void getInstance___deserializes_objects() throws JacksonException {
        ObjectMapper mapper = JsonMapper.getInstance();
        String json = "{\"known\":\"test\"}";

        TestClass result = mapper.readValue(json, TestClass.class);

        assertEquals("test", result.known);
    }

    @Test
    void getInstance___enum_with_toString___serializes_name() throws JacksonException {
        String json = JsonMapper.getInstance().writeValueAsString(Color.RED);

        assertEquals("\"RED\"", json);
    }

    @Test
    void getInstance___null_for_primitive___uses_default() throws JacksonException {
        Count result = JsonMapper.getInstance().readValue("{\"count\":null}", Count.class);

        assertEquals(0, result.count);
    }

    public static class TestClass {
        public String known;
    }

    public static class Count {
        public int count;
    }

    public enum Color {
        RED;

        @Override
        public String toString() {
            return "a red color";
        }
    }
}
