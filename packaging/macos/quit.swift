// Asks an app to quit, as Quit in the Dock and the end of the session do: macOS sends it the event,
// and the app may refuse. For test-macos.sh and test-update.sh; a click on a button would need the
// permission of Accessibility, which the machines of GitHub do not always give.
// Usage: quit <number of the process>
//
// It ends with 0 if macOS sent the request, 1 if it knows no such app, and 2 if it could not send it.
import AppKit

guard CommandLine.arguments.count == 2, let process = Int32(CommandLine.arguments[1]) else {
    print("usage: quit <number of the process>")
    exit(2)
}
guard let app = NSRunningApplication(processIdentifier: process) else {
    print("macOS knows no app with the process \(process)")
    exit(1)
}
guard app.terminate() else {
    print("macOS did not send the request to quit to the process \(process)")
    exit(2)
}
print("asked the process \(process) to quit")
