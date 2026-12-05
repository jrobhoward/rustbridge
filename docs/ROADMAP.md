# Roadmap

Ideas for later, in no particular order. None of them is promised. If you need one, please [open an issue](https://github.com/jrobhoward/rustbridge/issues).

## Performance

- **Parse responses once in the Java/Kotlin and Python packages.** They parse a plugin's response, write it out as JSON again, and then parse that. The Rust package stopped doing this in 3.0, and its calls took about half as long.

## Testing

- **Test the concurrent code with [Loom](https://github.com/tokio-rs/loom).** Loom runs a test with every possible thread interleaving. The log callback and plugin shutdown would benefit most. The locks have to be replaceable in tests first.
- **Move the C# tests to xunit v3.** xunit v2 is a legacy version. This does not affect users.

## Dependencies

- **`parking_lot` 0.13.** It needs Rust 1.95. Update it once `dashmap` 7 is released, so that plugins do not contain two versions.

## Packages

- **Publish the Erlang package to Hex.** See [Versioning](./VERSIONING.md#erlang) for what it needs.
