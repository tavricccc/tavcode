# tavcode for iPhone and iPad

The device build opens the same GPUI `TavcodeApp` as Windows. First launch offers QR scanning and manual pairing. Subsequent launches show the group cache while the phone verifies saved computers in parallel using credentials from Keychain. The phone never starts a local daemon. Phones and upright iPads show it as pages and bottom sheets, after the PWA (`client-ui/src/ui/phone`). From 900 points of width it shows the desktop layout.

The simulator also contains a system test shell. Only the system and input tests launch it with `TAVCODE_PROBE`. `ClientTests` opens the normal app, checks the guide and back button, rotates the display and brings the app back to the foreground. Look for `client-*.png` in the iPhone and iPad screenshot artifacts.

| Path | Contents |
| --- | --- |
| `src/` | App entry point, test screens, and `composer.rs`, which places the UIKit text editor inside a GPUI layout |
| `system/` | iOS features as plain Rust, without GPUI or other tavcode crates |
| `app/` | `Info.plist`, icon and launch screen descriptions, simulator entitlements |
| `scripts/` | Packaging and simulator tests |
| `uitests/` | XCUITest suite that drives the app through the real keyboard and system dialogs |

## Building

Every build runs in the `iOS` GitHub Actions workflow, which needs no Apple account.

- `tavcode-ios-unsigned-ipa`: the device build. Sign it with your own Apple ID using a sideloading tool.
- `tavcode-ios-simulator` contains the app for x86sim. Pushes to `tavcode/pure-hill` only build the two artifacts. Run the workflow manually for XCTest and `tavcode-ios-screenshots-*`.

Generate an invitation in Settings → Devices on a group computer. Scan the QR code or
enter its URL and eight-digit code. Keep the inviting computer online until the
other computers have appeared and connected at least once. The phone can then
reconnect to them directly. On a network change it probes saved routes again and
resumes subscriptions from the last received sequence number.

Leaving clears local pairing credentials and the conversation cache. If the phone
is offline, remove its entry on a computer to revoke its server-side credentials.
Older installations with a shared token need a new invitation for individual revocation.

On a Mac with Xcode:

```sh
scripts/package.sh device
scripts/package.sh simulator
scripts/simulator-test.sh iphone "iPhone 17"
```

The version number and icon come from `native/desktop`, like the Windows installer.

## Rules for new code

- Use `composer::NativeInput` for anything the user types into. GPUI 0.3 draws text but offers no selection handles, loupe or edit menu on iOS, and drops Delete at the start of a field.
- The UIKit editor covers whatever GPUI draws in the same place. Hide it while a dialog or menu overlaps it.
- Run `tavcode-ios-system` futures with `cx.spawn`. Running UIKit calls while GPUI is borrowed can call back into GPUI and panic.
- Save state on `LifecycleEvent::Background`. iOS usually ends a suspended app without warning.
- GPUI elements are invisible to UI tests. Use `probe::frame` only in the simulator test shell. Check the normal client through screenshots and gestures.
