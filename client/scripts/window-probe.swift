// window-probe TARGET_DIR EXPECT_PREFIX READY_PATH: watches, back to back until SIGTERM or its parent's exit, every
// window, LaunchServices launch and frontmost app belonging to an executable under TARGET_DIR, and how many
// processes run from there (EXPECT_PREFIX names the ones the caller means to watch). Once its launch observer is
// installed and its first sample taken it writes "ready" to READY_PATH (the sampler's FIFO), and it reports the
// longest gap between two samples, the one from the last sample to the stop included. `window-sampler.sh` builds
// and runs it; it never registers with LaunchServices itself (no NSApplication).
import AppKit
import CoreGraphics
import Darwin

let arguments = CommandLine.arguments
guard arguments.count == 4 else {
    FileHandle.standardError.write("usage: window-probe TARGET_DIR EXPECT_PREFIX READY_PATH\n".data(using: .utf8)!)
    exit(2)
}
let root = arguments[1].hasSuffix("/") ? arguments[1] : arguments[1] + "/"
let expect = arguments[2]
let readyPath = arguments[3]
let me = getpid()
let parent = getppid()

nonisolated(unsafe) var stopRequested: sig_atomic_t = 0
signal(SIGTERM) { _ in stopRequested = 1 }
signal(SIGINT) { _ in stopRequested = 1 }

nonisolated(unsafe) var pathBuffer = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)

func executable(of pid: pid_t) -> String? {
    let length = proc_pidpath(pid, &pathBuffer, UInt32(pathBuffer.count))
    guard length > 0 else { return nil }
    return String(cString: pathBuffer)
}

func underRoot(_ pid: pid_t) -> Bool {
    executable(of: pid)?.hasPrefix(root) ?? false
}

func underRoot(_ app: NSRunningApplication) -> Bool {
    guard let url = app.executableURL else { return underRoot(app.processIdentifier) }
    return url.path.hasPrefix(root)
}

/// Every live process whose executable is under the root, and how many of them carry the expected prefix.
func processes() -> (underRoot: Set<pid_t>, all: Set<pid_t>, expected: Int) {
    let capacity = Int(proc_listallpids(nil, 0)) + 64
    var pids = [pid_t](repeating: 0, count: capacity)
    let count = Int(proc_listallpids(&pids, Int32(capacity * MemoryLayout<pid_t>.size)))
    var mine = Set<pid_t>(), all = Set<pid_t>(), expected = 0
    for pid in pids.prefix(max(count, 0)) where pid > 0 && pid != me {
        all.insert(pid)
        guard let path = executable(of: pid), path.hasPrefix(root) else { continue }
        mine.insert(pid)
        if (path as NSString).lastPathComponent.hasPrefix(expect) { expected += 1 }
    }
    return (mine, all, expected)
}

nonisolated(unsafe) var launches = 0
let observer = NSWorkspace.shared.notificationCenter.addObserver(
    forName: NSWorkspace.didLaunchApplicationNotification, object: nil, queue: .main
) { note in
    guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
    var path = app.executableURL?.path
    if path == nil {
        var buffer = [CChar](repeating: 0, count: Int(MAXPATHLEN) * 4)
        if proc_pidpath(app.processIdentifier, &buffer, UInt32(buffer.count)) > 0 { path = String(cString: buffer) }
    }
    if path?.hasPrefix(root) ?? false { launches += 1 }
}

func monotonicMs() -> Double {
    Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)) / 1_000_000
}

var samples = 0, windows = 0, apps = 0, procsMax = 0, expectedMax = 0, samplesWithExpected = 0
var frontChanged = false
var lastSample: Double? = nil, maxGapMs = 0.0
// A sampler killed outright never sends TERM; once it is gone the probe is reparented and stops on its own.
while stopRequested == 0 && getppid() == parent {
    let started = monotonicMs()
    if let last = lastSample { maxGapMs = max(maxGapMs, started - last) }
    lastSample = started
    let live = processes()
    let info = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
    // A window's owner born after the process scan is looked up on its own.
    windows += info.filter { window in
        guard let pid = window[kCGWindowOwnerPID as String] as? pid_t else { return false }
        return live.underRoot.contains(pid) || (!live.all.contains(pid) && underRoot(pid))
    }.count
    apps += NSWorkspace.shared.runningApplications.filter(underRoot).count
    if let front = NSWorkspace.shared.frontmostApplication, underRoot(front) { frontChanged = true }
    procsMax = max(procsMax, live.underRoot.count)
    expectedMax = max(expectedMax, live.expected)
    if live.expected > 0 { samplesWithExpected += 1 }
    samples += 1
    // Delivers launch notifications without blocking, so even a launch that lives a millisecond is seen.
    RunLoop.main.run(mode: .default, before: .distantPast)
    if samples == 1, let ready = FileHandle(forWritingAtPath: readyPath) {
        ready.write("ready\n".data(using: .utf8)!)
        ready.closeFile()
    }
}
// A stall still running when the stop came is a gap too.
if let last = lastSample { maxGapMs = max(maxGapMs, monotonicMs() - last) }
NSWorkspace.shared.notificationCenter.removeObserver(observer)
print("samples=\(samples) windows=\(windows) launches=\(launches) apps=\(apps) front-changed=\(frontChanged ? "yes" : "no") procs-max=\(procsMax) expected-max=\(expectedMax) samples-with-expected=\(samplesWithExpected) max-gap-ms=\(Int(maxGapMs.rounded(.up)))")
