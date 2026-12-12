#!/usr/bin/env bash
# Publish the Rust crates to crates.io.
#
#   ./scripts/publish.sh           check everything, ask, then publish
#   ./scripts/publish.sh --check   only check; publishes nothing
#
# See docs/VERSIONING.md for the other packages.
set -euo pipefail
cd "$(dirname "$0")/.."

fail() {
    echo "ERROR: $1" >&2
    exit 1
}

case "${1:-}" in
    "" | --check) ;;
    *) fail "unknown option: $1" ;;
esac

version=$(cargo pkgid -p rustbridge | sed 's/.*[#@]//')

[ "$(git branch --show-current)" = main ] || fail "not on main"
[ -z "$(git status --porcelain --untracked-files=no)" ] || fail "there are uncommitted changes"
git fetch --quiet origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || fail "main differs from origin/main"
grep -qE "^## .*Rust ${version//./\\.}([ ,]|$)" CHANGELOG.md || fail "CHANGELOG.md has no release header for Rust $version"

./scripts/pre-commit.sh
cargo publish --workspace --dry-run

if [ "${1:-}" = --check ]; then
    echo "Ready to publish Rust $version"
    exit 0
fi

read -rp "Publish Rust $version to crates.io? This can't be undone. Type the version to confirm: " answer
[ "$answer" = "$version" ] || fail "not confirmed"

# Cargo publishes the crates in dependency order. An error partway can leave some
# of them unpublished.
if ! cargo publish --workspace; then
    fail "some crates may not be published. Look for $version on crates.io, then publish the rest with: cargo publish -p <crate> -p <crate> ..."
fi

echo "Published Rust $version. Now tag it: git tag v$version && git push origin v$version"
