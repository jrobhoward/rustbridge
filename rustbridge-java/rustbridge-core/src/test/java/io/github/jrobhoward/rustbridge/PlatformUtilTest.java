package io.github.jrobhoward.rustbridge;

import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

import java.io.File;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class PlatformUtilTest {

    private String originalLibraryPath;

    @BeforeEach
    void saveLibraryPath() {
        originalLibraryPath = System.getProperty("java.library.path");
    }

    @AfterEach
    void restoreLibraryPath() {
        System.setProperty("java.library.path", originalLibraryPath);
    }

    @Test
    void getDefaultSearchPaths___several_library_path_directories___lists_each_one() {
        System.setProperty("java.library.path", String.join(File.pathSeparator, "/first", "/second", "/third"));

        List<String> paths = List.of(PlatformUtil.getDefaultSearchPaths());

        assertEquals(List.of(".", "./target/release", "./target/debug", "/first", "/second", "/third"), paths);
    }

    @Test
    void getDefaultSearchPaths___empty_library_path_entries___are_skipped() {
        System.setProperty("java.library.path", File.pathSeparator + "/only" + File.pathSeparator);

        List<String> paths = List.of(PlatformUtil.getDefaultSearchPaths());

        assertEquals(List.of(".", "./target/release", "./target/debug", "/only"), paths);
    }

    @Test
    void getDefaultSearchPaths___empty_library_path___only_development_directories() {
        System.setProperty("java.library.path", "");

        List<String> paths = List.of(PlatformUtil.getDefaultSearchPaths());

        assertEquals(List.of(".", "./target/release", "./target/debug"), paths);
    }
}
