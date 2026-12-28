import XCTest

// What somebody does with a sign-in link on an iPhone, up to an app that opens from the icon.
final class IconTests: XCTestCase {
	let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
	let home = XCUIApplication(bundleIdentifier: "com.apple.springboard")
	let added = XCUIApplication(bundleIdentifier: "com.apple.webapp")
	let settings = ProcessInfo.processInfo.environment
	var pictures = 0

	func picture(_ name: String) {
		pictures += 1
		let file = URL(fileURLWithPath: settings["SHOTS"]!).appendingPathComponent(String(format: "%02d-%@.png", pictures, name))
		try? XCUIScreen.main.screenshot().pngRepresentation.write(to: file)
	}

	func press(_ element: XCUIElement, _ name: String) {
		if !element.waitForExistence(timeout: 40) {
			picture("no " + name)
			XCTFail("There is no " + name)
			return
		}
		element.tap()
	}

	func testIconSignsIn() {
		continueAfterFailure = false
		XCUIDevice.shared.system.open(URL(string: settings["LINK"]!)!)
		let signIn = safari.webViews.buttons["Sign in"].firstMatch
		XCTAssert(signIn.waitForExistence(timeout: 60))
		// A new Safari explains its menu, on top of the page.
		let tip = safari.buttons["xmark.circle.fill"].firstMatch
		if tip.waitForExistence(timeout: 5) { tip.tap() }
		picture("sign-in")
		press(signIn, "Sign in")
		press(safari.webViews.links["Show me how"].firstMatch, "card on Home")
		XCTAssert(safari.webViews.textFields["Sign-in link"].firstMatch.waitForExistence(timeout: 40))
		picture("steps")

		press(safari.buttons["MoreMenuButton"].firstMatch, "menu of Safari")
		press(safari.buttons["Share"].firstMatch, "Share")
		let add = safari.descendants(matching: .any).matching(NSPredicate(format: "label == 'Add to Home Screen'")).firstMatch
		let more = safari.descendants(matching: .any).matching(NSPredicate(format: "label == 'View More'")).firstMatch
		_ = add.waitForExistence(timeout: 5)
		for _ in 0..<4 where !(add.exists && add.isHittable) {
			if more.exists && more.isHittable { more.tap() } else { safari.swipeUp() }
			sleep(2)
		}
		press(add, "Add to Home Screen")
		let name = safari.buttons["Add"].firstMatch
		_ = name.waitForExistence(timeout: 20)
		picture("add")
		press(name, "Add")

		let icon = home.icons["Lambda"].firstMatch
		_ = icon.waitForExistence(timeout: 20)
		for _ in 0..<4 where !(icon.exists && icon.isHittable) {
			home.swipeLeft()
			sleep(1)
		}
		press(icon, "icon")
		let app = added.webViews.links["Test"].firstMatch
		XCTAssert(app.waitForExistence(timeout: 40), "The icon did not sign in")
		picture("opened")

		// Its link is spent now, and it still starts with it.
		added.terminate()
		home.activate()
		press(icon, "icon")
		press(app, "app")
		XCTAssert(added.webViews.webViews.firstMatch.waitForExistence(timeout: 40) || added.webViews.buttons["Back"].firstMatch.exists)
		sleep(3)
		picture("app")
	}
}
