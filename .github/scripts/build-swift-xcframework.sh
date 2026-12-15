#!/usr/bin/env bash
# Build the Onde XCFramework for Swift.
#
#   build-swift-xcframework.sh                  build every slice, then assemble
#   build-swift-xcframework.sh build <triple>   build one staticlib slice
#   build-swift-xcframework.sh assemble         package slices that already exist
#
# The release workflow runs `build <triple>` once per target on separate
# runners, then downloads the slices and runs `assemble`. With no argument the
# script does both on one machine, which is the local path.
set -euo pipefail

ROOT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$ROOT_DIR"

DIST_DIR="$ROOT_DIR/dist/swift"
PACKAGE_DIR="$DIST_DIR/Package"
HEADERS_DIR="$DIST_DIR/Headers"
FRAMEWORK_DIR="$DIST_DIR/OndeFramework.xcframework"
ZIP_PATH="$DIST_DIR/OndeFramework.xcframework.zip"
CHECKSUM_PATH="$DIST_DIR/OndeFramework.checksum.txt"
VERSION_PATH="$DIST_DIR/version.txt"
BINDGEN="$ROOT_DIR/target/release/uniffi-bindgen"

IOS_DEPLOYMENT_TARGET="${IOS_DEPLOYMENT_TARGET:-16.0}"
MACOS_DEPLOYMENT_TARGET="${MACOS_DEPLOYMENT_TARGET:-14.0}"
TVOS_DEPLOYMENT_TARGET="${TVOS_DEPLOYMENT_TARGET:-16.0}"
VISIONOS_DEPLOYMENT_TARGET="${VISIONOS_DEPLOYMENT_TARGET:-1.0}"
WATCHOS_DEPLOYMENT_TARGET="${WATCHOS_DEPLOYMENT_TARGET:-9.0}"

TARGETS=(
  aarch64-apple-ios
  aarch64-apple-ios-sim
  aarch64-apple-darwin
  aarch64-apple-tvos
  aarch64-apple-tvos-sim
  aarch64-apple-visionos
  aarch64-apple-visionos-sim
  aarch64-apple-watchos
  aarch64-apple-watchos-sim
)

usage() {
  echo "usage: $0 [build <triple> | assemble]" >&2
  echo "triples: ${TARGETS[*]}" >&2
  exit 2
}

# Build one staticlib slice. Only the staticlib is built, to avoid the cdylib
# link step; the XCFramework consumes .a slices.
build_slice() {
  local triple="$1"
  # tvOS, visionOS and watchOS are tier-3: no prebuilt std, so they need
  # nightly and -Z build-std (with the rust-src component).
  local -a cargo=(cargo)
  local -a build_std=()
  case "$triple" in
    aarch64-apple-ios | aarch64-apple-ios-sim)
      export IPHONEOS_DEPLOYMENT_TARGET="$IOS_DEPLOYMENT_TARGET"
      ;;
    aarch64-apple-darwin)
      export MACOSX_DEPLOYMENT_TARGET="$MACOS_DEPLOYMENT_TARGET"
      ;;
    aarch64-apple-tvos | aarch64-apple-tvos-sim)
      export TVOS_DEPLOYMENT_TARGET
      cargo=(cargo +nightly)
      build_std=(-Z build-std)
      ;;
    aarch64-apple-visionos | aarch64-apple-visionos-sim)
      export XROS_DEPLOYMENT_TARGET="$VISIONOS_DEPLOYMENT_TARGET"
      cargo=(cargo +nightly)
      build_std=(-Z build-std)
      ;;
    aarch64-apple-watchos | aarch64-apple-watchos-sim)
      export WATCHOS_DEPLOYMENT_TARGET
      cargo=(cargo +nightly)
      build_std=(-Z build-std)
      ;;
    *)
      echo "error: unknown target '$triple'" >&2
      usage
      ;;
  esac
  "${cargo[@]}" rustc ${build_std[@]+"${build_std[@]}"} --target "$triple" --release --lib --crate-type staticlib
}

# Fail before packaging if a slice or the bindgen binary is missing, and name
# every missing file, so a partial download is not mistaken for a build error.
require_inputs() {
  local -a missing=()
  local triple
  for triple in "${TARGETS[@]}"; do
    if [ ! -f "$ROOT_DIR/target/$triple/release/libonde.a" ]; then
      missing+=("target/$triple/release/libonde.a")
    fi
  done
  if [ ! -x "$BINDGEN" ]; then
    missing+=("target/release/uniffi-bindgen (missing or not executable)")
  fi
  if [ "${#missing[@]}" -gt 0 ]; then
    echo "error: cannot assemble the XCFramework, missing:" >&2
    printf '  %s\n' "${missing[@]}" >&2
    echo "Build a slice with: $0 build <triple>" >&2
    exit 1
  fi
}

MODE="${1:-all}"
case "$MODE" in
  build)
    [ "$#" -eq 2 ] || usage
    build_slice "$2"
    echo "Slice: $ROOT_DIR/target/$2/release/libonde.a"
    exit 0
    ;;
  all)
    [ "$#" -eq 0 ] || usage
    cargo build --manifest-path uniffi-bindgen/Cargo.toml --release
    for triple in "${TARGETS[@]}"; do
      # Subshell: each slice exports its own deployment target.
      (build_slice "$triple")
    done
    ;;
  assemble)
    [ "$#" -eq 1 ] || usage
    ;;
  *)
    usage
    ;;
esac

require_inputs

rm -rf "$FRAMEWORK_DIR" "$ZIP_PATH" "$CHECKSUM_PATH" "$VERSION_PATH"
mkdir -p "$DIST_DIR" "$PACKAGE_DIR/Sources/Onde" "$HEADERS_DIR"

"$BINDGEN" generate   "$ROOT_DIR/target/aarch64-apple-ios/release/libonde.a"   --language swift   --out-dir "$PACKAGE_DIR/Sources/Onde"

cp "$PACKAGE_DIR/Sources/Onde/ondeFFI.h" "$HEADERS_DIR/ondeFFI.h"
cp "$PACKAGE_DIR/Sources/Onde/ondeFFI.modulemap" "$HEADERS_DIR/module.modulemap"

cp "$ROOT_DIR/target/aarch64-apple-ios-sim/release/libonde.a" "$DIST_DIR/libonde-ios-sim.a"

cp "$ROOT_DIR/target/aarch64-apple-tvos-sim/release/libonde.a" "$DIST_DIR/libonde-tvos-sim.a"

cp "$ROOT_DIR/target/aarch64-apple-visionos-sim/release/libonde.a" "$DIST_DIR/libonde-visionos-sim.a"

cp "$ROOT_DIR/target/aarch64-apple-watchos-sim/release/libonde.a" "$DIST_DIR/libonde-watchos-sim.a"

cp "$ROOT_DIR/target/aarch64-apple-darwin/release/libonde.a" "$DIST_DIR/libonde-macos.a"

xcodebuild -create-xcframework \
  -library "$ROOT_DIR/target/aarch64-apple-ios/release/libonde.a" -headers "$HEADERS_DIR" \
  -library "$DIST_DIR/libonde-ios-sim.a" -headers "$HEADERS_DIR" \
  -library "$ROOT_DIR/target/aarch64-apple-tvos/release/libonde.a" -headers "$HEADERS_DIR" \
  -library "$DIST_DIR/libonde-tvos-sim.a" -headers "$HEADERS_DIR" \
  -library "$ROOT_DIR/target/aarch64-apple-visionos/release/libonde.a" -headers "$HEADERS_DIR" \
  -library "$DIST_DIR/libonde-visionos-sim.a" -headers "$HEADERS_DIR" \
  -library "$ROOT_DIR/target/aarch64-apple-watchos/release/libonde.a" -headers "$HEADERS_DIR" \
  -library "$DIST_DIR/libonde-watchos-sim.a" -headers "$HEADERS_DIR" \
  -library "$DIST_DIR/libonde-macos.a" -headers "$HEADERS_DIR" \
  -output "$FRAMEWORK_DIR"

export FRAMEWORK_DIR ZIP_PATH
python3 - <<'ZIP'
import os
import zipfile
from pathlib import Path
root = Path(os.environ['FRAMEWORK_DIR'])
out = Path(os.environ['ZIP_PATH'])
with zipfile.ZipFile(out, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
    for folder, _, files in os.walk(root):
        for name in files:
            path = Path(folder) / name
            zf.write(path, path.relative_to(root.parent))
ZIP

CHECKSUM=$(swift package compute-checksum "$ZIP_PATH")
printf '%s
' "$CHECKSUM" > "$CHECKSUM_PATH"

VERSION=$(python3 - <<'VER'
from pathlib import Path
import re
cargo = Path('Cargo.toml').read_text()
match = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.MULTILINE)
if not match:
    raise SystemExit('Could not parse package.version from Cargo.toml')
print(match.group(1))
VER
)
printf '%s
' "$VERSION" > "$VERSION_PATH"

echo "XCFramework: $FRAMEWORK_DIR"
echo "Zip: $ZIP_PATH"
echo "Checksum: $CHECKSUM"
echo "Version: $VERSION"
