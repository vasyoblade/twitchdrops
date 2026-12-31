#!/bin/bash
# Run after packaging the signed app and rendering both background sizes.
set -euo pipefail
cd "$(dirname "$0")/../target/release"

image=Drops-macOS-universal.dmg
executable=Drops.app/Contents/MacOS/drops
icon=Drops.app/Contents/Resources/Drops.icns
for input in "$executable" "$icon" installer.png installer@2x.png; do
    if [[ ! -s "$input" ]]; then
        echo "Не найден файл target/release/$input" >&2
        exit 1
    fi
done

work=$(mktemp -d "$PWD/.drops-dmg.XXXXXXXX")
volume="$work/volume"
mounted=false
cleanup() {
    if [[ "$mounted" == true ]]; then
        hdiutil detach "$volume" || hdiutil detach -force "$volume"
    fi
    # Never recurse into the mount point, even after a failed verification.
    if [[ -d "$volume" ]]; then
        rmdir "$volume"
    fi
    rm -f "$work/$image" "$work/$image.sha256"
    rmdir "$work"
}
trap cleanup EXIT

dmgbuild -s ../../scripts/dmg-settings.py Drops "$work/$image"
hdiutil verify "$work/$image"
mkdir "$volume"
hdiutil attach -nobrowse -readonly -mountpoint "$volume" "$work/$image"
mounted=true
if [[ ! -s "$volume/.DS_Store" || ! -s "$volume/.background.tiff" ]]; then
    echo "В образе отсутствуют настройки Finder или фон установщика." >&2
    exit 1
fi
if [[ ! -L "$volume/Applications" || "$(readlink "$volume/Applications")" != /Applications ]]; then
    echo "Не найдена ссылка на /Applications." >&2
    exit 1
fi
cmp "$icon" "$volume/.VolumeIcon.icns"
codesign --verify --strict --all-architectures "$volume/Drops.app"
cmp "$executable" "$volume/$executable"
hdiutil detach "$volume"
mounted=false

# Publish only the verified image. Its checksum must contain just the basename.
(cd "$work" && shasum -a 256 "$image" > "$image.sha256")
mv "$work/$image" "$work/$image.sha256" .
echo "$PWD/$image"
