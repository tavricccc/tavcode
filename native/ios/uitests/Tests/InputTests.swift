import XCTest

/// The same checks run against UIKit's editor and the one GPUI draws, using
/// the real software keyboard.
class InputTests: AppTestCase {
    var page: String { "native" }

    override func setUpWithError() throws {
        try super.setUpWithError()
        open(page)
        point("input").tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 40))
        pause(1)
    }

    private var content: String { text("\(page).text") }
    private var keyboard: XCUIElement { app.keyboards.firstMatch }

    /// Letters are shown in upper case while shift is on.
    private func key(_ label: String) -> XCUIElement {
        keyboard.keys.matching(NSPredicate(format: "label ==[c] %@", label)).firstMatch
    }

    /// The globe sits below the keyboard, outside its element.
    /// Quick taps walk the list; a single one returns to the keyboard used before.
    private func nextKeyboard(taps: Int = 1) {
        let globe = app.buttons.matching(
            NSPredicate(format: "label IN {'下一個鍵盤', 'Next keyboard'}")).firstMatch
        XCTAssertTrue(globe.waitForExistence(timeout: 40))
        globe.tap(withNumberOfTaps: taps, numberOfTouches: 1)
        // A new simulator explains the globe once, covering the keys.
        let introduction = app.buttons.matching(
            NSPredicate(format: "label IN {'繼續', 'Continue'}")).firstMatch
        if introduction.waitForExistence(timeout: 2) { introduction.tap() }
        pause(1)
    }

    private enum Layout { case english, zhuyin, pinyin }

    /// Pinyin has the keys of the English keyboard and a Chinese return key.
    private var layout: Layout {
        if key("ㄋ").exists { return .zhuyin }
        return keyboard.buttons["換行"].exists ? .pinyin : .english
    }

    private func use(_ wanted: Layout) {
        for taps in 1...5 where layout != wanted { nextKeyboard(taps: taps) }
        XCTAssertEqual(layout, wanted)
    }

    private func type(_ keys: [String]) {
        for label in keys {
            XCTAssertTrue(key(label).waitForExistence(timeout: 40))
            key(label).tap()
            pause(0.15)
        }
    }

    private var space: XCUIElement {
        keyboard.keys.matching(
            NSPredicate(format: "label IN {'空格', 'space'} OR identifier == 'space'")).firstMatch
    }

    private func pressReturn() {
        keyboard.buttons.matching(
            NSPredicate(format: "label IN {'換行', 'return', 'Return', '傳送'} OR identifier == 'Return'")
        ).firstMatch.tap()
    }

    private func pressDelete() {
        keyboard.keys.matching(
            NSPredicate(format: "label IN {'刪除', 'delete'} OR identifier == 'delete'")).firstMatch.tap()
    }

    /// Types a word and a space. Until then the keyboard may still have a correction waiting,
    /// which it applies on the next tap and moves the caret back to the end.
    private func typeSettledWord() {
        type(["h", "i"])
        space.tap()
        wait("text") { self.content.lowercased() == "hi " }
        pause(1)
    }

    func testZhuyinComposition() {
        use(.zhuyin)
        type(["ㄋ", "ㄧ", "三聲、"])
        wait("composition") { self.flag("\(self.page).composing") }
        screenshot("\(page)-zhuyin-composing")
        print("composing text", content)
        let candidate = app.cells.matching(NSPredicate(format: "label BEGINSWITH '你'")).firstMatch
        XCTAssertTrue(candidate.waitForExistence(timeout: 5))
        candidate.tap()
        wait("你") { self.content == "你" }
        XCTAssertFalse(flag("\(page).composing"))
        screenshot("\(page)-zhuyin-committed")
    }

    func testPinyinComposition() {
        use(.pinyin)
        print(keyboard.debugDescription)
        screenshot("\(page)-pinyin-keyboard")
        for letter in ["n", "i"] {
            key(letter).tap()
            pause(0.2)
        }
        wait("composition") { self.flag("\(self.page).composing") }
        screenshot("\(page)-pinyin-composing")
        let candidate = app.cells.matching(NSPredicate(format: "label BEGINSWITH '你'")).firstMatch
        XCTAssertTrue(candidate.waitForExistence(timeout: 5))
        candidate.tap()
        wait("你") { self.content == "你" }
    }

    func testReturnInsertsNewline() {
        use(.english)
        type(["o", "k"])
        pressReturn()
        wait("a newline") { self.content.hasSuffix("\n") }
        print("after return", content.debugDescription)
        screenshot("\(page)-return")
    }

    func testAutocorrect() {
        use(.english)
        type(["t", "e", "h"])
        pause(1)
        screenshot("\(page)-autocorrect-pending")
        space.tap()
        wait("the correction") { self.content.lowercased() == "the " }
        screenshot("\(page)-autocorrect")
    }

    func testDeleteAtStart() {
        use(.english)
        typeSettledWord()
        point("start").tap()
        wait("the caret at the start") { self.numbers("\(self.page).selection") == [0, 0] }
        let edits = number("gpui.edits")
        pressDelete()
        pause(1)
        XCTAssertEqual(content.lowercased(), "hi ")
        checkDeleteAtStart(editsBefore: edits)
    }

    func checkDeleteAtStart(editsBefore: Double) {
        XCTAssertEqual(number("native.deletes_at_start"), 1)
    }

    func testSelection() {
        use(.english)
        typeSettledWord()
        // iOS answers taps on a word it has just corrected, here "Hi", to offer the original.
        // They may never reach the app, so this selects a word typed as it stands.
        type(["t", "h", "e", "r", "e"])
        space.tap()
        wait("both words") { self.content.lowercased() == "hi there " }
        pause(1)
        let word = point("input", x: 0, y: 0).withOffset(CGVector(dx: 52, dy: 28))
        word.doubleTap()
        wait("a selection") { self.numbers("\(self.page).selection") == [3, 8] }
        pause(1)
        screenshot("\(page)-selection")
        let menu = app.menuItems.firstMatch.waitForExistence(timeout: 3)
        print("edit menu", page, menu)
        checkEditMenu(shown: menu)
        word.press(forDuration: 1.2)
        pause(0.5)
        screenshot("\(page)-long-press")
        type(["o"])
        pause(0.5)
        print("typed over selection", content)
    }

    func checkEditMenu(shown: Bool) {
        XCTAssertTrue(shown)
    }
}

final class GpuiInputTests: InputTests {
    override var page: String { "gpui" }

    // GPUI 0.3 cannot report either of these; the tests record that, so an
    // upgrade that changes it shows up.
    override func checkDeleteAtStart(editsBefore: Double) {
        XCTAssertEqual(number("gpui.edits"), editsBefore)
    }

    override func checkEditMenu(shown: Bool) {
        XCTAssertFalse(shown)
    }
}
