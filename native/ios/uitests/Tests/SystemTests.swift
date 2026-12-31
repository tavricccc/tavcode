import XCTest

final class SystemTests: AppTestCase {
    override func setUpWithError() throws {
        try super.setUpWithError()
        open("system")
    }

    func testFeaturesWithoutDialogs() {
        for feature in ["keychain", "decode_qr", "images", "haptics", "audio"] {
            XCTAssertEqual(run(feature).first, "done", feature)
        }
        // The simulator has no camera: these must fail politely.
        for feature in ["camera", "scan"] {
            XCTAssertEqual(run(feature).first, "failed", feature)
        }
        screenshot("system-results")
    }

    func testNotification() {
        var outcome = run("notify", timeout: 30) {
            let alert = self.springboard.alerts.firstMatch
            // A slow machine can take well over ten seconds to ask.
            if alert.waitForExistence(timeout: 60) {
                self.screenshot("notification-permission")
                alert.buttons.element(boundBy: 1).tap()
            }
        }
        // iOS can still refuse the first notification in the second after permission is given.
        if outcome.first == "failed", outcome.last?.contains("not authorized") == true {
            pause(3)
            outcome = run("notify", timeout: 30) { self.pause(1) }
        }
        XCTAssertEqual(outcome, ["done", "已送出"])
        let banner = springboard.descendants(matching: .any)
            .matching(identifier: "NotificationShortLookView").firstMatch
        XCTAssertTrue(banner.waitForExistence(timeout: 30))
        screenshot("notification-banner")
        banner.tap()
        wait("the tap") { self.text("notification_tap") == "thread-sample" }
    }

    func testPhotos() {
        let outcome = run("photos", timeout: 60) {
            // The first picker on a new simulator takes long to load.
            let photo = self.app.images.matching(
                NSPredicate(format: "identifier == 'PXGGridLayout-Info'")).firstMatch
            XCTAssertTrue(photo.waitForExistence(timeout: 120))
            self.pause(2)
            self.screenshot("photo-picker")
            // The picker runs in another process, so its photos never count as hittable.
            photo.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
            self.app.buttons.matching(
                NSPredicate(format: "label IN {'加入', '完成', 'Add'}")).firstMatch.tap()
        }
        XCTAssertEqual(outcome.first, "done")
        XCTAssertNotEqual(outcome.last, "已取消")
        screenshot("photo-result")
    }

    func testSaveThenPickFile() {
        let saved = run("save", timeout: 60) {
            // The first dialog on a new simulator takes long to load.
            let save = self.app.buttons.matching(
                NSPredicate(format: "label IN {'儲存', 'Save', '移動', 'Move'}")).firstMatch
            XCTAssertTrue(save.waitForExistence(timeout: 120))
            self.pause(2)
            self.screenshot("save-dialog")
            save.tap()
        }
        XCTAssertEqual(saved, ["done", "完成"])
        let picked = run("files", timeout: 60) {
            let file = self.app.cells.matching(
                NSPredicate(format: "label CONTAINS 'tavcode 測試'")).firstMatch
            // It can open on the recent files, which a new simulator does not fill.
            if !file.waitForExistence(timeout: 10) {
                let browse = self.app.buttons.matching(
                    NSPredicate(format: "label IN {'瀏覽', 'Browse'}")).firstMatch
                XCTAssertTrue(browse.waitForExistence(timeout: 60))
                browse.tap()
            }
            let device = self.app.cells.matching(
                NSPredicate(format: "label CONTAINS 'iPhone' OR label CONTAINS 'iPad'")).firstMatch
            if !file.waitForExistence(timeout: 10), device.exists { device.tap() }
            XCTAssertTrue(file.waitForExistence(timeout: 30))
            self.pause(2)
            self.screenshot("file-picker")
            file.tap()
            let open = self.app.buttons.matching(
                NSPredicate(format: "label IN {'打開', '開啟', 'Open'}")).firstMatch
            if open.waitForExistence(timeout: 5) { open.tap() }
        }
        XCTAssertEqual(picked.first, "done")
        XCTAssertTrue(picked.last?.contains("tavcode") ?? false, picked.description)
        screenshot("file-result")
    }

    func testShare() {
        point("share").tap()
        let sheet = app.otherElements["ActivityListView"].firstMatch
        XCTAssertTrue(sheet.waitForExistence(timeout: 30))
        pause(2)
        screenshot("share-sheet")
    }

    func testOpenURL() {
        XCTAssertEqual(run("url"), ["done", "完成"])
        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        XCTAssertTrue(safari.wait(for: .runningForeground, timeout: 20))
    }
}
