#!/bin/sh
# Builds target/release/waru.app with idb_companion inside, so iOS Simulator support needs
# nothing but Xcode on the user's Mac. The app runs waru-desktop; the `waru` command line
# tool is in Contents/MacOS too, where it finds the same idb_companion.
#
#   scripts/bundle-macos.sh                    # companion from Homebrew (brew install idb-companion)
#   IDB_COMPANION_DIR=/path/to/libexec scripts/bundle-macos.sh
#   CODESIGN_IDENTITY="Developer ID Application: …" scripts/bundle-macos.sh
set -eu
cd "$(dirname "$0")/.."

companion_dir=${IDB_COMPANION_DIR:-$(brew --prefix idb-companion 2>/dev/null)/libexec}
if [ ! -x "$companion_dir/idb_companion" ]; then
    echo "idb_companion not found in $companion_dir. Set IDB_COMPANION_DIR to its libexec folder." >&2
    exit 1
fi

cargo build --release -p waru-desktop -p waru-cli

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=target/release/waru.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/waru-desktop "$app/Contents/MacOS/waru-desktop"
cp target/release/waru "$app/Contents/MacOS/waru"
# The companion loads its Swift libraries and resource bundles relative to itself,
# so its whole libexec folder is copied as is.
cp -R "$companion_dir" "$app/Contents/Resources/idb"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>waru.</string>
    <key>CFBundleDisplayName</key><string>waru.</string>
    <key>CFBundleIdentifier</key><string>dev.waru.desktop</string>
    <key>CFBundleExecutable</key><string>waru-desktop</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

identity=${CODESIGN_IDENTITY:--}
# Sign inside out: the companion's executables and libraries, then the app.
find "$app/Contents/Resources/idb" -type f \( -perm -u+x -o -name '*.dylib' \) -print0 |
    xargs -0 codesign --force --options runtime --timestamp=none --sign "$identity"
codesign --force --options runtime --timestamp=none --sign "$identity" "$app/Contents/MacOS/waru"
codesign --force --options runtime --timestamp=none --sign "$identity" "$app"

echo "Built $app (idb_companion from $companion_dir)"
