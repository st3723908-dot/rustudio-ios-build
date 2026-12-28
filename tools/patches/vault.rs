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

#[derive(Clone)]
struct VaultUiState {
    query: String,
    category_filter: String,
    selected: Option<String>,
    title: String,
    content: String,
    category: String,
    tags: String,
    pinned: bool,
    import_json: String,
    importing: bool,
    notice: String,
    show_help: bool,
    confirm_delete: bool,
}

impl Default for VaultUiState {
    fn default() -> Self {
        Self {
            query: String::new(),
            category_filter: "All".into(),
            selected: None,
            title: String::new(),
            content: String::new(),
            category: "General".into(),
            tags: String::new(),
            pinned: false,
            import_json: String::new(),
            importing: false,
            notice: String::new(),
            show_help: true,
            confirm_delete: false,
        }
    }
}

fn new_memory(state: &mut VaultUiState) {
    state.selected = None;
    state.title.clear();
    state.content.clear();
    state.category = "General".into();
    state.tags.clear();
    state.pinned = false;
    state.confirm_delete = false;
    state.notice.clear();
}

fn memory_template(state: &mut VaultUiState, category: &str, title: &str, content: &str) {
    new_memory(state);
    state.category = category.into();
    state.title = title.into();
    state.content = content.into();
}

fn render_memory_list(
    ui: &mut egui::Ui,
    store: &VaultStore,
    state: &mut VaultUiState,
    max_height: f32,
) {
    let query = state.query.trim().to_lowercase();
    let category = state.category_filter.clone();
    let mut entries = store.entries.iter()
        .filter(|entry| {
            let category_match = category == "All" || entry.category.eq_ignore_ascii_case(&category);
            let query_match = query.is_empty()
                || entry.title.to_lowercase().contains(&query)
                || entry.content.to_lowercase().contains(&query)
                || entry.tags.iter().any(|tag| tag.to_lowercase().contains(&query));
            category_match && query_match
        })
        .cloned()
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| (!entry.pinned, std::cmp::Reverse(entry.updated_ms)));

    if entries.is_empty() {
        ui.group(|ui| {
            ui.strong(if store.entries.is_empty() { "No memories yet" } else { "No matching memories" });
            ui.small(if store.entries.is_empty() {
                "Create a memory on the right or below. Saved items stay in this Vault."
            } else {
                "Try another search or choose the All category."
            });
        });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("larp_vault_memory_list")
        .max_height(max_height)
        .show(ui, |ui| {
            for entry in entries {
                ui.group(|ui| {
                    let is_selected = state.selected.as_deref() == Some(entry.id.as_str());
                    let title = if entry.pinned {
                        format!("★  {}", entry.title)
                    } else {
                        entry.title.clone()
                    };
                    if ui.selectable_label(is_selected, title).clicked() {
                        state.selected = Some(entry.id.clone());
                        state.title = entry.title.clone();
                        state.content = entry.content.clone();
                        state.category = entry.category.clone();
                        state.tags = entry.tags.join(", ");
                        state.pinned = entry.pinned;
                        state.confirm_delete = false;
                        state.notice.clear();
                    }
                    let preview = entry.content.lines().next().unwrap_or("")
                        .chars().take(92).collect::<String>();
                    ui.small(format!("{}  ·  {} tags", entry.category, entry.tags.len()));
                    if !preview.trim().is_empty() {
                        ui.small(preview);
                    }
                });
            }
        });
}

fn save_editor_memory(store: &mut VaultStore, state: &mut VaultUiState) {
    if state.title.trim().is_empty() {
        state.notice = "Add a title so you can find this memory later.".into();
        return;
    }
    if state.content.trim().is_empty() {
        state.notice = "Add some details before saving.".into();
        return;
    }
    if state.content.len() > MAX_ENTRY_BYTES {
        state.notice = "This entry exceeds the 32 MiB limit.".into();
        return;
    }

    let tags = state.tags.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(|tag| tag.chars().take(64).collect::<String>())
        .take(64)
        .collect::<Vec<_>>();
    let category = if state.category.trim().is_empty() {
        "General".to_string()
    } else {
        state.category.trim().chars().take(100).collect()
    };

    let mut updated_existing = false;
    if let Some(id) = state.selected.as_deref() {
        if let Some(entry) = store.entries.iter_mut().find(|entry| entry.id == id) {
            entry.title = state.title.trim().chars().take(300).collect();
            entry.content = state.content.clone();
            entry.category = category.clone();
            entry.tags = tags.clone();
            entry.pinned = state.pinned;
            entry.updated_ms = now_ms();
            updated_existing = true;
        }
    }

    if !updated_existing {
        let now = now_ms();
        let entry = VaultEntry {
            id: make_id(store),
            title: state.title.trim().chars().take(300).collect(),
            content: state.content.clone(),
            category,
            tags,
            pinned: state.pinned,
            created_ms: now,
            updated_ms: now,
        };
        state.selected = Some(entry.id.clone());
        store.entries.push(entry);
    }

    match save_store(store) {
        Ok(()) => {
            state.confirm_delete = false;
            state.notice = "Saved. This memory is now available in your Vault and AI memory tools.".into();
        }
        Err(error) => state.notice = format!("Could not save memory: {error}"),
    }
}

fn delete_editor_memory(store: &mut VaultStore, state: &mut VaultUiState) {
    let Some(id) = state.selected.clone() else {
        state.confirm_delete = false;
        return;
    };
    let before = store.entries.len();
    store.entries.retain(|entry| entry.id != id);
    if store.entries.len() == before {
        state.notice = "That memory could not be found. Refresh the Vault list and try again.".into();
        state.confirm_delete = false;
        return;
    }
    match save_store(store) {
        Ok(()) => {
            new_memory(state);
            state.notice = "Memory deleted.".into();
        }
        Err(error) => state.notice = format!("Delete could not be saved: {error}"),
    }
}

fn render_memory_editor(ui: &mut egui::Ui, store: &mut VaultStore, state: &mut VaultUiState) {
    ui.heading(if state.selected.is_some() { "Edit memory" } else { "Create a memory" });
    ui.small("A memory is a note the LarpStudio AI can look up again later.");

    ui.label("1. Give it a clear title");
    ui.add(
        egui::TextEdit::singleline(&mut state.title)
            .hint_text("Example: My Roblox game uses R15")
            .desired_width(f32::INFINITY),
    );

    ui.label("2. Add the information to remember");
    ui.add(
        egui::TextEdit::multiline(&mut state.content)
            .hint_text("Write the important details here. You can also paste notes, plans, or code.")
            .desired_rows(if ui.available_width() < 420.0 { 7 } else { 11 })
            .desired_width(f32::INFINITY),
    );

    ui.label("3. Organize it");
    ui.horizontal_wrapped(|ui| {
        ui.label("Category");
        ui.add(
            egui::TextEdit::singleline(&mut state.category)
                .hint_text("General, Roblox, Projects...")
                .desired_width(130.0),
        );
        ui.checkbox(&mut state.pinned, "Pin this memory");
    });
    ui.label("Tags (optional, separated by commas)");
    ui.add(
        egui::TextEdit::singleline(&mut state.tags)
            .hint_text("roblox, combat, animation")
            .desired_width(f32::INFINITY),
    );

    ui.horizontal_wrapped(|ui| {
        if ui.button("Save memory").clicked() {
            save_editor_memory(store, state);
        }
        if ui.button("Clear editor").clicked() {
            new_memory(state);
        }
        if state.selected.is_some() && ui.button("Delete").clicked() {
            state.confirm_delete = true;
        }
    });

    if state.confirm_delete {
        ui.group(|ui| {
            ui.colored_label(egui::Color32::RED, "Delete this memory permanently?");
            ui.small("This removes the entry from the Vault. Automatic backups may still contain an older copy.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Yes, delete memory").clicked() {
                    delete_editor_memory(store, state);
                }
                if ui.button("Keep memory").clicked() {
                    state.confirm_delete = false;
                }
            });
        });
    }
}

pub fn ui(ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let id = egui::Id::new(UI_STATE_ID);
    let mut state = ctx.data(|data| data.get_temp::<VaultUiState>(id)).unwrap_or_default();
    let mut store = match load_store() {
        Ok(store) => store,
        Err(error) => {
            ui.heading("Vault");
            ui.colored_label(egui::Color32::RED, "Vault storage is unavailable");
            ui.label(error);
            ui.label("Your existing data was not overwritten. Check app storage or restore a backup before trying again.");
            return;
        }
    };

    if state.selected.as_deref().is_some_and(|id| !store.entries.iter().any(|entry| entry.id == id)) {
        new_memory(&mut state);
    }

    let compact = ui.available_width() < 650.0;
    egui::ScrollArea::vertical()
        .id_salt("larp_vault_main_page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading("Vault");
                ui.label("Your saved knowledge");
            });
            ui.label("Save useful information here so it is not lost when a chat ends. Your AI Assistant can use the same memories.");

            ui.group(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{} memories", store.entries.len()));
                    ui.separator();
                    ui.label(format!("{} pinned", store.entries.iter().filter(|entry| entry.pinned).count()));
                    ui.separator();
                    let bytes = serde_json::to_vec(&store).map_or(0, |data| data.len());
                    ui.label(format!("{:.1} KB stored", bytes as f64 / 1024.0));
                    ui.separator();
                    ui.label("Saved on this device");
                });
            });

            ui.horizontal_wrapped(|ui| {
                if ui.button("＋ New memory").clicked() {
                    new_memory(&mut state);
                }
                if ui.button(if state.importing { "Close import" } else { "Import backup" }).clicked() {
                    state.importing = !state.importing;
                    state.notice.clear();
                }
                if ui.button("Copy backup JSON").clicked() {
                    match serde_json::to_string_pretty(&store) {
                        Ok(data) => {
                            ctx.copy_text(data);
                            state.notice = "Backup copied. Paste it somewhere safe, or paste it into Import backup to restore it.".into();
                        }
                        Err(error) => state.notice = format!("Export failed: {error}"),
                    }
                }
                if ui.button("Backup now").clicked() {
                    match save_store(&store) {
                        Ok(()) => state.notice = "Backup refreshed. On iPhone, a copy is also kept in the app's Files-accessible Documents folder.".into(),
                        Err(error) => state.notice = format!("Backup failed: {error}"),
                    }
                }
                if ui.button(if state.show_help { "Hide guide" } else { "How to use Vault" }).clicked() {
                    state.show_help = !state.show_help;
                }
            });

            if store.entries.is_empty() {
                ui.group(|ui| {
                    ui.heading("Start with your first memory");
                    ui.label("For example, save your game's rig type, a project plan, an important coding decision, or instructions you want the AI to remember.");
                    if ui.button("Create my first memory").clicked() {
                        new_memory(&mut state);
                    }
                });
            }

            if state.show_help {
                ui.group(|ui| {
                    ui.heading("How to use Vault");
                    ui.label("1. Tap New memory.");
                    ui.label("2. Enter a short title and write the details you want to keep.");
                    ui.label("3. Choose a category, add optional tags, then tap Save memory.");
                    ui.label("4. Later, search for the title or a word from the note and tap it to edit.");
                    ui.separator();
                    ui.strong("Use it with the AI Assistant");
                    ui.label("Switch the AI Assistant to Agent mode and say something like:");
                    ui.label("“Remember that my main Roblox game uses R15 and keep that for future sessions.”");
                    ui.label("The Assistant's Vault tools use this same list. You can also save everything manually here.");
                    ui.separator();
                    ui.small("Copy backup JSON copies a portable backup. Import backup restores entries from pasted JSON without replacing your current memories.");
                });
            }

            ui.horizontal_wrapped(|ui| {
                ui.strong("Quick templates");
                if ui.small_button("Project plan").clicked() {
                    memory_template(
                        &mut state,
                        "Projects",
                        "Project plan",
                        "Project:\nGoal:\nImportant decisions:\nCurrent status:\nNext steps:\n",
                    );
                }
                if ui.small_button("Roblox game").clicked() {
                    memory_template(
                        &mut state,
                        "Roblox",
                        "Roblox game details",
                        "Game / place:\nRig type:\nCore systems:\nImportant scripts or assets:\nKnown issues:\nNext steps:\n",
                    );
                }
                if ui.small_button("Code note").clicked() {
                    memory_template(
                        &mut state,
                        "Code",
                        "Code reference",
                        "Language:\nWhat this does:\nCode or reference:\nHow to use it:\n",
                    );
                }
                if ui.small_button("Idea").clicked() {
                    memory_template(
                        &mut state,
                        "Ideas",
                        "New idea",
                        "Idea:\nWhy it is useful:\nHow it could work:\n",
                    );
                }
            });

            if state.importing {
                ui.group(|ui| {
                    ui.heading("Import a Vault backup");
                    ui.label("Paste the JSON text from a previous Copy backup JSON export. Existing memories will be kept; duplicate IDs are safely regenerated.");
                    ui.add(
                        egui::TextEdit::multiline(&mut state.import_json)
                            .hint_text("Paste backup JSON here...")
                            .desired_rows(6)
                            .desired_width(f32::INFINITY),
                    );
                    if ui.button("Import memories").clicked() {
                        match serde_json::from_str::<VaultStore>(&state.import_json) {
                            Ok(imported) => {
                                if imported.entries.len() > MAX_ENTRIES {
                                    state.notice = format!("This backup exceeds the {MAX_ENTRIES} entry limit.");
                                } else {
                                    let mut added = 0usize;
                                    for mut entry in imported.entries {
                                        if entry.title.trim().is_empty() || entry.content.len() > MAX_ENTRY_BYTES {
                                            continue;
                                        }
                                        if entry.id.is_empty() || store.entries.iter().any(|current| current.id == entry.id) {
                                            entry.id = make_id(&store);
                                        }
                                        if entry.created_ms == 0 {
                                            entry.created_ms = now_ms();
                                        }
                                        entry.updated_ms = now_ms();
                                        store.entries.push(entry);
                                        added += 1;
                                        if store.entries.len() >= MAX_ENTRIES {
                                            break;
                                        }
                                    }
                                    match save_store(&store) {
                                        Ok(()) => {
                                            state.notice = format!("Imported {added} memories. Your existing entries were kept.");
                                            state.import_json.clear();
                                            state.importing = false;
                                        }
                                        Err(error) => state.notice = format!("Import could not be saved: {error}"),
                                    }
                                }
                            }
                            Err(error) => state.notice = format!("Invalid Vault backup JSON: {error}"),
                        }
                    }
                });
            }

            if !state.notice.is_empty() {
                ui.label(&state.notice);
            }

            ui.separator();
            ui.label("Find a memory");
            ui.add(
                egui::TextEdit::singleline(&mut state.query)
                    .hint_text("Search titles, notes, and tags...")
                    .desired_width(f32::INFINITY),
            );

            let mut categories = vec!["All".to_string()];
            for entry in &store.entries {
                if !categories.iter().any(|category| category.eq_ignore_ascii_case(&entry.category)) {
                    categories.push(entry.category.clone());
                }
            }
            categories[1..].sort_by_key(|category| category.to_lowercase());
            egui::ScrollArea::horizontal()
                .id_salt("larp_vault_category_filters")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for category in &categories {
                            if ui.selectable_label(state.category_filter == category.as_str(), category.as_str()).clicked() {
                                state.category_filter = category.clone();
                            }
                        }
                    });
                });

            ui.separator();
            if compact {
                ui.heading("Your memories");
                render_memory_list(ui, &store, &mut state, 190.0);
                ui.separator();
                render_memory_editor(ui, &mut store, &mut state);
            } else {
                let width = ui.available_width();
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2((width * 0.34).clamp(210.0, 300.0), 420.0),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            ui.heading("Your memories");
                            render_memory_list(ui, &store, &mut state, 390.0);
                        },
                    );
                    ui.separator();
                    ui.vertical(|ui| {
                        render_memory_editor(ui, &mut store, &mut state);
                    });
                });
            }
        });

    ctx.data_mut(|data| data.insert_temp(id, state));
}
