// Whether a process shows a window of the size of GridFlow's, for test-macos.sh and
// test-update.sh. It asks the window server for the list of windows, which needs no permission of macOS: neither Accessibility nor, as it
// does not use the titles, Screen Recording. Usage: window <number of the process>
//
// It ends with 0 if there is one, 1 if there is none yet, and 2 if it cannot know.
import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2, let process = Int(CommandLine.arguments[1]) else {
    print("usage: window <number of the process>")
    exit(2)
}
let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else {
    print("macOS gives no list of windows: this program does not run in a session with a screen")
    exit(2)
}

var found = false
for window in windows {
    let owner = window[kCGWindowOwnerPID as String] as? Int ?? -1
    let layer = window[kCGWindowLayer as String] as? Int ?? -1
    let bounds = window[kCGWindowBounds as String] as? [String: Double] ?? [:]
    let width = bounds["Width"] ?? 0
    let height = bounds["Height"] ?? 0
    // The layer of normal windows is 0; menus and the icons of the bar have others.
    if owner == process && layer == 0 && width >= 640 && height >= 400 {
        found = true
        print("process \(process) shows a window of \(Int(width)) x \(Int(height))")
    }
}
if !found {
    print("process \(process) shows no window. These are on the screen:")
    for window in windows {
        let name = window[kCGWindowOwnerName as String] as? String ?? "?"
        let owner = window[kCGWindowOwnerPID as String] as? Int ?? -1
        let layer = window[kCGWindowLayer as String] as? Int ?? -1
        let bounds = window[kCGWindowBounds as String] as? [String: Double] ?? [:]
        print("  \(name) (\(owner)), layer \(layer), \(bounds["Width"] ?? 0) x \(bounds["Height"] ?? 0)")
    }
}
exit(found ? 0 : 1)
