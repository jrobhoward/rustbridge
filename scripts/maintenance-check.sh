#!/usr/bin/env bash
# Report what needs attention in a maintenance pass. Changes nothing.
# See "Periodic Maintenance" in CLAUDE.md for what this does not cover.
#
# Needs: cargo-deny, a nightly toolchain with clippy, python3, curl, and gh.
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

section() {
    printf '\n=== %s\n' "$1"
}

section "Rust advisories, licences and sources"
cargo deny --log-level error check
(cd rustbridge-erlang/port-driver && cargo deny --log-level error check advisories)

section "Rust dependencies with a newer version than the one in Cargo.lock"
cargo metadata --no-deps --format-version 1 |
    python3 -c '
import json, sys
names = {d["name"] for p in json.load(sys.stdin)["packages"] for d in p["dependencies"] if d["source"]}
print("\n".join(sorted(names)))' |
    while read -r name; do
        cargo info "$name" 2>/dev/null | grep -E '^version:.*latest' | sed "s/^/$name /"
    done

section "Known vulnerabilities in the Java, C#, Python and Go dependencies (OSV)"
python3 - <<'PY'
import glob, json, re, urllib.request

pins = set()
for path in glob.glob("rustbridge-java/**/build.gradle.kts", recursive=True):
    for name, version in re.findall(r'"([\w.-]+:[\w.-]+):([\d][\w.-]*)"', open(path).read()):
        pins.add(("Maven", name, version))
for path in glob.glob("rustbridge-csharp/*/*.csproj"):
    for name, version in re.findall(r'<PackageReference Include="([^"]+)" Version="([^"]+)"', open(path).read()):
        pins.add(("NuGet", name, version))
text = open("rustbridge-python/pyproject.toml").read()
for name, version in re.findall(r'"([A-Za-z][\w.-]*)>=([\d.]+)"', text):
    pins.add(("PyPI", name, version))
for name, version in re.findall(r"^(?:require )?\s*([\w./-]+\.[\w./-]+) (v[\d.]+)", open("rustbridge-go/go.mod").read(), re.M):
    pins.add(("Go", name, version))

pins = sorted(pins)
query = {"queries": [{"package": {"ecosystem": e, "name": n}, "version": v.lstrip("v")} for e, n, v in pins]}
request = urllib.request.Request("https://api.osv.dev/v1/querybatch", json.dumps(query).encode())
results = json.load(urllib.request.urlopen(request, timeout=60))["results"]
found = [(p, r["vulns"]) for p, r in zip(pins, results) if r.get("vulns")]
for (ecosystem, name, version), vulns in found:
    print(f"{ecosystem} {name} {version}: {', '.join(v['id'] for v in vulns)}")
print(f"{len(found)} of {len(pins)} pinned versions have advisories")
PY

section "Lints that will reach stable (nightly clippy)"
cargo +nightly clippy --workspace --all-targets 2>&1 | grep -E '^(warning|error)' | sort | uniq -c

section "Latest CI runs, and the last one's warnings"
gh run list --limit 5
run=$(gh run list --limit 1 --json databaseId --jq '.[0].databaseId')
gh run view "$run" | grep -E '^[!X-] ' | sort | uniq -c
