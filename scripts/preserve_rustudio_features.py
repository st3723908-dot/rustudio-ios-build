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


def patch_github_plugin_import_ui():
    rel = "src/plugin_store/mod.rs"
    src = read(rel)
    module_anchor = "pub mod import;\n"
    module_decl = '#[cfg(not(target_arch = "wasm32"))]\npub mod github;\n'
    if "pub mod github;" not in src:
        if module_anchor not in src:
            raise SystemExit("Plugin store module insertion point changed")
        src = src.replace(module_anchor, module_anchor + module_decl, 1)
        write(rel, src)

    rel = "src/plugin_store/ui.rs"
    src = read(rel)
    fields_anchor = "    pub import_status: Option<(String, bool)>,\n"
    fields = """    #[cfg(not(target_arch = "wasm32"))]
    pub github_url: String,
    #[cfg(not(target_arch = "wasm32"))]
    pub github_importing: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub github_status: Option<(String, bool)>,
    #[cfg(not(target_arch = "wasm32"))]
    pub github_receiver: Option<std::sync::mpsc::Receiver<Result<super::github::ImportPreview, String>>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub github_preview: Option<super::github::ImportPreview>,
"""
    if "pub github_receiver:" not in src:
        if fields_anchor not in src:
            raise SystemExit("Manage Plugins state insertion point changed")
        src = src.replace(fields_anchor, fields_anchor + fields, 1)

    actions_anchor = "    let mut actions = Vec::new();\n    prompts(ctx);\n"
    actions_update = """    let mut actions = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    poll_github_import(m);
    prompts(ctx);
"""
    if actions_update not in src:
        if actions_anchor not in src:
            raise SystemExit("Manage Plugins frame insertion point changed")
        src = src.replace(actions_anchor, actions_update, 1)

    section_anchor = """            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
"""
    section_update = """            #[cfg(not(target_arch = "wasm32"))]
            if m.ui.tab == ManageTab::Plugins {
                github_import_section(ui, m);
            }
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
"""
    if section_update not in src:
        if section_anchor not in src:
            raise SystemExit("Manage Plugins GitHub section insertion point changed")
        src = src.replace(section_anchor, section_update, 1)

    if "fn github_import_section(" not in src:
        fn_anchor = "fn plugin_description<'a>"
        idx = src.find(fn_anchor)
        if idx < 0:
            raise SystemExit("Manage Plugins helper insertion point changed")
        helpers = r'''
#[cfg(not(target_arch = "wasm32"))]
fn poll_github_import(m: &mut PluginManager) {
    use std::sync::mpsc::TryRecvError;

    match m.ui.github_receiver.as_ref().map(|rx| rx.try_recv()) {
        Some(Ok(Ok(preview))) => {
            m.ui.github_receiver = None;
            m.ui.github_importing = false;
            m.ui.github_status = Some((
                format!("Inspected {} plugin file(s) from {}/{}.", preview.files.len(), preview.owner, preview.repository),
                false,
            ));
            m.ui.github_preview = Some(preview);
        }
        Some(Ok(Err(error))) => {
            m.ui.github_receiver = None;
            m.ui.github_importing = false;
            m.ui.github_preview = None;
            m.ui.github_status = Some((error, true));
        }
        Some(Err(TryRecvError::Disconnected)) => {
            m.ui.github_receiver = None;
            m.ui.github_importing = false;
            m.ui.github_status = Some(("GitHub inspection stopped before returning a result.".into(), true));
        }
        Some(Err(TryRecvError::Empty)) | None => {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn github_import_section(ui: &mut egui::Ui, m: &mut PluginManager) {
    let mut inspect = false;
    let mut cancel = false;
    let mut install = false;

    egui::CollapsingHeader::new("Install from GitHub")
        .default_open(false)
        .show(ui, |ui| {
            ui.label(
                RichText::new("Paste a public GitHub repository, folder, plugin file, or raw-file link.")
                    .small()
                    .color(theme::text_dim()),
            );
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 76.0).max(100.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut m.ui.github_url)
                        .hint_text("https://github.com/owner/plugin")
                        .desired_width(width),
                );
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    inspect = true;
                }
                if ui
                    .add_enabled(
                        !m.ui.github_importing && !m.ui.github_url.trim().is_empty(),
                        egui::Button::new("Inspect"),
                    )
                    .clicked()
                {
                    inspect = true;
                }
            });
            ui.label(
                RichText::new("Supported: .lua, .luau, .rbxm, .rbxmx. Files are validated and previewed before installation.")
                    .small()
                    .color(theme::text_dim()),
            );
            if m.ui.github_importing {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label("Inspecting GitHub repository and downloading plugin files…");
                });
            }
            if let Some((message, is_error)) = m.ui.github_status.as_ref() {
                let color = if *is_error { theme::error() } else { switch_green() };
                ui.label(RichText::new(message).small().color(color));
            }
            if let Some(preview) = m.ui.github_preview.as_ref() {
                ui.separator();
                ui.label(RichText::new(format!("{}/{}", preview.owner, preview.repository)).strong());
                ui.label(
                    RichText::new(format!("Branch: {} · {} file(s) · {:.1} KiB", preview.branch, preview.files.len(), preview.total_bytes as f32 / 1024.0))
                        .small()
                        .color(theme::text_dim()),
                );
                ui.label(RichText::new(&preview.description).small());
                for file in &preview.files {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("•").color(accent_blue()));
                        ui.label(&file.path);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(file.kind).small().color(theme::text_dim()));
                        });
                    });
                }
                ui.label(
                    RichText::new("Review the repository before installing. Imported plugin scripts run as local plugins.")
                        .small()
                        .color(theme::warn()),
                );
                ui.horizontal(|ui| {
                    if ui.button("Download & Install").clicked() {
                        install = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            }
        });

    if inspect {
        match super::github::inspect(&m.ui.github_url) {
            Ok(receiver) => {
                m.ui.github_receiver = Some(receiver);
                m.ui.github_importing = true;
                m.ui.github_preview = None;
                m.ui.github_status = Some(("GitHub link accepted. Inspecting repository contents…".into(), false));
            }
            Err(error) => {
                m.ui.github_receiver = None;
                m.ui.github_importing = false;
                m.ui.github_preview = None;
                m.ui.github_status = Some((error, true));
            }
        }
    }

    if cancel {
        m.ui.github_preview = None;
        m.ui.github_status = None;
    }

    if install {
        if let Some(preview) = m.ui.github_preview.take() {
            let owner = preview.owner.clone();
            let repository = preview.repository.clone();
            let mut installed = Vec::new();
            let mut errors = Vec::new();

            for file in preview.files {
                let file_name = file.path.rsplit('/').next().unwrap_or("Plugin.lua");
                let extension = file.path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                let path = if extension == "rbxm" || extension == "rbxmx" {
                    m.store.plugins_dir.join(format!("GitHub_{owner}_{repository}_{file_name}"))
                } else {
                    m.store.plugins_dir.join("GitHub").join(format!("{owner}_{repository}")).join(&file.path)
                };

                match m.save_local(&path, &file.bytes) {
                    Ok(plugin) => installed.push(plugin.name),
                    Err(error) => errors.push(format!("{}: {error}", file.path)),
                }
            }

            if errors.is_empty() {
                m.ui.github_status = Some((
                    format!("Installed {} plugin file(s) from {owner}/{repository}.", installed.len()),
                    false,
                ));
            } else {
                m.ui.github_status = Some((
                    format!("Installed {} file(s); {} failed: {}", installed.len(), errors.len(), errors.join(" · ")),
                    true,
                ));
            }
        }
    }
}

'''
        src = src[:idx] + helpers + src[idx:]

    write(rel, src)


def main():
    patch_legacy_syntax_fixes()
    patch_github_plugin_import_ui()
    patch_text_chat()
    patch_game_viewport_gesture_guard()
    patch_run_session_rust()
    patch_run_session_swift()
    add_chat_regression_test()
    print("Preserved multi-client chat broadcast and iOS Run-session background handling.")

if __name__ == "__main__":
    main()
