import XCTest

/// Drives the app by coordinates it reports itself, because GPUI elements are
/// invisible to accessibility. See `src/probe.rs`.
class AppTestCase: XCTestCase {
    let app = XCUIApplication(bundleIdentifier: "dev.tav.tavcode")
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")

    private let environment = ProcessInfo.processInfo.environment
    private var probeFile: URL {
        URL(fileURLWithPath: environment["APP_DATA"]!).appendingPathComponent("Documents/probe.json")
    }

    override func setUpWithError() throws {
        continueAfterFailure = false
        try? FileManager.default.removeItem(at: probeFile)
        XCUIDevice.shared.orientation = .portrait
        app.launchEnvironment["TAVCODE_PROBE"] = "1"
        app.launch()
        wait("the first screen") { self.probe("frame.input") != nil }
    }

    override func tearDown() {
        if let run = testRun, run.totalFailureCount > 0 {
            screenshot("failed-\(name.filter { $0.isLetter || $0.isNumber })")
            print("probe:", (try? String(contentsOf: probeFile, encoding: .utf8)) ?? "none")
            print(app.debugDescription)
        }
        XCTAssertNotEqual(app.state, .notRunning, "the app crashed")
    }

    func probe(_ key: String) -> Any? {
        guard let data = try? Data(contentsOf: probeFile),
              let state = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return nil }
        return state[key]
    }

    func text(_ key: String) -> String { probe(key) as? String ?? "" }
    func number(_ key: String) -> Double { (probe(key) as? NSNumber)?.doubleValue ?? -1 }
    func flag(_ key: String) -> Bool { probe(key) as? Bool ?? false }
    func numbers(_ key: String) -> [Double] {
        (probe(key) as? [NSNumber])?.map(\.doubleValue) ?? []
    }

    func wait(
        _ what: String, timeout: TimeInterval = 15, file: StaticString = #filePath,
        line: UInt = #line, until condition: () -> Bool
    ) {
        let deadline = Date().addingTimeInterval(timeout)
        while !condition() {
            guard Date() < deadline else {
                return XCTFail("timed out waiting for \(what)", file: file, line: line)
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.1))
        }
    }

    func pause(_ seconds: TimeInterval) {
        RunLoop.current.run(until: Date().addingTimeInterval(seconds))
    }

    /// A point inside a reported element; `x` and `y` are fractions of it.
    func point(_ name: String, x: Double = 0.5, y: Double = 0.5) -> XCUICoordinate {
        wait("the position of \(name)") { self.numbers("frame.\(name)").count == 4 }
        let frame = numbers("frame.\(name)")
        return app.coordinate(withNormalizedOffset: .zero)
            .withOffset(CGVector(dx: frame[0] + frame[2] * x, dy: frame[1] + frame[3] * y))
    }

    func open(_ page: String) {
        point(page).tap()
        wait("page \(page)") { self.text("page") == page }
        pause(0.5)
    }

    /// Runs a feature and returns its final state and message.
    func run(_ feature: String, timeout: TimeInterval = 20, during: () -> Void = {}) -> [String] {
        point(feature).tap()
        during()
        let key = "feature.\(feature)"
        wait(feature, timeout: timeout) {
            ((self.probe(key) as? [String])?.first).map { $0 != "running" } ?? false
        }
        let outcome = probe(key) as? [String] ?? []
        print("feature", feature, outcome)
        return outcome
    }

    func screenshot(_ name: String) {
        let file = URL(fileURLWithPath: environment["SCREENSHOTS"]!).appendingPathComponent("\(name).png")
        XCTAssertNoThrow(try XCUIScreen.main.screenshot().pngRepresentation.write(to: file))
    }
}
