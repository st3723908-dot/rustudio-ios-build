from pathlib import Path

def replace_once(path, old, new, label):
    p = Path(path)
    source = p.read_text()
    count = source.count(old)
    if count == 0 and new in source:
        return
    if count != 1:
        raise SystemExit(f"{label}: expected one anchor, found {count}")
    p.write_text(source.replace(old, new, 1))

# Install the standalone persistent Vault implementation from the build-config repo.
vault_source = Path("../build-config/tools/patches/vault.rs").read_text()
Path("src/vault.rs").write_text(vault_source)

replace_once(
    "src/lib.rs",
    "pub mod assistant;\n",
    "pub mod assistant;\npub mod vault;\n",
    "Vault module export",
)

replace_once(
    "src/app.rs",
    "    Assistant,\n    /// Roblox AI Generator",
    "    Assistant,\n    /// Persistent AI knowledge library and long-term memory store.\n    Vault,\n    /// Roblox AI Generator",
    "Vault tab enum",
)
# Persist the Vault tab in the dock layout.
replace_once(
    "src/layout_store.rs",
    "    Assistant,\n    Generator,",
    "    Assistant,\n    Vault,\n    Generator,",
    "SavedTab Vault variant",
)
replace_once(
    "src/layout_store.rs",
    "            Tab::Assistant => SavedTab::Assistant,\n",
    "            Tab::Assistant => SavedTab::Assistant,\n            Tab::Vault => SavedTab::Vault,\n",
    "Vault saved-tab serialization",
)
replace_once(
    "src/layout_store.rs",
    "            SavedTab::Assistant => Tab::Assistant,\n",
    "            SavedTab::Assistant => Tab::Assistant,\n            SavedTab::Vault => Tab::Vault,\n",
    "Vault saved-tab restoration",
)
replace_once(
    "src/app/dock_strips.rs",
    '        Tab::Assistant => "sparkles",\n',
    '        Tab::Assistant => "sparkles",\n        Tab::Vault => "brain",\n',
    "Vault dock icon",
)

replace_once(
    "src/app.rs",
    '            Tab::Assistant => "AI Assistant",\n',
    '            Tab::Assistant => "AI Assistant",\n            Tab::Vault => "Vault",\n',
    "Vault tab title",
)
replace_once(
    "src/app.rs",
    "            Tab::Assistant => self.ed.assistant_ui(ui),\n",
    "            Tab::Assistant => self.ed.assistant_ui(ui),\n            Tab::Vault => crate::vault::ui(ui),\n",
    "Vault tab renderer",
)
replace_once(
    "src/app.rs",
    '            (Tab::Assistant, "AI Assistant"),\n',
    '            (Tab::Assistant, "AI Assistant"),\n            (Tab::Vault, "Vault"),\n',
    "Vault panel menu",
)

replace_once(
    "src/panels.rs",
    '    row("assistant", "AI Assistant", Right, &[], 0.28),\n',
    '    row("assistant", "AI Assistant", Right, &[], 0.28),\n    row("vault", "Vault", Right, &[TabWith("assistant")], 0.28),\n',
    "Vault default docking",
)

replace_once(
    "src/app.rs",
    "                if let Some(d) = l.dock() {\\n                    dock = d;\\n                }\\n                panels = l.panels(&dock);",
    "                if let Some(d) = l.dock() {\\n                    dock = d;\\n                }\\n"
    "                // Migrate existing saved layouts without resetting other panels.\\n"
    "                if dock.find_tab(&Tab::Vault).is_none() {\\n"
    "                    crate::panels::place(&mut dock, Tab::Vault, &l.homes);\\n"
    "                }\\n"
    "                panels = l.panels(&dock);",
    "Vault existing-layout migration",
)
replace_once(
    "src/panels.rs",
    '            Tab::Assistant => "assistant",\n',
    '            Tab::Assistant => "assistant",\n            Tab::Vault => "vault",\n',
    "Vault panel key",
)

tools_path = Path("src/mcp/tools.rs")
tools = tools_path.read_text()
anchor = '''    tool!("session_info", Read, false, false,
        "This rustudio window: pid, title, the open place (file, Roblox place, live Team Create session), mode (edit / play / run and the side shown), whether it has unsaved changes, instance count, which MCP tool groups are on, and the other rustudio windows with MCP on (their URLs).",
        "{}", []),
'''
vault_tools = '''    tool!("vault_backup", Edit, true, false,
        "Forces a durable Vault checkpoint. Flushes the current store, rotates two local recovery copies, and refreshes the iOS Documents backup. Use after major memory imports or project milestones.",
        "{}",
        []),
    tool!("vault_stats", Read, false, false,
        "Returns Vault storage usage, entry count, pinned count and configured limits. Vault is persistent long-term AI memory stored in the app data directory.",
        "{}", []),
    tool!("vault_list", Read, false, false,
        "Lists saved Vault memories, newest first with pinned entries first. Use offset and limit for paging.",
        r#"{"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":500}}"#, []),
    tool!("vault_search", Read, false, false,
        "Searches persistent Vault memory by title, content, tags, category or tag filter. Retrieve relevant memories before answering project-specific questions.",
        r#"{"query":{"type":"string"},"category":{"type":"string"},"tag":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":200}}"#, []),
    tool!("vault_get", Read, false, false,
        "Retrieves the full content and metadata of one Vault memory by id.",
        r#"{"id":{"type":"string"}}"#, ["id"]),
    tool!("vault_export", Read, false, false,
        "Exports the complete Vault as portable JSON. Use this for backups and migration.",
        "{}", []),
    tool!("vault_save", Edit, true, false,
        "Saves a new persistent long-term memory in Vault. Store durable project facts, architecture decisions, user-approved preferences, reusable code references and task context. Do not save secrets or sensitive personal data. Content may be up to 32 MiB.",
        r#"{"title":{"type":"string"},"content":{"type":"string"},"category":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}},"pinned":{"type":"boolean"}}"#, ["title","content"]),
    tool!("vault_update", Edit, true, false,
        "Updates an existing Vault memory by id. Only supplied fields change; tags replace the previous tag list.",
        r#"{"id":{"type":"string"},"title":{"type":"string"},"content":{"type":"string"},"category":{"type":"string"},"tags":{"type":"array","items":{"type":"string"}},"pinned":{"type":"boolean"}}"#, ["id"]),
    tool!("vault_delete", Edit, true, false,
        "Permanently deletes one Vault memory by id. Confirm with the user before deleting unless the user explicitly requested deletion.",
        r#"{"id":{"type":"string"}}"#, ["id"]),
    tool!("vault_import", Edit, true, false,
        "Imports a Vault JSON backup without replacing existing memories. Supply either json as a serialized Vault backup or data as a Vault object. Duplicate ids are regenerated.",
        r#"{"json":{"type":"string"},"data":{"type":"object"}}"#, []),
'''
if anchor not in tools:
    if "tool!(\"vault_stats\"" not in tools:
        raise SystemExit("Vault MCP tool insertion anchor not found")
else:
    tools_path.write_text(tools.replace(anchor, anchor + vault_tools, 1))

replace_once(
    "src/mcp/exec.rs",
    '            "session_info" => Ok(self.mcp_session_info().into()),\n',
    '            "session_info" => Ok(self.mcp_session_info().into()),\n'
    '            "vault_backup" | "vault_stats" | "vault_list" | "vault_search" | "vault_get" | "vault_export" | "vault_save" | "vault_update" | "vault_delete" | "vault_import" => crate::vault::mcp_call(tool, a).map(Into::into),\n',
    "Vault MCP dispatch",
)

server_path = Path("src/mcp/server.rs")
server = server_path.read_text()
guidance_anchor = "Use undo for place edits."
guidance = " Use Vault as durable project memory: search before asking the user to repeat known project facts, save durable non-sensitive decisions and reusable technical knowledge, retrieve full entries when needed, update stale entries, and never store credentials, tokens, passwords or sensitive personal data. Ask before destructive memory deletion unless explicitly requested."
if server.count(guidance_anchor) == 2:
    server = server.replace(guidance_anchor, guidance_anchor + guidance)
    server_path.write_text(server)
elif guidance not in server:
    raise SystemExit(f"Expected two MCP instruction anchors, found {server.count(guidance_anchor)}")

# Make the Vault tools visible to the built-in Roblox Assistant provider as well as BYOK/MCP clients.
assistant_tools = Path("src/assistant/tools.rs")
assistant_src = assistant_tools.read_text()
# Give the built-in Assistant an explicit memory policy on every turn.
reminder_anchor = '    lines.push(format!("- Current Studio Mode: {mode}"));'
reminder_text = reminder_anchor + '''
    lines.push("- Persistent Vault memory is available through vault_search, vault_get, vault_save and related tools. Search Vault before asking the user to repeat durable project context. Save useful long-lived project decisions, architecture facts, reusable implementation notes and explicit preferences when they will help future sessions. Do not save credentials, tokens, passwords or sensitive personal data. Update stale memories and ask before destructive deletion unless the user explicitly requested it.".into());'''
replace_once("src/assistant/tools.rs", reminder_anchor, reminder_text, "Assistant Vault memory policy")
assistant_src = assistant_tools.read_text()

assistant_anchor = "    // Read-only, so Plan mode keeps it too.\n    tools.extend(super::skills::tool_definition(&super::skills::enabled()));"
assistant_block = """    // Vault is long-term memory, not place editing. Expose its read tools in Plan mode
    // and its write tools in Agent mode through the same MCP schemas and dispatcher.
    let vault_tools = crate::mcp::tools::list()
        .into_iter()
        .filter(|entry| {
            let Some(name) = entry.get("name").and_then(|v| v.as_str()) else { return false };
            name.starts_with("vault_")
                && (!plan_mode || crate::mcp::tools::find(name).is_some_and(|tool| !tool.write))
        })
        .filter_map(|entry| {
            let name = entry.get("name")?.as_str()?.to_string();
            let description = entry.get("description")?.as_str()?.to_string();
            let input_schema = entry.get("inputSchema").cloned()
                .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            Some(ToolDefinition { name, description, input_schema })
        })
        .collect::<Vec<_>>();
    tools.extend(vault_tools);

"""
if assistant_anchor not in assistant_src:
    if "let vault_tools = crate::mcp::tools::list()" not in assistant_src:
        raise SystemExit("Built-in assistant tool-definition anchor not found")
else:
    assistant_tools.write_text(assistant_src.replace(assistant_anchor, assistant_block + assistant_anchor, 1))

print("Vault UI, persistent JSON storage, assistant memory policy, built-in tool integration, and nine Vault MCP tools installed.")
