# Roadmap

Ideas for later, in no particular order. None of them is promised. If you need one, please [open an issue](https://github.com/jrobhoward/rustbridge/issues).

## Performance

- **Enter the runtime's context more cheaply on JSON calls.** Tokio's `Handle::enter` clones and drops a shared `Arc` on every call, about 43% of a JSON call with 16 threads. Without it, hello-plugin made 17.1M JSON calls per second with 16 threads, against 11.7M. Ask Tokio for a way to enter without the clone. See [Call Scaling](./CALL_SCALING.md#what-remains) for this and the other known limits.
- **Parse responses once in the Java/Kotlin and Python packages.** They parse a plugin's response, write it out as JSON again, and then parse that. The Rust package stopped doing this in 3.0, and its calls took about half as long.
- **Deliver log messages without shared writes.** Each message a plugin logs takes two read locks and copies a shared reference before the host's callback runs, so a plugin that logs on every call from many threads contends for them. This has not been measured. The handle table's design (a read-only table and per-thread counters) would fit.
- **Count Go calls without a shared counter.** The Go package counts the calls in progress in one counter, which every call writes twice. The other hosts count in per-thread slots, which Go does not have. Measure first whether it matters next to the cost of cgo itself.

## Closing plugins and log callbacks

- **Put an upper limit on closing a plugin whose log callback does not return.** Closing a plugin waits, without a limit, for the plugin's threads that are inside the host's log callback. If the callback is waiting for the thread that closes the plugin, neither finishes. The plugin could stop its runtime with a timeout instead, and report that it did not stop, so that the host keeps the library loaded.
- **Unload the library when the last call returns (Java/Kotlin, C#, Go).** Closing a plugin from a log callback during a call leaves the library loaded, because that call has not returned. Go also waits 5 seconds for it first. Python unloads when the last call returns, without a wait. The others could do the same.
- **Give each Go plugin its own log handler.** The Go package has one log handler for the whole process: the last one set receives every plugin's messages. The Rust host package gives each plugin its own.
- **Keep the host's log callback out of the panic hook.** A panic is logged from the panic hook, on the panicking thread, through the host's callback. If the callback calls the plugin and that call panics too, the process aborts. The hook could record the message, to be logged once the panic has been caught.

- **Look again at unloading plugins.** It is [not recommended](./PLUGIN_LIFECYCLE.md#known-issues), mainly because Rust's standard library does not delete its TLS key ([rust-lang/rust#91979](https://github.com/rust-lang/rust/issues/91979)). Check at each maintenance pass if that is fixed. Until then, `plugin_init` keeps the library loaded on Linux and FreeBSD (`pin.rs` in `rustbridge-ffi`). Windows unloads it without crashing, so it is not kept loaded there; [Unloading on Windows](./TESTING.md#unloading-on-windows) checks that before each release.

## Benchmarks

Measured for 3.0 and not yet explained. See [Benchmark Results](./BENCHMARK_RESULTS.md) and [Call Scaling](./CALL_SCALING.md).

- **One thread's binary calls on Windows run at one of two speeds.** On the Threadripper, a Rust host's binary calls from one thread run at 2.1M or 4.3M per second (1.8M or 3.2M before the changes in [Call Scaling](./CALL_SCALING.md#windows)), depending only on the process's memory layout: different command-line arguments to `thread_sweep` are enough to switch. Nothing else uses the CPU and no kernel time is spent, so it is not contention. Profile both layouts with hardware counters (for example with AMD uProf) to find the slow access.
- **Python binary calls on macOS are slower than in 1.0.0.** 3.0 takes 2.96 μs per call on Python 3.14 and 2.36 μs on Python 3.10, against 1.94 μs measured for 1.0.0 on Python 3.10. Measure the 1.0.0 code on the same machine and Python to find where the remaining 0.4 μs comes from. macOS was also upgraded between the two runs (26.2 to 27.2.1).

## Bundles

- **Turn off Tokio's `signal` and `process` features.** rustbridge uses neither, but they make every loaded copy of a plugin library keep two sockets and 11 KB until the process exits ([why](./PLUGIN_LIFECYCLE.md#loading-a-bundle-repeatedly)). Without them, the example plugin left no file descriptors behind, and 45 KB instead of 58 KB, measured on macOS. It does not affect the [TLS key](./PLUGIN_LIFECYCLE.md#known-issues) that each copy uses on macOS, Linux and FreeBSD. A plugin that uses `tokio::signal` or `tokio::process` without enabling the feature itself would stop compiling, so this belongs in a major version.
- **Record checksums for the SBOM, notices and license files.** A bundle's signatures cover the manifest and the libraries, and schemas through the checksums the manifest records for them. The SBOM, notices and license files are recorded by path only, so a loader cannot tell if one was changed. New optional checksum fields beside those paths, checked by every loader when it reads the file, would cover them. Loaders ignore unknown fields, so this is an additive change.
- **Show each library's build information with `bundle list --show-build`.** A bundle made by `bundle combine` keeps the build information of each library, not of the bundle. `bundle list --show-build` shows it only with `--show-variants` as well, so on its own it shows no build information for a combined bundle.
- **Write `build_info.custom` in a fixed key order.** `custom` is a `HashMap`, so two identical builds write its keys in different orders and their manifests differ, which gets in the way of reproducible bundles. Sort the keys when writing the manifest. Changing the field to a `BTreeMap` would be simpler, but it is a public field, so that would be a breaking change.

## Testing

- **Move the C# tests to xunit v3.** xunit v2 is a legacy version. This does not affect users.
- **Follow the rest of the tutorials on macOS and Windows.** The review after 3.1 followed them on x86-64 Linux, and checked [Chapter 6](./tutorials/06-cross-compilation/03-cross-compilation.md) and [Chapter 9](./tutorials/09-tracing/README.md) on an ARM64 Raspberry Pi. On an Apple Silicon Mac, Getting Started and Chapters 1 to 9 work with the published packages, except two steps that were not run: tracing with `sudo dtrace` in Chapter 9, and running the `darwin-x86_64` library built in Chapter 6. On x86-64 Windows 11 they work too, followed in Git Bash, with Chapter 9's ETW script and Chapter 6's build script in PowerShell. Not tried on Windows: the other steps in PowerShell, the Windows ARM64 build, and building the Linux libraries in Chapter 6.
- **Check the package versions in the tutorials automatically.** Dependabot updates the CLI templates, but not the versions written in the tutorials, such as `jackson-module-kotlin` in the Kotlin chapter or `json-schema-validator` in the production bundles chapter. A script could list them and compare each with the latest release.
- **Load a plugin from a bundle in the Erlang tests.** `load_bundle___hello_plugin___is_active` is skipped, because neither CI nor `pre-commit.sh` builds the bundle it needs. The other bundle tests only check signatures.
- **Run Clippy on the Erlang port driver.** It is outside the Cargo workspace, so neither CI nor `pre-commit.sh` checks it.
- **Test `rustbridge new` in CI.** Only `scripts/tutorial-env.sh`, which is run by hand, creates projects and builds them.
- **Measure the test coverage of the Java/Kotlin packages.** They have no coverage tool, such as JaCoCo or Kover.
- **Add fuzz targets for the bundle, manifest and signature parsers.** They read files that anyone can have made. Short runs of temporary targets for the Rust and Go loaders found no crashes, but the Go one missed a crash on a `null` platform in the manifest, so give them seeds with `null` values.
- **Check the binary handler table and the caller's wake-up code as thoroughly as the handle registry.** The handler table in `exports.rs` also replaces a table that calls may still be reading, but it does not use the atomics in `sync.rs`, so loom cannot check it, and CI's Miri job skips it. The wake-up code in `rustbridge-runtime` has a TLA+ model, but no loom model or Miri job. Its tests pass under Miri, so they could be added to CI. See [Call Scaling](./CALL_SCALING.md#verification).
- **Find advisories that OSV has no package for.** `scripts/maintenance-check.sh` asks OSV by package and version. It reported nothing for Jackson 3.1.9, although CVE-2026-142546 and CVE-2026-150521 had been published: OSV listed them with Git commits, not Maven versions. Listing newer patch releases of the host packages' dependencies, as the script does for Rust, would have shown the update.

## Packages

- **Say "unknown message type" once for an unknown binary message ID (Rust host).** The plugin answers an unknown binary message ID with error code 6 and the message `Unknown message ID: 999`. `rustbridge-consumer` turns code 6 into `PluginError::UnknownMessageType`, whose message adds `unknown message type:` in front, so users see `unknown message type: Unknown message ID: 999`. [Binary Transport](./tutorials/08-binary-transport/05-rust-consumer.md) shows this output. It has been the same since 3.0. Changing either text changes what hosts print, so check the other hosts' messages for code 6 at the same time.
- **Make `PluginConfig.copy` copy the settings (Kotlin).** `base.copy { ... }` starts from an empty configuration, so every setting of `base` is lost, although its documentation says they are copied. `PluginConfig` has no getters to copy them with.

- **Publish the Erlang package to Hex.** See [Versioning](./VERSIONING.md#erlang) for what it needs.
- **Make the Erlang port driver handle calls at the same time, and stop cleanly.** The driver handles one request at a time, so one slow call holds up the rest and `max_concurrent_ops` is never reached. Stopping a plugin does not wait for the driver to exit, anything a plugin prints to standard output breaks the message framing, and a driver that dies is not always reported as `port_crashed`. While the driver is busy, `rustbridge_plugin:stop/1` can also wait for the call in progress, if enough requests are queued to fill the pipe, and the driver does not notice that Erlang has closed its input, so it keeps running until the call returns.
