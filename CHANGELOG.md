# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

Each ecosystem (Rust, Java/Kotlin, C#, Python, Erlang, Go) is versioned independently.
Entries are tagged with ecosystem prefixes. Release headers list which packages were
published. See [docs/VERSIONING.md](./docs/VERSIONING.md) for the full versioning policy.

## [Unreleased]

## 2026-12-29 — Rust 3.2.0

**Published:** Rust crates 3.2.0 (crates.io), rustbridge-cli 3.2.0, Java/Kotlin 2.2.0 (Maven Central),
C# 2.2.0 (NuGet), Python 2.2.0 (PyPI), Go rustbridge-go/v0.13.0. Erlang 2.2.0 (not published)

A minor release in every ecosystem, with the fixes from a review of the whole project. In short:

- **Loading a bundle is safer.** In every package, a small bundle can no longer make the loader use many gigabytes of memory. In some of them, a bundle's schema or, on Windows, its library could be extracted outside the directory you chose, or another user of the computer could replace a library after its signature was checked. The Java packages also update Jackson, for four published vulnerabilities. See Security below
- **Malformed bundles are always reported with the documented error or exception.** Go could panic instead, and Java, C# and Python could throw others
- **Rebuild your plugins** to keep a panic in a `Drop` from aborting the host, and for fixes to closing a plugin while it is in use. Other fixes need only the new host packages
- **Rust and Erlang hosts extract bundles to the system's temporary directory**, no longer next to the bundle

See [docs/UPGRADING.md](./docs/UPGRADING.md#from-31-to-32).

### Added
- **All**: A limit on the size of the files that loaders read from a bundle: 1 GiB for libraries and other files, which hosts can change with `BundleLoader::set_max_file_size` (Rust), `maxFileSize` (Java/Kotlin), `WithMaxFileSize` (C#, Go) or `max_file_size` (Python), 16 MiB for the manifest and 1 MiB for signatures. See [Size Limits](./docs/BUNDLE_FORMAT.md#size-limits) and Security below
- **Rust**: `BundleError::FileTooLarge`
- **Java/Kotlin**: The JARs contain the license files, and the sources JAR of `rustbridge-ffm` also has the sources of its classes for Java 22 and later

### Changed
- **CLI**: Java and Kotlin projects made by `rustbridge new` use rustbridge 2.2.0, and Kotlin projects Jackson 3.1.10
- **Rust/Erlang**: `NativePluginLoader::load_bundle`, `load_bundle_with_config` and `load_bundle_variant_with_config`, and `rustbridge_plugin:start_link_bundle` in Erlang, extract the library to a new directory in the system's temporary directory instead of `.rustbridge-cache` next to the bundle (see Security below). It is deleted when the plugin is dropped or the process exits (on Windows, only when the plugin is dropped). Bundles can now be loaded from a read-only directory. You can delete `.rustbridge-cache` directories that earlier versions left behind. If `/tmp` is mounted with `noexec`, set `TMPDIR` to another directory, or use `load_bundle_to_dir` in Rust
- **Rust/Erlang**: A bundle whose `plugin.name` or `plugin.version` looks like a path, such as `org/hello`, loads again. 3.1.1 refused it, because the names were part of the path that the library was extracted to
- **Rust/Erlang/CLI**: Bundles must be stored or compressed with Deflate, as the CLI writes them. A bundle that was repacked with another method, such as bzip2, LZMA or Zstandard, no longer loads. The decompressors for those methods are no longer built in, which takes `rustbridge-bundle` from 75 crates to 43, none of which compile C code
- **Rust/CLI**: The files in a new bundle are dated 1980-01-01 instead of the time that the bundle was made
- **CLI**: The `.gitignore` files made by `rustbridge new` list `*.key`, so that a secret signing key in the project is not committed

### Fixed
- **Java/C#/Python**: `extractSchema` (`ExtractSchema`, `extract_schema`) creates the subdirectory that a schema name such as `v1/messages.h` needs. It used to fail unless the subdirectory existed
- **Go**: `ExtractLibrary` and `ExtractVariant` no longer overwrite an existing file, which could crash a program that had loaded it. They put a new file in its place, or keep the old one if it is the same library
- **Go**: A bundle whose manifest has `null` for a platform, variant or schema is refused with an error. It could make `ListVariants`, `ExtractLibrary` and `Load` panic
- **Java/C#/Python**: A malformed bundle is always reported with a documented exception: `IOException` in Java and C#, `SignatureException` (Java) or `CryptographicException` (C#) if a library's signature is not valid, and `PluginException` in Python. Others could be thrown before, such as `RuntimeException` and `NullPointerException` in Java, `JsonException` and `InvalidDataException` in C#, and `BadZipFile` and `ValueError` in Python, so a host that caught only the documented ones could crash. If your code catches one of those for a malformed bundle, catch the documented one instead. The original exception, if there is one, is its cause
- **Python**: A forked child leaves the plugins of its parent alone. It waited forever when it exited, or closed or deleted a plugin that was loaded before `os.fork()`, because the plugin's threads are not in the child. A child that exited also deleted the temporary directories that its parent had extracted libraries to. Children made by `multiprocessing` do not run their parent's exit handlers, so they were only affected if they closed or deleted a plugin. See [Forked Processes](./docs/using-plugins/PYTHON.md#forked-processes)
- **Rust**: A panic in a `Drop` can no longer abort the host, or be reported by the wrong call. Rebuild a plugin to get this
  - A plugin whose own `Drop` panics: if another plugin in the same library was in a call at that moment, that call could fail in its place, or abort the host if it was panicking too. `plugin_shutdown` also returned `false`, although the plugin had stopped
  - A panic with a value whose `Drop` panics, which takes `std::panic::panic_any` with a type of your own: it aborted the host, from a plugin's constructor or handler and from the log callback of a Rust host
- **Rust**: Closing a plugin while it is in use, in three rare cases. Rebuild a plugin to get this
  - `plugin_shutdown` returned `false` although the plugin had stopped, if a call panicked while `on_stop` was running or just before. Hosts then report an error and keep the library loaded
  - A call that had succeeded returned error code 11, if it was made on a plugin's own thread, such as from a log callback, and outlived the closing of the plugin that it called
  - Closing a plugin from the `on_stop` of another one in the same library failed, also from a log callback during that `on_stop`. The plugin was closed without its own `on_stop`
- **Java/Kotlin**: Closing a plugin no longer crashes the JVM if its log callback is still running. This could happen with two plugins loaded from the same file, which share the log callback: when the callback closed its own plugin during a call to the other one, or ran for more than about 10 seconds while another thread closed the plugin. The library now stays loaded in this case, and a warning is logged
- **C#**: `Dispose` no longer frees a log callback that is still running, in the same cases. This did not crash in our tests, but .NET does not allow it
- **Java/Kotlin/C#**: Closing a plugin from its log callback during a call no longer waits 5 seconds for that call, which could not end
- **C#**: `BundleLoader` closes the file when it is not a valid zip file. It stayed open until the garbage collector ran
- **Java/C#/Python/Go**: A bundle whose `bundle_version` is not `1.0` or `1.1` is refused, as it already was in Rust and Erlang
- **Java/C#**: A bundle whose manifest has no `plugin.name`, `plugin.version` or `platforms` is refused when it is opened. Java also refuses a manifest with text after its JSON, as the other packages do
- **Rust/Erlang/CLI**: An encrypted file in a bundle is reported as such, instead of as "File not found in bundle"
- **Java/Kotlin**: Plugins load on systems whose language is Turkish or Azerbaijani. The log level `info` was sent to the plugin as `ınfo`, which it refused, if a program set it. Kotlin's `pluginConfig` always sets it, so no plugin loaded with it
- **Kotlin**: `PluginConfig.copy` keeps the settings of the original, as its documentation says. It started from an empty configuration
- **Java/Kotlin/C#/Python/Go**: A type tag that contains a NUL character is refused with error code 4. It was cut off there, so `echo\0.admin` called `echo`. Rust and Erlang already refused it
- **C#/Go**: A library path that contains a NUL character is refused. It was cut off there, so another file could be loaded
- **Python**: Loading a library path that contains a NUL character raises `PluginException` instead of `ValueError`
- **C#**: `NativePluginLoader.LoadByName` searches each directory in `PATH`. It took the whole variable as one directory, so it only found libraries there if `PATH` had a single entry
- **Python**: `load_by_name` finds a library in the current directory, and `load` accepts a `Path` without a directory, such as `Path("./libplugin.so")`. `Path` drops the `./`, so the system looked only in its library directories, and could load another library with the same name. A string without a directory is still looked for there
- **Erlang**: Library and bundle paths, and type tags, can be strings with characters outside ASCII. They made `start_link` crash, or a call fail
- **Erlang**: `rustbridge_plugin:stop/1` returns at once while a call is running. It could wait for the call if other large requests were queued
- **Erlang**: The port driver exits when its plugin is stopped during a call. It kept running until that call and all queued ones had returned. The call now has `shutdown_timeout_ms` to finish, and queued calls are dropped
- **Java/C#/Go**: Signature files that are not valid UTF-8 are refused, as Rust, Python and Erlang do. Java and C# accepted invalid text in the untrusted comment, and Go in both comments and in the manifest. A signature still had to match, so this did not let anyone change a signed bundle's contents
- **Rust/CLI**: `BundleBuilder::write`, and with it the CLI, refuses a schema name that loaders do not extract, such as `../messages.h` ([rules](./docs/BUNDLE_FORMAT.md#optional-fields)). It wrote bundles whose schemas could not be extracted
- **Go**: A log message of 2 GiB or more no longer ends the process, and one of 4 GiB or more is no longer cut short
- **Erlang**: A response of 2 GiB or more returns error 12, and a log message of that size is dropped. Both crashed the whole Erlang VM. A request of 4 GiB or more returns error 200: the port sent a wrong length for it, and the port driver read the rest of the request as other commands
- **Java/Python**: Extracting a library to a directory fails if its path there is a symbolic link to a file that does not exist, as it does for an existing file. The library was written to the link's target
- **Docs**: `plugin_set_log_level`, `plugin_get_state` and `plugin_get_rejected_count` are listed as required exports, not optional ones. No host loads a library without them, and all plugins built with rustbridge have them
- **Erlang**: `rebar3 compile` no longer fails with "Text file busy" while a plugin is running
- **Docs**: [PLUGIN_LIFECYCLE.md](./docs/PLUGIN_LIFECYCLE.md#when-on_stop-is-not-called) says that `on_stop` is not called when a plugin is closed after a panic, and shows how to clean up in `Drop` instead. This has always been so, but was not documented
- **Docs**: The Python wrapper in [tutorial 7](./docs/tutorials/07-backpressure-queues/02-python-consumer.md) no longer leaves callers waiting forever if it is shut down while they submit requests, or if a request is cancelled while it is in the queue. Update your copy if you use it

### Security
- **CLI**: `rustbridge bundle combine`, `bundle slim` and `promote` refuse a library that does not match its checksum in the manifest. They copied it, and signed the new bundle if a key was given. They still do not check the signatures of the input, so sign only bundles that you trust ([CLI.md](./docs/CLI.md#signing-an-existing-bundle))
- **Java/C#/Python**: `extractSchema` (`ExtractSchema`, `extract_schema`) no longer writes outside the output directory when the manifest's name for a schema is a path such as `../../messages.h` or an absolute path. It could overwrite any file the host can write to. It now throws `IOException`, or `PluginException` in Python. On every OS, a name is refused if it has an empty, `.` or `..` part, a `:` or a NUL character. A bundle checked against a trusted key was not affected, unless the key's owner made it so. The other packages do not extract schemas
- **Rust/Erlang/CLI/C#/Python**: On Windows, extracting a library no longer writes outside the output directory when its path in the manifest contains a drive, such as `lib/C:plugin.dll`. The library was written to the current directory of that drive (in Python, only of a drive other than the output directory's), and Rust and the CLI (`rustbridge bundle extract`) replaced an existing file there. A bundle checked against a trusted key was not affected, unless the key's owner made it so. All loaders, on every OS, now refuse a library path that contains a `:`, and `BundleBuilder::write` and the CLI do not write one
- **Rust/Erlang**: Another user of the computer can no longer replace a bundle's library between the check of its signature and loading it, if they can write to the directory that the bundle is in. The library was extracted to a predictable path there, `.rustbridge-cache/<name>/<version>/release-0`, and then loaded from it, so even a host that checks bundles against a trusted key could load a library that its owner did not sign
- **C#**: On Unix, `ExtractLibrary()` and `ExtractJniBridge()` extract to a temporary directory that only the current user can use. It was created with the process's default permissions, so another user could replace the library before it was loaded, even one checked against a trusted key, if the `umask` lets others write (such as `000`, which some daemons use, or `002` for users in the same group). A library extracted this way can no longer be loaded by another user: extract it to a directory of your own with `ExtractLibrary(outputDir)` for that. The other packages already used a private directory, except Rust and Erlang (see above)
- **All**: A small bundle can no longer make a loader use many gigabytes of memory. The manifest and signatures are decompressed before the bundle is verified, and there was no limit on their size, so a trusted key did not help: a 3 KB bundle made the Rust loader use 8 GB, for example. The loaders now refuse files over the limits above
- **Python**: Bundles compressed with bzip2 or LZMA are refused, because Python's `zipfile` cannot limit how much of them it decompresses at a time. `rustbridge` has never written such bundles
- **Rust/Erlang/Java/C#/Python**: The manifest whose signature is checked is always the one that the loader uses. The loaders read it from the bundle twice, once to use it and once to check its signature, so a program that changed the bundle in between could make them report another name, version or schema for a plugin. The library could not be replaced this way, because its own signature is checked too. Go was not affected
- **Java/Kotlin**: Update Jackson 3.1.9 → 3.1.10, which fixes CVE-2026-142547 in `jackson-core`: JSON read from bytes can take far more CPU time than its size suggests, if it has many long property names chosen to collide. `BundleLoader` reads a bundle's `manifest.json` this way, before it checks the signature, so a trusted key does not prevent it. Plugin responses are read from strings, which Jackson says are not affected in the same way
- **Java/Kotlin**: Jackson 3.1.10 also fixes CVE-2026-142546, CVE-2026-150521 and GHSA-268j-6pjg-73vh in `jackson-databind`. All three concern polymorphic types (`@JsonTypeInfo`), which rustbridge's own types do not use, but request and response types passed to rustbridge may

## 2026-12-21 — Rust 3.1.1

**Published:** Rust crates 3.1.1 (crates.io), rustbridge-cli 3.1.1

A patch release of the Rust crates and the CLI. The other packages changed only in their
documentation, and are not released. In short:

- **Closing a plugin no longer crashes a Linux host** when a thread that called the plugin exits afterwards. Plugins now keep their library loaded on Linux and FreeBSD: rebuild a plugin with 3.1.1 to get this. Hosts need no change
- **Unloading plugins is not recommended.** [PLUGIN_LIFECYCLE.md](./docs/PLUGIN_LIFECYCLE.md#plugin-unloading-and-reloading) says what each load leaves behind on macOS, Linux, FreeBSD and Windows, and what to do if you cannot avoid it
- **The Rust bundle loaders no longer extract outside their cache** when a bundle's manifest names a path as the plugin's name or version
- **`rustbridge new`** makes Rust 2024 projects, and C# consumers that match the snake_case field names of Rust structs

### Changed
- **Rust**: `rustbridge new` generates Rust projects with `edition = "2024"`, matching the edition rustbridge itself uses
- **Rust**: The C# consumer from `rustbridge new --csharp` uses `JsonNamingPolicy.SnakeCaseLower`, which matches the snake_case field names of Rust structs; it used camelCase, which only works for one-word fields
- **Rust**: `rustbridge new --python` prints how to create a virtual environment, and that Python 3.11 or later is needed
- **Rust**: `BundleError::Io` and `BundleError::Json`, and `ConsumerError::CallFailed`, `Bundle`, `Io` and `Serialization`, no longer return the wrapped error from `source()`. Their messages already include it, so a printed error chain (`anyhow`'s `{:?}`, for example) showed it two or three times. Messages are unchanged, `From` conversions still work, and matching on the variant still gives the wrapped error
- **Rust**: `rustbridge bundle create` prints a missing `--license`, `--notices`, `--schema` or `--sbom` file's error once, instead of three times
- **Docs**: [PLUGIN_LIFECYCLE.md](./docs/PLUGIN_LIFECYCLE.md#loading-a-bundle-repeatedly) recommends loading each plugin once and keeping it open. It says what each load from a bundle leaves behind until the process exits, measured on macOS, Linux, FreeBSD and Windows: memory, two file descriptors, a TLS key and a loaded copy of the library, or on Windows only memory. It also says what to do if you cannot avoid repeated loads. The bundle loaders' documentation says so too
- **Docs**: Unloading and reloading plugins is no longer recommended. [Known Issues](./docs/PLUGIN_LIFECYCLE.md#known-issues) lists what can go wrong, including a crash on Linux, with links to the causes. On Windows, unloading did not crash with plugins built with Rust 1.95 to 1.100, but each load of the same file loses about 41 KB unless [the host keeps the library loaded](./docs/PLUGIN_LIFECYCLE.md#on-windows). Nothing is removed or deprecated

### Fixed
- **Rust**: `NativePluginLoader::load_bundle` and the other bundle loaders that pick their own extraction directory no longer extract outside `.rustbridge-cache` when the manifest's `plugin.name` or `plugin.version` is a path such as `../..` or an absolute path. They return `ConsumerError::Bundle(BundleError::InvalidManifest)` instead. A bundle checked against a trusted key was not affected, because its signature is verified before anything is written. The Erlang package, whose port driver uses these loaders, is fixed as well
- **Rust**: On Linux, a host no longer crashes when a thread that called a plugin exits after the plugin was closed. It could happen in Rust, Java/Kotlin, C# and Go hosts if the plugin's binary handler used `std::thread::current()`, for example. Plugins now keep their library loaded until the process exits, on Linux (glibc) and FreeBSD. Rebuild the plugin to get this; hosts need no change. A host that repeatedly loads a bundle uses more memory than before if the library used to be unloaded, about 1 MB per load for the example plugin. See [Keeping the Library Loaded](./docs/PLUGIN_LIFECYCLE.md#keeping-the-library-loaded)
- **Rust**: On FreeBSD, loading and closing the same plugin library repeatedly no longer leaks, or aborts the process on the 256th load
- **Rust**: Starting a plugin that registers binary handlers no longer uses a little more memory each time while another instance of the same library is open

## 2026-12-13 — Rust 3.1.0

**Published:** Rust crates 3.1.0 (crates.io), rustbridge-cli 3.1.0, Java/Kotlin 2.1.0 (Maven Central),
C# 2.1.0 (NuGet), Python 2.1.0 (PyPI), Go rustbridge-go/v0.12.0. Erlang 2.1.0 (not published)

A minor release in every ecosystem: nothing that compiled or loaded with 3.0 needs to change.
In short:

- **Post-quantum signatures.** Bundles can be signed with SLH-DSA-SHA2-128s (minisign 2), with Ed25519 as before, or with both. Every loader verifies both kinds, and the trusted key's algorithm chooses which signatures it checks. `rustbridge keygen` makes SLH-DSA keys by default; loaders before 3.1 verify only Ed25519, so sign with both keys while your users upgrade
- **`cargo install rustbridge-cli` works again**, with Cargo versions that picked a `minisign` patch release that broke the 3.0.0 build
- **Rust 1.95** is the minimum supported version, up from 1.93.1

See [docs/UPGRADING.md](./docs/UPGRADING.md#from-30-to-31).

### Added
- **Rust**: Bundles can be signed with SLH-DSA (post-quantum, minisign 2), alone or with Ed25519; see [BUNDLE_FORMAT.md](./docs/BUNDLE_FORMAT.md#code-signing-optional). The loader verifies `.minisig2` files: `SignatureCheck::TrustedKey` with an SLH-DSA key (`U0...`) checks the SLH-DSA signatures and an Ed25519 key (`RW...`) the Ed25519 ones, and `SignatureCheck::EmbeddedKeyIntegrityOnly` checks every algorithm the manifest has a key for. New optional manifest field `slh_dsa_public_key` (`Manifest::slh_dsa_public_key`)
- **Rust**: `SigningKey::from_minisign` accepts SLH-DSA keys, and `BundleBuilder::with_signing_key` keeps one key per algorithm: call it with an Ed25519 key and an SLH-DSA key to sign with both. A second key of the same algorithm replaces the first, as before
- **Java/Kotlin**: Bundles signed with SLH-DSA load: `trustedPublicKey("U0...")` checks the bundle's `.minisig2` signatures, and an Ed25519 key (`RW...`) its `.minisig` signatures, as before. `embeddedKeyIntegrityOnly(true)` checks every algorithm the manifest has a key for. Verified with Bouncy Castle, already a dependency. New manifest field `BundleManifest.slhDsaPublicKey`
- **C#**: Bundles signed with SLH-DSA load: `WithTrustedPublicKey("U0...")` checks the bundle's `.minisig2` signatures, and an Ed25519 key (`RW...`) its `.minisig` signatures, as before. `WithEmbeddedKeyIntegrityOnly(true)` checks every algorithm the manifest has a key for. New manifest property `BundleManifest.SlhDsaPublicKey`. `RustBridge.Core` now depends on `BouncyCastle.Cryptography` 2.7.0, for SLH-DSA
- **Python**: Bundles signed with SLH-DSA load: `trusted_public_key="U0..."` checks the bundle's `.minisig2` signatures, and an Ed25519 key (`RW...`) its `.minisig` signatures, as before. `embedded_key_integrity_only=True` checks every algorithm the manifest has a key for. SLH-DSA-SHA2-128s verification is written in Python with `hashlib` (no new dependency) and checked against NIST's FIPS 205 test vectors. New manifest field `BundleManifest.slh_dsa_public_key`
- **Go**: Bundles signed with SLH-DSA load: `WithTrustedPublicKey("U0...")` checks the bundle's `.minisig2` signatures, and an Ed25519 key (`RW...`) its `.minisig` signatures, as before. `WithEmbeddedKeyIntegrityOnly()` checks every algorithm the manifest has a key for. SLH-DSA-SHA2-128s verification is written in Go with `crypto/sha256` (no new module dependency) and checked against NIST's FIPS 205 test vectors. New manifest field `BundleManifest.SlhDsaPublicKey`
- **Erlang**: Bundles signed with SLH-DSA load: `trusted_public_key => <<"U0...">>` checks the bundle's `.minisig2` signatures, and an Ed25519 key (`RW...`) its `.minisig` signatures, as before. `embedded_key_integrity_only => true` checks every algorithm the manifest has a key for. The port driver verifies them with the Rust loader
- **CLI**: `rustbridge keygen --algorithm slh-dsa|ed25519`. `--sign-key` can be given twice, with an Ed25519 key and an SLH-DSA key, to sign with both, in `pack`, `promote`, `bundle create`, `bundle combine` and `bundle slim`. `RUSTBRIDGE_SIGNING_KEY_PASSWORD` is used for every key; without it the CLI asks for each key's password. `bundle list` shows the keys the manifest names

### Changed
- **Rust**: The minimum supported Rust version rises from 1.93.1 to 1.95, for every crate and the Erlang port driver, because `parking_lot` 0.13 needs it. As [VERSIONING.md](./docs/VERSIONING.md) says, this is a minor release
- **Rust**: Update `parking_lot` 0.12 → 0.13, used inside `rustbridge-ffi` and `rustbridge-logging`
- **Rust**: Update `minisign` 0.10 → 0.11 (bundle signing, inside `rustbridge-bundle` and `rustbridge-cli`) and `minisign-verify` 0.3.0 → 0.3.2
- **Rust**: `SigningKey::from_minisign` refuses a public key that is not the secret key's own, with `BundleError::InvalidSigningKey`. Before, the bundle was written with the wrong key in its manifest and failed verification later
- **CLI**: `rustbridge keygen` makes an SLH-DSA key by default, as minisign does. Loaders before rustbridge 3.1 verify only Ed25519 signatures: to keep bundles loadable by them, also make an Ed25519 key with `--algorithm ed25519` and sign with both
- **CLI**: A signing key whose `.pub` file holds another key's public key is refused, with the reason. Before, any error loading a key was reported as "Invalid password or corrupted key file"
- **CLI**: Java and Kotlin projects made by `rustbridge new` include an SLF4J backend, `slf4j-simple`, so they no longer start with SLF4J's "No SLF4J providers were found" warning, and rustbridge's own warnings are printed. They also use Gradle 9.9.4, Gson 2.15.0, JUnit 6.1.3 and Kotlin 2.5.0
- **Rust**: The install instructions use `cargo install rustbridge-cli --locked`, so the CLI builds with the dependency versions it was tested with

### Fixed
- **Rust**: `cargo install rustbridge-cli` 3.0.0 fails to build with Cargo versions that do not use the lock file shipped in the crate (for example Rust 1.93.1): they pick `minisign` 0.10.1, a patch release that changed how keys are generated. 3.1.0 builds with the new API. With 3.0.0, `cargo install rustbridge-cli --locked` works
- **Java/Kotlin**: `FfmPluginLoader.loadByName` searches each directory in `java.library.path`. It treated the whole property as one directory, so it found nothing when the property held more than one
- **Docs**: [BUNDLE_FORMAT.md](./docs/BUNDLE_FORMAT.md) showed a `rustbridge bundle info` command and a `--json` option, which do not exist. The examples use `bundle list`

## 2026-12-11 — Rust 3.0.0

**Published:** Rust crates 3.0.0 (crates.io), rustbridge-cli 3.0.0, Java/Kotlin 2.0.0 (Maven Central),
C# 2.0.0 (NuGet), Python 2.0.0 (PyPI), Go rustbridge-go/v0.11.0. Erlang 2.0.0 (not published)

Rust 3.0.0; 2.0.0 of the Java/Kotlin, C# and Python packages and the Erlang
application; and the Go module, under a new path. The C ABI and the `.rbp`
bundle format are unchanged, so plugins and the applications that load them
can be upgraded separately, in any order. In short:

- **An API that can grow without a major version.** Public enums and structs that may gain variants or fields are `#[non_exhaustive]`, with constructors and setters. `rustbridge-ffi`, `rustbridge-runtime`, `rustbridge-logging` and `rustbridge-transport` are implementation details of `rustbridge` and expose less. Building on 2.0.0, which took other libraries' types out of the Rust API, the Java/Kotlin API no longer includes Jackson apart from its annotations. Adding a field or variant, or taking a dependency's new major version, should no longer force a major release
- **Signatures are checked against a key you trust.** Loading a bundle needs the publisher's public key, or verification turned off explicitly. All six loaders accept and reject the same signature files
- **Calls on many threads scale.** A call no longer writes memory that other threads' calls write too. On a 16-core AMD Threadripper, a Rust host makes 86M binary calls per second with 16 threads, against 4.1M before, and 11.7M JSON calls, against 0.6M; Java makes 38M binary calls, against 4.1M. On an Apple M1, Java (JDK 25) makes 22.9M binary calls per second with 8 threads, against 1.3-1.9M with 1.0.0. JSON calls on one thread are faster too, by about 200 ns per call from C# and Go. See [docs/BENCHMARK_RESULTS.md](./docs/BENCHMARK_RESULTS.md#changes-since-100) and [docs/CALL_SCALING.md](./docs/CALL_SCALING.md)
- **Closing a plugin is safe while it is in use.** The Java/Kotlin, C#, Python and Go packages wait for calls on other threads to return before they unload the library. A close from one of the plugin's own threads is refused and can be retried. Panics are caught in every FFI function, and undefined behaviour in binary transport and log callbacks is fixed

See [docs/UPGRADING.md](./docs/UPGRADING.md) for what to change in your plugins and applications.

### Breaking
- **Rust**: These enums are now `#[non_exhaustive]`, so a `match` on them needs a wildcard arm: `PluginError`, `LifecycleState`, `LogLevel`, `CodecError`, `ResponseStatus` and `rustbridge_bundle::Platform`
- **Rust**: These structs are now `#[non_exhaustive]`, so they cannot be built with a struct literal (including `..Default::default()`): `PluginConfig`, `PluginMetadata`, `RuntimeConfig`, `RequestEnvelope`, `ResponseEnvelope`, and the bundle manifest types `Manifest`, `PluginInfo`, `PlatformInfo`, `VariantInfo`, `BuildInfo`, `GitInfo`, `Sbom` and `SchemaInfo`. Use their constructors or `Default`, then set fields. For `PluginConfig`, replace `PluginConfig { log_level, ..Default::default() }` with `PluginConfig::default().with_log_level(log_level)`
- **Rust**: Loading a bundle takes a `SignatureCheck`, so you choose whether to verify its signatures. `load_bundle`, `load_bundle_with_config`, `load_bundle_variant_with_config` and `load_bundle_to_dir` on `NativePluginLoader` have it as a new last argument. They did not verify signatures before: pass `SignatureCheck::TrustedKey(key)` with the publisher's key, or `SignatureCheck::Skip` to keep that behaviour. `load_bundle_with_verification` is removed: use `load_bundle_with_config`
- **Rust**: The signature checks on `rustbridge_bundle::BundleLoader` (`extract_library_verified`, `verify_manifest_signature` and `verify_library_signature`) take a `SignatureCheck` instead of a `bool` and an optional key, and the two `_with_key` variants are removed. `extract_library_verified` also takes the variant to extract. For these and `load_bundle_with_verification`, replace `true, Some(key)` with `SignatureCheck::TrustedKey(key)` and `false, None` with `SignatureCheck::Skip`. `true, None` checked against the key inside the bundle, which does not show who made it: pass a trusted key, or use `SignatureCheck::EmbeddedKeyIntegrityOnly` to keep that behaviour
- **Rust**: Removed items that did nothing or had no use: the `impl_plugin!` macro (it generated no code), the `#[rustbridge_plugin]` and `#[rustbridge_handler]` attributes (they did not dispatch messages as documented; `rustbridge_plugin` only added a `new()` that calls `default()`), `RequestContext`, `ResponseBuilder`, `rustbridge_ffi::plugin_entry!` (use `rustbridge_entry!`), and `RbStringOwned` and `RbBytesOwned` (the functions to free them never existed)
- **Rust**: `RbResponse::as_ref` is replaced by `RbResponse::read`, which copies the struct out and so works for any alignment. `RbResponse::success` needs a `Copy` type
- **Rust**: `rustbridge-ffi`, `rustbridge-runtime`, `rustbridge-logging` and `rustbridge-transport` are now documented as implementation details of `rustbridge`, and expose less: their `prelude` modules, the types `rustbridge-ffi` re-exported from other crates (other than `LogCallback`), `AsyncRuntime::handle`, `ResponseEnvelope::success_raw`, `FfiLoggingLayer` and `ReloadHandle` (use `rustbridge_logging::set_log_level`) are gone. `rustbridge` no longer re-exports `PluginHandleManager`. Plugins that depend on `rustbridge` and use its `prelude` are not affected
- **Rust**: Signing bundles with `rustbridge-bundle` (`SigningKey` and `BundleBuilder::with_signing_key`) needs its new `sign` feature. Verifying signatures does not
- **Java/Kotlin**, **C#**, **Python**, **Go**, **Erlang**: Verifying a bundle's signatures needs a trusted public key, and loading fails without one. Previously the key inside the bundle was used, which does not show who made it. Pass the publisher's key, or turn verification off:
  - **Java/Kotlin**: `trustedPublicKey("RWS...")` (was `publicKey`) or `verifySignatures(false)`
  - **C#**: `WithTrustedPublicKey("RWS...")` (was `WithPublicKey`) or `WithSignatureVerification(false)`
  - **Python**: `BundleLoader(trusted_public_key="RWS...")` (was `public_key_override`) or `verify_signatures=False`
  - **Go**: `WithTrustedPublicKey("RWS...")` (was `WithPublicKeyOverride`) or `WithVerifySignatures(false)`
  - **Erlang**: `trusted_public_key => <<"RWS...">>` (was `public_key`) or `verify_signatures => false`

  To keep checking against the key inside the bundle, which detects corruption but not tampering, use the new `embeddedKeyIntegrityOnly` option (`WithEmbeddedKeyIntegrityOnly` in C# and Go, `embedded_key_integrity_only` in Python and Erlang)
- **Go**: `LoadBundle` now verifies signatures, and takes the trusted public key as its second argument. To load a bundle without verifying it, replace `LoadBundle(path, opts...)` with `NewBundleLoader(WithVerifySignatures(false)).Load(path, opts...)`
- **Erlang**: `start_link_bundle` now verifies signatures by default, and always takes an options map: use `start_link_bundle(Path, Config, Opts)` or `start_link_bundle(Name, Path, Config, Opts)`. To load a bundle without verifying it, pass `#{verify_signatures => false}`
- **Python**, **Go**: Reading a bundle's manifest, variants or schemas now verifies the manifest's signature, so it needs a trusted public key too. Previously only loading or extracting the plugin did. To read them without verifying, turn verification off as shown above
- **Java/Kotlin**, **C#**, **Python**, **Go**: Legacy minisign signatures (made without prehashing) are rejected, as the Rust loader already did. Bundles made with the rustbridge CLI are not affected
- **Java/Kotlin**: `rustbridge-kotlin` needs Kotlin 2.3 or later (was 2.2)
- **Java/Kotlin**: Apart from its annotations, Jackson is no longer part of the API, so later Jackson updates should not affect your code. `JsonMapper` is no longer public. If your code uses Jackson for more than annotations, add it as a dependency, in any version. rustbridge itself now uses Jackson 3; the JSON sent to plugins has not changed
- **Java/Kotlin**: Code that uses the Kotlin extensions must be recompiled. When JSON does not match the type, typed Kotlin calls now throw a `RuntimeException` with the Jackson exception as its cause, as the Java ones do
- **Python**: Python 3.11 or later is required. Python 3.10 is out of support
- **Go**: The module is now `github.com/jrobhoward/rustbridge/rustbridge-go`, so that `go get` works. Under the old name, `github.com/jrobhoward/rustbridge-go`, it could not be installed
- **Go**: Go 1.26 or later is required, by the current `golang.org/x/crypto`. Security scanners flag the version used before, although the affected parts were not used
- **Rust**: `rustbridge-logging`'s `LogCallbackManager::register_plugin` returns a `CallbackRegistration`, and `unregister_plugin` takes it back, so closing one plugin cannot clear another's log callback. `rustbridge-logging` is an implementation detail of `rustbridge`; plugins and hosts are not affected

### Changed
- **Rust**: JSON calls are faster, because a plugin's response is no longer parsed and rewritten on its way to the host. With a Rust host they take about half as long. Hosts now get the JSON exactly as the plugin wrote it: previously its keys were sorted and its whitespace removed
- **Rust**: Calls through `rustbridge-consumer` contend less when made on several threads: it asks for the plugin's state only after a call fails, not before every call, and plugins look up their handle and binary handlers without a lock or a shared reference count. On an Apple M1, binary calls from a Rust host with 8 threads went from 2.5M to 56M calls per second, and concurrent JSON calls from Go took 280 ns instead of 795 ns. On a 16-core AMD Threadripper they went from 4.1M to 86M calls per second with 16 threads. JSON calls no longer collapse with many threads: `max_concurrent_ops` is enforced without Tokio's semaphore, which took a mutex on every call. They also no longer go through Tokio's `block_on`, which took a mutex on every call: a plugin runs each JSON call on the calling thread, inside its runtime's context. On the Threadripper, JSON calls with 16 threads went from 0.6M to 11.7M per second. Under Windows on the same machine, binary calls with 16 threads went from 4.2M to 51M per second, and JSON calls from 0.65M to 10.2M
- **Java/Kotlin**: Calls on several threads no longer contend: each call acquired the plugin's shared arena to keep its library loaded, and every thread wrote the same memory to do it. Calls now count themselves per thread instead. On a 16-core AMD Threadripper, binary calls with 16 threads went from 4.1M to 38M per second, and JSON calls from 3.3M to 5.0M. On an Apple M1, with the plugin's changes above, binary calls with 8 threads went from 1.5M to 14M per second, and JSON calls from 1.2M to 3.9M. Under Windows on the Threadripper, JDK 25, binary calls with 16 threads went from 3.8M to 24M per second, and JSON calls from 2.1M to 4.5M. `close()` now waits for calls in progress on other threads to return before it unloads the library (for up to 5 seconds; after that it leaves the library loaded and logs a warning). Previously, closing a plugin while another thread was calling it failed with an `IllegalStateException`
- **Rust**: `rustbridge-bundle` verifies signatures with the `minisign-verify` crate, so `rustbridge-consumer` no longer pulls in `minisign`, `scrypt` and `rpassword`
- **Java/Kotlin**: Signatures are verified with the JDK's Ed25519 instead of `net.i2p.crypto:eddsa`, which is unmaintained and accepts altered copies of a valid signature (signature malleability)
- **Java/Kotlin**: Updated dependencies, including Jackson and Bouncy Castle, which fix published security advisories
- **C#**: The packages now include builds for .NET 10 as well as .NET 8, and use newer versions of NSec
- **Rust**: The rustbridge crates depend on each other with exact versions, so Cargo always updates them together
- **Rust**: `rustbridge new --csharp` creates a .NET 10 project, because .NET 8 is out of support. The C# packages still work with .NET 8
- **Rust**: `plugin_shutdown` waits for calls in progress on other threads, including calls on other instances of the same library, for up to `shutdown_timeout_ms`, and then frees the plugin (joining its runtime's threads and running its `Drop`) before it returns. Previously whichever of those calls ended last freed it after `plugin_shutdown` had returned, perhaps on a thread calling another instance. A call on the thread that shuts the plugin down is not waited for. See [`plugin_shutdown`](./docs/FFI.md#plugin_shutdown) for everything it waits for
- **Rust**: With `max_concurrent_ops`, a call can be refused just under the limit while a permit moves between threads, so slightly fewer calls than the limit may run at once. Calls are refused, not queued, as before
- **Rust**: `rustbridge-consumer` gives at most 256 loaded plugins a log callback at once. A plugin loaded beyond that works, but its log messages are dropped and a warning is logged
- **Rust**: Dependencies: `dashmap` and `once_cell` are no longer used, `sha2` is updated to 0.11, and `rustbridge-ffi` no longer depends on Tokio directly
- **Rust**: The lock files have `serde_json` 1.0.157, for RUSTSEC-2026-0649, -0650 and -0659, and `serde` 1.0.230, as 1.0.229 was yanked. `cargo install --locked rustbridge-cli` builds with the published lock file

### Added
- **Rust**: `rustbridge keygen` and the commands that sign bundles take the key's password from the `RUSTBRIDGE_SIGNING_KEY_PASSWORD` environment variable if it is set, so keys can be made and bundles signed in CI. Otherwise they prompt for it as before, and stop with an error if there is no terminal to prompt on. On Windows they used to wait for ever
- **Rust**, **Python**: Bundles can contain plugins for FreeBSD on x86_64 (`freebsd-x86_64`), and Rust and Python applications can load them there. CI does not test this platform
- **Rust**: The opt-in `probes` feature of `rustbridge` adds probes where calls enter and leave a plugin, so `bpftrace`, `dtrace` or ETW can show them in a running application. See the [tutorial](./docs/tutorials/09-tracing/README.md)
- **Rust**: `PluginConfig` setters (`with_data`, `with_init_params`, `with_worker_threads`, `with_log_level`, `with_max_concurrent_ops`, `with_shutdown_timeout_ms`), `VariantInfo::new`, `GitInfo::new`, `SchemaInfo::new`, and `Default` for `PlatformInfo` and `Sbom`
- **Rust**: `Debug` for `PluginContext`, `NativePlugin` and other public types that were missing it

### Fixed
- **Java/Kotlin**: A log callback that throws an `Error`, such as a failed `AssertionError` or a `StackOverflowError`, no longer ends the JVM. The call still succeeds and later messages still arrive
- **Python**: A `shutdown()` refused on a plugin's own thread keeps the log callback alive, so later log messages no longer crash the process. A plugin left open at interpreter exit is closed by an `atexit` hook, instead of aborting the process
- **C#**: `NativePluginLoader.Load` throws `PluginException` when the config cannot be serialised, as its documentation says, instead of `NotSupportedException`. The original exception is the inner exception. Code that caught `NotSupportedException` from `Load` must catch `PluginException` instead
- **Java/Kotlin**, **C#**: A binary call whose request struct reports more bytes than it has (`byteSize()` in Java, `ByteSize` in C#), or a negative size, throws `IllegalArgumentException` (Java) or `ArgumentException` (C#) without calling the plugin. Previously the plugin read past the end of the struct
- **Python**: A library without the plugin symbols raises `PluginException`, as documented, instead of `AttributeError`
- **Java/Kotlin**, **Python**, **Go**: A config that cannot be serialised no longer leaks the plugin object, because it is serialised before the plugin is created. Java/Kotlin also unloads the library and frees the log callback stub when loading fails with an `Error`, Python unloads the library when `plugin_init` fails, and Go installs a new log handler only once `plugin_init` has succeeded
- **Java/Kotlin**: `close()` on an interrupted thread waits up to 5 seconds for calls in progress, as on any other thread, and then restores the interrupt status. Previously it gave up at once, left the library loaded, and said it had waited 5 seconds
- **Go**: The plugin handle is kept as an integer, not a pointer. Go's runtime can stop the process ("invalid pointer found on stack") when a small integer is held in a pointer
- **Erlang**: `call_raw` returns the response bytes decoded, not base64-encoded. Requests may be iodata, as `json:encode/1` returns. A command the port driver cannot parse is answered with its own request id, so the caller no longer waits for its whole timeout
- **Go**: A binary call rejects a negative size or a nil request with a positive size, and a response of 2 GiB or more returns an error, instead of wrapping the length
- **Java/Kotlin**, **C#**, **Go**: Calls polling a plugin's state, or calling `close` from several threads, while a plugin closes no longer keep the close from completing
- **Rust**: Several plugins loaded from one library file share one log callback. Closing one of them no longer removes the callback that another still uses, so the one that stays keeps logging. Previously closing any of them silenced the others until they registered again
- **Rust**: A call made from a log callback that runs on one of a plugin's own threads now succeeds and leaves the plugin Active. Previously the plugin was marked Failed, and if the callback also called the plugin for an ERROR message, the process could abort
- **Java/Kotlin**, **C#**, **Python**, **Go**, **Rust**: A close refused because it was called on one of the plugin's own threads can now be tried again: closing the plugin again from another thread stops it and unloads its library. Previously the first close was final, so the plugin kept running and its library stayed loaded until the process exited, and Python's `shutdown()` returned `True` the second time. Python also tries again at interpreter exit
- **Rust**: When a call panics, `rustbridge-consumer` returns `ConsumerError::CallFailed` with error code 11 and the panic message. Previously it returned `NotActive(Failed)`, because the panic leaves the plugin Failed, and the error was lost. Later calls on that plugin still return `NotActive(Failed)`. The Erlang package, which uses `rustbridge-consumer`, now reports such a call as error 11 instead of 1
- **Python**, **Go**, **Rust**: Asking for a plugin's state while another thread closes it returns Stopping or Stopped. Previously Python raised `PluginException`, Go returned the unknown state 255, and the Rust consumer returned `Failed`
- **Rust**: A panic in a handler no longer leaves its calling thread's call depth raised. Later calls on that thread that had to wait were polled once more than needed
- **Rust**: `plugin_shutdown` called on one of a plugin's own threads, for example from a host's log callback on a worker, returns false and leaves the plugin running. Previously it failed partway, and the host then unloaded the library under that thread, which could crash the process. `rustbridge-consumer` keeps the library loaded when the plugin does not stop
- **Java/Kotlin**, **C#**, **Go**: When the plugin does not stop, closing it leaves its library loaded (Go's `Close` returns an error; Java/Kotlin and C# log a warning), as Python already did. See "Closing a Plugin from Its Own Callbacks" in docs/PLUGIN_LIFECYCLE.md
- **Go**: `Close` called from a log handler no longer deadlocks, and neither does `State` called from a log handler while `Close` is waiting. Calls no longer hold a lock while they run: `Close` waits for calls in progress to return before it unloads the library, for up to 5 seconds, and after that leaves the library loaded and logs a warning
- **C#**: `Dispose` waits for calls in progress on other threads to return before it unloads the library and frees the log callback (for up to 5 seconds; after that it leaves the library loaded and writes a warning). Previously a call on another thread could run code from a library that had been unloaded. Calling `Dispose` from several threads at once also no longer frees the log callback's handle more than once
- **Rust**: `rustbridge bundle create` accepts Windows paths with a drive letter, such as `--lib windows-x86_64:C:\build\plugin.dll`. The drive letter was read as a variant name. `--schema`, `--sbom`, `--generate-header` and `--generate-schema` had the same problem
- **Python**: On Windows, closing a plugin unloads its library once calls on other threads have returned, so the temporary copy is deleted when the program exits. Previously it stayed in the temporary directory. Counting those calls adds about 1 μs to each call on Windows
- **Python**: Requests, responses and configuration are copied in one step instead of byte by byte. A binary call with an 84 KB request took 13 ms longer
- **Rust**: Java and Kotlin projects from `rustbridge new` print text such as `µs` correctly through `gradlew run` on Windows
- **Rust**: `rustbridge pack` and `bundle create` record the build machine's target triple as `host` in the build info
- **Rust**, **Erlang**: A bundle that also has a platform unknown to this version can be opened. Previously the whole bundle was rejected
- **Rust**: A plugin's state can no longer be overwritten when two threads change it at the same time, for example when a call panics during shutdown
- **Rust**: `rustbridge promote`, `bundle slim` and `bundle combine` keep the schemas, license and notices in the manifest, so that applications can find them. `bundle combine` also keeps the SBOM files
- **Rust**: `rustbridge bundle combine` fails if the bundles have different schemas, as documented. Use `--schema-mismatch warn` to combine them anyway
- **Rust**: Java and Kotlin projects from `rustbridge new` use the Java that runs Gradle, if it is 21 or later. Previously they needed Java 21 itself, and failed to build with only a newer one
- **Rust**, **Erlang**: Loading a rebuilt bundle no longer overwrites a library that another program is using, which could crash either program. On macOS, the second program was killed
- **Java/Kotlin**, **C#**, **Python**: The temporary copy of a plugin's library is deleted when the program exits. On Windows, it stays if the library is still loaded
- **Rust**: Generated JSON schemas are valid for `usize` fields and types from other files, and `#[serde(default)]` fields are not required
- **Java/Kotlin**, **C#**, **Python**: Extracting a schema creates the output directory if it does not exist
- **Rust**: `rustbridge keygen` creates secret keys that only you can read. Keys made before may be readable by other users: run `chmod 600 ~/.rustbridge/signing.key`
- **Rust**, **Java/Kotlin**, **C#**, **Python**: When a call fails, the error has the plugin's message. Previously the message was the plugin's whole JSON response
- **Go**: When a plugin panics, the error has the panic message and its code. Previously it was a JSON parse error
- **Rust**: Error messages from binary calls no longer end with a NUL character
- **Rust**: `rustbridge bundle list` shows platforms and variants in alphabetical order
- **Rust**: Shutting down a plugin now waits up to 5 seconds for calls to its log callback that are still running, including when a plugin loaded later from the same library has already replaced that callback. Previously a plugin could call the host's log callback after the host had freed it, if another thread was logging during shutdown
- **Python**: Log callbacks no longer read past the end of the message in the plugin's memory. Messages containing a NUL character are no longer cut off
- **Java/Kotlin**, **C#**, **Python**, **Go**: The trusted comment of a signature is now verified. Previously it could be changed without the signature becoming invalid
- **All**: Every loader now accepts and rejects the same signature files. Malformed ones, such as those with extra lines or control characters in comments, are rejected
- **Rust**: Plugins loaded with `rustbridge-consumer` from different library files, or from bundles, each keep their own log callback. Previously the callback of the last plugin loaded received the messages of all of them, including plugins loaded without one. A callback that panics no longer aborts the process
- **Rust**: `PluginFactory::create_configured` now receives the configuration data set by the host. Previously no host loader passed it on, so plugins using `rustbridge_entry!(MyPlugin::create)` were always built with `Default`. Plugins need to be rebuilt with this release; hosts do not. A constructor error now makes `plugin_init` fail and is sent to the host's log callback
- **Rust**: The `log_level` setting now applies to every plugin instance. Previously only the first one in a process could turn on more verbose logging
- **Rust**: The `shutdown_timeout_ms` setting is now respected. Previously the timeout was always 5 seconds
- **Rust**: A panic in a plugin's constructor (`PluginFactory::create_configured` or `Default::default`) no longer aborts the host process. The `plugin_create` and `plugin_create_with_config` functions generated by `rustbridge_entry!` now catch it and return null
- **Rust**: `plugin_free_buffer`, `plugin_set_log_level`, `plugin_get_state`, `plugin_get_rejected_count` and `rb_response_free` now catch panics like the other FFI functions. Previously a plugin whose `Drop` panicked could abort the host if it was shut down while another thread was in one of the calls that take a handle
- **Rust**: A panic caught in `plugin_init` or `plugin_shutdown` no longer leaks its error message
- **Rust**: Shutting down one plugin instance no longer removes the binary message handlers of the other instances in the process, which made their binary calls fail with error 6. Handlers are now cleared when the last instance is gone, including after a failed start or a panic in `on_stop`
- **Rust**: The host's log callback is now removed when `plugin_init` fails or a plugin panics in `on_stop`. Previously it stayed installed, so later logging could call a function the host had already freed. `plugin_init` also no longer leaks the plugin when the config is invalid
- **Rust**: Binary transport responses are now freed with the same layout they were allocated with. Previously `rb_response_free` used a different alignment, which is undefined behaviour and can corrupt the heap with some allocators
- **Rust**: A binary response too large for the 32-bit size fields of `RbResponse` is now returned as an error (code 11) instead of with truncated sizes
- **Rust**: `RbString::as_str` and `RbString::to_string` return `None` for invalid UTF-8 instead of causing undefined behaviour
- **Rust**: `plugin_init` reports an invalid config through the host's log callback instead of writing to the host's stderr
- **Docs**: The binary transport examples read request and response structs with `ptr::read_unaligned`. They cast a byte pointer to a struct reference, which is undefined behaviour if the bytes are not aligned: plugins that copied this code should make the same change
- **Rust**: `SigningKey::from_minisign` loads a key without a password when `password` is `None`, as documented. It rejected those keys, and prompted on the terminal for encrypted ones
- **Docs**: The examples of loading bundles used a static `BundleLoader.load` method that does not exist
- **Docs**: The guide in `docs/creating-plugins` depends on the `rustbridge` crate. It listed only the sub-crates, and did not compile
- **Docs**: `RbLogCallback` in `include/rustbridge_types.h` was missing its `target` parameter: C hosts that use it need to add the parameter to their callback. The binary transport error codes in `docs/TRANSPORT.md` were wrong
- **Docs**: The `RbResponse` struct in `docs/FFI.md` and `docs/TRANSPORT.md` had the wrong field order and types

## 2026-12-01 — Rust 2.0.0

**Published:** Rust crates 2.0.0 (crates.io), rustbridge-cli 2.0.0

A major version for the Rust crates only, so the `zip` advisories below could
be fixed: they are fixed only in `zip` 9, and `rustbridge-bundle` 1.x exposed
`zip`'s error type in its public API. The same release takes the other
incidental pre-1.0 types out of the public API (`libloading`'s error in
`ConsumerError`, `minisign`'s secret key in `BundleBuilder`, a
`tracing-subscriber` handle in `ReloadHandle`), so new majors of those
dependencies are no longer breaking here. Plugins built with Rust 1.x
and 2.0.0 are interchangeable: the C ABI and the `.rbp` bundle format are
unchanged, and no other ecosystem needs a release (the Erlang port driver
gains only a wildcard `match` arm and a refreshed lock file).

### Breaking
- **Rust**: The minimum supported Rust version rises from 1.90 to 1.93.1, for every crate and the Erlang port driver (`serial_test` 4, below, needs it; Cargo refuses an older toolchain with a message naming 1.93.1). Rust plugins and consumers built with 2.0.0 need Rust 1.93.1 or later
- **Rust**: `rustbridge_bundle::BundleError` is now `#[non_exhaustive]`; a `match` on it needs a wildcard arm
- **Rust**: `BundleError::Zip` now holds an opaque `rustbridge_bundle::ArchiveError` instead of `zip::result::ZipError`, and `BundleError` no longer implements `From<zip::result::ZipError>`. The message is unchanged (`Archive error: …`); the `zip` error is still reachable through `std::error::Error::source`. Upgrading `zip` is no longer a breaking change for `rustbridge-bundle`
- **Rust**: `rustbridge_consumer::ConsumerError` is now `#[non_exhaustive]`; a `match` on it needs a wildcard arm
- **Rust**: `ConsumerError::LibraryLoad` now holds an opaque `rustbridge_consumer::LibraryLoadError` instead of `libloading::Error`, and `ConsumerError` no longer implements `From<libloading::Error>`. The message is unchanged (`failed to load library: …`), a missing required symbol still reports as `LibraryLoad`, and the `libloading` error is reachable through `std::error::Error::source`. Upgrading `libloading` is no longer a breaking change for `rustbridge-consumer`
- **Rust**: `BundleBuilder::with_signing_key` takes a `rustbridge_bundle::SigningKey` instead of a public-key string and a `minisign::SecretKey`. Build one with `SigningKey::from_minisign(secret_key_file_contents, password, public_key_base64)`, which decrypts the key and reports a bad file or password as the new `BundleError::InvalidSigningKey`. `SigningKey`'s `Debug` output shows the public key only. Upgrading `minisign` is no longer a breaking change for `rustbridge-bundle`
- **Rust**: `rustbridge_logging::ReloadHandle::set_handle` is crate-private. It took a `tracing_subscriber` reload handle and was only ever called by `init_logging`; `ReloadHandle::global()` and `reload_level` are unchanged
- **Rust**: All crates move to 2.0.0 in lock-step (see [docs/VERSIONING.md](./docs/VERSIONING.md)). Code that does not match on `BundleError`/`ConsumerError` or convert `zip`/`libloading` errors into them needs only the version requirement changed; code that calls `with_signing_key` changes as above

### Security
- **Rust**: Update `zip` 8.2 → 9.9 for RUSTSEC-2026-0367, -0368, -0369, -0429, -0545, -0546, -0547 and -0548. Most concern `ZipArchive::extract` and `ZipStreamReader`, which `rustbridge-bundle` does not call (it reads entries by name and writes with `ZipWriter`), and the AES issue needs password-based reads, which it does not do; but every downstream `cargo deny`/`cargo audit` flagged `rustbridge-bundle`
- **Rust**: `zstd` 0.13.3 → 0.14 (via `zip` 9) for RUSTSEC-2026-0391, -0398, -0403 and -0410
- **Rust**: Update `tokio` 1.50.0 → 1.54.1 for RUSTSEC-2026-0386 (`AsyncFd` constructors violate I/O safety; rustbridge does not use `AsyncFd`)
- **Rust**: Update `anyhow` 1.0.102 → 1.0.104 for unsoundness in `Error::downcast_mut()` (RUSTSEC advisory; `rustbridge-cli` does not call `downcast_mut`, so there was no practical exposure)
- **Rust**: Update `crossbeam-epoch` 0.9.18 → 0.9.20 for invalid pointer dereference in the `fmt::Pointer` impl for `Atomic`/`Shared` (RUSTSEC-2026-0204; reached only via `criterion`, a dev-dependency)

### Fixed
- **Rust**: Fix flaky concurrency-limit tests in `rustbridge-ffi`, which slept 10 ms and assumed the other threads' calls had taken their permits by then; a test plugin now holds those calls at a barrier inside the handler
- **Rust**: Fix flaky `ffi_log_callback` tests in `rustbridge-consumer` caused by shared global state race condition
- **Build**: Remove committed `.cargo/config.toml` pinning the `aarch64-unknown-linux-gnu` linker to `aarch64-linux-gnu-gcc`. Cargo applies a `[target.<triple>]` block whenever that triple is built — including natively on ARM64 Linux, where the cross wrapper is absent — so the config broke native ARM64 builds (Graviton, ARM CI runners, ARM64 containers)
- **Build**: `scripts/build-linux-bundle.sh` no longer writes the cross-linker into the repository's `.cargo/config.toml`; it sets `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER` on the ARM64 build only
- **Docs**: Cross-compilation tutorial taught the same pattern to plugin authors; it now scopes the linker to the cross build and explains why a committed config breaks native ARM64 consumers

### Changed
- **Rust**: Update `minisign` 0.9 → 0.10 (`rustbridge-bundle`, `rustbridge-cli`). Signatures keep the same format (prehashed Ed25519, 74 bytes; the format tests are unchanged and pass), so the Java, C#, Python, Go and Erlang loaders verify them as before
- **Rust**: Update `base64` 0.22 → 0.23 (a `rustbridge-bundle` dev-dependency) and `serial_test` 3 → 4 (a `rustbridge-consumer` dev-dependency, which needs Rust 1.93.1)
- **Rust**: Update `syn` 2 → 3 and `darling` 0.23 → 0.24 (`rustbridge-macros`, `rustbridge-cli`). Neither type reaches the public API: `rustbridge-macros` is a proc-macro crate and `rustbridge-cli` a binary. The macros generate the same code
- **Docs**: Fix rustdoc invalid-HTML warnings (`Vec<u8>`, `Option<T>` in doc comments, which docs.rs would have rendered as tags); `rustbridge-cli`'s `--help` text keeps its literal `<name>` placeholders and URLs
- **Rust**: `rustbridge new` scaffolds Rust plugins with `rustbridge = "2.0"`; docs and tutorials reference the 2.0 crates
- **Rust**: `BundleLoader::list_files` leaves out an entry whose name cannot be decoded (`zip` 9 decodes names lazily); such an entry could not be opened by name either
- **Build**: Refresh `Cargo.lock` to the newest versions compatible with Rust 1.93.1, and the Erlang port driver's lock file with it (this also replaces the yanked `pin-project-lite` 0.2.18)
- **Build**: Mark the `hello-plugin` and `variant-log-plugin` examples `publish = false`; they were never meant for crates.io
- **Build**: Remove unused dependencies reported by Cargo 1.100 (`dirs` and `rustbridge-core` from `rustbridge-cli`, `uuid` from `hello-plugin`, `filetime` from `rustbridge-cli`'s dev-dependencies, and the unused `uuid` and `rustbridge-consumer` workspace entries)
- **Build**: `rustbridge-transport` benchmarks use `std::hint::black_box` instead of the deprecated `criterion::black_box`, so `cargo clippy --all-targets` is clean; `rustbridge-cli` tests set file times with `std::fs::File::set_times` instead of the deprecated `filetime::set_file_mtime`
- **Erlang**: The port driver maps any `ConsumerError` variant added later to error code 11 (internal) until it is given its own code
- **CI**: Add `linux-aarch64` (`ubuntu-24.04-arm`) and `windows-aarch64` (`windows-11-arm`) to the Rust test matrix. Architecture coverage matters for an FFI project — `c_char` is signed on x86_64 and unsigned on aarch64. Note `darwin-x86_64` remains uncovered — `macos-latest` is Apple silicon, and no Intel macOS runner is currently in the matrix
- **CI**: Add weekly (Mondays 06:00 UTC) and manual `workflow_dispatch` triggers. An advisory can be published against an unchanged dependency, and the five external toolchains drift between releases, so the tree can go red with no commit
- **Build**: Harden `deny.toml` — pin the six supported target triples to match the `Platform` enum, enable `unmaintained` advisories for workspace dependencies (previously disabled entirely), raise the licence-detection confidence threshold to 0.93, and deny wildcard version requirements. The one non-permissive allowance, `MPL-2.0` (via `option-ext`), now records why it is acceptable

## 2026-03-08

**Published:** C# NuGet 1.0.2, Python PyPI 1.0.1

### Fixed
- **C#**: Add `CallRawBytes` for variable-length binary transport (NuGet 1.0.2)
- **Python**: Add `call_raw_bytes` for variable-length binary transport (PyPI 1.0.1)
- **Docs**: Fix error code table in Java consumer tutorial (code 7, not 3)
- **Docs**: Fix schemars version in production bundles tutorial (1.x, not 0.8)
- **Docs**: Fix Kotlin version in binary transport tutorial (2.3.0, not 2.0.0)
- **Docs**: Fix Rust consumer bundle paths in backpressure and binary transport tutorials
- **Docs**: Fix NuGet version references in C# tutorial and language guide (1.0.2)

## 2026-03-07 — Rust 1.0.1

**Published:** Rust crates 1.0.1 (crates.io), rustbridge-cli 1.0.1

### Fixed
- **CLI**: Rust plugin template referenced `rustbridge = "0.8"` instead of `"1.0"` — scaffolded plugins pulled stale v0.8.1
- **CLI**: C# consumer template used `ProjectReference` instead of NuGet `PackageReference`
- **CLI**: Python consumer template had empty `requirements.txt` (comments only)
- **C#**: NuGet packages contained stale assembly with version 0.8.0.0 (MSBuild incremental build cached old DLL)

### Changed
- **Docs**: Update all documentation for published package registries (crates.io, Maven Central, PyPI, NuGet)
- **Docs**: Add `docs/DEVELOPMENT.md` build-from-source guide for contributors
- **Docs**: Rewrite `docs/INSTALL.md` to reference published packages as primary installation path

## 2026-03-07 — 1.0.0 (all ecosystems)

**Published:** All ecosystems at 1.0.0 — Rust (crates.io), Java/Kotlin (Maven Central), C# (NuGet), Python (PyPI), Erlang (hex.pm)

### Changed
- **Java/Kotlin**: Rename Maven groupId and Java packages from `com.rustbridge` to `io.github.jrobhoward.rustbridge`
- **Java/Kotlin**: Published to Maven Central — consumers now use `mavenCentral()` instead of `mavenLocal()`
- **All**: First stable release — version 1.0.0 across all ecosystems (Rust, Java, C#, Python, Erlang)
- **Docs**: Update all tutorials and guides to reference Maven Central and version 1.0.0
- **Dependencies**: Upgrade workspace dependencies (zip 8.2, tokio 1.50, libloading 0.9, minisign 0.9, others)

## [0.10.0] - 2026-02-14

### Added
- **Bundle**: v1.1 format with variant-level `build_info`, `sbom`, `schema_checksum`, and `schemas` for per-platform build provenance in combined bundles
- **Bundle**: `combine` CLI now propagates source bundle build metadata to each variant; `slim` preserves variant-level metadata
- **Bundle**: `list --build --variants` displays variant-level build info
- **Bundle**: Resolution methods (`get_effective_build_info`, etc.) in Java, C#, and Python loaders
- **Erlang**: Erlang/OTP consumer via Port-based architecture (`rustbridge-erlang/` OTP application + `rustbridge-port-driver` Rust binary)
- **Erlang**: JSON and binary transport, log forwarding to OTP `logger`, bundle loading with signature verification
- **Erlang**: EUnit and Common Test suites with full integration tests against hello-plugin
- **Erlang**: Rejected request count API (`get_rejected_count/1`) for concurrency limit monitoring
- **Erlang**: Benchmark suite (`rustbridge_bench_SUITE`) measuring JSON, binary, and concurrent call latency
- **Go**: Go consumer via CGo + dlopen for direct in-process FFI (`rustbridge-go/` Go module)
- **Go**: JSON transport via `Call()` and `CallTyped()`, binary transport via `CallRaw()`
- **Go**: Log callback integration with `log/slog` adapter (`SlogLogHandler`)
- **Go**: Functional options config pattern (`WithLogLevel`, `WithWorkerThreads`, etc.)
- **Go**: Bundle loading (`.rbp`) with SHA256 checksum verification and minisign signature verification
- **Go**: Integration tests and benchmarks against hello-plugin
- **Docs**: Erlang testing conventions (`docs/TESTING_ERLANG.md`)
- **Docs**: Go testing conventions (`docs/TESTING_GO.md`)
- **Docs**: Erlang and Go benchmark results added to `docs/BENCHMARK_RESULTS.md`
- **Docs**: Feature support matrix added to `docs/ARCHITECTURE.md` covering all 6 host languages
- **Tests**: Rust consumer integration tests for binary transport (`call_raw`), rejected request count stress, `load_by_name`, and bundle verification
- **Tests**: Go rejected request count stress test (`WithMaxConcurrentOps(1)`)
- **Tests**: Erlang bundle loading integration test (`load_bundle___hello_plugin___is_active`)

### Fixed
- **Go**: Error code constant names now match Rust `PluginError::error_code()` mapping (previously misnamed)
- **Go**: `BundleLoader.Load()` no longer leaks temp directory on success
- **Go**: TOCTOU race in `Call()`/`CallRaw()` — read lock now held across FFI calls
- **Go**: `HasBinaryTransport()` now holds mutex; `IsPluginError()` uses `errors.As` for wrapped errors
- **Go**: Added missing v1.1 manifest fields (`BuildInfo`, `Sbom`, `Schemas`, etc.) and `GetEffective*` methods
- **Erlang**: `decode_message/1` no longer crashes on malformed JSON — returns `{error, ...}` tuple
- **Erlang**: `get_state/1` uses `binary_to_atom/2` instead of `binary_to_existing_atom/2` to avoid `badarg`
- **Erlang**: `terminate/2` sends best-effort shutdown command before closing port
- **Erlang**: Added `handle_call` catch-all to prevent gen_server crash on unknown requests
- **Rust CLI**: `bundle combine`/`slim` now propagate errors from variant metadata setters instead of silently discarding with `.ok()`
- **Rust CLI**: Replace all production `unwrap()` calls in bundle operations with proper error handling
- **Java/C#/Python**: Added missing `BuildInfo.custom` field and `getEffectiveSchemaChecksum` method
- **Java/C#/Python**: Fixed stale `(v2.0+)` comments to `(v1.0+)`
- **Docs**: Updated Go error code tables in `ERROR_HANDLING.md` and `GO.md` to match corrected constants
- **Docs**: Added Go/Erlang sections to error handling ToC, `get_rejected_count` to Erlang monitoring docs
- **Docs**: Updated `BUNDLE_FORMAT.md` to reflect v1.1 support; added Go/Erlang pointer to `GETTING_STARTED.md`

### Changed
- **Pre-commit**: Added Erlang and Go change detection and test steps to `pre-commit.sh`

## [0.9.1] - 2026-02-06

### Added
- **Docs**: Added v0.9 release notes (`docs/RELEASE_NOTES_0.9.md`) for This Week in Rust announcement

### Fixed
- **Rust Consumer**: `NativePlugin::state()` now returns `Stopped` after shutdown instead of `Failed` (handle was removed from FFI manager, causing state query to return unknown)

### Changed
- **CI**: Added .NET 8.0, Python 3.12, and consumer integration tests to the `validate` job
- **CI**: Added clippy and consumer integration tests to the cross-platform `test-matrix` job
- **Pre-commit**: Added Python test section and consumer integration tests to `pre-commit.sh` and `pre-commit.bat`

## [0.9.0] - 2026-02-06

### Changed
- **CLI**: `rustbridge new` now prints `rustbridge pack` as the bundling step instead of `rustbridge bundle create`
- **Docs**: Tutorials and guides updated to recommend `rustbridge pack` for standard single-platform builds
- **Docs**: Added CLI reference (`docs/CLI.md`) covering all commands: `new`, `pack`, `promote`, `bundle`, `keygen`, `generate-header`
- **Docs**: Added C# and Python sections to `docs/ERROR_HANDLING.md` (PluginException, error codes, testing patterns)
- **Docs**: Added pack/promote workflow guide and command decision table to `docs/packaging/README.md`
- **Docs**: Added 1.0 release notes (`docs/RELEASE_NOTES_1.0.md`) with feature overview

### Added
- **CLI**: `rustbridge pack` now warns when libraries appear older than source files, helping catch forgotten rebuilds
- **CLI**: Colored warnings (yellow/bold) for all CLI commands via `yansi` — signing key missing, staleness, schema mismatch
- **CLI**: `rustbridge pack` command to auto-detect plugin project and create bundles from `Cargo.toml` metadata
- **CLI**: `rustbridge promote` command to slim a dev bundle to a signed release bundle
- **Rust Consumer**: `load_bundle_variant_with_config()` for loading specific variants (debug/release) from bundles
- **Python**: `BundleLoader.load_variant_with_config()` for loading specific variants from bundles
- **Example Plugin**: `variant-log-plugin` example that identifies its build variant for testing
- **Integration Tests**: Bundle variant loading tests (serial, parallel, unload/reload, log callback verification)
- **Build Script**: `scripts/build-variant-test-bundles.sh` for building 4 variant configurations into 2 bundles

### Fixed
- **CLI**: `rustbridge new` now prints correct bundle copy path (`target/bundle/`) in consumer next-steps output
- **Docs**: Fixed bundle copy paths in Getting Started guide, Kotlin consumer tutorial (Ch2), and Java consumer tutorial (Ch4)
- **Docs**: Fixed unused `PluginConfig` import in Getting Started Rust consumer example
- **Docs**: Replaced non-existent docs.rs link for `rustbridge-consumer` with local Rust language guide link
- **Docs**: Removed references to non-existent example implementations in tutorials README
- **Rust Consumer**: Fixed SIGBUS crash when multiple threads load plugins from bundles concurrently (extraction paths now unique per load)

### Added
- **Rust Consumer**: New `rustbridge-consumer` crate for loading plugins from Rust applications
  - Dynamic loading of shared libraries (.so, .dylib, .dll) and .rbp bundles
  - JSON transport via `call()` and `call_typed()` methods
  - Binary transport via `call_raw()` for high-performance paths
  - Full lifecycle management (Installed, Starting, Active, Stopping, Stopped, Failed)
  - Log callback integration for routing plugin logs to host
  - Bundle signature verification via minisign Ed25519
  - Automatic plugin cleanup on drop
- **Tutorial**: Rust consumer sections for Chapters 7 (Backpressure Queues) and 8 (Binary Transport)
- **Bundle Loader**: Added `verify_manifest_signature()` and `extract_library_verified()` methods to `BundleLoader`

## [0.8.1] - 2026-02-04

### Security
- Updated `bytes` crate to 1.11.1 to fix integer overflow vulnerability (RUSTSEC-2026-0007)

### Removed
- Removed unimplemented async FFI stubs (`plugin_call_async`, `plugin_cancel_async`) from C API

### Changed
- Documentation: Fixed Jackson dependency version inconsistencies (standardized to 2.18.2)
- Documentation: Added ERROR_HANDLING.md cross-references to language guides
- Documentation: Fixed formatting issues in KOTLIN.md

## [0.8.0] - 2026-02-01

### Removed
- **BREAKING: Removed JNI transport layer** - Java minimum version now 21+ (FFM only)
  - Removed `rustbridge-jni` Rust crate and all JNI-related code
  - Removed `rustbridge-jni` Java module and JNI implementation
  - Removed `install-jni-bridge` CLI command and `--jni-lib` bundle flags
  - Removed JNI templates from CLI (`java-jni/` template directory)
  - Updated all documentation to reflect FFM-only Java integration
  - Java users must now use Java 21+ with FFM (Foreign Function & Memory API)
  - Note: Java 21 requires `--enable-preview` in addition to `--enable-native-access=ALL-UNNAMED`

### Changed
- Java/Kotlin: Updated to Kotlin 2.3.0 and Gradle 9.3.1 for native Java 25 support
  - Templates: kotlin, java-ffm now use Gradle 9.3.1
  - rustbridge-kotlin uses Kotlin 2.3.0 (was 2.0.21)
  - Kotlin template uses Kotlin 2.3.0 (was 2.0.0)
- Java: Added automatic Java 21 preview feature detection in Gradle builds
  - Build files now conditionally add `--enable-preview` only when Java 21 is detected
  - Same build files work seamlessly on Java 21 and Java 22+ without modification
  - Updated FFM API calls to use Java 21-compatible methods (`allocateUtf8String`, `getUtf8String`)
- Docs: Updated all documentation to reflect Java 21+ support
  - FFM now works with Java 21+
  - Java 21 requires `--enable-preview` flag (automatically handled by Gradle)
  - Removed all JNI references from documentation
- Updated all version references from 0.7.0 to 0.8.0 across all languages and documentation

### Added
- Tutorial: Chapter 8 - Binary Transport with image thumbnail generator plugin
  - Java FFM, Kotlin, C#, and Python consumers demonstrating binary FFI
  - Variable-length binary response handling (header + payload pattern)
- Tutorial: Chapter 7 - Backpressure Queues for bounded queue flow control
  - C# and Python implementations demonstrating blocking producers when queues are full
- Docs: C# troubleshooting section for MSBuild metadata file errors
- Build: Added MPL-2.0 to allowed licenses in deny.toml (used by dirs crate)

## [0.7.0] - 2026-01-30

### Changed
- Java: Replaced `System.err.println` with slf4j logging in FFM plugin loader
- Java: Consolidated `ObjectMapper` instances to use shared `JsonMapper.getInstance()`
- Java: Extracted platform detection logic to `PlatformUtil` utility class
- C#: Optimized `MinisignVerifier.Verify(ReadOnlySpan<byte>)` to avoid array allocation
- Rust: Optimized `RequestEnvelope.payload_as()` and `ResponseEnvelope.payload_as()` to deserialize without cloning JSON
- Java FFM: Simplified binary transport to single `callRawBytes(int, BinaryStruct)` method
  - Removed complex `callRaw` variants and `callRawZeroCopy`
  - `callRawBytes` returns `byte[]` for simplicity while remaining high-performance
- Java FFM `BinaryStruct`: Now uses unaligned memory access to support heap-backed segments
  - Enables wrapping `byte[]` arrays returned from `callRawBytes` with `MemorySegment.ofArray()`

### Removed
- `rustbridge build` CLI command (redundant wrapper around `cargo build`)
- Bundle manifest API fields (reserved for future use):
  - `api.messages` - message schema definitions
  - `api.min_rustbridge_version` - version constraint
  - `api.transports` - transport types
- Java FFM: Removed `callRaw`, `callRawZeroCopy`, and `RawResponse` inner class

### Added
- Test coverage improved for FFI, bundle, and edge cases
  - Rust FFI integration tests (23 tests): plugin lifecycle, concurrent calls, unicode handling
  - CLI bundle integration tests (43 tests): platform parsing, manifest validation, transport codec
  - C# edge case tests (10 tests): dispose handling, concurrent access, missing DLL handling
  - Python bundle loader tests (7 new tests): corrupted/truncated bundles, invalid manifests
- JNI bridge bundling support for self-contained Java 17+ distribution
  - New `bridges` field in bundle manifest for including bridge libraries
  - CLI: `--jni-lib PLATFORM[:VARIANT]:PATH` flag for `rustbridge bundle create`
  - Rust: `BundleBuilder::add_jni_library()` and `add_jni_library_variant()` methods
  - Java: `BundleLoader.hasJniBridge()` and `extractJniBridge()` methods
  - Java: `JniPluginLoader.loadFromBundle()` for automatic bridge loading
  - Python/C#: Manifest parsing and extraction methods for API parity
- `hasBinaryTransport()` method to Java FFM `FfmPlugin` and C# `IPlugin`/`NativePlugin`
  - Checks if binary transport symbols are available in the loaded library
  - Java FFM and C# now handle optional binary transport symbols gracefully

### Fixed
- C#: `BundleLoader.Dispose()` now uses try-finally to ensure both streams are disposed
- C#: `MinisignVerifier` constructor now validates null/empty public key with proper exceptions
- Java: JNI static initializer no longer throws harsh `RuntimeException` on missing library
- Rust: Documented async API placeholders (`plugin_call_async`, `plugin_cancel_async`) with status and planned behavior
- Minisign signature verification in Java, C#, and Python consumers
  - Fixed BLAKE2b-512 prehashing for "ED" algorithm signatures
  - Fixed public key format parsing (algorithm ID "Ed" + key ID + public key)
  - Fixed ambiguous `HashAlgorithm` reference in C# verifier
- Bundle CLI now correctly extracts public key from .pub file (line 2 only)
- Tutorial code examples: added missing imports, `throws` declarations, and `#[allow(non_snake_case)]`
- Tutorial documentation fixes for Chapters 5-6:
  - Fixed non-existent CLI commands (`bundle info` → `bundle list --show-build`)
  - Fixed non-existent CLI flags (`--schema-only`, `--sbom-only`)
  - Fixed `cargo sbom` format argument (`cdx` → `cyclone_dx_json_1_6`)
  - Removed `cargo-spdx` references (use `cargo sbom --output-format spdx_json_2_3`)
  - Removed musl target references (musl doesn't support cdylib/shared libraries)
  - Fixed Java FFM commands: added `--enable-preview` and `--enable-native-access=ALL-UNNAMED`
  - Fixed Shadow JAR filename in cross-compilation tutorial

### Added
- Oracle-based minisign verification tests across all languages
  - Rust tests verify signature generation and format
  - Java, C#, Python tests verify against reference vectors from Rust minisign crate

## [0.6.2] - 2025-01-29

### Added
- `rustbridge new` now supports multi-language consumer generation with flags:
  - `--kotlin`, `--java-ffm`, `--java-jni`, `--csharp`, `--python`, `--all`
  - Generated consumers placed in `consumers/` subdirectory
- Rust plugin template with placeholder substitution (embedded in CLI)
- Tutorial Chapter 3: Building a JSON Plugin (scaffold, validate message, prettify message, error handling)
- Tutorial Chapter 4: Calling from Java (project setup, type-safe calls with records/Gson, error handling)
- Tutorial Chapter 5: Production Bundles (code signing, JSON schemas, build metadata, SBOM)
- Tutorial Chapter 6: Cross-Compilation (platform overview, native toolchains, cross-compilation)
- `examples/json-plugin/` - Reference implementation for JSON validation and prettification
- `--license PATH` flag for `rustbridge bundle create` to include the plugin's own LICENSE file
- `--metadata KEY=VALUE` flag for `rustbridge bundle create` for arbitrary custom metadata

### Changed
- `rustbridge new` now uses embedded templates via `include_str!` instead of `cargo-generate`
  - No external dependency on `cargo-generate` required
  - Templates are versioned with the CLI binary
  - Templates moved from `templates/` to `crates/rustbridge-cli/templates/` for crates.io compatibility
- Tutorials and documentation updated to use `rustbridge new` instead of `cargo generate`
- Generated projects use Option B structure: Rust plugin at root, consumers in `consumers/`

### Removed
- `templates/` (workspace root) - Templates moved to `crates/rustbridge-cli/templates/`
- `templates/plugin/` - Replaced by embedded `rust` template
- `templates/tutorial-plugin/` - No longer needed; tutorials use `rustbridge new` + `examples/regex-plugin` as reference

## [0.6.1] - 2025-01-29

### Added
- Tutorial system with step-by-step guides for building plugins
  - Chapter 1: Building a Regex Plugin (scaffold, matching, LRU cache, configuration)
  - Chapter 2: Calling from Kotlin (setup, JSON calls, logging, type-safe wrappers, benchmarking)
- `templates/tutorial-plugin/` - cargo-generate template with configurable features (regex, cache, config, logging)
- `examples/regex-plugin/` - Complete reference implementation with LRU caching and configuration
- Comprehensive tests for structured logging with key=value fields

### Changed
- Updated dependencies to latest versions:
  - `tokio` 1.43 → 1.49
  - `thiserror` 1.0 → 2.0
  - `darling` 0.20 → 0.23
  - `toml` 0.8 → 0.9
  - `uuid` 1.11 → 1.20
  - `once_cell` 1.19 → 1.21
  - `dashmap` 5.5 → 6.1
  - `zip` 2.2 → 7.2
  - `criterion` 0.5 → 0.8
- `templates/tutorial-plugin/` - Unified basic and completed templates with `completed` boolean option
  - Default (`false`) generates basic echo plugin (replaces manual `cp` of `templates/plugin`)
  - With `-d completed=true` generates full regex plugin with LRU caching
- Templates and examples now use proper `use` imports instead of fully qualified paths
- Templates generate clippy-clean code (fixed `field_reassign_with_default` warnings)
- `templates/plugin/` - Fixed tokio test dependency for standalone template usage
- Kotlin tutorials updated with correct API usage (FfmPluginLoader, LogCallback, PluginConfig)
- Tutorial Section 5 now demonstrates bundle variants (single .rbp with both debug and release builds)
- Added permissive licenses to `deny.toml`: Zlib, bzip2-1.0.6, CC0-1.0, MIT-0

### Fixed
- **CRITICAL**: Structured logging fields (e.g., `cache_size = 100`) now appear in log messages
  - `rustbridge-logging` MessageVisitor was discarding all fields except "message"
  - Now properly collects and formats all fields as `key=value` pairs
- **CRITICAL**: Log level from PluginConfig is now correctly applied during initialization
  - `rustbridge-ffi` was initializing logging before parsing config
  - Reordered initialization to parse config first, then apply log level
- Clarified in README that `rustbridge.toml` is a development-time config file, not the bundle manifest (`manifest.json`)
- Fixed JSON escaping examples in Kotlin tutorials (regex backslashes in JSON strings)

## [0.6.0] - 2025-01-28

### Added
- New `rustbridge` facade crate - single dependency for plugin development
  - Re-exports core types, macros, and FFI functions
  - Includes common dependencies: `async-trait`, `serde`, `serde_json`, `tokio`, `tracing`
  - Use `rustbridge::prelude::*` for convenient imports
  - Use `rustbridge::ffi_exports::*` for FFI function re-exports

### Changed
- All README documentation links now use absolute GitHub URLs (fixes broken links on crates.io)
- Plugin template (`rustbridge new`) now uses single `rustbridge` dependency instead of multiple crates
- Version bumped to 0.6.0

## [0.5.1] - 2025-01-27

### Added
- Published all crates to [crates.io](https://crates.io/crates/rustbridge-core)
- CI status badge in README

### Changed
- Plugin templates now use crates.io dependencies instead of git

## [0.5.0] - 2025-01-26

Initial public release.

### Added

#### Core Framework
- OSGI-inspired plugin lifecycle (Installed → Starting → Active → Stopping → Stopped → Failed)
- Async-first design built on Tokio runtime
- JSON-based message transport with typed envelopes
- Binary transport for performance-critical paths (7x faster than JSON)
- Concurrency limiting with configurable `max_concurrent_ops`
- Graceful shutdown with configurable timeout

#### Rust Crates
- `rustbridge-core`: Core traits (`Plugin`, `PluginFactory`), types, and lifecycle management
- `rustbridge-transport`: JSON and binary codec with message envelopes
- `rustbridge-ffi`: C ABI exports, buffer management, panic guards
- `rustbridge-runtime`: Tokio integration and async task management
- `rustbridge-logging`: Tracing integration with FFI callbacks to host languages
- `rustbridge-macros`: Procedural macros (`rustbridge_entry!`, `#[derive(Message)]`)
- `rustbridge-bundle`: `.rbp` bundle creation, loading, and signature verification
- `rustbridge-cli`: Command-line tool for bundle operations
- `rustbridge-jni`: JNI bridge for Java 17+ support

#### Bundle Format (.rbp)
- ZIP-based portable plugin distribution
- Multi-platform library support (Linux, macOS, Windows; x86_64, ARM)
- Multi-variant support (release, debug, custom variants)
- SHA256 checksums for integrity verification
- Optional minisign code signing
- Build metadata collection (git info, compiler version, timestamps)
- SBOM support (CycloneDX and SPDX formats)

#### Java/Kotlin Bindings
- JNI implementation for Java 17+ (recommended, better binary performance)
- FFM implementation for Java 22+ (experimental)
- Kotlin extensions and type-safe DSL
- Bundle loader with automatic platform detection
- Signature verification support

#### C# Bindings
- P/Invoke-based native plugin loader (.NET 8.0+)
- Bundle loader with platform detection
- Minisign signature verification
- Binary transport support

#### Python Bindings
- ctypes-based native plugin loader (Python 3.10+)
- Bundle loader with platform detection
- Minisign signature verification
- Binary transport support

#### Tooling
- `rustbridge bundle create` command for building bundles
- `rustbridge bundle info` command for inspecting bundles
- Pre-commit validation scripts (Linux/macOS/Windows)
- Property-based testing with proptest

#### Documentation
- Architecture overview and design decisions
- Memory model and ownership patterns
- Plugin lifecycle state machine
- Testing conventions for all platforms
- Getting started tutorial with templates
- Language-specific usage guides

#### Templates
- Rust plugin template
- Java FFM consumer template
- Java JNI consumer template
- Kotlin consumer template
- C# consumer template
- Python consumer template

### Security
- Panic guards at FFI boundary (never panic across FFI)
- Lock safety enforcement (`await_holding_lock = "deny"`)
- No `.unwrap()` or `.expect()` in production code
- Minisign signature verification for bundle integrity

[Unreleased]: https://github.com/jrobhoward/rustbridge/compare/v1.0.1...HEAD
[0.10.0]: https://github.com/jrobhoward/rustbridge/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/jrobhoward/rustbridge/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/jrobhoward/rustbridge/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/jrobhoward/rustbridge/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/jrobhoward/rustbridge/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/jrobhoward/rustbridge/compare/v0.6.2...v0.7.0
[0.6.2]: https://github.com/jrobhoward/rustbridge/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/jrobhoward/rustbridge/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/jrobhoward/rustbridge/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/jrobhoward/rustbridge/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/jrobhoward/rustbridge/releases/tag/v0.5.0
