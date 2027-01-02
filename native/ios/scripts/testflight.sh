#!/usr/bin/env bash
# Signs the unsigned device build for App Store Connect and uploads it to TestFlight.
#
#   testflight.sh build/device/tavcode-unsigned.ipa
#
# CERTIFICATE and PROFILE are the base64 .p12 and .mobileprovision, CERTIFICATE_PASSWORD opens the
# .p12. APPLE_ID and APPLE_APP_PASSWORD (an app-specific password) belong to the uploader.
set -euo pipefail

: "${1:?usage: testflight.sh <unsigned.ipa>}"
: "${CERTIFICATE:?}" "${CERTIFICATE_PASSWORD:?}" "${PROFILE:?}" "${APPLE_ID:?}" "${APPLE_APP_PASSWORD:?}"
export APPLE_APP_PASSWORD

ipa="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
work="$(mktemp -d)"
keychain="$work/signing.keychain-db"
cleanup() {
    security delete-keychain "$keychain" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

plist() { /usr/libexec/PlistBuddy -c "$1" "$2"; }

unzip -q "$ipa" -d "$work"
app="$work/Payload/tavcode.app"
printf %s "$PROFILE" | base64 --decode > "$app/embedded.mobileprovision"
security cms -D -i "$app/embedded.mobileprovision" > "$work/profile.plist"

# The profile must be for this app, or Apple refuses the upload with a much less clear message.
team="$(plist 'Print :TeamIdentifier:0' "$work/profile.plist")"
bundle="$(plist 'Print :CFBundleIdentifier' "$app/Info.plist")"
allowed="$(plist 'Print :Entitlements:application-identifier' "$work/profile.plist")"
[[ "$allowed" == "$team.$bundle" ]] || { echo "The profile is for $allowed, not $team.$bundle" >&2; exit 1; }

# The profile allows a wildcard keychain group. The app asks only for its own.
plutil -extract Entitlements xml1 -o "$work/app.entitlements" "$work/profile.plist"
plist 'Delete :keychain-access-groups' "$work/app.entitlements"
plist 'Add :keychain-access-groups array' "$work/app.entitlements"
plist "Add :keychain-access-groups:0 string $team.$bundle" "$work/app.entitlements"

keychain_password="$(uuidgen)"
security create-keychain -p "$keychain_password" "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
printf %s "$CERTIFICATE" | base64 --decode > "$work/certificate.p12"
security import "$work/certificate.p12" -k "$keychain" -P "$CERTIFICATE_PASSWORD" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" login.keychain-db
identity="$(security find-identity -v -p codesigning "$keychain" | awk '/Apple Distribution/ { print $2; exit }')"
[[ -n "$identity" ]] || { echo "No valid Apple Distribution identity in the certificate" >&2; exit 1; }

codesign --force --sign "$identity" --keychain "$keychain" --entitlements "$work/app.entitlements" \
    --generate-entitlement-der "$app"
codesign --verify --strict --verbose=2 "$app"

signed="$work/tavcode.ipa"
(cd "$work" && zip -qry "$signed" Payload)

altool() { xcrun altool "$@" --type ios --username "$APPLE_ID" --password @env:APPLE_APP_PASSWORD; }
altool --validate-app --file "$signed"
altool --upload-app --file "$signed"
