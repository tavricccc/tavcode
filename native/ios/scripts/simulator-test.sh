#!/usr/bin/env bash
# Installs build/simulator/tavcode.app, checks that it stays alive, then drives
# it with the UI tests. Screenshots go to build/screenshots/<name>.
#
#   simulator-test.sh <name> <device> [xcodebuild -only-testing value...]
set -euo pipefail

name="$1" device="$2"
shift 2
bundle=dev.tav.tavcode
root="$(cd "$(dirname "$0")/.." && pwd)"
shots="$root/build/screenshots/$name"
mkdir -p "$shots"

newest_runtime() {
    xcrun simctl list runtimes -j | python3 -c '
import json, sys
found = [r for r in json.load(sys.stdin)["runtimes"] if r["isAvailable"] and r["platform"] == "iOS"]
print(max(found, key=lambda r: [int(n) for n in r["version"].split(".")])["identifier"])'
}

# A runner that has just started sometimes refuses the device ("Incompatible device") although
# the same image accepts it elsewhere. Look again for a minute, and show what it offers.
id=""
for attempt in 1 2 3 4 5 6 7; do
    runtime="$(newest_runtime)" || runtime=""
    if [ -n "$runtime" ] && id="$(xcrun simctl create "tavcode-$name" "$device" "$runtime")"; then
        break
    fi
    id=""
    echo "Attempt $attempt: no $device on ${runtime:-any iOS runtime}" >&2
    xcrun simctl list runtimes >&2 || true
    [ "$attempt" = 7 ] || sleep 10
done
if [ -z "$id" ]; then
    echo "The simulator could not be created" >&2
    exit 1
fi
trap 'xcrun simctl delete "$id" || true' EXIT
echo "$device on $runtime"

defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false
xcrun simctl bootstatus "$id" -b >/dev/null
set_global() { xcrun simctl spawn "$id" defaults write .GlobalPreferences "$@"; }
set_global AppleLanguages -array zh-Hant-TW en-TW
set_global AppleLocale zh_TW
set_global AppleKeyboards -array 'en_US@sw=QWERTY;hw=Automatic' 'zh_Hant-Zhuyin@sw=Zhuyin;hw=Automatic' 'zh_Hant-Pinyin@sw=Pinyin-Traditional;hw=Automatic'
set_global AppleKeyboardsExpanded -int 1
xcrun simctl spawn "$id" defaults write com.apple.keyboard.preferences DidShowContinuousPathIntroduction -bool true
xcrun simctl shutdown "$id"
xcrun simctl bootstatus "$id" -b >/dev/null
xcrun simctl status_bar "$id" override --time 9:41 --batteryState charged --batteryLevel 100 --wifiBars 3

xcrun simctl install "$id" "$root/build/simulator/tavcode.app"
xcrun simctl privacy "$id" grant microphone "$bundle"

# Smoke test: a crash on launch fails here, before the slower UI tests.
xcrun simctl launch --stdout="$shots/stdout.txt" --stderr="$shots/stderr.txt" "$id" "$bundle"
sleep 8
xcrun simctl io "$id" screenshot "$shots/00-launch.png"
# Read in full first: grep -q would close the pipe early and look like a crash.
running="$(xcrun simctl spawn "$id" launchctl list)"
if ! grep -q "$bundle" <<<"$running"; then
    echo "The app crashed after launch" >&2
    cat "$shots/stderr.txt" >&2
    find ~/Library/Logs/DiagnosticReports -name 'tavcode-ios*' -exec head -c 20000 {} + >&2
    exit 1
fi
xcrun simctl terminate "$id" "$bundle"

data="$(xcrun simctl get_app_container "$id" "$bundle" data)"
only=()
for test in "$@"; do only+=("-only-testing:$test"); done
TEST_RUNNER_APP_DATA="$data" TEST_RUNNER_SCREENSHOTS="$shots" \
    xcodebuild test -project "$root/uitests/UITests.xcodeproj" -scheme UITests \
    -destination "id=$id" -derivedDataPath "$root/build/uitests" \
    -parallel-testing-enabled NO "${only[@]}"
