#!/usr/bin/env bash
# Build dist/Shiv-<version>-x86_64.AppImage from a release build.
#
# Needs: cargo, rsvg-convert (librsvg), and linuxdeploy plus its appimage
# plugin on PATH (CI downloads them; see .github/workflows/release.yml).
# Build on an older distro (CI uses Ubuntu 22.04) so the AppImage runs on
# newer ones: it can only rely on the glibc it was built against.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
version="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/crates/shiv-rune/Cargo.toml" | head -1)}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cargo build --release --locked -p shiv-rune --manifest-path "$root/Cargo.toml"

rsvg-convert -w 256 -h 256 "$root/style/svg/shiv-icon.svg" -o "$work/shiv.png"

mkdir -p "$root/dist"
cd "$work"
# winit loads libxkbcommon and libxkbcommon-x11 with dlopen at startup, so
# linuxdeploy cannot see them as dependencies; bundle them explicitly or the
# app panics on systems that lack the X11 one.
libpath="$(ldconfig -p | awk '/libxkbcommon\.so\.0 / && /x86-64/ {print $NF; exit}')"
if [[ -z "$libpath" ]]; then
  echo "error: libxkbcommon.so.0 (x86-64) not found via ldconfig" >&2
  exit 1
fi
libdir="$(dirname "$libpath")"
# appimagetool's xz preset (-b 16384) shrinks the SquashFS image well below the
# 25 MiB gate while keeping small blocks for random-access startup.
ARCH=x86_64 LDAI_COMP="${LDAI_COMP:-xz}" LINUXDEPLOY_OUTPUT_VERSION="$version" \
  linuxdeploy --appdir AppDir \
    --executable "$root/target/release/shiv" \
    --library "$libdir/libxkbcommon.so.0" \
    --library "$libdir/libxkbcommon-x11.so.0" \
    --desktop-file "$root/packaging/shiv.desktop" \
    --icon-file "$work/shiv.png" \
    --output appimage

out="$root/dist/Shiv-$version-x86_64.AppImage"
mv ./*.AppImage "$out"
size_bytes="$(stat -c%s "$out")"
max_bytes=$((25 * 1024 * 1024))
if (( size_bytes > max_bytes )); then
  echo "error: AppImage size ${size_bytes} bytes exceeds 25 MiB gate (${max_bytes})" >&2
  exit 1
fi
(cd "$root/dist" && sha256sum "$(basename "$out")" > "$(basename "$out").sha256")
echo "built $out (${size_bytes} bytes)"
