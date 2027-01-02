#!/usr/bin/env bash
# Builds the app bundle. Runs on macOS with Xcode.
#
#   package.sh device      build/device/tavcode-unsigned.ipa
#   package.sh simulator   build/simulator/tavcode.app
#
# PROFILE overrides the Cargo profile, BUILD_NUMBER the bundle version.
set -euo pipefail

export IPHONEOS_DEPLOYMENT_TARGET=16.0

kind="${1:-}"
case "$kind" in
    device) target=aarch64-apple-ios sdk=iphoneos platform=iPhoneOS profile="${PROFILE:-release}" ;;
    simulator) target=aarch64-apple-ios-sim sdk=iphonesimulator platform=iPhoneSimulator profile="${PROFILE:-lab}" ;;
    *) echo "usage: package.sh device|simulator" >&2; exit 2 ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)"
desktop="$root/../desktop"
output="$root/build/$kind"
app="$output/tavcode.app"
assets="$output/Assets.xcassets"

cd "$root"
cargo build --locked --profile "$profile" --target "$target" --bin tavcode-ios

rm -rf "$output"
mkdir -p "$app" "$assets/AppIcon.appiconset" "$assets/LaunchLogo.imageset" "$assets/LaunchBackground.colorset"
cp "target/$target/$profile/tavcode-ios" "$app/tavcode-ios"
cp app/Info.plist "$app/Info.plist"

# Icons and launch screen
swift scripts/icon.swift "$desktop/assets/icon.png" "$assets/AppIcon.appiconset/icon.png"
sips --resampleHeightWidth 288 288 "$desktop/assets/icon.png" --out "$assets/LaunchLogo.imageset/logo.png" >/dev/null
cp app/AppIcon.json "$assets/AppIcon.appiconset/Contents.json"
cp app/LaunchLogo.json "$assets/LaunchLogo.imageset/Contents.json"
cp app/LaunchBackground.json "$assets/LaunchBackground.colorset/Contents.json"
xcrun actool "$assets" --compile "$app" --platform "$sdk" \
    --minimum-deployment-target "$IPHONEOS_DEPLOYMENT_TARGET" \
    --target-device iphone --target-device ipad --app-icon AppIcon \
    --output-partial-info-plist "$output/icons.plist" --output-format human-readable-text

plist() { /usr/libexec/PlistBuddy -c "$1" "$app/Info.plist"; }
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$desktop/Cargo.toml" | head -n 1)"
[[ -n "$version" ]] || { echo "No version in $desktop/Cargo.toml" >&2; exit 1; }
plist "Merge $output/icons.plist"
plist "Set :CFBundleShortVersionString $version"
plist "Set :CFBundleVersion ${BUILD_NUMBER:-1}"
plist "Add :MinimumOSVersion string $IPHONEOS_DEPLOYMENT_TARGET"
plist "Add :CFBundleSupportedPlatforms array"
plist "Add :CFBundleSupportedPlatforms:0 string $platform"
plist "Add :DTPlatformName string $sdk"
plist "Add :DTSDKName string $sdk$(xcrun --sdk "$sdk" --show-sdk-version)"
plutil -convert binary1 "$app/Info.plist"

if [[ "$kind" == simulator ]]; then
    codesign --force --sign - "$app"
    echo "$app"
    exit
fi

mkdir "$output/Payload"
mv "$app" "$output/Payload/"
(cd "$output" && zip -qry tavcode-unsigned.ipa Payload)
echo "$output/tavcode-unsigned.ipa"
