#!/bin/zsh
set -euo pipefail
root="${0:A:h}"
app="${1:-$root/build/Stillshot.app}"
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$scratch/Stillshot.iconset"
cp "$root/LICENSE" "$app/Contents/Resources/LICENSE"
cp "$root/Info.plist" "$app/Contents/Info.plist"

for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$root/Assets/Stillshot.png" --out "$scratch/Stillshot.iconset/icon_${size}x${size}.png" >/dev/null
    doubled=$((size * 2))
    sips -z "$doubled" "$doubled" "$root/Assets/Stillshot.png" --out "$scratch/Stillshot.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$scratch/Stillshot.iconset" -o "$app/Contents/Resources/Stillshot.icns"

export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/rust/target}"
archs=(${=STILLSHOT_ARCHS:-$(uname -m)})
binaries=()
for arch in "${archs[@]}"; do
    case "$arch" in
        arm64) target=aarch64-apple-darwin ;;
        x86_64) target=x86_64-apple-darwin ;;
        *) print -u2 "Unsupported macOS architecture: $arch"; exit 1 ;;
    esac
    cargo build --locked --release --manifest-path "$root/rust/Cargo.toml" --target "$target"
    binaries+=("$CARGO_TARGET_DIR/$target/release/stillshot")
done
lipo -create "${binaries[@]}" -output "$app/Contents/MacOS/Stillshot"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
