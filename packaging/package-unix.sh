#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)"
test -n "$version"
test -f LICENSE
test -f THIRD-PARTY-NOTICES.txt
case "${CARGO_BUILD_TARGET:-}" in
  x86_64-apple-darwin) platform=macos-x86_64 ;;
  aarch64-apple-darwin) platform=macos-arm64 ;;
  x86_64-unknown-linux-gnu) platform=linux-x86_64 ;;
  "") platform="" ;;
  *) echo "Unsupported target" >&2; exit 1 ;;
esac
if [[ -z "$platform" ]]; then
case "$(uname -s):$(uname -m)" in
  Darwin:arm64) platform=macos-arm64 ;;
  Darwin:x86_64) platform=macos-x86_64 ;;
  Linux:x86_64) platform=linux-x86_64 ;;
  *) echo "Unsupported packaging host" >&2; exit 1 ;;
esac
fi
cargo build --locked --release -p pocketfox-desktop -p pocketfox-cli
target_dir="${CARGO_TARGET_DIR:-target}"
if [[ -n "${CARGO_BUILD_TARGET:-}" ]]; then
  target_dir="$target_dir/$CARGO_BUILD_TARGET"
fi
out="${POCKETFOX_PACKAGE_DIR:-$root/artifacts/releases}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
for client in desktop cli; do
  name="PocketFox-${version}-${platform}-${client}"
  dir="$stage/$name"
  mkdir -p "$dir"
  cp LICENSE THIRD-PARTY-NOTICES.txt README.md "$dir/"
  if [[ "$platform" == macos-* && "$client" == desktop ]]; then
    contents="$dir/PocketFox.app/Contents"
    mkdir -p "$contents/MacOS" "$contents/Resources"
    cp "$target_dir/release/pocketfox-desktop" "$contents/MacOS/PocketFox"
    cp packaging/assets/pocketfox.icns "$contents/Resources/PocketFox.icns"
    cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>PocketFox</string>
<key>CFBundleIdentifier</key><string>org.pocketfox.desktop</string>
<key>CFBundleName</key><string>PocketFox</string>
<key>CFBundleIconFile</key><string>PocketFox.icns</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
    codesign --force --deep --sign - "$dir/PocketFox.app"
    codesign --verify --deep --strict "$dir/PocketFox.app"
  else
    cp "$target_dir/release/pocketfox-$client" "$dir/"
  fi
  if [[ "$platform" == macos-* ]]; then
    (cd "$stage" && ditto -c -k --sequesterRsrc --keepParent "$name" "$out/$name.zip")
    (cd "$out" && shasum -a 256 "$name.zip" > "$name.sha256")
  else
    tar -czf "$out/$name.tar.gz" -C "$stage" "$name"
    (cd "$out" && sha256sum "$name.tar.gz" > "$name.sha256")
  fi
done
