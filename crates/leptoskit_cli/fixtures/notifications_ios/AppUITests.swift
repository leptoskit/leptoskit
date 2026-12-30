import Foundation
import XCTest

/// Taps notifications the way a person does, in the simulator's Notification
/// Center, and reads what the app says it received. Each push is sent by the
/// runner, `examples/notifications_ios.rs`, when this test asks for it.
@MainActor
final class AppUITests: XCTestCase {
    private let app = XCUIApplication()
    private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func testPushWithTheAppOpen() throws {
        launchWithPushOn()
        try send("simctl/open")
        assertShows("Shown: open")
        try tapNotification("Check open")
        assertShows("Tapped: open at /checks/open")
    }

    func testPushWithTheAppInTheBackground() throws {
        launchWithPushOn()
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(springboard.wait(for: .runningForeground, timeout: 10))
        try send("simctl/background")
        try tapNotification("Check background")
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 20))
        assertShows("Tapped: background at /checks/background")
    }

    func testPushWithTheAppClosed() throws {
        launchWithPushOn()
        close()
        try send("simctl/closed")
        try tapNotification("Check closed")
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 30))
        assertShows("Tapped: closed at /checks/closed, which started the app")
    }

    /// The whole path, with the app closed: the runner prints this simulator's
    /// own token, and someone sends a push to it through Apple, from this Mac
    /// or another.
    func testRealPushWithTheAppClosed() throws {
        launchWithPushOn()

        // Without a network, or on a Mac that gets no tokens, the app says why.
        let line = app.staticTexts.matching(
            NSPredicate(format: "label MATCHES %@", "Token: .*|Push: Apple.*")
        ).firstMatch
        XCTAssertTrue(line.waitForExistence(timeout: 90), "Apple's answer about a device token")
        let label = line.label
        XCTAssertTrue(label.hasPrefix("Token: "), label)

        close()
        let parts = label.split(separator: " ")
        XCTAssertEqual(parts.count, 3, label)
        try send("token/\(parts[1])/\(parts[2])")
        try tapNotification("Check apple", arrivesWithin: __WAIT_SECONDS__)
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 30))
        assertShows("Tapped: apple at /checks/apple, which started the app")
        try send("seen/tapped")
    }

    /// Launches the app and turns notifications on, answering iOS's question
    /// the first time it is asked.
    private func launchWithPushOn() {
        app.launch()
        let turnOn = app.buttons["Turn on notifications"]
        XCTAssertTrue(turnOn.waitForExistence(timeout: 30))
        turnOn.tap()

        let allow = springboard.buttons["Allow"]

        if allow.waitForExistence(timeout: 5) { allow.tap() }

        let on = app.staticTexts.matching(
            NSPredicate(format: "label MATCHES %@", "Push: allowed|Token: .*|Push: Apple.*")
        ).firstMatch
        XCTAssertTrue(on.waitForExistence(timeout: 15), "notifications are allowed")
    }

    private func close() {
        app.terminate()
        XCTAssertTrue(app.wait(for: .notRunning, timeout: 10))
    }

    /// Finds the notification in Notification Center and taps it there. Its
    /// banner leaves after a few seconds, so tapping that would be a race; the
    /// banner only shortens the wait for it to arrive.
    private func tapNotification(_ title: String, arrivesWithin seconds: TimeInterval = 15) throws {
        let banner = notification(title)

        if banner.waitForExistence(timeout: seconds) {
            try send("seen/arrived")
            _ = banner.waitForNonExistence(timeout: 15)
        }

        let top = springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0))
        let bottom = springboard.coordinate(withNormalizedOffset: CGVector(dx: 0.2, dy: 0.8))
        top.press(forDuration: 0.1, thenDragTo: bottom)

        let listed = notification(title)

        // Ones that already showed as a banner can be further up the history.
        if !listed.waitForExistence(timeout: 5) { springboard.swipeUp() }

        XCTAssertTrue(listed.waitForExistence(timeout: 5), "\(title) is in Notification Center")
        try send("seen/listed")
        listed.tap()
    }

    /// A notification's own element, whose label is its app, age, and text.
    private func notification(_ title: String) -> XCUIElement {
        springboard.descendants(matching: .any).matching(
            NSPredicate(format: "label CONTAINS %@", title)
        ).firstMatch
    }

    private func assertShows(_ text: String) {
        XCTAssertTrue(app.staticTexts[text].waitForExistence(timeout: 20), text)
    }

    /// Tells the runner to push, or what this test sees, and waits until the
    /// runner has done its part.
    private func send(_ message: String) throws {
        let sent = expectation(description: message)
        let url = try XCTUnwrap(URL(string: "__SERVER__/\(message)"))
        URLSession.shared.dataTask(with: url) { data, response, error in
            let said = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
            XCTAssertNil(error)
            XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200, said)
            sent.fulfill()
        }.resume()
        wait(for: [sent], timeout: 60)
    }
}
