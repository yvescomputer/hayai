#!/bin/bash
# Puts a program into an app bundle for the Mac: a name and icon in the Dock and Finder, notifications, and one thing to copy.
# mac-bundle.sh <program> <name> <identifier> [version] [icon.png, 1024 x 1024] [folder]
# It is signed for this Mac only. To give it to others, sign and notarise it with your own certificate:
#   codesign --force --options runtime --timestamp --sign "Developer ID Application: ..." Name.app
set -euo pipefail
[ $# -ge 3 ] || { sed -n '2,4s/^# //p' "$0"; exit 2; }
BIN=$1 NAME=$2 ID=$3 VERSION=${4:-0.1.0} ICON=${5:-} DIR=${6:-.}
APP="$DIR/$NAME.app"
xml() { sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g' <<<"$1"; }
NEW=$(mktemp -d); trap 'rm -rf "$NEW"' EXIT
mkdir -p "$NEW/Contents/MacOS" "$NEW/Contents/Resources" "$DIR"
cp "$BIN" "$NEW/Contents/MacOS/$NAME"
strip -x "$NEW/Contents/MacOS/$NAME" 2>/dev/null || true
printf 'APPL????' > "$NEW/Contents/PkgInfo"
if [ -n "$ICON" ]; then
    SET="$NEW/icon.iconset"; mkdir "$SET"
    for s in 16 32 128 256 512; do
        sips -z $s $s "$ICON" --out "$SET/icon_${s}x$s.png" >/dev/null
        sips -z $((s * 2)) $((s * 2)) "$ICON" --out "$SET/icon_${s}x$s@2x.png" >/dev/null
    done
    iconutil -c icns "$SET" -o "$NEW/Contents/Resources/icon.icns"; rm -r "$SET"
fi
cat > "$NEW/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key><string>$(xml "$NAME")</string>
	<key>CFBundleIdentifier</key><string>$(xml "$ID")</string>
	<key>CFBundleName</key><string>$(xml "$NAME")</string>
	<key>CFBundleDisplayName</key><string>$(xml "$NAME")</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleShortVersionString</key><string>$(xml "$VERSION")</string>
	<key>CFBundleVersion</key><string>$(xml "$VERSION")</string>
${ICON:+	<key>CFBundleIconFile</key><string>icon</string>
}	<key>LSMinimumSystemVersion</key><string>14.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSPrincipalClass</key><string>NSApplication</string>
	<key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
EOF
plutil -lint -s "$NEW/Contents/Info.plist"
codesign --force --sign - "$NEW" 2>/dev/null
# Only a bundle takes the place of an old one, nothing else.
[ ! -e "$APP" ] || [ -d "$APP/Contents" ] || { echo "$APP is in the way" >&2; exit 1; }
rm -rf "$APP"; mv "$NEW" "$APP"; chmod 755 "$APP"
echo "$APP"
