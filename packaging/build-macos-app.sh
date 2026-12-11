#!/usr/bin/env bash
# Build dist/Shiv.app (and dist/Shiv-<version>-macos.zip) from a release build.
#
# Needs: cargo, and optionally codesign (macOS) for ad-hoc signing.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/shiv-rune/Cargo.toml" | head -1)}"

cargo build --release --locked -p shiv-rune --manifest-path "$root/Cargo.toml"

app="$root/dist/Shiv.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

cp "$root/target/release/shiv" "$app/Contents/MacOS/shiv"
chmod 755 "$app/Contents/MacOS/shiv"
cp "$root/packaging/macos/Shiv.icns" "$app/Contents/Resources/Shiv.icns"
sed "s/@VERSION@/$version/g" "$root/packaging/macos/Info.plist" > "$app/Contents/Info.plist"

if command -v codesign >/dev/null 2>&1; then
  codesign --force --deep --sign - "$app"
fi

echo "built $app (version $version)"
