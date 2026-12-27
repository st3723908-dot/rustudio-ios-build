//! Persistent long-term knowledge store for the LarpStudio AI assistant.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as J};
use std::path::PathBuf;

const MAX_ENTRIES: usize = 20_000;
const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const MAX_STORE_BYTES: usize = 512 * 1024 * 1024;
const UI_STATE_ID: &str = "larpstudio_vault_ui_state";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultEntry {
    pub id: String,
    pub title: String,
    pub content: String,
    pub category: String,
    pub tags: Vec<String>,
    pub pinned: bool,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl Default for VaultEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            content: String::new(),
            category: "General".into(),
            tags: Vec::new(),
            pinned: false,
            created_ms: 0,
            updated_ms: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultStore {
    pub version: u32,
    pub entries: Vec<VaultEntry>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(not(target_arch = "wasm32"))]
fn store_path() -> Option<PathBuf> {
    // Keep the original location so existing Vault data survives this upgrade.
    // HOME is a reliable final fallback inside the iOS application sandbox.
    dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .map(|root| root.join("rustudio").join("vault").join("vault.json"))
}

#[cfg(target_os = "ios")]
fn files_backup_path() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join("Documents").join("LarpStudio Vault Backup.json"))
}

#[cfg(target_os = "ios")]
fn write_files_backup(bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let path = files_backup_path().ok_or("The iOS app home directory is unavailable.")?;
    let parent = path.parent().ok_or("The iOS Documents directory is unavailable.")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("Could not create Files backup: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true).truncate(true).write(true).open(&tmp)
        .map_err(|e| format!("Could not open Files backup: {e}"))?;
    file.write_all(bytes).map_err(|e| format!("Could not write Files backup: {e}"))?;
    file.sync_all().map_err(|e| format!("Could not flush Files backup: {e}"))?;
    drop(file);
    std::fs::rename(&tmp, &path).map_err(|e| format!("Could not commit Files backup: {e}"))?;
    Ok(())
}

fn read_store_file(path: &std::path::Path) -> Result<Option<VaultStore>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let metadata = std::fs::metadata(path)
        .map_err(|e| format!("Vault metadata ({}): {e}", path.display()))?;
    if metadata.len() > MAX_STORE_BYTES as u64 {
        return Err(format!("Vault file {} exceeds the 512 MiB safety limit.", path.display()));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Could not read Vault {}: {e}", path.display()))?;
    let mut store: VaultStore = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Vault data {} is invalid: {e}", path.display()))?;
    if store.entries.len() > MAX_ENTRIES {
        return Err(format!(
            "Vault file {} contains more than {MAX_ENTRIES} entries; it was left untouched.",
            path.display()
        ));
    }
    store.version = 1;
    Ok(Some(store))
}

fn load_store() -> Result<VaultStore, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let path = store_path().ok_or("The app data directory is unavailable.")?;
        match read_store_file(&path) {
            Ok(Some(store)) => return Ok(store),
            Ok(None) => {}
            Err(primary_error) => {
                let mut candidates = vec![
                    path.with_extension("json.bak"),
                    path.with_extension("json.bak2"),
                    path.with_extension("json.tmp"),
                ];
                #[cfg(target_os = "ios")]
                if let Some(files_backup) = files_backup_path() {
                    candidates.push(files_backup);
                }
                for candidate in &candidates {
                    if let Ok(Some(store)) = read_store_file(candidate) {
                        // Restore the newest valid copy without deleting the recovery source.
                        let _ = save_store(&store);
                        return Ok(store);
                    }
                }
                return Err(format!(
                    "{primary_error} No valid automatic recovery copy was found. The original file was not overwritten."
                ));
            }
        }

        // A missing primary file can happen after an interrupted first save or a restore.
        let mut candidates = vec![
            path.with_extension("json.bak"),
            path.with_extension("json.bak2"),
            path.with_extension("json.tmp"),
        ];
        #[cfg(target_os = "ios")]
        if let Some(files_backup) = files_backup_path() {
            candidates.push(files_backup);
        }
        let mut recovery_errors = Vec::new();
        for candidate in &candidates {
            match read_store_file(candidate) {
                Ok(Some(store)) => {
                    eprintln!("LarpStudio Vault: recovered {} entries from {}", store.entries.len(), candidate.display());
                    let _ = save_store(&store);
                    return Ok(store);
                }
                Ok(None) => {}
                Err(error) => recovery_errors.push(error),
            }
        }
        if !recovery_errors.is_empty() {
            return Err(format!(
                "The primary Vault file is missing and one or more recovery copies are damaged. No empty Vault was created. {}",
                recovery_errors.join(" | ")
            ));
        }
        Ok(VaultStore { version: 1, entries: Vec::new() })
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err("Persistent Vault storage is not available in this web build.".into())
    }
}

fn save_store(store: &VaultStore) -> Result<(), String> {
    if store.entries.len() > MAX_ENTRIES {
        return Err(format!("Vault supports at most {MAX_ENTRIES} entries."));
    }
    let bytes = serde_json::to_vec(store).map_err(|e| format!("Could not encode Vault: {e}"))?;
    if bytes.len() > MAX_STORE_BYTES {
        return Err("Vault has reached its 512 MiB storage limit.".into());
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;

        let path = store_path().ok_or("The app data directory is unavailable.")?;
        let parent = path.parent().ok_or("Vault storage path has no parent.")?;
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create Vault directory: {e}"))?;

        let tmp = path.with_extension("json.tmp");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp)
            .map_err(|e| format!("Could not open Vault temporary file: {e}"))?;
        file.write_all(&bytes).map_err(|e| format!("Could not write Vault: {e}"))?;
        file.sync_all().map_err(|e| format!("Could not flush Vault to storage: {e}"))?;
        drop(file);

        // Rotate only a valid current file. Keep two recovery generations so a
        // damaged write or interrupted update cannot silently replace good data.
        if matches!(read_store_file(&path), Ok(Some(_))) {
            let backup = path.with_extension("json.bak");
            let backup2 = path.with_extension("json.bak2");
            if matches!(read_store_file(&backup), Ok(Some(_))) {
                let _ = std::fs::copy(&backup, &backup2);
            }
            std::fs::copy(&path, &backup)
                .map_err(|e| format!("Could not preserve the previous Vault backup: {e}"))?;
            std::fs::File::open(&backup)
                .and_then(|f| f.sync_all())
                .map_err(|e| format!("Could not flush the previous Vault backup: {e}"))?;
        }

        // rename is atomic on the iOS sandbox filesystem. The old primary stays
        // intact until the complete, flushed temporary file is committed.
        std::fs::rename(&tmp, &path)
            .map_err(|e| format!("Could not commit Vault update: {e}"))?;
        if let Ok(directory) = std::fs::File::open(parent) {
            let _ = directory.sync_all();
        }
        #[cfg(target_os = "ios")]
        if let Err(error) = write_files_backup(&bytes) {
            eprintln!("LarpStudio Vault: local save succeeded but Files backup refresh failed: {error}");
        }
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        Err("Persistent Vault storage is not available in this web build.".into())
    }
}

fn required<'a>(args: &'a J, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(J::as_str).map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} must be a non-empty string"))
}

fn tags_from(args: &J) -> Vec<String> {
    args.get("tags").and_then(J::as_array).map(|items| {
        items.iter().filter_map(J::as_str)
            .map(str::trim).filter(|s| !s.is_empty())
            .map(|s| s.chars().take(64).collect::<String>())
            .take(64).collect()
    }).unwrap_or_default()
}

fn entry_json(entry: &VaultEntry) -> J {
    serde_json::to_value(entry).unwrap_or(J::Null)
}

fn make_id(store: &VaultStore) -> String {
    let stamp = now_ms();
    let mut id = format!("vault-{stamp}");
    let mut suffix = 1u64;
    while store.entries.iter().any(|e| e.id == id) {
        id = format!("vault-{stamp}-{suffix}");
        suffix += 1;
    }
    id
}

pub fn mcp_call(tool: &str, args: &J) -> Result<crate::mcp::server::ToolResult, String> {
    let mut store = load_store()?;
    match tool {
        "vault_backup" => {
            save_store(&store)?;
            Ok(crate::mcp::server::ToolResult::json(&json!({
                "ok": true,
                "entries": store.entries.len(),
                "message": "Vault checkpoint saved with automatic recovery copies."
            })))
        }
        "vault_stats" => {
            let bytes = serde_json::to_vec(&store).map_or(0, |b| b.len());
            let pinned = store.entries.iter().filter(|e| e.pinned).count();
            Ok(crate::mcp::server::ToolResult::json(&json!({
                "entries": store.entries.len(),
                "pinned": pinned,
                "bytes_used": bytes,
                "max_bytes": MAX_STORE_BYTES,
                "max_entries": MAX_ENTRIES,
                "storage": "local persistent app data",
                "backup_policy": "atomic writes, two automatic recovery generations, and an iOS Documents JSON backup",
                "files_backup": if cfg!(target_os = "ios") { "Documents/LarpStudio Vault Backup.json" } else { "not available on this platform" }
            })))
        }
        "vault_list" => {
            let offset = args.get("offset").and_then(J::as_u64).unwrap_or(0) as usize;
            let limit = args.get("limit").and_then(J::as_u64).unwrap_or(100).clamp(1, 500) as usize;
            let mut entries = store.entries.clone();
            entries.sort_by_key(|e| (!e.pinned, std::cmp::Reverse(e.updated_ms)));
            let total = entries.len();
            let page = entries.iter().skip(offset).take(limit).map(entry_json).collect::<Vec<_>>();
            Ok(crate::mcp::server::ToolResult::json(&json!({
                "total": total, "offset": offset, "limit": limit, "entries": page
            })))
        }
        "vault_search" => {
            let query = args.get("query").and_then(J::as_str).unwrap_or("").trim().to_lowercase();
            let category = args.get("category").and_then(J::as_str).map(str::to_lowercase);
            let tag = args.get("tag").and_then(J::as_str).map(str::to_lowercase);
            let limit = args.get("limit").and_then(J::as_u64).unwrap_or(30).clamp(1, 200) as usize;
            let results = store.entries.iter()
                .filter(|e| category.as_ref().map_or(true, |c| e.category.eq_ignore_ascii_case(c)))
                .filter(|e| tag.as_ref().map_or(true, |t| e.tags.iter().any(|x| x.eq_ignore_ascii_case(t))))
                .filter(|e| query.is_empty() || e.title.to_lowercase().contains(&query)
                    || e.content.to_lowercase().contains(&query)
                    || e.tags.iter().any(|t| t.to_lowercase().contains(&query)))
                .take(limit).map(entry_json).collect::<Vec<_>>();
            Ok(crate::mcp::server::ToolResult::json(&json!({
                "query": query, "count": results.len(), "results": results
            })))
        }
        "vault_get" => {
            let id = required(args, "id")?;
            let entry = store.entries.iter().find(|e| e.id == id)
                .ok_or_else(|| format!("Vault entry {id:?} was not found."))?;
            Ok(crate::mcp::server::ToolResult::json(&entry_json(entry)))
        }
        "vault_save" => {
            let title = required(args, "title")?;
            let content = required(args, "content")?;
            if content.len() > MAX_ENTRY_BYTES {
                return Err("Vault entry exceeds the 32 MiB per-entry limit.".into());
            }
            let now = now_ms();
            let entry = VaultEntry {
                id: make_id(&store),
                title: title.chars().take(300).collect(),
                content: content.to_string(),
                category: args.get("category").and_then(J::as_str).unwrap_or("General").chars().take(100).collect(),
                tags: tags_from(args),
                pinned: args.get("pinned").and_then(J::as_bool).unwrap_or(false),
                created_ms: now,
                updated_ms: now,
            };
            store.entries.push(entry.clone());
            save_store(&store)?;
            Ok(crate::mcp::server::ToolResult::json(&entry_json(&entry)))
        }
        "vault_update" => {
            let id = required(args, "id")?;
            let entry = store.entries.iter_mut().find(|e| e.id == id)
                .ok_or_else(|| format!("Vault entry {id:?} was not found."))?;
            if let Some(title) = args.get("title").and_then(J::as_str) {
                if title.trim().is_empty() { return Err("title cannot be empty".into()); }
                entry.title = title.trim().chars().take(300).collect();
            }
            if let Some(content) = args.get("content").and_then(J::as_str) {
                if content.len() > MAX_ENTRY_BYTES { return Err("Vault entry exceeds the 32 MiB per-entry limit.".into()); }
                entry.content = content.to_string();
            }
            if let Some(category) = args.get("category").and_then(J::as_str) {
                entry.category = category.chars().take(100).collect();
            }
            if args.get("tags").is_some() { entry.tags = tags_from(args); }
            if let Some(pinned) = args.get("pinned").and_then(J::as_bool) { entry.pinned = pinned; }
            entry.updated_ms = now_ms();
            let updated = entry.clone();
            save_store(&store)?;
            Ok(crate::mcp::server::ToolResult::json(&entry_json(&updated)))
        }
        "vault_delete" => {
            let id = required(args, "id")?;
            let before = store.entries.len();
            store.entries.retain(|e| e.id != id);
            if store.entries.len() == before {
                return Err(format!("Vault entry {id:?} was not found."));
            }
            save_store(&store)?;
            Ok(crate::mcp::server::ToolResult::json(&json!({
                "deleted": id, "remaining": store.entries.len()
            })))
        }
        "vault_export" => {
            let data = serde_json::to_string_pretty(&store).map_err(|e| e.to_string())?;
            Ok(crate::mcp::server::ToolResult::text(data))
        }
        "vault_import" => {
            let imported: VaultStore = if let Some(raw) = args.get("json").and_then(J::as_str) {
                serde_json::from_str(raw).map_err(|e| format!("Import JSON is invalid: {e}"))?
            } else {
                serde_json::from_value(args.get("data").cloned().unwrap_or(J::Null))
                    .map_err(|e| format!("Import data is invalid: {e}"))?
            };
            if imported.entries.len() > MAX_ENTRIES {
                return Err(format!("Import exceeds the {MAX_ENTRIES} entry limit."));
            }
            let mut added = 0usize;
            for mut entry in imported.entries {
                if entry.title.trim().is_empty() || entry.content.len() > MAX_ENTRY_BYTES { continue; }
                if entry.id.is_empty() || store.entries.iter().any(|e| e.id == entry.id) {
                    entry.id = make_id(&store);
                }
                if entry.created_ms == 0 { entry.created_ms = now_ms(); }
                entry.updated_ms = now_ms();
                store.entries.push(entry);
                added += 1;
                if store.entries.len() >= MAX_ENTRIES { break; }
            }
            save_store(&store)?;
            Ok(crate::mcp::server::ToolResult::json(&json!({
                "imported": added, "total": store.entries.len()
            })))
        }
        _ => Err(format!("Unknown Vault tool: {tool}")),
    }
}

#[derive(Clone, Default)]
struct VaultUiState {
    query: String,
    selected: Option<String>,
    title: String,
    content: String,
    category: String,
    tags: String,
    pinned: bool,
    import_json: String,
    importing: bool,
    notice: String,
}

pub fn ui(ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::new(UI_STATE_ID);
    let mut state = ctx.data(|d| d.get_temp::<VaultUiState>(id)).unwrap_or_default();
    let mut store = match load_store() {
        Ok(store) => store,
        Err(error) => {
            ui.heading("Vault");
            ui.colored_label(egui::Color32::RED, "Vault storage unavailable");
            ui.label(error);
            ui.label("The existing Vault file was left untouched. Check app storage permissions or restore a backup.");
            return;
        }
    };

    ui.heading("Vault");
    ui.label("Persistent AI knowledge library — saved outside the current chat context.");
    ui.label("Every save is committed atomically, with two automatic recovery copies. On iPhone, a JSON backup is also refreshed in the app's Documents folder for access through Files.");
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{} memories", store.entries.len()));
        ui.separator();
        ui.label(format!("{} pinned", store.entries.iter().filter(|e| e.pinned).count()));
        ui.separator();
        ui.label(format!("{:.1} MB used", serde_json::to_vec(&store).map_or(0, |b| b.len()) as f64 / 1_048_576.0));
    });
    ui.separator();

    ui.horizontal(|ui| {
        ui.label("Search");
        ui.add(egui::TextEdit::singleline(&mut state.query).desired_width(ui.available_width().min(320.0)));
        if ui.button("New memory").clicked() {
            state.selected = None;
            state.title.clear();
            state.content.clear();
            state.category = "General".into();
            state.tags.clear();
            state.pinned = false;
            state.notice.clear();
        }
        if ui.button("Export").clicked() {
            match serde_json::to_string_pretty(&store) {
                Ok(data) => { ctx.copy_text(data); state.notice = "Vault backup copied as JSON.".into(); }
                Err(e) => state.notice = format!("Export failed: {e}"),
            }
        }
        if ui.button("Backup now").clicked() {
            match save_store(&store) {
                Ok(()) => state.notice = "Vault saved. Automatic recovery copies refreshed.".into(),
                Err(e) => state.notice = format!("Backup failed: {e}"),
            }
        }
        if ui.button("Import").clicked() { state.importing = !state.importing; }
    });
    if state.importing {
        ui.label("Paste a Vault JSON backup below, then import it. Existing entries are preserved.");
        ui.add(egui::TextEdit::multiline(&mut state.import_json).desired_rows(5).desired_width(f32::INFINITY));
        if ui.button("Import backup").clicked() {
            match serde_json::from_str::<VaultStore>(&state.import_json) {
                Ok(imported) => {
                    let mut added = 0usize;
                    for mut entry in imported.entries {
                        if entry.title.trim().is_empty() || entry.content.len() > MAX_ENTRY_BYTES { continue; }
                        if entry.id.is_empty() || store.entries.iter().any(|e| e.id == entry.id) {
                            entry.id = make_id(&store);
                        }
                        if entry.created_ms == 0 { entry.created_ms = now_ms(); }
                        entry.updated_ms = now_ms();
                        store.entries.push(entry);
                        added += 1;
                        if store.entries.len() >= MAX_ENTRIES { break; }
                    }
                    match save_store(&store) {
                        Ok(()) => state.notice = format!("Imported {added} memories."),
                        Err(e) => state.notice = e,
                    }
                    state.import_json.clear();
                    state.importing = false;
                }
                Err(e) => state.notice = format!("Invalid backup: {e}"),
            }
        }
    }

    if !state.notice.is_empty() {
        ui.label(&state.notice);
    }
    ui.separator();

    let query = state.query.to_lowercase();
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2((ui.available_width() * 0.38).max(180.0), ui.available_height()),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.strong("Knowledge");
                egui::ScrollArea::vertical().max_height(ui.available_height()).show(ui, |ui| {
                    let mut entries = store.entries.iter().filter(|e| {
                        query.is_empty() || e.title.to_lowercase().contains(&query)
                            || e.content.to_lowercase().contains(&query)
                            || e.tags.iter().any(|t| t.to_lowercase().contains(&query))
                    }).cloned().collect::<Vec<_>>();
                    entries.sort_by_key(|e| (!e.pinned, std::cmp::Reverse(e.updated_ms)));
                    for entry in entries {
                        let label = if entry.pinned { format!("★ {}", entry.title) } else { entry.title.clone() };
                        if ui.selectable_label(state.selected.as_deref() == Some(entry.id.as_str()), label).clicked() {
                            state.selected = Some(entry.id.clone());
                            state.title = entry.title;
                            state.content = entry.content;
                            state.category = entry.category;
                            state.tags = entry.tags.join(", ");
                            state.pinned = entry.pinned;
                        }
                    }
                });
            },
        );
        ui.separator();
        ui.vertical(|ui| {
            ui.strong(if state.selected.is_some() { "Edit memory" } else { "Create memory" });
            ui.label("Title");
            ui.add(egui::TextEdit::singleline(&mut state.title).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label("Category");
                ui.add(egui::TextEdit::singleline(&mut state.category).desired_width(150.0));
                ui.checkbox(&mut state.pinned, "Pinned");
            });
            ui.label("Tags (comma-separated)");
            ui.add(egui::TextEdit::singleline(&mut state.tags).desired_width(f32::INFINITY));
            ui.label("Knowledge / notes / code / instructions");
            ui.add(egui::TextEdit::multiline(&mut state.content).desired_rows(12).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if ui.button("Save memory").clicked() {
                    if state.title.trim().is_empty() || state.content.trim().is_empty() {
                        state.notice = "A title and content are required.".into();
                    } else if state.content.len() > MAX_ENTRY_BYTES {
                        state.notice = "This entry exceeds the 32 MiB limit.".into();
                    } else {
                        let tags = state.tags.split(',').map(str::trim).filter(|s| !s.is_empty())
                            .map(|s| s.chars().take(64).collect::<String>()).take(64).collect::<Vec<_>>();
                        if let Some(id) = state.selected.clone() {
                            if let Some(entry) = store.entries.iter_mut().find(|e| e.id == id) {
                                entry.title = state.title.trim().chars().take(300).collect();
                                entry.content = state.content.clone();
                                entry.category = if state.category.trim().is_empty() { "General".into() } else { state.category.trim().chars().take(100).collect() };
                                entry.tags = tags;
                                entry.pinned = state.pinned;
                                entry.updated_ms = now_ms();
                            }
                        } else {
                            let now = now_ms();
                            let entry = VaultEntry {
                                id: make_id(&store),
                                title: state.title.trim().chars().take(300).collect(),
                                content: state.content.clone(),
                                category: if state.category.trim().is_empty() { "General".into() } else { state.category.trim().chars().take(100).collect() },
                                tags,
                                pinned: state.pinned,
                                created_ms: now,
                                updated_ms: now,
                            };
                            state.selected = Some(entry.id.clone());
                            store.entries.push(entry);
                        }
                        match save_store(&store) {
                            Ok(()) => state.notice = "Memory saved to persistent Vault.".into(),
                            Err(e) => state.notice = e,
                        }
                    }
                }
                if state.selected.is_some() && ui.button("Delete").clicked() {
                    let id = state.selected.clone().unwrap_or_default();
                    store.entries.retain(|e| e.id != id);
                    match save_store(&store) {
                        Ok(()) => {
                            state.selected = None;
                            state.title.clear();
                            state.content.clear();
                            state.notice = "Memory deleted.".into();
                        }
                        Err(e) => state.notice = e,
                    }
                }
            });
        });
    });
    ctx.data_mut(|d| d.insert_temp(id, state));
}
