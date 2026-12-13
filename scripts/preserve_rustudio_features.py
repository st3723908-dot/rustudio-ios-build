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

    original_player = """        let Some(player) = self.play.as_ref().map(|p| p.player) else {
            return;
        };
"""
    updated_player = """        let Some((player, sender_index, client_count)) = self
            .play
            .as_ref()
            .map(|p| (p.player, p.active_client, p.client_count))
        else {
            return;
        };
        if client_count == 0 || sender_index >= client_count {
            return;
        }
"""
    if updated_player not in src:
        if original_player not in src:
            if "for recipient_index in 0..client_count" in src:
                return
            raise SystemExit("Text-chat player selection block changed; refusing a broad replacement")
        src = src.replace(original_player, updated_player, 1)

    original_delivery = """            if to.contains(&uid) {
                let client_ch = server_ch.and_then(|sc| self.client_of(sc));
                if m.kind == "legacy" || client_ch.is_some() {
                    self.with_side(Side::Client, |rt, _, _| {
                        pc::client_receive(&rt.lua, client_ch, uid, &m);
                        rt.dispatch();
                    });
                }
            }
"""
    updated_delivery = """            for recipient_index in 0..client_count {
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
"""
    if updated_delivery not in src:
        if original_delivery not in src:
            if "for recipient_index in 0..client_count" in src:
                return
            raise SystemExit("Text-chat delivery block changed; refusing a broad replacement")
        src = src.replace(original_delivery, updated_delivery, 1)

    write(rel, src)

def patch_game_viewport_gesture_guard():
    rel = "crates/rustudio-player/src/play_game.rs"
    src = read(rel)

    original_signature = """    pub fn game_viewport(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        resp: &egui::Response,
        gui_took: bool,
    ) -> bool {
"""
    guarded_signature = """    pub fn game_viewport(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        resp: &egui::Response,
        gui_took: bool,
    ) -> bool {
        self.game_viewport_with_gesture_guard(ui, rect, resp, gui_took, false, false)
    }

    /// Keeps gestures that start on an editor panel out of game/player input
    /// until the pointer or touch is released.
    pub fn game_viewport_with_gesture_guard(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        resp: &egui::Response,
        gui_took: bool,
        ui_pointer_blocked: bool,
        ui_scroll_blocked: bool,
    ) -> bool {
"""
    if guarded_signature not in src:
        if original_signature not in src:
            raise SystemExit("Game viewport signature changed; refusing to patch")
        src = src.replace(original_signature, guarded_signature, 1)

    original_over_gui = "        let over_gui = gui_took || self.gui.pointer_over_sink() || core_menu || menu;\n"
    guarded_over_gui = "        let over_gui = gui_took || self.gui.pointer_over_sink() || core_menu || menu || ui_pointer_blocked || ui_scroll_blocked;\n"
    if guarded_over_gui not in src:
        if original_over_gui not in src:
            raise SystemExit("Game viewport GUI hit-test changed; refusing to patch")
        src = src.replace(original_over_gui, guarded_over_gui, 1)

    original_touch_start = """        let mut touch_events = Vec::new();
        if self.touch_mode() {
"""
    guarded_touch_start = """        let mut touch_events = Vec::new();
        if ui_pointer_blocked {
            // A dock/HUD-origin gesture is not a game touch. Reset synthesized
            // touch state so dropped touch-end events cannot keep the character moving.
            self.multi_touch_frame_events.clear();
            self.multi_touch.clear();
            self.touch = Default::default();
            self.touch_gpe.clear();
        }
        if self.touch_mode() {
"""
    if guarded_touch_start not in src:
        if original_touch_start not in src:
            raise SystemExit("Game viewport touch-input boundary changed; refusing to patch")
        src = src.replace(original_touch_start, guarded_touch_start, 1)

    original_native_events = "                touch_events.extend(std::mem::take(&mut self.multi_touch_frame_events));\n"
    guarded_native_events = """                if !ui_pointer_blocked {
                    touch_events.extend(std::mem::take(&mut self.multi_touch_frame_events));
                } else {
                    self.multi_touch_frame_events.clear();
                }
"""
    if guarded_native_events not in src:
        if original_native_events not in src:
            raise SystemExit("Native multi-touch event boundary changed; refusing to patch")
        src = src.replace(original_native_events, guarded_native_events, 1)

    original_fallback_touch = """            } else if let Some((centre, screen)) = self.touch_frame() {
                let (alt, shift, down, t) = ctx.input(|i| (i.modifiers.alt, i.modifiers.shift, i.pointer.primary_down(), i.time));
"""
    guarded_fallback_touch = """            } else if let Some((centre, screen)) = self.touch_frame().filter(|_| !ui_pointer_blocked) {
                let (alt, shift, down, t) = ctx.input(|i| (i.modifiers.alt, i.modifiers.shift, i.pointer.primary_down(), i.time));
"""
    if guarded_fallback_touch not in src:
        if original_fallback_touch not in src:
            raise SystemExit("Touch-emulation fallback changed; refusing to patch")
        src = src.replace(original_fallback_touch, guarded_fallback_touch, 1)

    write(rel, src)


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
    if "private var runBackgroundTaskId:" not in src:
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

def patch_legacy_syntax_fixes():
    # The preserved pre-0.11.1 branch accidentally concatenated adjacent
    # attributes/declarations in two files. Repair only the exact corrupt lines.
    rel = "src/app.rs"
    src = read(rel)
    bad = "mod patched_model_import_tests#[cfg(test)]\n"
    if bad in src:
        src = src.replace(bad, "", 1)
        write(rel, src)
    elif src.count("mod patched_model_import_tests {") != 1:
        raise SystemExit("Legacy app.rs model-import test boundary is not in a known state")

    rel = "src/script_editor/autocomplete.rs"
    src = read(rel)
    bad = "    fn stdlib_datatypes_and_enums() {    #[test]\n"
    if bad in src:
        src = src.replace(bad, "", 1)
        write(rel, src)
    elif src.count("fn stdlib_datatypes_and_enums() {") != 1:
        raise SystemExit("Legacy autocomplete test boundary is not in a known state")


def main():
    patch_legacy_syntax_fixes()
    patch_text_chat()
    patch_game_viewport_gesture_guard()
    patch_run_session_rust()
    patch_run_session_swift()
    add_chat_regression_test()
    print("Preserved multi-client chat broadcast and iOS Run-session background handling.")

if __name__ == "__main__":
    main()
