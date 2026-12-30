import XCTest

/// The same checks run against UIKit's editor and the one GPUI draws, using
/// the real software keyboard.
class InputTests: AppTestCase {
    var page: String { "native" }

    override func setUpWithError() throws {
        try super.setUpWithError()
        open(page)
        point("input").tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 15))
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
        app.buttons.matching(
            NSPredicate(format: "label IN {'下一個鍵盤', 'Next keyboard'}")).firstMatch
            .tap(withNumberOfTaps: taps, numberOfTouches: 1)
        // A new simulator explains the globe once, covering the keys.
        let introduction = app.buttons.matching(
            NSPredicate(format: "label IN {'繼續', 'Continue'}")).firstMatch
        if introduction.waitForExistence(timeout: 2) { introduction.tap() }
        pause(1)
    }

    /// Pinyin has the Latin keys of the English keyboard and a Chinese return key.
    private var isPinyin: Bool {
        key("q").exists && keyboard.buttons["換行"].exists
    }

    private func switchKeyboard(until label: String) {
        for _ in 0..<4 {
            if key(label).waitForExistence(timeout: 2) { return }
            nextKeyboard()
        }
        XCTFail("no keyboard has the key \(label)")
    }

    private func type(_ keys: [String]) {
        for label in keys {
            key(label).tap()
            pause(0.15)
        }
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

    func testZhuyinComposition() {
        switchKeyboard(until: "ㄋ")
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
        for taps in 1...4 where !isPinyin { nextKeyboard(taps: taps) }
        XCTAssertTrue(isPinyin, "no pinyin keyboard")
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
        switchKeyboard(until: "o")
        type(["o", "k"])
        pressReturn()
        wait("a newline") { self.content.hasSuffix("\n") }
        print("after return", content.debugDescription)
        screenshot("\(page)-return")
    }

    func testAutocorrect() {
        switchKeyboard(until: "t")
        let space = keyboard.keys.matching(
            NSPredicate(format: "label IN {'空格', 'space'} OR identifier == 'space'")).firstMatch
        type(["t", "e", "h"])
        pause(1)
        screenshot("\(page)-autocorrect-pending")
        space.tap()
        pause(1)
        screenshot("\(page)-autocorrect")
        XCTAssertEqual(content.lowercased(), "the ")
    }

    func testDeleteAtStart() {
        switchKeyboard(until: "o")
        type(["o", "k"])
        wait("text") { self.content.lowercased() == "ok" }
        point("start").tap()
        wait("the caret at the start") { self.numbers("\(self.page).selection") == [0, 0] }
        let edits = number("gpui.edits")
        pressDelete()
        pause(1)
        XCTAssertEqual(content.lowercased(), "ok")
        checkDeleteAtStart(editsBefore: edits)
    }

    func checkDeleteAtStart(editsBefore: Double) {
        XCTAssertEqual(number("native.deletes_at_start"), 1)
    }

    func testSelection() {
        switchKeyboard(until: "o")
        type(["o", "k"])
        wait("text") { self.content.lowercased() == "ok" }
        let word = point("input", x: 0, y: 0).withOffset(CGVector(dx: 26, dy: 28))
        word.doubleTap()
        wait("a selection") { self.numbers("\(self.page).selection") == [0, 2] }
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
