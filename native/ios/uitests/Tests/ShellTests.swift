import XCTest

final class ShellTests: AppTestCase {
    func testPagesAndRotation() {
        for page in ["native", "gpui", "system"] {
            open(page)
            screenshot("shell-\(page)")
        }
        let portrait = numbers("window")
        XCUIDevice.shared.orientation = .landscapeLeft
        wait("landscape") { self.numbers("window").first == portrait.last }
        pause(1)
        screenshot("shell-landscape")
        open("native")
        point("input").tap()
        wait("the keyboard") { self.number("keyboard.height") > 0 }
        pause(1)
        screenshot("shell-landscape-keyboard")
        XCUIDevice.shared.orientation = .portrait
        wait("portrait") { self.numbers("window").first == portrait.first }
    }

    func testLifecycle() {
        XCUIDevice.shared.press(.home)
        wait("background") { (self.probe("lifecycle") as? [String])?.contains("Background") ?? false }
        app.activate()
        wait("foreground") {
            let events = self.probe("lifecycle") as? [String] ?? []
            guard let background = events.lastIndex(of: "Background") else { return false }
            return events[background...].contains("Foreground") && events.last == "Active"
        }
        print("lifecycle", probe("lifecycle") ?? "none")
    }
}
