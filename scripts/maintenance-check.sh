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
echo "Erlang port driver, which has a Cargo.lock of its own:"
(cd rustbridge-erlang/port-driver && cargo update --dry-run 2>&1 | grep -E '^ +Updating .* -> ')

section "Known vulnerabilities in the Java, C#, Python and Go dependencies (OSV)"
python3 - <<'PY'
import concurrent.futures, glob, json, re, urllib.parse, urllib.request

templates = "crates/rustbridge-cli/templates"
pins = set()
plugins = set()
for path in glob.glob("rustbridge-java/**/*.gradle.kts", recursive=True) + glob.glob(f"{templates}/*/*.gradle.kts"):
    text = open(path).read()
    for name, version in re.findall(r'"([\w.-]+:[\w.-]+):([\d][\w.-]*)"', text):
        pins.add(("Maven", name, version))
    for kind, name, version in re.findall(r'\b(id|kotlin)\("([\w.-]+)"\) version "([^"]+)"', text):
        name = f"org.jetbrains.kotlin.{name}" if kind == "kotlin" else name
        plugins.add(("Gradle plugin", name, version))
for path in glob.glob("rustbridge-java/gradle/wrapper/*.properties") + glob.glob(f"{templates}/*/gradle/wrapper/*.properties"):
    for version in re.findall(r"gradle-([\d.]+)-bin\.zip", open(path).read()):
        plugins.add(("Gradle", "gradle", version))
for path in glob.glob("rustbridge-csharp/*/*.csproj") + glob.glob(f"{templates}/csharp/*.csproj.tmpl"):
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

# OSV can miss an advisory, for example one listed by Git commit, so a newer patch release is
# worth a look even without one
print("\n=== Java, C#, Python and Go dependencies with a newer version than the pinned one")


def fetch(url):
    return urllib.request.urlopen(url, timeout=60).read().decode()


def versions(ecosystem, name):
    """Every published version, in no particular order."""
    if ecosystem in ("Maven", "Gradle plugin"):
        base = "https://repo1.maven.org/maven2"
        if ecosystem == "Gradle plugin":
            base, name = "https://plugins.gradle.org/m2", f"{name}:{name}.gradle.plugin"
        group, artifact = name.split(":")
        path = f"{group.replace('.', '/')}/{artifact}"
        return re.findall(r"<version>([^<]+)</version>", fetch(f"{base}/{path}/maven-metadata.xml"))
    if ecosystem == "Gradle":
        releases = json.loads(fetch("https://services.gradle.org/versions/all"))
        return [r["version"] for r in releases if not r["broken"]]
    if ecosystem == "NuGet":
        return json.loads(fetch(f"https://api.nuget.org/v3-flatcontainer/{name.lower()}/index.json"))["versions"]
    if ecosystem == "PyPI":
        releases = json.loads(fetch(f"https://pypi.org/pypi/{name}/json"))["releases"]
        return [v for v, files in releases.items() if any(not f["yanked"] for f in files)]
    return fetch(f"https://proxy.golang.org/{urllib.parse.quote(name)}/@v/list").split()


def parts(version):
    """The version as numbers without trailing zeros, or None for a pre-release."""
    if not re.fullmatch(r"v?\d+(\.\d+)*", version):
        return None
    numbers = [int(n) for n in version.lstrip("v").split(".")]
    while numbers and numbers[-1] == 0:
        numbers.pop()
    return numbers


def newer(pin):
    ecosystem, name, version = pin
    pinned = parts(version)
    try:
        published = sorted((p, v) for v in versions(ecosystem, name) if (p := parts(v)))
    except (OSError, ValueError, KeyError) as error:
        return f"{ecosystem} {name} {version}: could not check ({error})"
    if pinned is None or not published:
        return f"{ecosystem} {name} {version}: could not check (no version to compare)"
    line = (pinned + [0, 0])[:2]
    patches = [v for p, v in published if p > pinned and (p + [0, 0])[:2] == line]
    if published[-1][0] <= pinned:
        return None
    patch = f"patch release {patches[-1]}, " if patches else ""
    return f"{ecosystem} {name} {version}: {patch}latest {published[-1][1]}"


with concurrent.futures.ThreadPoolExecutor(8) as pool:
    lines = [line for line in pool.map(newer, pins + sorted(plugins)) if line]
print("\n".join(lines))
unknown = sum("could not check" in line for line in lines)
print(f"{len(lines) - unknown} of {len(pins) + len(plugins)} pinned versions are not the latest, {unknown} not checked")
PY

section "Lints that will reach stable (nightly clippy)"
cargo +nightly clippy --workspace --all-targets 2>&1 | grep -E '^(warning|error)' | sort | uniq -c

section "Latest CI runs, and the last one's warnings"
gh run list --limit 5
run=$(gh run list --limit 1 --json databaseId --jq '.[0].databaseId')
gh run view "$run" | grep -E '^[!X-] ' | sort | uniq -c
