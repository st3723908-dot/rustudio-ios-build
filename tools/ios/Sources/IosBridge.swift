import AVFoundation
import BackgroundTasks
import CoreFoundation
import CoreText
import Darwin
import Foundation
import Metal
import ObjectiveC
import os
import UIKit
import UniformTypeIdentifiers

private let iosTextTraitNone: @convention(c) (UnsafeRawPointer, Selector) -> Int = { _, _ in
    UITextAutocapitalizationType.none.rawValue
}
private let iosTextTraitNo: @convention(c) (UnsafeRawPointer, Selector) -> Int = { _, _ in
    UITextAutocorrectionType.no.rawValue
}

/// Native UIKit/AVFoundation bridge called from Rust (`crates/rustudio-core/src/ios_ffi.rs`).
private final class RustudioIosBridge: NSObject {
    static let shared = RustudioIosBridge()

    private let lock = NSLock()
    private var cachedSafeInsets: (Float, Float, Float, Float) = (0, 0, 0, 0)
    private var cachedIsIpad: Bool?
    private var imeHeightDp: Float = 0.0
    private var imeWasVisible = false
    private var inputBlurred = false
    private var textTraitsInstalled = false
    private var lastMemoryWarning: Date?
    private var pendingOpenPaths: [String] = []
    private var activeScopedURLs: [URL] = []
    private var activePickerDelegate: DocumentPickerCoordinator?

    // A Play/Run session is user-started work. iOS 26+ can continue it through
    // BGContinuedProcessingTask; older iOS releases get only the short UIKit
    // background-task grace period.
    private let continuedRunTaskIdentifier = "io.github.rippelz.rustudio.continued-run"
    private var runSessionActive = false
    private var appIsBackgrounded = false
    private var continuedRunTaskActive = false
    private var legacyRunTaskActive = false
    private var legacyRunTask: UIBackgroundTaskIdentifier = .invalid
    private var runSessionStartedAt: Date?
    private var lastRunProgressSecond = -1
    private var backgroundWakeTimer: DispatchSourceTimer?
    // Store the iOS 26-only task as AnyObject so the iOS 16 deployment target
    // does not require an availability annotation on a stored property.
    private var continuedRunTaskStorage: AnyObject?

    @available(iOS 26.0, *)
    private var continuedRunTask: BGContinuedProcessingTask? {
        get { continuedRunTaskStorage as? BGContinuedProcessingTask }
        set { continuedRunTaskStorage = newValue }
    }

    private var continuedProgressTimer: DispatchSourceTimer?

    func install() {
        if Thread.isMainThread {
            let pad = UIDevice.current.userInterfaceIdiom == .pad
            lock.lock()
            cachedIsIpad = pad
            lock.unlock()
        }
        configureAudioSession()
        installObservers()
        ensureDocumentsDir()
        scanInbox()
    }

    func isIpad() -> Bool {
        lock.lock()
        if let cached = cachedIsIpad {
            lock.unlock()
            return cached
        }
        lock.unlock()
        if Thread.isMainThread {
            let pad = UIDevice.current.userInterfaceIdiom == .pad
            lock.lock()
            cachedIsIpad = pad
            lock.unlock()
            return pad
        }
        // Never call DispatchQueue.main.sync here: the main thread may be
        // blocked joining a worker thread (such as `ios-shader` during startup).
        var size = 0
        sysctlbyname("hw.machine", nil, &size, nil, 0)
        if size > 0 {
            var buf = [CChar](repeating: 0, count: size)
            if sysctlbyname("hw.machine", &buf, &size, nil, 0) == 0 {
                return String(cString: buf).hasPrefix("iPad")
            }
        }
        return false
    }

    private func ensureDocumentsDir() {
        guard let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first else {
            return
        }
        try? FileManager.default.createDirectory(at: docs, withIntermediateDirectories: true)
    }

    private func configureAudioSession() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .default, options: [.mixWithOthers])
        try? session.setActive(true)
    }

    private func installObservers() {
        let nc = NotificationCenter.default

        // The bridge installs before UIApplicationMain; register BackgroundTasks
        // at the actual app-launch notification, as required by iOS lifecycle.
        nc.addObserver(
            forName: UIApplication.didFinishLaunchingNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.registerContinuedRunTaskIfAvailable()
        }

        nc.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard
                let typeRaw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                let type = AVAudioSession.InterruptionType(rawValue: typeRaw),
                type == .ended
            else { return }
            self?.configureAudioSession()
        }

        nc.addObserver(
            forName: UIResponder.keyboardWillChangeFrameNotification,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let self else { return }
            guard let rawEndFrame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else {
                return
            }
            let win = self.activeWindow()
            let endFrame = win?.convert(rawEndFrame, from: nil) ?? rawEndFrame
            let screenHeight = win?.bounds.height ?? UIScreen.main.bounds.height
            let visibleHeight = max(0.0, Float(screenHeight - endFrame.origin.y))
            self.lock.lock()
            let wasVisible = self.imeWasVisible
            self.imeHeightDp = visibleHeight
            self.imeWasVisible = visibleHeight > 40.0
            if self.imeWasVisible {
                self.inputBlurred = false
            } else if wasVisible {
                self.inputBlurred = true
            }
            self.lock.unlock()
        }

        nc.addObserver(
            forName: UIResponder.keyboardWillHideNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            if self.imeWasVisible {
                self.inputBlurred = true
            }
            self.imeHeightDp = 0.0
            self.imeWasVisible = false
            self.lock.unlock()
        }

        nc.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            self.lastMemoryWarning = Date()
            self.lock.unlock()
        }

        nc.addObserver(
            forName: UIApplication.didEnterBackgroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.appDidEnterBackground()
        }

        nc.addObserver(
            forName: UIApplication.willEnterForegroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.appWillEnterForeground()
        }

        nc.addObserver(
            forName: UIApplication.didBecomeActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.configureTextInputTraitsIfNeeded()
            self?.scanInbox()
        }
    }

    private func registerContinuedRunTaskIfAvailable() {
        if #available(iOS 26.0, *) {
            let registered = BGTaskScheduler.shared.register(
                forTaskWithIdentifier: continuedRunTaskIdentifier,
                using: nil
            ) { [weak self] task in
                guard let self = self, let continued = task as? BGContinuedProcessingTask else {
                    task.setTaskCompleted(success: false)
                    return
                }
                self.startContinuedRunTask(continued)
            }
            if !registered {
                NSLog("Rustudio: could not register continued game-session task")
            }
        }
    }

    /// Called by the Rust Play/Run session only after the user starts a test.
    func beginRunSession() {
        lock.lock()
        guard !runSessionActive else {
            lock.unlock()
            return
        }
        runSessionActive = true
        appIsBackgrounded = false
        continuedRunTaskActive = false
        legacyRunTaskActive = false
        runSessionStartedAt = Date()
        lastRunProgressSecond = -1
        lock.unlock()

        if #available(iOS 26.0, *) {
            let request = BGContinuedProcessingTaskRequest(
                identifier: continuedRunTaskIdentifier,
                title: "Rustudio Game Session",
                subtitle: "Preparing Run/Play simulation"
            )
            // Do not leave a delayed task queued for a session that may already
            // have been stopped; either start now or fall back to UIKit's brief
            // background-time extension.
            request.strategy = .fail
            do {
                // Submission only queues the request. The OS grants the
                // continued-processing time only when it invokes the handler.
                try BGTaskScheduler.shared.submit(request)
            } catch {
                NSLog("Rustudio: continued background session unavailable: %@", error.localizedDescription)
            }
        }
    }

    func endRunSession() {
        lock.lock()
        runSessionActive = false
        appIsBackgrounded = false
        continuedRunTaskActive = false
        let legacyID = legacyRunTask
        legacyRunTask = .invalid
        legacyRunTaskActive = false
        lock.unlock()

        if #available(iOS 26.0, *) {
            stopContinuedRunTask(success: true)
        }
        stopBackgroundWakeTimer()
        if legacyID != .invalid {
            UIApplication.shared.endBackgroundTask(legacyID)
        }
    }

    func backgroundRunActive() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return runSessionActive
            && appIsBackgrounded
            && (continuedRunTaskActive || legacyRunTaskActive)
    }

    private func appDidEnterBackground() {
        lock.lock()
        appIsBackgrounded = true
        let shouldBegin = runSessionActive && !legacyRunTaskActive
        lock.unlock()
        guard shouldBegin else { return }

        let identifier = UIApplication.shared.beginBackgroundTask(
            withName: "Rustudio Run/Play simulation"
        ) { [weak self] in
            self?.expireLegacyRunTask()
        }

        guard identifier != .invalid else {
            // BGContinuedProcessingTask can still grant background time even
            // when UIKit cannot issue the shorter legacy assertion.
            startBackgroundWakeTimerIfNeeded()
            return
        }
        lock.lock()
        let keep = runSessionActive && appIsBackgrounded && !legacyRunTaskActive
        if keep {
            legacyRunTask = identifier
            legacyRunTaskActive = true
        }
        lock.unlock()
        if !keep {
            UIApplication.shared.endBackgroundTask(identifier)
        }
        startBackgroundWakeTimerIfNeeded()
    }

    private func expireLegacyRunTask() {
        lock.lock()
        let identifier = legacyRunTask
        legacyRunTask = .invalid
        legacyRunTaskActive = false
        lock.unlock()
        if identifier != .invalid {
            UIApplication.shared.endBackgroundTask(identifier)
        }
        stopBackgroundWakeTimerIfNeeded()
    }

    private func appWillEnterForeground() {
        lock.lock()
        appIsBackgrounded = false
        lock.unlock()
        stopBackgroundWakeTimer()
        expireLegacyRunTask()
    }

    private func startBackgroundWakeTimerIfNeeded() {
        lock.lock()
        let shouldStart = runSessionActive
            && appIsBackgrounded
            && (continuedRunTaskActive || legacyRunTaskActive)
            && backgroundWakeTimer == nil
        lock.unlock()
        guard shouldStart else { return }

        let timer = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .userInitiated))
        timer.schedule(deadline: .now(), repeating: .milliseconds(16), leeway: .milliseconds(4))
        timer.setEventHandler { [weak self] in
            guard let self = self else { return }
            self.lock.lock()
            let active = self.runSessionActive
                && self.appIsBackgrounded
                && (self.continuedRunTaskActive || self.legacyRunTaskActive)
            self.lock.unlock()
            if active {
                CFRunLoopWakeUp(CFRunLoopGetMain())
            } else {
                self.stopBackgroundWakeTimerIfNeeded()
            }
        }
        timer.resume()

        lock.lock()
        let keep = runSessionActive
            && appIsBackgrounded
            && (continuedRunTaskActive || legacyRunTaskActive)
            && backgroundWakeTimer == nil
        if keep {
            backgroundWakeTimer = timer
        }
        lock.unlock()
        if !keep {
            timer.cancel()
        }
    }

    private func stopBackgroundWakeTimer() {
        lock.lock()
        let timer = backgroundWakeTimer
        backgroundWakeTimer = nil
        lock.unlock()
        timer?.cancel()
    }

    private func stopBackgroundWakeTimerIfNeeded() {
        lock.lock()
        let shouldStop = !runSessionActive
            || !appIsBackgrounded
            || (!continuedRunTaskActive && !legacyRunTaskActive)
        lock.unlock()
        if shouldStop {
            stopBackgroundWakeTimer()
        }
    }

    @available(iOS 26.0, *)
    private func startContinuedRunTask(_ task: BGContinuedProcessingTask) {
        lock.lock()
        guard runSessionActive else {
            lock.unlock()
            task.setTaskCompleted(success: false)
            return
        }
        continuedRunTask = task
        continuedRunTaskActive = true
        let startedAt = runSessionStartedAt ?? Date()
        lastRunProgressSecond = -1
        lock.unlock()

        task.expirationHandler = { [weak self, weak task] in
            guard let self = self, let task = task else { return }
            self.expireContinuedRunTask(task)
        }

        task.progress.totalUnitCount = 60
        task.progress.completedUnitCount = 0

        // Progress updates are once per second. The separate 60 Hz wake timer
        // exists only while backgrounded, so foreground Play doesn't pay for
        // an unnecessary polling thread.
        let progressTimer = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .utility))
        progressTimer.schedule(deadline: .now() + .seconds(1), repeating: .seconds(1))
        progressTimer.setEventHandler { [weak self, weak task] in
            guard let self = self, let task = task else { return }

            self.lock.lock()
            let active = self.runSessionActive && self.continuedRunTask === task
            let elapsed = max(0, Int(Date().timeIntervalSince(startedAt)))
            let reportProgress = active && elapsed != self.lastRunProgressSecond
            if reportProgress {
                self.lastRunProgressSecond = elapsed
            }
            self.lock.unlock()

            guard active, reportProgress else { return }
            let progress = task.progress
            if progress.completedUnitCount >= progress.totalUnitCount {
                progress.totalUnitCount = progress.completedUnitCount + 60
            }
            progress.completedUnitCount += 1
            task.updateTitle(
                "Rustudio Game Session",
                subtitle: "Run/Play active · \(elapsed)s"
            )
        }
        progressTimer.resume()

        lock.lock()
        let keep = runSessionActive && continuedRunTask === task
        if keep {
            continuedProgressTimer = progressTimer
        }
        lock.unlock()
        if !keep {
            progressTimer.cancel()
            task.setTaskCompleted(success: false)
            return
        }
        startBackgroundWakeTimerIfNeeded()
    }

    @available(iOS 26.0, *)
    private func expireContinuedRunTask(_ task: BGContinuedProcessingTask) {
        lock.lock()
        guard continuedRunTask === task else {
            lock.unlock()
            return
        }
        let timer = continuedProgressTimer
        continuedProgressTimer = nil
        continuedRunTask = nil
        continuedRunTaskActive = false
        lock.unlock()
        timer?.cancel()
        task.setTaskCompleted(success: false)
        stopBackgroundWakeTimerIfNeeded()
    }

    @available(iOS 26.0, *)
    private func stopContinuedRunTask(success: Bool) {
        lock.lock()
        let timer = continuedProgressTimer
        let task = continuedRunTask
        continuedProgressTimer = nil
        continuedRunTask = nil
        continuedRunTaskActive = false
        lock.unlock()
        timer?.cancel()
        task?.setTaskCompleted(success: success)
        stopBackgroundWakeTimerIfNeeded()
    }

    /// Disables iOS autocorrect, auto-capitalization, spellcheck, smart quotes,
    /// smart dashes, and smart insert/delete on winit's `WinitView` so Luau
    /// scripts, identifiers, and chat inputs aren't mangled by the OS keyboard.
    func configureTextInputTraitsIfNeeded() {
        guard Thread.isMainThread, !textTraitsInstalled else { return }
        guard let root = activeWindow()?.rootViewController?.view else { return }
        textTraitsInstalled = true
        let cls: AnyClass = type(of: root)
        let noneImp = unsafeBitCast(iosTextTraitNone, to: IMP.self)
        let noImp = unsafeBitCast(iosTextTraitNo, to: IMP.self)
        class_replaceMethod(cls, Selector(("autocapitalizationType")), noneImp, "q@:")
        class_replaceMethod(cls, Selector(("autocorrectionType")), noImp, "q@:")
        class_replaceMethod(cls, Selector(("spellCheckingType")), noImp, "q@:")
        class_replaceMethod(cls, Selector(("smartQuotesType")), noImp, "q@:")
        class_replaceMethod(cls, Selector(("smartDashesType")), noImp, "q@:")
        class_replaceMethod(cls, Selector(("smartInsertDeleteType")), noImp, "q@:")
        if root.isFirstResponder {
            root.reloadInputViews()
        }
    }

    private func scanInbox() {
        guard let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first else {
            return
        }
        let inbox = docs.appendingPathComponent("Inbox", isDirectory: true)
        guard let items = try? FileManager.default.contentsOfDirectory(
            at: inbox,
            includingPropertiesForKeys: nil,
            options: [.skipsHiddenFiles]
        ) else { return }

        let importedDir = docs.appendingPathComponent("Imported", isDirectory: true)
        try? FileManager.default.createDirectory(at: importedDir, withIntermediateDirectories: true)

        for src in items {
            let ext = src.pathExtension.lowercased()
            guard ["rbxl", "rbxlx", "rbxm", "rbxmx"].contains(ext) else { continue }
            var dest = importedDir.appendingPathComponent(src.lastPathComponent)
            if FileManager.default.fileExists(atPath: dest.path) {
                let stem = src.deletingPathExtension().lastPathComponent
                let stamp = Int(Date().timeIntervalSince1970)
                dest = importedDir.appendingPathComponent("\(stem)-\(stamp).\(ext)")
            }
            if (try? FileManager.default.moveItem(at: src, to: dest)) != nil {
                lock.lock()
                pendingOpenPaths.append(dest.path)
                lock.unlock()
            }
        }
    }

    func activeWindow() -> UIWindow? {
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene else { continue }
            if let key = windowScene.windows.first(where: { $0.isKeyWindow }) {
                return key
            }
            if let first = windowScene.windows.first {
                return first
            }
        }
        return nil
    }

    func topViewController() -> UIViewController? {
        guard var vc = activeWindow()?.rootViewController else { return nil }
        while let presented = vc.presentedViewController {
            vc = presented
        }
        return vc
    }

    func safeInsets() -> (Float, Float, Float, Float) {
        if Thread.isMainThread {
            configureTextInputTraitsIfNeeded()
            if let win = activeWindow() {
                let insets = win.safeAreaInsets
                var l = Float(insets.left)
                let t = Float(insets.top)
                var r = Float(insets.right)
                let b = Float(insets.bottom)
                // iOS reports symmetrical horizontal safe-area insets in landscape
                // (e.g. 47-59pt on both left and right) even though the notch /
                // Dynamic Island is only on one edge. Keep full clearance on the
                // hardware-cutout edge and trim the opposite edge to 8pt so HUD
                // bars and docked drawers sit cleanly near the screen edge.
                // (`play_safe_insets_dp` still takes `l.max(r)` for symmetrical
                // Roblox Play mode.)
                if l > 24.0 && r > 24.0 && abs(l - r) < 4.0 {
                    switch win.windowScene?.interfaceOrientation {
                    case .landscapeRight:
                        // Top of phone (notch/Dynamic Island) is on the left edge.
                        r = min(r, 8.0)
                    case .landscapeLeft:
                        // Top of phone (notch/Dynamic Island) is on the right edge.
                        l = min(l, 8.0)
                    default:
                        break
                    }
                }
                let cur = (l, t, r, b)
                lock.lock()
                cachedSafeInsets = cur
                lock.unlock()
                return cur
            }
        }
        lock.lock()
        defer { lock.unlock() }
        return cachedSafeInsets
    }

    func imeHeight() -> Float {
        lock.lock()
        defer { lock.unlock() }
        return imeHeightDp
    }

    func takeInputBlurred() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        let v = inputBlurred
        inputBlurred = false
        return v
    }

    func lowMemory() -> Bool {
        let avail = os_proc_available_memory()
        if avail > 0 && avail < 160 * 1024 * 1024 {
            return true
        }
        lock.lock()
        defer { lock.unlock() }
        // Consume each UIApplicationDidReceiveMemoryWarningNotification once
        // instead of keeping it latched true for 15s (which triggered repeated
        // stop-the-world GC/cache trims every 5s even with 600+ MiB free).
        if lastMemoryWarning != nil {
            lastMemoryWarning = nil
            return true
        }
        return false
    }

    func takePendingOpenPath() -> String? {
        lock.lock()
        defer { lock.unlock() }
        guard !pendingOpenPaths.isEmpty else { return nil }
        return pendingOpenPaths.removeFirst()
    }

    private func documentsURL() -> URL? {
        FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
    }

    private func importedDocumentsURL() -> URL? {
        guard let docs = documentsURL() else { return nil }
        let imported = docs.appendingPathComponent("Imported", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: imported, withIntermediateDirectories: true)
            return imported
        } catch { return nil }
    }

    private func localRobloxFiles(extensions: Set<String>) -> [URL] {
        guard let docs = documentsURL() else { return [] }
        let imported = docs.appendingPathComponent("Imported", isDirectory: true)
        try? FileManager.default.createDirectory(at: imported, withIntermediateDirectories: true)
        let supported = extensions.isEmpty ? Set(["rbxl", "rbxlx", "rbxm", "rbxmx"]) : extensions
        var files: [URL] = []
        for folder in [docs, imported] {
            guard let entries = try? FileManager.default.contentsOfDirectory(
                at: folder,
                includingPropertiesForKeys: [.isRegularFileKey],
                options: [.skipsHiddenFiles, .skipsPackageDescendants]
            ) else { continue }
            for url in entries {
                guard supported.contains(url.pathExtension.lowercased()) else { continue }
                let regular = (try? url.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) ?? false
                if regular { files.append(url) }
            }
        }
        return files.sorted { $0.lastPathComponent.localizedCaseInsensitiveCompare($1.lastPathComponent) == .orderedAscending }
    }

    func retainScopedURL(_ url: URL) -> String {
        _ = url.startAccessingSecurityScopedResource()
        lock.lock()
        activeScopedURLs.append(url)
        lock.unlock()
        return url.path
    }

    private func importPickedURL(_ url: URL) -> String? {
        let didStartAccess = url.startAccessingSecurityScopedResource()
        defer { if didStartAccess { url.stopAccessingSecurityScopedResource() } }
        guard let imported = importedDocumentsURL() else { return nil }
        let manager = FileManager.default
        let ext = url.pathExtension.lowercased()
        let base = url.deletingPathExtension().lastPathComponent
        let preferredName = url.lastPathComponent.isEmpty ? "Imported File" : url.lastPathComponent
        var destination = imported.appendingPathComponent(preferredName, isDirectory: false)
        if manager.fileExists(atPath: destination.path) {
            var suffix = 2
            repeat {
                let candidate = ext.isEmpty ? "\(base) (\(suffix))" : "\(base) (\(suffix)).\(ext)"
                destination = imported.appendingPathComponent(candidate, isDirectory: false)
                suffix += 1
            } while manager.fileExists(atPath: destination.path)
        }
        let coordinator = NSFileCoordinator(filePresenter: nil)
        var coordinationError: NSError?
        var copyError: Error?
        coordinator.coordinate(readingItemAt: url, options: [], error: &coordinationError) { coordinatedURL in
            do { try manager.copyItem(at: coordinatedURL, to: destination) }
            catch { copyError = error }
        }
        guard manager.fileExists(atPath: destination.path) else {
            let reason = copyError ?? coordinationError
            NSLog("Rustudio import failed for %@: %@", url.lastPathComponent, reason?.localizedDescription ?? "provider returned no local data")
            return nil
        }
        return destination.path
    }

    func showKeyboard() {
        lock.lock()
        inputBlurred = false
        lock.unlock()
        DispatchQueue.main.async {
            self.configureTextInputTraitsIfNeeded()
            if let root = self.activeWindow()?.rootViewController?.view {
                root.becomeFirstResponder()
            }
        }
    }

    func hideKeyboard() {
        DispatchQueue.main.async {
            UIApplication.shared.sendAction(
                #selector(UIResponder.resignFirstResponder),
                to: nil,
                from: nil,
                for: nil
            )
        }
    }

    func setOrientation(mode: UInt8) {
        DispatchQueue.main.async {
            guard #available(iOS 16.0, *) else { return }
            guard let scene = self.activeWindow()?.windowScene else { return }
            let mask: UIInterfaceOrientationMask
            switch mode {
            case 1: mask = .landscape
            case 2: mask = .portrait
            default: mask = .allButUpsideDown
            }
            scene.requestGeometryUpdate(.iOS(interfaceOrientations: mask)) { _ in }
        }
    }

    func haptic(kind: UInt8) {
        DispatchQueue.main.async {
            switch kind {
            case 0:
                let g = UISelectionFeedbackGenerator()
                g.prepare()
                g.selectionChanged()
            case 1:
                let g = UIImpactFeedbackGenerator(style: .light)
                g.prepare()
                g.impactOccurred()
            case 2:
                let g = UIImpactFeedbackGenerator(style: .heavy)
                g.prepare()
                g.impactOccurred()
            default:
                let g = UINotificationFeedbackGenerator()
                g.prepare()
                g.notificationOccurred(.success)
            }
        }
    }

    func shareText(title: String, text: String) -> Bool {
        DispatchQueue.main.async {
            guard let presenter = self.topViewController() else { return }
            let vc = UIActivityViewController(activityItems: [text], applicationActivities: nil)
            if !title.isEmpty {
                vc.setValue(title, forKey: "subject")
            }
            if let pop = vc.popoverPresentationController {
                pop.sourceView = presenter.view
                pop.sourceRect = CGRect(
                    x: presenter.view.bounds.midX,
                    y: presenter.view.bounds.midY,
                    width: 1,
                    height: 1
                )
            }
            presenter.present(vc, animated: true)
        }
        return true
    }

    func openURL(_ urlStr: String) {
        guard let url = URL(string: urlStr) else { return }
        DispatchQueue.main.async {
            UIApplication.shared.open(url, options: [:], completionHandler: nil)
        }
    }

    func presentAlert(title: String, body: String) {
        DispatchQueue.main.async {
            guard let presenter = self.topViewController() else { return }
            let alert = UIAlertController(title: title, message: body, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "OK", style: .default))
            presenter.present(alert, animated: true)
        }
    }

    /// Blocking worker-thread entry point for file/folder pickers and Save dialogs.
    func runFileDialog(mode: UInt8, title: String, defaultName: String, extensionsCsv: String) -> String? {
        if Thread.isMainThread {
            return nil
        }
        let sem = DispatchSemaphore(value: 0)
        var resultPaths: [String] = []

        DispatchQueue.main.async {
            guard let presenter = self.topViewController() else {
                sem.signal()
                return
            }

            if mode == 3 {
                self.presentSaveDialog(
                    on: presenter,
                    title: title.isEmpty ? "Save File" : title,
                    defaultName: defaultName.isEmpty ? "place.rbxl" : defaultName
                ) { chosen in
                    if let chosen { resultPaths = [chosen] }
                    sem.signal()
                }
                return
            }

            let allowMulti = (mode == 1)
            let isFolder = (mode == 2)
            let requestedExtensions = Set(extensionsCsv.split(separator: ",").map {
                $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            }.filter { !$0.isEmpty && $0 != "*" })
            let robloxExtensions: Set<String> = ["rbxl", "rbxlx", "rbxm", "rbxmx"]
            let isRobloxDocumentPicker = !requestedExtensions.isEmpty && !requestedExtensions.isDisjoint(with: robloxExtensions)
            let types: [UTType] = isFolder ? [.folder] : self.contentTypes(from: extensionsCsv)

            if mode == 0 && !isFolder && isRobloxDocumentPicker {
                let browser = RustudioLocalFilesViewController(
                    files: self.localRobloxFiles(extensions: requestedExtensions),
                    title: title.isEmpty ? "Open Roblox File" : title
                )
                let navigation = UINavigationController(rootViewController: browser)
                navigation.modalPresentationStyle = .formSheet
                browser.onPick = { [weak navigation] url in
                    guard let navigation else { sem.signal(); return }
                    navigation.dismiss(animated: true) {
                        resultPaths = [url.path]
                        sem.signal()
                    }
                }
                browser.onCancel = { [weak navigation] in
                    navigation?.dismiss(animated: true) { sem.signal() }
                }
                browser.onBrowse = { [weak self, weak browser, weak navigation] in
                    guard let self, let browser, let navigation else { return }
                    self.presentExternalDocumentPicker(from: browser, types: types, allowMultiple: false) { urls in
                        guard !urls.isEmpty else { return }
                        DispatchQueue.global(qos: .userInitiated).async {
                            let imported = urls.compactMap { self.importPickedURL($0) }
                            DispatchQueue.main.async {
                                guard !imported.isEmpty else { browser.showImportError(); return }
                                navigation.dismiss(animated: true) {
                                    resultPaths = imported
                                    sem.signal()
                                }
                            }
                        }
                    }
                }
                presenter.present(navigation, animated: true)
                return
            }

            if isFolder {
                let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: false)
                picker.allowsMultipleSelection = false
                picker.shouldShowFileExtensions = true
                if let docs = self.documentsURL() { picker.directoryURL = docs }
                let coord = DocumentPickerCoordinator { [weak self] urls in
                    guard let self else { sem.signal(); return }
                    self.activePickerDelegate = nil
                    if let dir = urls.first { resultPaths = [self.retainScopedURL(dir)] }
                    sem.signal()
                }
                self.activePickerDelegate = coord
                picker.delegate = coord
                presenter.present(picker, animated: true)
                return
            }

            self.presentExternalDocumentPicker(from: presenter, types: types, allowMultiple: allowMulti) { urls in
                guard !urls.isEmpty else { sem.signal(); return }
                DispatchQueue.global(qos: .userInitiated).async {
                    resultPaths = urls.compactMap { self.importPickedURL($0) }
                    sem.signal()
                }
            }
        }

        sem.wait()
        return resultPaths.isEmpty ? nil : resultPaths.joined(separator: "\n")
    }

    private func presentExternalDocumentPicker(
        from presenter: UIViewController,
        types: [UTType],
        allowMultiple: Bool,
        completion: @escaping ([URL]) -> Void
    ) {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
        picker.allowsMultipleSelection = allowMultiple
        picker.shouldShowFileExtensions = true
        if let docs = documentsURL() { picker.directoryURL = docs }
        let coord = DocumentPickerCoordinator { [weak self] urls in
            self?.activePickerDelegate = nil
            completion(urls)
        }
        activePickerDelegate = coord
        picker.delegate = coord
        presenter.present(picker, animated: true)
    }

    private func presentSaveDialog(
        on presenter: UIViewController,
        title: String,
        defaultName: String,
        completion: @escaping (String?) -> Void
    ) {
        let alert = UIAlertController(
            title: title,
            message: "Files saved to the Rustudio folder appear in the iOS Files app under On My iPhone/iPad > Rustudio.",
            preferredStyle: .alert
        )
        alert.addTextField { tf in
            tf.text = defaultName
            tf.placeholder = "filename"
            tf.clearButtonMode = .whileEditing
        }

        alert.addAction(UIAlertAction(title: "Save to Rustudio Folder", style: .default) { [weak alert] _ in
            let raw = alert?.textFields?.first?.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let safeName = (raw.isEmpty ? defaultName : raw).replacingOccurrences(of: "/", with: "_")
            guard let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first else {
                completion(nil)
                return
            }
            try? FileManager.default.createDirectory(at: docs, withIntermediateDirectories: true)
            completion(docs.appendingPathComponent(safeName).path)
        })

        alert.addAction(UIAlertAction(title: "Choose Folder…", style: .default) { [weak self, weak alert] _ in
            guard let self else {
                completion(nil)
                return
            }
            let raw = alert?.textFields?.first?.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let safeName = (raw.isEmpty ? defaultName : raw).replacingOccurrences(of: "/", with: "_")
            let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.folder], asCopy: false)
            let coord = DocumentPickerCoordinator { [weak self] urls in
                guard let self, let dir = urls.first else {
                    completion(nil)
                    return
                }
                let dirPath = self.retainScopedURL(dir)
                self.activePickerDelegate = nil
                completion((dirPath as NSString).appendingPathComponent(safeName))
            }
            self.activePickerDelegate = coord
            picker.delegate = coord
            presenter.present(picker, animated: true)
        })

        alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in
            completion(nil)
        })

        presenter.present(alert, animated: true)
    }

    private func contentTypes(from csv: String) -> [UTType] {
        let exts = csv
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
            .filter { !$0.isEmpty && $0 != "*" }
        if exts.isEmpty {
            return [.item]
        }
        var out: [UTType] = []
        var allowAnyDocument = false
        for ext in exts {
            let declared: UTType?
            switch ext {
            case "rbxl", "rbxlx": declared = UTType("com.Roblox.RobloxStudio-document")
            case "rbxm", "rbxmx": declared = UTType("io.github.rippelz.rustudio.model")
            default: declared = nil
            }
            let resolved = declared ?? UTType(filenameExtension: ext, conformingTo: .data)
            if let resolved, !out.contains(resolved) { out.append(resolved) }
            else if resolved == nil { allowAnyDocument = true }
        }
        let robloxExtensions: Set<String> = ["rbxl", "rbxlx", "rbxm", "rbxmx"]
        let isRobloxRequest = !exts.isEmpty && !Set(exts).isDisjoint(with: robloxExtensions)
        if (isRobloxRequest || allowAnyDocument) && !out.contains(.item) { out.append(.item) }
        return out.isEmpty ? [.item] : out
    }
}

private final class RustudioLocalFilesViewController: UITableViewController {
    private let files: [URL]
    var onPick: ((URL) -> Void)?
    var onBrowse: (() -> Void)?
    var onCancel: (() -> Void)?

    init(files: [URL], title: String) {
        self.files = files
        super.init(style: .insetGrouped)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "RobloxFile")
        navigationItem.leftBarButtonItem = UIBarButtonItem(barButtonSystemItem: .cancel, target: self, action: #selector(cancelTapped))
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: "Browse Files…", style: .done, target: self, action: #selector(browseTapped))
        if files.isEmpty {
            let message = UILabel()
            message.text = "No Roblox files are saved in Rustudio yet.\n\nTap Browse Files to open iCloud Drive, Downloads, or On My iPhone."
            message.textAlignment = .center
            message.numberOfLines = 0
            message.textColor = .secondaryLabel
            message.font = .preferredFont(forTextStyle: .body)
            message.accessibilityIdentifier = "rustudio.emptyFilesMessage"
            tableView.backgroundView = message
        }
        navigationController?.navigationBar.prefersLargeTitles = false
    }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { files.count }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "RobloxFile", for: indexPath)
        let url = files[indexPath.row]
        var content = cell.defaultContentConfiguration()
        content.text = url.lastPathComponent
        content.secondaryText = url.deletingLastPathComponent().lastPathComponent == "Imported" ? "Imported into Rustudio" : "On My iPhone · Rustudio"
        content.image = UIImage(systemName: ["rbxm", "rbxmx"].contains(url.pathExtension.lowercased()) ? "shippingbox" : "doc.text")
        cell.contentConfiguration = content
        cell.accessoryType = .disclosureIndicator
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        onPick?(files[indexPath.row])
    }

    func showImportError() {
        let alert = UIAlertController(title: "Couldn’t Import File", message: "The Files provider did not give Rustudio a readable local copy. Download the file in Files first, then choose it again.", preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "OK", style: .default))
        present(alert, animated: true)
    }

    @objc private func browseTapped() { onBrowse?() }
    @objc private func cancelTapped() { onCancel?() }
}

private final class DocumentPickerCoordinator: NSObject, UIDocumentPickerDelegate {
    private let completion: ([URL]) -> Void
    private var completed = false

    init(completion: @escaping ([URL]) -> Void) {
        self.completion = completion
    }

    private func finish(_ urls: [URL]) {
        guard !completed else { return }
        completed = true
        completion(urls)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        finish(urls)
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        finish([])
    }
}

private func dupCString(_ s: String?) -> UnsafeMutablePointer<CChar>? {
    guard let s, !s.isEmpty else { return nil }
    return strdup(s)
}

@_cdecl("rustudio_ios_init_bridge")
public func rustudio_ios_init_bridge() {
    RustudioIosBridge.shared.install()
}

@_cdecl("rustudio_ios_free_str")
public func rustudio_ios_free_str(_ ptr: UnsafeMutablePointer<CChar>?) {
    if let ptr {
        free(ptr)
    }
}

@_cdecl("rustudio_ios_safe_insets")
public func rustudio_ios_safe_insets(_ outLtrb: UnsafeMutablePointer<Float>?) {
    guard let outLtrb else { return }
    let (l, t, r, b) = RustudioIosBridge.shared.safeInsets()
    outLtrb[0] = l
    outLtrb[1] = t
    outLtrb[2] = r
    outLtrb[3] = b
}

@_cdecl("rustudio_ios_ime_height")
public func rustudio_ios_ime_height() -> Float {
    RustudioIosBridge.shared.imeHeight()
}

@_cdecl("rustudio_ios_take_input_blurred")
public func rustudio_ios_take_input_blurred() -> Bool {
    RustudioIosBridge.shared.takeInputBlurred()
}

@_cdecl("rustudio_ios_show_keyboard")
public func rustudio_ios_show_keyboard() {
    RustudioIosBridge.shared.showKeyboard()
}

@_cdecl("rustudio_ios_hide_keyboard")
public func rustudio_ios_hide_keyboard() {
    RustudioIosBridge.shared.hideKeyboard()
}

@_cdecl("rustudio_ios_set_orientation")
public func rustudio_ios_set_orientation(_ mode: UInt8) {
    RustudioIosBridge.shared.setOrientation(mode: mode)
}

@_cdecl("rustudio_ios_haptic")
public func rustudio_ios_haptic(_ kind: UInt8) {
    RustudioIosBridge.shared.haptic(kind: kind)
}

@_cdecl("rustudio_ios_clipboard_set")
public func rustudio_ios_clipboard_set(_ text: UnsafePointer<CChar>?) {
    guard let text else { return }
    let s = String(cString: text)
    if Thread.isMainThread {
        UIPasteboard.general.string = s
    } else {
        DispatchQueue.main.async {
            UIPasteboard.general.string = s
        }
    }
}

@_cdecl("rustudio_ios_clipboard_get")
public func rustudio_ios_clipboard_get() -> UnsafeMutablePointer<CChar>? {
    let read: () -> String? = { UIPasteboard.general.string }
    let s = Thread.isMainThread ? read() : DispatchQueue.main.sync(execute: read)
    return dupCString(s)
}

@_cdecl("rustudio_ios_share_text")
public func rustudio_ios_share_text(
    _ title: UnsafePointer<CChar>?,
    _ text: UnsafePointer<CChar>?
) -> Bool {
    let t = title.map { String(cString: $0) } ?? ""
    let b = text.map { String(cString: $0) } ?? ""
    return RustudioIosBridge.shared.shareText(title: t, text: b)
}

@_cdecl("rustudio_ios_open_url")
public func rustudio_ios_open_url(_ url: UnsafePointer<CChar>?) {
    guard let url else { return }
    RustudioIosBridge.shared.openURL(String(cString: url))
}

@_cdecl("rustudio_ios_low_memory")
public func rustudio_ios_low_memory() -> Bool {
    RustudioIosBridge.shared.lowMemory()
}

@_cdecl("rustudio_ios_memory_stats")
public func rustudio_ios_memory_stats(
    _ outFootprintMb: UnsafeMutablePointer<UInt64>?,
    _ outAvailMb: UnsafeMutablePointer<UInt64>?
) {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(
        MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size
    )
    let kr = withUnsafeMutablePointer(to: &info) { ptr in
        ptr.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { intPtr in
            task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), intPtr, &count)
        }
    }
    let footprintBytes: UInt64 = (kr == KERN_SUCCESS) ? UInt64(info.phys_footprint) : 0
    let availBytes = UInt64(os_proc_available_memory())
    outFootprintMb?.pointee = footprintBytes >> 20
    outAvailMb?.pointee = availBytes >> 20
}

private let cachedMetalDevice: MTLDevice? = MTLCreateSystemDefaultDevice()

@_cdecl("rustudio_ios_memory_breakdown")
public func rustudio_ios_memory_breakdown(
    _ outHeapUsedMb: UnsafeMutablePointer<UInt64>?,
    _ outHeapAllocMb: UnsafeMutablePointer<UInt64>?,
    _ outMetalMb: UnsafeMutablePointer<UInt64>?
) {
    var stats = malloc_statistics_t()
    malloc_zone_statistics(nil, &stats)
    outHeapUsedMb?.pointee = UInt64(stats.size_in_use) >> 20
    outHeapAllocMb?.pointee = UInt64(stats.size_allocated) >> 20
    let metalBytes = UInt64(cachedMetalDevice?.currentAllocatedSize ?? 0)
    outMetalMb?.pointee = metalBytes >> 20
}

@_cdecl("rustudio_ios_take_pending_open_url")
public func rustudio_ios_take_pending_open_url() -> UnsafeMutablePointer<CChar>? {
    dupCString(RustudioIosBridge.shared.takePendingOpenPath())
}

@_cdecl("rustudio_ios_file_dialog")
public func rustudio_ios_file_dialog(
    _ mode: UInt8,
    _ title: UnsafePointer<CChar>?,
    _ defaultName: UnsafePointer<CChar>?,
    _ extensionsCsv: UnsafePointer<CChar>?
) -> UnsafeMutablePointer<CChar>? {
    let t = title.map { String(cString: $0) } ?? ""
    let n = defaultName.map { String(cString: $0) } ?? ""
    let e = extensionsCsv.map { String(cString: $0) } ?? ""
    return dupCString(RustudioIosBridge.shared.runFileDialog(
        mode: mode,
        title: t,
        defaultName: n,
        extensionsCsv: e
    ))
}

@_cdecl("rustudio_ios_alert")
public func rustudio_ios_alert(
    _ title: UnsafePointer<CChar>?,
    _ body: UnsafePointer<CChar>?
) {
    let t = title.map { String(cString: $0) } ?? "Rustudio"
    let b = body.map { String(cString: $0) } ?? ""
    RustudioIosBridge.shared.presentAlert(title: t, body: b)
}

@_cdecl("rustudio_ios_fallback_fonts")
public func rustudio_ios_fallback_fonts() -> UnsafeMutablePointer<CChar>? {
    // Keep only lightweight single-face symbol/script fallbacks on iOS.
    // Loading multi-face CJK `.ttc` collections (PingFang/Hiragino/AppleSDGothicNeo)
    // and SFUI into Rust's leaked font Vec adds ~145 MiB of permanent heap at boot
    // and pushes large places into repeated Jetsam memory warnings.
    let fontNames = [
        "AppleSymbols",
        "STIXGeneral-Regular",
        "GeezaPro",
        "Thonburi",
        "DevanagariSangamMN",
        "KohinoorBangla-Regular",
        "ArialHebrew",
    ]
    let maxSingleBytes: UInt64 = 6 * 1024 * 1024
    let maxTotalBytes: UInt64 = 8 * 1024 * 1024
    var totalBytes: UInt64 = 0
    var found: [String] = []
    let fm = FileManager.default

    func tryAdd(_ path: String) {
        guard !path.isEmpty, !found.contains(path) else { return }
        let ext = URL(fileURLWithPath: path).pathExtension.lowercased()
        guard ext != "ttc" && ext != "otc" else { return }
        guard let attrs = try? fm.attributesOfItem(atPath: path),
              let size = attrs[.size] as? UInt64,
              size > 0,
              size <= maxSingleBytes,
              totalBytes + size <= maxTotalBytes
        else { return }
        totalBytes += size
        found.append(path)
    }

    for name in fontNames {
        let wanted = CTFontDescriptorCreateWithNameAndSize(name as CFString, 12.0)
        guard let matched = CTFontDescriptorCreateMatchingFontDescriptor(wanted, nil),
              let urlObj = CTFontDescriptorCopyAttribute(matched, kCTFontURLAttribute),
              let url = urlObj as? URL
        else {
            continue
        }
        tryAdd(url.path)
    }
    tryAdd("/System/Library/Fonts/Core/AppleSymbols.ttf")
    return found.isEmpty ? nil : dupCString(found.joined(separator: "\n"))
}

@_cdecl("rustudio_ios_begin_run_session")
public func rustudio_ios_begin_run_session() {
    RustudioIosBridge.shared.beginRunSession()
}

@_cdecl("rustudio_ios_end_run_session")
public func rustudio_ios_end_run_session() {
    RustudioIosBridge.shared.endRunSession()
}

@_cdecl("rustudio_ios_background_run_active")
public func rustudio_ios_background_run_active() -> Bool {
    RustudioIosBridge.shared.backgroundRunActive()
}

@_cdecl("rustudio_ios_is_ipad")
public func rustudio_ios_is_ipad() -> Bool {
    RustudioIosBridge.shared.isIpad()
}
