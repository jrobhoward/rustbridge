# Section 2: JSON Schemas

In this section, you'll generate a JSON schema from your plugin's message types and embed it in the bundle.

## Why Embed Schemas?

Embedded schemas provide:

- **Validation**: Consumers can validate requests before sending
- **Documentation**: Schema files describe the plugin's API
- **Code Generation**: Generate type-safe clients from schemas
- **Tooling**: IDE support, schema explorers, API documentation

## Generate Schema During Bundle Creation

We'll use the json-plugin from Chapter 3. Declare the schema source in its `Cargo.toml`. The end of the file already
has this section, commented out: uncomment the `[package.metadata.rustbridge]` and `schema-source` lines, and change
`schema.json` to `messages.json`:

```toml
[package.metadata.rustbridge]
schema-source = "src/lib.rs:messages.json"
```

Then `rustbridge pack` auto-generates the schema and embeds it in the bundle:

```bash
cd $RUSTBRIDGE_WORKSPACE/json-plugin
rustbridge pack --no-sign
```

`--no-sign` keeps the bundles in this section and the next unsigned, so you aren't asked for your key's password each
time. Sign release bundles as in Section 1.

You can ignore a warning that the release library appears out of date. You only changed `Cargo.toml`, which Cargo doesn't rebuild the library for. The warning comes back on each `rustbridge pack` in this chapter, until you next change the plugin's source and build it.

This parses your Rust source file, finds the message types (structs that derive `Message`, or both `Serialize` and `Deserialize`), generates a JSON Schema file, and embeds it in the bundle. The doc comments (`///`) on the types become `description` fields.

> **Tip**: You can also pass `--generate-schema src/lib.rs:messages.json` to `rustbridge bundle create` for one-off builds without modifying `Cargo.toml`.

## Verify Schema Inclusion

```bash
rustbridge bundle list target/bundle/json-plugin-0.1.0.rbp
```

```
Bundle: json-plugin v0.1.0
Bundle format: v1.0

Platforms:
  linux-x86_64:
    Variants: release

Signing keys (named in the manifest, not verified):
  (not signed)

Files:
  manifest.json
  lib/linux-x86_64/release/libjson_plugin.so
  schema/messages.json
```

## Generated Schema Example

The generated `messages.json` will look like:

```json
{
  "$schema": "http://json-schema.org/draft-07/schema#",
  "definitions": {
    "PrettifyRequest": {
      "description": "Request to pretty-print a JSON string",
      "properties": {
        "indent": {
          "minimum": 0,
          "type": "integer"
        },
        "json": {
          "type": "string"
        }
      },
      "required": [
        "json"
      ],
      "type": "object"
    },
    "PrettifyResponse": {
      "description": "Response containing the formatted JSON",
      "properties": {
        "result": {
          "type": "string"
        }
      },
      "required": [
        "result"
      ],
      "type": "object"
    },
    "ValidateRequest": {
      "description": "Request to validate a JSON string",
      "properties": {
        "json": {
          "type": "string"
        }
      },
      "required": [
        "json"
      ],
      "type": "object"
    },
    "ValidateResponse": {
      "description": "Response indicating whether the JSON is valid",
      "properties": {
        "valid": {
          "type": "boolean"
        }
      },
      "required": [
        "valid"
      ],
      "type": "object"
    }
  }
}
```

## Extract Schema from Bundle

Consumers can extract schemas for tooling. Since `.rbp` bundles are ZIP archives, you can use standard tools:

```bash
# Extract just the schema file
unzip -j target/bundle/json-plugin-0.1.0.rbp "schema/*" -d target/schemas/

# Or extract everything
unzip target/bundle/json-plugin-0.1.0.rbp -d target/extracted/
```

Or programmatically, after copying the new bundle to your consumer project:

### Java

```java
try (var loader = BundleLoader.builder()
        .bundlePath("json-plugin-0.1.0.rbp")
        .verifySignatures(false)  // Development only
        .build()) {

    // Get schema as string
    String schema = loader.readSchema("messages.json");

    // Or extract to file
    Path schemaPath = loader.extractSchema("messages.json", Paths.get("./schemas/"));
}
```

### Python

```python
from rustbridge import BundleLoader

loader = BundleLoader(verify_signatures=False)  # Development only
schema = loader.read_schema("json-plugin-0.1.0.rbp", "messages.json")

# Or extract to file
schema_path = loader.extract_schema("json-plugin-0.1.0.rbp", "messages.json", "./schemas/")
```

## Using Schemas for Validation

### Java with networknt/json-schema-validator

Add the dependency to your `build.gradle.kts`:

```kotlin
dependencies {
    implementation("com.networknt:json-schema-validator:3.0.9")
}
```

Version 3 uses Jackson 3, the same as rustbridge, so it adds no second Jackson to your application.

Validate requests before calling the plugin:

```java
import com.networknt.schema.Schema;
import com.networknt.schema.SchemaRegistry;
import com.networknt.schema.SpecificationVersion;
import tools.jackson.databind.ObjectMapper;
import tools.jackson.databind.node.ObjectNode;

// Load schema from bundle, and choose the type to validate
var objectMapper = new ObjectMapper();
var schemaNode = (ObjectNode) objectMapper.readTree(bundleLoader.readSchema("messages.json"));
schemaNode.put("$ref", "#/definitions/ValidateRequest");
Schema schema = SchemaRegistry
    .withDefaultDialect(SpecificationVersion.DRAFT_7)
    .getSchema(schemaNode);

// Validate a request
var request = new ValidateRequest("{\"test\": true}");
String requestJson = gson.toJson(request);

var errors = schema.validate(objectMapper.readTree(requestJson));

if (errors.isEmpty()) {
    // Request is valid, send to plugin
    plugin.call("validate", requestJson);
} else {
    System.err.println("Validation errors: " + errors);
}
```

### Python with jsonschema

Install it with `pip install jsonschema`.

```python
import jsonschema
import json
from rustbridge import BundleLoader

loader = BundleLoader(verify_signatures=False)  # Development only
schema = json.loads(loader.read_schema("json-plugin-0.1.0.rbp", "messages.json"))

# Validate a request
request = {"json": '{"test": true}'}
jsonschema.validate(
    request,
    schema["definitions"]["ValidateRequest"]
)
```

## Schema Compatibility

When combining bundles from different builds, rustbridge checks schema compatibility:

```bash
# Combining bundles with different schemas
rustbridge bundle combine \
  --output combined.rbp \
  linux-bundle.rbp macos-bundle.rbp

# Error: Schema mismatch between linux-bundle.rbp and macos-bundle.rbp
```

Options for mismatched schemas:

```bash
# Warn but continue
rustbridge bundle combine --schema-mismatch warn ...

# Ignore schema differences
rustbridge bundle combine --schema-mismatch ignore ...
```

## Summary

You've learned to:

- Auto-generate schemas with `schema-source` or `--generate-schema`
- Extract and use schemas in consumer applications
- Validate requests against schemas before calling plugins

## What's Next?

In the next section, you'll add build metadata for provenance tracking.

[Continue to Section 3: Build Metadata →](./03-build-metadata.md)
