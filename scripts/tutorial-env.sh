#!/usr/bin/env bash
# Set up a directory for following the tutorials with the packages in this checkout,
# which may not be published yet. Then check that a new project works in each language.
#
# Usage: ./scripts/tutorial-env.sh [directory]    (default: a new temporary directory)
#
# Needs the .NET 10 SDK, Java 21+ and Python 3.11+. Nothing is published or signed.
# On Windows, run it from Git Bash.

set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
dir=${1:-$(mktemp -d)}
mkdir -p "$dir"
dir=$(cd "$dir" && pwd)

# Windows programs read paths in files as C:/..., not as Git Bash's /c/... or /tmp/...
if command -v cygpath > /dev/null; then
    native() { cygpath -m "$1"; }
    exe=.exe venv_bin=Scripts
else
    native() { echo "$1"; }
    exe='' venv_bin=bin
fi

if [[ "$dir/" == "$repo"/* ]]; then
    echo "Use a directory outside the repository: Cargo would treat new plugins as part of its workspace" >&2
    exit 1
fi
if ! dotnet --list-sdks | grep -q '^10\.'; then
    echo "The .NET 10 SDK is not installed" >&2
    exit 1
fi
if ! python3 -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2> /dev/null; then
    found=$(python3 --version 2>&1) || found="no python3"
    echo "Needs Python 3.11 or later as python3 on PATH, found: $found" >&2
    echo "On macOS, /usr/bin/python3 is too old: put a newer python3 first on PATH" >&2
    exit 1
fi

mkdir -p "$dir"/{bin,home,nuget,wheels,gradle/init.d,workspace/.cargo}

echo "==> Building the packages"
cargo build --quiet --release --manifest-path "$repo/Cargo.toml" --target-dir "$dir/target" -p rustbridge-cli
cp "$dir/target/release/rustbridge$exe" "$dir/bin/"

cat > "$dir/no-signing.init.gradle.kts" <<END
allprojects { tasks.withType<Sign>().configureEach { enabled = false } }
END
(cd "$repo/rustbridge-java" && ./gradlew --quiet --init-script "$(native "$dir/no-signing.init.gradle.kts")" \
    -Dmaven.repo.local="$(native "$dir/maven")" publishToMavenLocal)
for project in Core Native; do
    dotnet pack --verbosity quiet -c Release -o "$(native "$dir/nuget")" "$(native "$repo/rustbridge-csharp/RustBridge.$project")"
done
python3 -m venv "$dir/venv"
venv="$dir/venv/$venv_bin"
"$venv/pip" wheel --quiet --no-deps -w "$(native "$dir/wheels")" "$(native "$repo/rustbridge-python")"

# Make each build tool use those packages
{
    echo "[patch.crates-io]"
    for crate in "$repo"/crates/*/; do
        name=$(basename "$crate")
        [[ $name == rustbridge-cli ]] || echo "$name = { path = \"$(native "${crate%/}")\" }"
    done
} > "$dir/workspace/.cargo/config.toml"

cat > "$dir/gradle/init.d/local.init.gradle.kts" <<END
allprojects { repositories { maven { url = uri("$(native "$dir/maven")") } } }
END

cat > "$dir/workspace/NuGet.config" <<END
<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <packageSources>
    <clear />
    <add key="local" value="$(native "$dir/nuget")" />
    <add key="nuget.org" value="https://api.nuget.org/v3/index.json" />
  </packageSources>
  <packageSourceMapping>
    <packageSource key="local"><package pattern="RustBridge.*" /></packageSource>
    <packageSource key="nuget.org"><package pattern="*" /></packageSource>
  </packageSourceMapping>
</configuration>
END

# HOME is changed so that the signing tutorial cannot touch your real keys
cat > "$dir/env.sh" <<END
export RUSTBRIDGE_WORKSPACE="$dir/workspace"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export GRADLE_USER_HOME="$(native "$dir/gradle")" NUGET_PACKAGES="$(native "$dir/nuget-cache")" PIP_FIND_LINKS="$(native "$dir/wheels")"
export HOME="$dir/home"
export PATH="$dir/bin:\$PATH"
END

echo "==> Checking a new project in each language"
# shellcheck source=/dev/null
source "$dir/env.sh"
cd "$RUSTBRIDGE_WORKSPACE"
rm -rf smoke-test
rustbridge new smoke-test --all > /dev/null
cd smoke-test
cargo build --quiet --release
rustbridge pack --no-sign > /dev/null
for consumer in consumers/*/; do
    cp target/bundle/*.rbp "$consumer"
done
(cd consumers/java-ffm && ./gradlew --quiet --no-daemon run)
(cd consumers/kotlin && ./gradlew --quiet --no-daemon run)
(cd consumers/csharp && dotnet run)
(cd consumers/python && "$venv/pip" install --quiet -r requirements.txt && "$venv/python" main.py)
cd ..
rm -rf smoke-test

echo
echo "All four work. To follow the tutorials with these packages, run this in each new shell:"
echo "  source $dir/env.sh && cd \$RUSTBRIDGE_WORKSPACE"
