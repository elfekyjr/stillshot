#!/bin/zsh
set -euo pipefail
root="${0:A:h}"
version="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$root/Info.plist")"
destination="${1:-$root/build/Stillshot-$version.dmg}"
destination="${destination:A}"
if [[ -e "$destination" ]]; then
    print -u2 "Disk image already exists: $destination"
    exit 1
fi
mkdir -p "${destination:h}"
scratch="$(mktemp -d)"
trap 'rm -rf -- "$scratch"' EXIT
staging="$scratch/Stillshot"
mkdir -p "$staging"
STILLSHOT_ARCHS='arm64 x86_64' "$root/build.sh" "$staging/Stillshot.app"

build_utility() {
    local title="$1" id="$2"
    local bundle="$staging/$title.app"
    ditto "$staging/Stillshot.app" "$bundle"
    /usr/libexec/PlistBuddy -c "Set CFBundleIdentifier $id" -c "Set CFBundleName $title" "$bundle/Contents/Info.plist"
    codesign --force --sign - "$bundle"
    codesign --verify --strict "$bundle"
}

build_utility 'Install Stillshot' org.stillshot.Installer
build_utility 'Uninstall Stillshot' org.stillshot.Uninstaller
ln -s /Applications "$staging/Applications"
hdiutil create -format UDZO -volname Stillshot -srcfolder "$staging" "$destination"
