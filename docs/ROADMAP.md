# Roadmap

Ideas for later, in no particular order. None of them is promised. If you need one, please [open an issue](https://github.com/jrobhoward/rustbridge/issues).

## Performance

- **Profile a call.** Use `perf` on a small JSON call, from the host's call to its response, to find avoidable copies, allocations and lock waits. The existing benchmarks give the numbers to compare with.

## Observability

- **Try [anyprobe](https://github.com/jrobhoward/anyprobe).** Probes where calls enter and leave a plugin would let `bpftrace`, `dtrace` or ETW show each message type, request, response, error code and duration. This would work for every host language, without restarting the application. The probes would be behind a feature that is off by default.
  - First check that tracers can attach to a plugin that is loaded at run time, and measure the cost of a probe that nothing is attached to.
  - Payloads can contain sensitive data, so the documentation must say who can read them.
  - If it works, add a tutorial: find out why a call is slow in a running application.

## Testing

- **Test the concurrent code with [Loom](https://github.com/tokio-rs/loom).** Loom runs a test with every possible thread interleaving. The log callback and plugin shutdown would benefit most. The locks have to be replaceable in tests first.
- **Move the C# tests to xunit v3.** xunit v2 is a legacy version. This does not affect users.

## Dependencies

- **`parking_lot` 0.13.** It needs Rust 1.95. Update it once `dashmap` 7 is released, so that plugins do not contain two versions.

## Packages

- **Publish the Erlang package to Hex.** See [Versioning](./VERSIONING.md#erlang) for what it needs.
