#!/bin/bash
# Run after cargo build --release. Only the staged copy of the executable is signed.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != Darwin ]]; then
    echo "Для сборки Drops.app требуется macOS." >&2
    exit 1
fi

binary="$PWD/target/release/drops"
output="$PWD/target/release/Drops.app"
bundle_id="local.drops.desktop"
if [[ ! -x "$binary" ]]; then
    echo "Сначала выполните cargo build --release." >&2
    exit 1
fi
version=$(awk -F'"' '/^version *=/ {print $2; exit}' Cargo.toml)
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Проверьте версию в Cargo.toml." >&2
    exit 1
fi

work=$(mktemp -d "$PWD/target/.macos-build.XXXXXX")
cleanup() {
    # Restore the old application if installation failed after moving it aside.
    if [[ -d "$work/previous" && ! -e "$output" ]]; then
        if [[ -L "$output" ]] || ! mv "$work/previous" "$output"; then
            echo "Не удалось восстановить Drops.app. Копия сохранена в $work/previous" >&2
            return 1
        fi
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
export TMPDIR="$work/"
export CLANG_MODULE_CACHE_PATH="$PWD/target/swift-module-cache"
export SWIFT_MODULE_CACHE_PATH="$CLANG_MODULE_CACHE_PATH"
app="$work/Drops.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$CLANG_MODULE_CACHE_PATH"
install -m 755 "$binary" "$contents/MacOS/drops"

cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>$bundle_id</string>
    <key>CFBundleName</key><string>Drops</string>
    <key>CFBundleDisplayName</key><string>Drops</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleExecutable</key><string>drops</string>
    <key>CFBundleIconFile</key><string>Drops.icns</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSFileQuarantineEnabled</key><true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
plutil -lint "$contents/Info.plist"

xcrun swiftc -module-cache-path "$CLANG_MODULE_CACHE_PATH" scripts/macos-icon.swift -o "$work/icon"
"$work/icon" "$work/Drops.iconset"
iconutil -c icns -o "$contents/Resources/Drops.icns" "$work/Drops.iconset"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict "$app"

# Keep the previous bundle only during replacement, without an indexable .app suffix.
if [[ -e "$output" || -L "$output" ]]; then
    if [[ -L "$output" || "$(plutil -extract CFBundleIdentifier raw -o - "$output/Contents/Info.plist" 2>/dev/null || true)" != "$bundle_id" ]]; then
        echo "Путь $output уже занят другим файлом или приложением." >&2
        exit 1
    fi
    mv "$output" "$work/previous"
fi
mv "$app" "$output"
echo "$output"
