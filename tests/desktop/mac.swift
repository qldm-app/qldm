// Lists the windows of a program and sends keys, for mac.mjs.
//
//   mac windows NAME        the visible windows of the programs with this name, as JSON
//   mac icons PID          its icons in the menu bar, as JSON (needs the permission below)
//   mac read PICTURE       the texts in a picture
//   mac key CODE [cmd]      presses a key
//   mac click X Y [right]   clicks at a point of the screen
//   mac handler ADDRESS     the application that opens this address
//   mac trusted             whether this program may send keys and clicks

import AppKit
import Vision

func windows(of name: String) -> [[String: Any]] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    let all = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] ?? []
    return all.compactMap { w in
        guard let owner = w[kCGWindowOwnerName as String] as? String, owner.hasPrefix(name),
            let bounds = w[kCGWindowBounds as String] as? [String: Double]
        else { return nil }
        return [
            "owner": owner, "pid": w[kCGWindowOwnerPID as String] ?? 0, "id": w[kCGWindowNumber as String] ?? 0,
            "level": w[kCGWindowLayer as String] ?? 0,
            "x": bounds["X"] ?? 0, "y": bounds["Y"] ?? 0, "width": bounds["Width"] ?? 0, "height": bounds["Height"] ?? 0,
        ]
    }
}

/// Since macOS 26 the windows of these icons belong to the Control Center, so they are not in the list above.
func icons(of pid: pid_t) -> [[String: Double]] {
    func value(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var found: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, name as CFString, &found) == .success ? found : nil
    }
    guard let bar = value(AXUIElementCreateApplication(pid), "AXExtrasMenuBar"),
        let items = value(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement]
    else { return [] }
    return items.compactMap { item in
        guard let at = value(item, kAXPositionAttribute), let area = value(item, kAXSizeAttribute) else { return nil }
        var (point, size) = (CGPoint.zero, CGSize.zero)
        AXValueGetValue(at as! AXValue, .cgPoint, &point)
        AXValueGetValue(area as! AXValue, .cgSize, &size)
        return ["x": point.x, "y": point.y, "width": size.width, "height": size.height]
    }
}

func post(_ events: [CGEvent?]) {
    for event in events {
        event?.post(tap: .cghidEventTap)
        usleep(60_000)
    }
}

let words = CommandLine.arguments
switch words[1] {
case "windows":
    let json = try! JSONSerialization.data(withJSONObject: windows(of: words[2]))
    print(String(data: json, encoding: .utf8)!)
case "icons":
    let json = try! JSONSerialization.data(withJSONObject: icons(of: pid_t(words[2])!))
    print(String(data: json, encoding: .utf8)!)
case "read":
    let request = VNRecognizeTextRequest()
    try! VNImageRequestHandler(url: URL(fileURLWithPath: words[2])).perform([request])
    for found in request.results ?? [] { print(found.topCandidates(1).first?.string ?? "") }
case "key":
    let events = [true, false].map { CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(words[2])!, keyDown: $0) }
    if words.contains("cmd") { events.forEach { $0?.flags = .maskCommand } }
    post(events)
case "click":
    let at = CGPoint(x: Double(words[2])!, y: Double(words[3])!)
    let right = words.contains("right")
    let kinds: [CGEventType] = right ? [.mouseMoved, .rightMouseDown, .rightMouseUp] : [.mouseMoved, .leftMouseDown, .leftMouseUp]
    post(kinds.map { CGEvent(mouseEventSource: nil, mouseType: $0, mouseCursorPosition: at, mouseButton: right ? .right : .left) })
case "handler":
    print(NSWorkspace.shared.urlForApplication(toOpen: URL(string: words[2])!)?.path ?? "none")
case "trusted":
    print(AXIsProcessTrusted())
default:
    exit(2)
}
