import XCTest

/// Exercise the regular client from outside the app. Don't inherit AppTestCase:
/// it launches a different root view and relies on the probe file.
final class ClientTests: XCTestCase {
    private let app = XCUIApplication(bundleIdentifier: "dev.tav.tavcode")

    func testUnpairedLaunchAndRotation() throws {
        continueAfterFailure = false
        XCUIDevice.shared.orientation = .portrait
        defer { XCUIDevice.shared.orientation = .portrait }
        app.launch()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        let welcome = try capture("client-welcome")

        // The help button is below the scan and manual actions. GPUI draws
        // these directly into the Metal layer, without UIKit subviews.
        let center = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        center.withOffset(CGVector(dx: 0, dy: 94)).tap()
        let help = try capture("client-help")
        XCTAssertNotEqual(welcome, help, "Tapping the pairing guide did not change the content")
        center.withOffset(CGVector(dx: 0, dy: 98)).tap()
        let back = try capture("client-return")
        XCTAssertEqual(welcome, back, "The back button did not restore the welcome screen")

        XCUIDevice.shared.orientation = .landscapeLeft
        _ = try capture("client-landscape")
        XCTAssertGreaterThan(app.frame.width, app.frame.height)
        XCUIDevice.shared.press(.home)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 15))
        _ = try capture("client-resumed")
    }

    /// Compare the central content only. The system clock, home indicator,
    /// and screenshot metadata can change between otherwise identical frames.
    private func capture(_ name: String) throws -> [UInt8] {
        RunLoop.current.run(until: Date().addingTimeInterval(1))
        let shot = XCUIScreen.main.screenshot()
        let directory = try XCTUnwrap(ProcessInfo.processInfo.environment["SCREENSHOTS"])
        try shot.pngRepresentation.write(to: URL(fileURLWithPath: directory)
            .appendingPathComponent("\(name).png"))
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 15))
        let image = try XCTUnwrap(shot.image.cgImage)
        let side = min(image.width, image.height) / 2
        let area = CGRect(x: (image.width - side) / 2, y: (image.height - side) / 2,
                          width: side, height: side)
        let middle = try XCTUnwrap(image.cropping(to: area))
        var pixels = [UInt8](repeating: 0, count: 128 * 128)
        try pixels.withUnsafeMutableBytes { buffer in
            let context = try XCTUnwrap(CGContext(data: buffer.baseAddress, width: 128, height: 128,
                bitsPerComponent: 8, bytesPerRow: 128, space: CGColorSpaceCreateDeviceGray(),
                bitmapInfo: CGImageAlphaInfo.none.rawValue))
            context.draw(middle, in: CGRect(x: 0, y: 0, width: 128, height: 128))
        }
        XCTAssertGreaterThan(Int(pixels.max()!) - Int(pixels.min()!), 40, "Empty GPUI content")
        return pixels
    }
}
