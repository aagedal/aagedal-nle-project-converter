#!/usr/bin/env bash
set -euo pipefail

# Package Aagedal NLE Project Converter as a macOS .app bundle (+ .zip and .dmg) in dist/.
#
# Usage:
#   ./scripts/package_macos.sh [--target <rust-triple>] [--skip-build] [--no-dmg] [--notarize-profile <profile>]
#
# Environment variables:
#   CODESIGN_IDENTITY   Optional Developer ID Application identity (defaults to ad-hoc "-")
#   NOTARY_PROFILE      Optional `xcrun notarytool` keychain profile name to notarize & staple .app/.zip/.dmg

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

TARGET=""
SKIP_BUILD=0
BUILD_DMG=1
NOTARY_PROFILE="${NOTARY_PROFILE:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --target)
      TARGET="${2:?missing value for --target}"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --no-dmg)
      BUILD_DMG=0
      shift
      ;;
    --notarize-profile)
      NOTARY_PROFILE="${2:?missing value for --notarize-profile}"
      shift 2
      ;;
    -h|--help)
      sed -n '3,12p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

VERSION="$(awk -F'"' '/^version[[:space:]]*=/{print $2; exit}' Cargo.toml)"
if [[ -z "$VERSION" ]]; then
  echo "Failed to extract workspace version from Cargo.toml" >&2
  exit 1
fi
SHORT_VERSION="${VERSION%%-*}"
APP_NAME="Aagedal NLE Project Converter"
BUNDLE_ID="me.aagedal.nle-project-converter"
GUI_BIN="aagedal-nle-converter"
CLI_BIN="nle-convert"
MCP_BIN="nle-mcp"

if [[ -n "$TARGET" ]]; then
  ARCH_LABEL="$TARGET"
  BIN_DIR="$ROOT_DIR/target/$TARGET/release"
  CARGO_TARGET_ARGS=(--target "$TARGET")
else
  ARCH_LABEL="macos-$(uname -m)"
  BIN_DIR="$ROOT_DIR/target/release"
  CARGO_TARGET_ARGS=()
fi

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "Building release binaries ($VERSION)..."
  cargo build --release -p nle-gui -p nle-cli -p nle-mcp ${CARGO_TARGET_ARGS[@]+"${CARGO_TARGET_ARGS[@]}"}
fi

if [[ ! -x "$BIN_DIR/$GUI_BIN" ]]; then
  echo "Expected GUI binary not found: $BIN_DIR/$GUI_BIN" >&2
  exit 1
fi
if [[ ! -x "$BIN_DIR/$CLI_BIN" ]]; then
  echo "Expected CLI binary not found: $BIN_DIR/$CLI_BIN" >&2
  exit 1
fi
if [[ ! -x "$BIN_DIR/$MCP_BIN" ]]; then
  echo "Expected MCP binary not found: $BIN_DIR/$MCP_BIN" >&2
  exit 1
fi

DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/$APP_NAME.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"

cp "$BIN_DIR/$GUI_BIN" "$MACOS_DIR/$GUI_BIN"
cp "$BIN_DIR/$CLI_BIN" "$MACOS_DIR/$CLI_BIN"
cp "$BIN_DIR/$MCP_BIN" "$MACOS_DIR/$MCP_BIN"
chmod +x "$MACOS_DIR/$GUI_BIN" "$MACOS_DIR/$CLI_BIN" "$MACOS_DIR/$MCP_BIN"
cp "$ROOT_DIR/assets/icons/icon.icns" "$RESOURCES_DIR/AppIcon.icns"
cp "$ROOT_DIR/LICENSE" "$RESOURCES_DIR/LICENSE"
cp "$ROOT_DIR/THIRD_PARTY_NOTICES.md" "$RESOURCES_DIR/THIRD_PARTY_NOTICES.md"

cat > "$CONTENTS_DIR/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleVersion</key>
  <string>${SHORT_VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${SHORT_VERSION}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleExecutable</key>
  <string>${GUI_BIN}</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.video</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>Licensed under GNU GPL v3.0 or later (GPL-3.0-or-later)</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Adobe Premiere Pro Project / Production</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>prproj</string><string>prodset</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>DaVinci Resolve Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>drp</string><string>drt</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Final Cut Pro XML</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>fcpxml</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Final Cut Pro Library / Bundle</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSTypeIsPackage</key>
      <true/>
      <key>CFBundleTypeExtensions</key>
      <array><string>fcpxmld</string><string>fcpbundle</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Avid Media Composer Project / Bin</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>avp</string><string>avb</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Kdenlive Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>kdenlive</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>FilmCraft Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>fcproj</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>OpenShot Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>osp</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Shotcut Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>mlt</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>OpenTimelineIO Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>otio</string><string>otioz</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>OpenTimelineIO Directory Bundle</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSTypeIsPackage</key>
      <true/>
      <key>CFBundleTypeExtensions</key>
      <array><string>otiod</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>CMX 3600 EDL</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>edl</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Advanced Authoring Format (AAF)</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>aaf</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>FCP7 XML (XMEML)</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>xml</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Universal NLE Project</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>nleproject</string><string>nleprojz</string></array>
    </dict>
  </array>
</dict>
</plist>
EOF

SIGN_ID="${CODESIGN_IDENTITY:--}"
echo "Signing app bundle with identity: $SIGN_ID"
if [[ "$SIGN_ID" == "-" ]]; then
  codesign --force --sign "-" "$MACOS_DIR/$CLI_BIN"
  codesign --force --sign "-" "$MACOS_DIR/$MCP_BIN"
  codesign --force --sign "-" "$MACOS_DIR/$GUI_BIN"
  codesign --force --sign "-" "$APP_DIR"
else
  # Sign inner executables first, then the outer .app bundle with Hardened Runtime + secure timestamp.
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$MACOS_DIR/$CLI_BIN"
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$MACOS_DIR/$MCP_BIN"
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$MACOS_DIR/$GUI_BIN"
  codesign --force --options runtime --timestamp --sign "$SIGN_ID" "$APP_DIR"
  codesign --verify --deep --strict --verbose=2 "$APP_DIR"
fi

ZIP_PATH="$DIST_DIR/aagedal-nle-project-converter-${VERSION}-${ARCH_LABEL}.zip"
rm -f "$ZIP_PATH"
ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$ZIP_PATH"

if [[ -n "$NOTARY_PROFILE" ]]; then
  if [[ "$SIGN_ID" == "-" ]]; then
    echo "Cannot notarize an ad-hoc signed app; set CODESIGN_IDENTITY to a Developer ID Application certificate." >&2
    exit 1
  fi
  echo "Submitting app archive for notarization (profile: $NOTARY_PROFILE)..."
  xcrun notarytool submit "$ZIP_PATH" --keychain-profile "$NOTARY_PROFILE" --wait
  echo "Stapling notarization ticket to $APP_DIR..."
  xcrun stapler staple "$APP_DIR"
  xcrun stapler validate "$APP_DIR"
  spctl --assess --type execute --verbose "$APP_DIR"
  # Re-archive the stapled .app bundle so the downloadable .zip carries the ticket.
  rm -f "$ZIP_PATH"
  ditto -c -k --sequesterRsrc --keepParent "$APP_DIR" "$ZIP_PATH"
fi
echo "Created $ZIP_PATH"

if [[ "$BUILD_DMG" -eq 1 ]]; then
  mkdir -p "$DIST_DIR"
  DMG_STAGE="$(mktemp -d "$DIST_DIR/.dmg-stage-${ARCH_LABEL}.XXXXXX")"
  DMG_PATH="$DIST_DIR/aagedal-nle-project-converter-${VERSION}-${ARCH_LABEL}.dmg"
  trap 'rm -rf "$DMG_STAGE"' EXIT
  rm -f "$DMG_PATH"
  ditto "$APP_DIR" "$DMG_STAGE/$APP_NAME.app"
  ln -s /Applications "$DMG_STAGE/Applications"
  hdiutil create \
    -volname "$APP_NAME" \
    -srcfolder "$DMG_STAGE" \
    -ov \
    -format UDZO \
    "$DMG_PATH"
  rm -rf "$DMG_STAGE"
  trap - EXIT
  if [[ "$SIGN_ID" != "-" ]]; then
    echo "Signing DMG with identity: $SIGN_ID"
    codesign --force --timestamp --sign "$SIGN_ID" "$DMG_PATH"
    codesign --verify --verbose=2 "$DMG_PATH"
  fi
  if [[ -n "$NOTARY_PROFILE" ]]; then
    echo "Submitting DMG for notarization (profile: $NOTARY_PROFILE)..."
    xcrun notarytool submit "$DMG_PATH" --keychain-profile "$NOTARY_PROFILE" --wait
    echo "Stapling notarization ticket to $DMG_PATH..."
    xcrun stapler staple "$DMG_PATH"
    xcrun stapler validate "$DMG_PATH"
  fi
  echo "Created $DMG_PATH"
fi
