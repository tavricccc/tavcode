# tavcode for iPhone and iPad

A GPUI app plus the iOS features the chat interface will need. The current screens only exercise those features; the shared chat interface replaces them later.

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
- `tavcode-ios-screenshots-*`: what the simulator showed.

On a Mac with Xcode:

```sh
scripts/package.sh device
scripts/package.sh simulator
scripts/simulator-test.sh iphone "iPhone 17"
```

The version number and icon come from `apps/desktop`, like the Windows installer.

## Rules for new code

- Use `composer::NativeInput` for anything the user types into. GPUI 0.3 draws text but offers no selection handles, loupe or edit menu on iOS, and drops Delete at the start of a field.
- The UIKit editor covers whatever GPUI draws in the same place. Hide it while a dialog or menu overlaps it.
- Run `tavcode-ios-system` futures with `cx.spawn`. Running UIKit calls while GPUI is borrowed can call back into GPUI and panic.
- Save state on `LifecycleEvent::Background`. iOS usually ends a suspended app without warning.
- GPUI elements are invisible to UI tests. Mark tappable ones with `probe::frame`.
