from pathlib import Path

def replace_once(path: Path, old: str, new: str) -> None:
    source = path.read_text()
    count = source.count(old)
    if count != 1:
        raise SystemExit(f"Expected one exact source anchor in {path}, found {count}")
    path.write_text(source.replace(old, new, 1))

vault = Path("src/vault.rs")
replace_once(
    vault,
    "e.category=category;e.tags=tags;",
    "e.category=category.clone();e.tags=tags.clone();",
)
replace_once(
    vault,
    "if !state.notice.is_empty(){ui.label(&state.notice)}",
    "if !state.notice.is_empty(){ui.label(&state.notice);}",
)
replace_once(
    vault,
    "let tags=state.tags.split(',').map(str::trim).filter(|s|!s.is_empty()).map(|s|s.chars().take(64).collect()).take(64).collect();",
    "let tags:Vec<String>=state.tags.split(',').map(str::trim).filter(|s|!s.is_empty()).map(|s|s.chars().take(64).collect()).take(64).collect();",
)

mcp_import = Path("src/mcp/import.rs")
old_batch_response = '''        let doc=&self.game.doc;
        let inserted:Vec<J>=refs.iter().take(MAX_LISTED).map(|&r|json!({"path":tree::path(doc,r),"id":tree::id(r),"class":doc.class_of(r).map(|c|c.to_string())})).collect();
        let assets=asset_import::local_references(&doc.dom,&refs);
        self.info(format!("Imported {} asset files in one undo step (MCP)",files.len()));
        Ok(ToolResult::json(&json!({"files":files,"file_count":files.len(),"inserted":inserted,"inserted_total":refs.len(),"local_assets":assets.iter().take(MAX_LISTED).map(|l|json!({"path":tree::path(doc,l.instance),"id":tree::id(l.instance),"property":l.property,"content":l.uri})).collect::<Vec<_>>(),"local_assets_total":assets.len(),"single_undo_step":true})))'''
new_batch_response = '''        let response={
            let doc=&self.game.doc;
            let inserted:Vec<J>=refs.iter().take(MAX_LISTED).map(|&r|json!({"path":tree::path(doc,r),"id":tree::id(r),"class":doc.class_of(r).map(|c|c.to_string())})).collect();
            let assets=asset_import::local_references(&doc.dom,&refs);
            let local_assets:Vec<J>=assets.iter().take(MAX_LISTED).map(|l|json!({"path":tree::path(doc,l.instance),"id":tree::id(l.instance),"property":l.property,"content":l.uri})).collect();
            json!({"files":files,"file_count":files.len(),"inserted":inserted,"inserted_total":refs.len(),"local_assets":local_assets,"local_assets_total":assets.len(),"single_undo_step":true})
        };
        self.info(format!("Imported {} asset files in one undo step (MCP)",files.len()));
        Ok(ToolResult::json(&response))'''
replace_once(mcp_import, old_batch_response, new_batch_response)

print("Patched Vault ownership, UI response, explicit tag type, and MCP batch-import borrow lifetime.")
