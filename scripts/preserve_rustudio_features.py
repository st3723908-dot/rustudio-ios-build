#!/usr/bin/env python3
"""Reapply project-specific fixes after integrating upstream Rustudio 0.11.1.

This patches the 0.11.1 files in place instead of restoring older files.
"""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

def read(rel):
    path = ROOT / rel
    if not path.is_file():
        raise SystemExit(f"required source file missing: {rel}")
    return path.read_text(encoding="utf-8")

def write(rel, content):
    (ROOT / rel).write_text(content, encoding="utf-8")

def patch_text_chat():
    rel = "crates/rustudio-player/src/play_game.rs"
    src = read(rel)
    start = src.find("    fn pump_text_chat(&mut self) {")
    if start < 0:
        raise SystemExit("could not find Game::pump_text_chat")
    kick = src.find("        let kick = self", start)
    if kick < 0:
        raise SystemExit("could not find end of text-chat pump prefix")
    if "for recipient_index in 0..client_count" in src[start:kick]:
        return
    prefix = """    fn pump_text_chat(&mut self) {
        use rustudio_engine::runtime::domains::players_chat as pc;
        let Some((player, sender_index, client_count)) = self
            .play
            .as_ref()
            .map(|p| (p.player, p.active_client, p.client_count))
        else {
            return;
        };
        if client_count == 0 || sender_index >= client_count {
            return;
        }
        let out = self
            .with_side(Side::Client, |rt, _, _| pc::take_outgoing(&rt.lua))
            .unwrap_or_default();
        let uid = match self.doc.prop(player, "UserId") {
            Some(Variant::Int64(u)) => u,
            _ => 0,
        };
        for m in out {
            let server_ch = match m.channel {
                Some(c) => match self.server_of(c) {
                    Some(sc) => Some(sc),
                    None => continue,
                },
                None => None,
            };
            let to = self
                .with_side(Side::Server, |rt, _, _| {
                    let ids = pc::server_receive(&rt.lua, player, server_ch, &m);
                    rt.dispatch();
                    ids
                })
                .unwrap_or_default();
            // Route an accepted message to every client named by the server's
            // ShouldDeliverCallback result, not only to the sending client.
            for recipient_index in 0..client_count {
                self.swap_client(recipient_index);
                let recipient_uid = self
                    .play
                    .as_ref()
                    .map(|p| p.player)
                    .and_then(|recipient| match self.doc.prop(recipient, "UserId") {
                        Some(Variant::Int64(value)) => Some(value),
                        _ => None,
                    });
                if recipient_uid.is_some_and(|recipient_uid| to.contains(&recipient_uid)) {
                    let client_ch = server_ch.and_then(|sc| self.client_of(sc));
                    if m.kind == "legacy" || client_ch.is_some() {
                        self.with_side(Side::Client, |rt, _, _| {
                            pc::client_receive(&rt.lua, client_ch, uid, &m);
                            rt.dispatch();
                        });
                    }
                }
            }
            self.swap_client(sender_index);
        }
"""
    write(rel, src[:start] + prefix + src[kick:])

def patch_run_session_rust():
    rel = "crates/rustudio-core/src/ios_ffi.rs"
    src = read(rel)
    if "rustudio_ios_begin_run_session" not in src:
        decl = "    fn rustudio_ios_fallback_fonts() -> *mut c_char;\n"
        if decl not in src:
            raise SystemExit("iOS FFI extern insertion point changed")
        src = src.replace(decl, decl + """    fn rustudio_ios_begin_run_session();
    fn rustudio_ios_end_run_session();
    fn rustudio_ios_background_run_active() -> bool;
""", 1)
    if "pub fn begin_run_session()" not in src:
        needle = "pub fn is_ipad() -> bool {"
        idx = src.find(needle)
        if idx < 0:
            raise SystemExit("iOS FFI wrapper insertion point changed")
        src = src[:idx] + """/// Starts the native background-continuation request for a user-started Run/Play session.
pub fn begin_run_session() {
    unsafe { rustudio_ios_begin_run_session() };
}

/// Ends the native background-continuation request when the user stops Run/Play.
pub fn end_run_session() {
    unsafe { rustudio_ios_end_run_session() };
}

/// True only while an active Run/Play session has an iOS background execution grant.
pub fn background_run_active() -> bool {
    unsafe { rustudio_ios_background_run_active() }
}

""" + src[idx:]
    write(rel, src)

    rel = "crates/rustudio-player/src/play.rs"
    src = read(rel)
    if "rustudio_core::ios_ffi::begin_run_session()" not in src:
        needle = "        self.add_chat_stub();"
        if needle not in src:
            raise SystemExit("PlaySession initialization boundary changed")
        src = src.replace(needle, """        #[cfg(target_os = "ios")]
        if mode == RunMode::Run {
            rustudio_core::ios_ffi::begin_run_session();
        }
        self.add_chat_stub();""", 1)
    if "rustudio_core::ios_ffi::end_run_session()" not in src:
        needle = "        self.cancel_play_start();"
        if needle not in src:
            raise SystemExit("stop_play_now boundary changed")
        src = src.replace(needle, """        #[cfg(target_os = "ios")]
        if self.play.as_ref().is_some_and(|session| session.mode == RunMode::Run) {
            rustudio_core::ios_ffi::end_run_session();
        }
        self.cancel_play_start();""", 1)
    write(rel, src)

def patch_run_session_swift():
    rel = "tools/ios/Sources/IosBridge.swift"
    src = read(rel)
    if "import CoreFoundation" not in src:
        src = src.replace("import AVFoundation\n", "import AVFoundation\nimport CoreFoundation\n", 1)

    anchor = "    private var backgroundTaskId: UIBackgroundTaskIdentifier = .invalid\n"
    if "private var runSessionActive = false" not in src:
        if anchor not in src:
            raise SystemExit("Swift bridge state insertion point changed")
        src = src.replace(anchor, anchor + """    private var runSessionActive = false
    private var appIsBackgrounded = false
    private var runBackgroundTaskId: UIBackgroundTaskIdentifier = .invalid
""", 1)

    method_anchor = "    private func beginBackgroundKeepAliveTask() {"
    if "func beginRunSession()" not in src:
        idx = src.find(method_anchor)
        if idx < 0:
            raise SystemExit("Swift background keepalive method missing")
        methods = """    /// Called only while the editor has an active Run/Play session.
    func beginRunSession() {
        lock.lock()
        runSessionActive = true
        lock.unlock()
    }

    func endRunSession() {
        lock.lock()
        runSessionActive = false
        appIsBackgrounded = false
        let taskId = runBackgroundTaskId
        runBackgroundTaskId = .invalid
        lock.unlock()
        guard taskId != .invalid else { return }
        if Thread.isMainThread {
            UIApplication.shared.endBackgroundTask(taskId)
        } else {
            DispatchQueue.main.async {
                UIApplication.shared.endBackgroundTask(taskId)
            }
        }
    }

    func backgroundRunActive() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return runSessionActive && appIsBackgrounded && runBackgroundTaskId != .invalid
    }

    private func beginRunBackgroundTaskIfNeeded() {
        guard Thread.isMainThread else {
            DispatchQueue.main.async { [weak self] in self?.beginRunBackgroundTaskIfNeeded() }
            return
        }
        lock.lock()
        appIsBackgrounded = true
        let shouldBegin = runSessionActive && runBackgroundTaskId == .invalid
        lock.unlock()
        guard shouldBegin else { return }

        var createdTask: UIBackgroundTaskIdentifier = .invalid
        createdTask = UIApplication.shared.beginBackgroundTask(withName: "Rustudio Run/Play simulation") { [weak self] in
            guard let self else { return }
            self.lock.lock()
            if self.runBackgroundTaskId == createdTask {
                self.runBackgroundTaskId = .invalid
            }
            self.lock.unlock()
            if createdTask != .invalid {
                UIApplication.shared.endBackgroundTask(createdTask)
            }
        }
        guard createdTask != .invalid else { return }
        lock.lock()
        let keep = runSessionActive && appIsBackgrounded && runBackgroundTaskId == .invalid
        if keep { runBackgroundTaskId = createdTask }
        lock.unlock()
        if !keep { UIApplication.shared.endBackgroundTask(createdTask) }
    }

    private func endRunBackgroundTask() {
        lock.lock()
        appIsBackgrounded = false
        let taskId = runBackgroundTaskId
        runBackgroundTaskId = .invalid
        lock.unlock()
        guard taskId != .invalid else { return }
        if Thread.isMainThread {
            UIApplication.shared.endBackgroundTask(taskId)
        } else {
            DispatchQueue.main.async {
                UIApplication.shared.endBackgroundTask(taskId)
            }
        }
    }

"""
        src = src[:idx] + methods + src[idx:]

    # Keep the existing networking assertion; add the simulation assertion alongside it.
    if ("self?.beginRunBackgroundTaskIfNeeded()\n        }" not in src and "self?.appDidEnterBackground()\n        }" not in src):
        old = """        nc.addObserver(
            forName: UIApplication.didEnterBackgroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.beginBackgroundKeepAliveTask()
        }
"""
        new = old.replace(
            "            self?.beginBackgroundKeepAliveTask()\n",
            "            self?.beginBackgroundKeepAliveTask()\n            self?.beginRunBackgroundTaskIfNeeded()\n",
            1,
        )
        if old not in src:
            raise SystemExit("Swift didEnterBackground observer changed")
        src = src.replace(old, new, 1)
    if ("self?.endRunBackgroundTask()\n        }" not in src and "self?.appWillEnterForeground()\n        }" not in src):
        old = """        nc.addObserver(
            forName: UIApplication.willEnterForegroundNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            self?.endBackgroundKeepAliveTask()
        }
"""
        new = old.replace(
            "            self?.endBackgroundKeepAliveTask()\n",
            "            self?.endBackgroundKeepAliveTask()\n            self?.endRunBackgroundTask()\n",
            1,
        )
        if old not in src:
            raise SystemExit("Swift willEnterForeground observer changed")
        src = src.replace(old, new, 1)

    if '@_cdecl("rustudio_ios_begin_run_session")' not in src:
        anchor = '@_cdecl("rustudio_ios_is_ipad")'
        idx = src.find(anchor)
        if idx < 0:
            raise SystemExit("Swift C export insertion point changed")
        src = src[:idx] + """@_cdecl("rustudio_ios_begin_run_session")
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

""" + src[idx:]
    write(rel, src)

def add_chat_regression_test():
    rel = "crates/rustudio-player/src/play_multi_client_tests.rs"
    src = read(rel)
    if "fn multi_client_text_chat_broadcasts_to_all_eligible_clients()" in src:
        return
    test = r'''

/// TextChatService messages are visible to every eligible joined client.
#[test]
fn multi_client_text_chat_broadcasts_to_all_eligible_clients() {
    let mut game = Game::new(None);
    game.fixed_dt = Some(1.0 / 60.0);
    game.start_play_multi_joined(2);
    tick(&mut game, 12);

    for idx in 0..2 {
        assert_eq!(
            game.run_luau_client(
                idx,
                r#"
                _G.chat_received = {}
                local text_chat = game:GetService("TextChatService")
                text_chat.MessageReceived:Connect(function(message)
                    if message.Status == Enum.TextChatMessageStatus.Success then
                        table.insert(_G.chat_received, message.Text)
                    end
                end)
                "#,
            ),
            None
        );
    }

    assert_eq!(
        game.run_luau_client(
            0,
            r#"
            local channels = game:GetService("TextChatService"):FindFirstChild("TextChannels")
            assert(channels and channels:FindFirstChild("RBXGeneral"), "RBXGeneral channel exists")
            channels.RBXGeneral:SendAsync("from-player1")
            "#,
        ),
        None
    );
    tick(&mut game, 4);

    assert_eq!(
        eval_client(&mut game, 0, r#"table.concat(_G.chat_received, ",")"#),
        "from-player1",
        "Player1 should receive its own accepted chat message"
    );
    assert_eq!(
        eval_client(&mut game, 1, r#"table.concat(_G.chat_received, ",")"#),
        "from-player1",
        "Player2 must receive Player1's accepted chat message"
    );
}
'''
    write(rel, src.rstrip() + test + "\n")

def main():
    patch_text_chat()
    patch_run_session_rust()
    patch_run_session_swift()
    add_chat_regression_test()
    print("Preserved multi-client chat broadcast and iOS Run-session background handling.")

if __name__ == "__main__":
    main()
