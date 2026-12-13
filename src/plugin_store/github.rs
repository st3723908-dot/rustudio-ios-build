//! Import local Roblox plugins from public GitHub repositories.
//!
//! Only HTTPS GitHub links are accepted. The importer inspects repository
//! metadata and the Git tree, downloads only supported plugin file types,
//! validates their content, and returns a preview for the user to approve.

use std::sync::mpsc::{channel, Receiver};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_PLUGIN_FILES: usize = 12;
const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 12 * 1024 * 1024;
const MAX_TREE_ITEMS: usize = 10_000;

#[derive(Debug)]
pub struct ImportedFile {
    /// Path relative to the plugin repository.
    pub path: String,
    pub bytes: Vec<u8>,
    pub kind: &'static str,
}

#[derive(Debug)]
pub struct ImportPreview {
    pub owner: String,
    pub repository: String,
    pub description: String,
    pub branch: String,
    pub files: Vec<ImportedFile>,
    pub total_bytes: usize,
}

#[derive(Debug)]
struct GithubTarget {
    owner: String,
    repository: String,
    branch: Option<String>,
    prefix: Option<String>,
    direct_path: Option<String>,
    release_url: Option<String>,
    raw_url: Option<String>,
}

fn decode_path_piece(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err("The GitHub URL contains an incomplete percent escape.".into());
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                .map_err(|_| "The GitHub URL contains an invalid percent escape.")?;
            out.push(u8::from_str_radix(hex, 16)
                .map_err(|_| "The GitHub URL contains an invalid percent escape.")?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "The GitHub URL contains invalid UTF-8.".into())
}

fn safe_repo_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && s != "."
        && s != ".."
}

fn safe_repo_path(s: &str) -> bool {
    if s.is_empty() || s.len() > 1024 || s.contains('\\') || s.starts_with('/') {
        return false;
    }
    s.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part.starts_with('.')
            && !part.chars().any(|c| c.is_control())
    })
}

fn is_plugin_path(path: &str) -> bool {
    if !safe_repo_path(path) {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.iter().any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            "node_modules" | "vendor" | "tests" | "test" | "__tests__" | "examples"
                | "example" | "docs" | "dist" | "build" | "target"
        )
    }) {
        return false;
    }
    let name = parts.last().copied().unwrap_or("").to_ascii_lowercase();
    if name.ends_with(".spec.lua") || name.ends_with(".test.lua") || name.ends_with(".spec.luau") || name.ends_with(".test.luau") {
        return false;
    }
    matches!(
        path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str(),
        "lua" | "luau" | "rbxm" | "rbxmx"
    )
}

pub fn local_install_relative_path(
    owner: &str,
    repository: &str,
    file_path: &str,
) -> Result<PathBuf, String> {
    if !safe_repo_name(owner) || !safe_repo_name(repository) || !is_plugin_path(file_path) {
        return Err("The GitHub plugin path is not safe to install.".into());
    }

    let extension = file_path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if extension == "rbxm" || extension == "rbxmx" {
        let file_name = Path::new(file_path)
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("The plugin model filename is invalid.")?;
        return Ok(PathBuf::from(format!("GitHub_{owner}_{repository}_{file_name}")));
    }

    let relative_source = if extension == "luau" {
        Path::new(file_path).with_extension("lua")
    } else {
        PathBuf::from(file_path)
    };
    Ok(PathBuf::from("GitHub")
        .join(format!("{owner}_{repository}"))
        .join(relative_source))
}

fn parse_github_link(input: &str) -> Result<GithubTarget, String> {
    let input = input.trim();
    let rest = input
        .strip_prefix("https://")
        .ok_or("Paste an HTTPS GitHub link (https://github.com/…).")?;
    let (host, raw_path) = rest.split_once('/').ok_or("The GitHub URL is missing its repository path.")?;
    if host.contains('@') || host.contains(':') {
        return Err("GitHub links with credentials or custom ports are not supported.".into());
    }
    let path = raw_path.split(|ch| ch == '?' || ch == '#').next().unwrap_or("").trim_matches('/');
    let pieces: Vec<String> = path
        .split('/')
        .filter(|part| !part.is_empty())
        .map(decode_path_piece)
        .collect::<Result<_, _>>()?;

    match host.to_ascii_lowercase().as_str() {
        "github.com" => {
            if pieces.len() < 2 {
                return Err("Use a repository link such as https://github.com/owner/plugin.".into());
            }
            let owner = pieces[0].clone();
            let repository = pieces[1].trim_end_matches(".git").to_string();
            if !safe_repo_name(&owner) || !safe_repo_name(&repository) {
                return Err("The GitHub owner or repository name is invalid.".into());
            }
            if pieces.get(2).is_some_and(|p| p == "releases") {
                if pieces.get(3).is_some_and(|p| p == "download") && pieces.len() >= 6 {
                    let file_path = pieces.last().cloned().unwrap_or_default();
                    if !is_plugin_path(&file_path) {
                        return Err("That GitHub release asset is not a supported plugin file (.lua, .luau, .rbxm, or .rbxmx).".into());
                    }
                    return Ok(GithubTarget {
                        owner,
                        repository,
                        branch: None,
                        prefix: None,
                        direct_path: Some(file_path),
                        release_url: Some(input.to_string()),
                        raw_url: None,
                    });
                }
                return Err("Open a direct GitHub release asset link, or paste the repository link.".into());
            }
            match pieces.get(2).map(String::as_str) {
                Some("blob") | Some("tree") => {
                    if pieces.len() < 5 {
                        return Err("That GitHub file or folder link is incomplete.".into());
                    }
                    let branch = pieces[3].clone();
                    if !safe_repo_name(&branch) {
                        return Err("Use a branch name without slashes in the GitHub link.".into());
                    }
                    let repo_path = pieces[4..].join("/");
                    if !safe_repo_path(&repo_path) {
                        return Err("The GitHub file path is invalid.".into());
                    }
                    if pieces[2] == "blob" {
                        if !is_plugin_path(&repo_path) {
                            return Err("That GitHub file is not a supported plugin (.lua, .luau, .rbxm, or .rbxmx).".into());
                        }
                        Ok(GithubTarget {
                            owner,
                            repository,
                            branch: Some(branch),
                            prefix: None,
                            direct_path: Some(repo_path),
                            release_url: None,
                            raw_url: None,
                        })
                    } else if is_plugin_path(&repo_path) {
                        Ok(GithubTarget {
                            owner,
                            repository,
                            branch: Some(branch),
                            prefix: None,
                            direct_path: Some(repo_path),
                            release_url: None,
                            raw_url: None,
                        })
                    } else {
                        Ok(GithubTarget {
                            owner,
                            repository,
                            branch: Some(branch),
                            prefix: Some(repo_path),
                            direct_path: None,
                            release_url: None,
                            raw_url: None,
                        })
                    }
                }
                Some(_) => Err("That GitHub URL format is not supported. Paste a repository, file, or folder link.".into()),
                None => Ok(GithubTarget {
                    owner,
                    repository,
                    branch: None,
                    prefix: None,
                    direct_path: None,
                    release_url: None,
                    raw_url: None,
                }),
            }
        }
        "raw.githubusercontent.com" => {
            if pieces.len() < 4 {
                return Err("That raw GitHub link is missing its file path.".into());
            }
            let owner = pieces[0].clone();
            let repository = pieces[1].trim_end_matches(".git").to_string();
            let branch = pieces[2].clone();
            let repo_path = pieces[3..].join("/");
            if !safe_repo_name(&owner) || !safe_repo_name(&repository) || !safe_repo_name(&branch) || !is_plugin_path(&repo_path) {
                return Err("That raw GitHub URL is not a supported Roblox plugin file.".into());
            }
            Ok(GithubTarget {
                owner,
                repository,
                branch: Some(branch),
                prefix: None,
                direct_path: Some(repo_path),
                release_url: None,
                raw_url: Some(input.to_string()),
            })
        }
        _ => Err("Only github.com and raw.githubusercontent.com links are supported.".into()),
    }
}

fn encode_path_piece(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn request_bytes(url: &str, accept: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut response = ureq::get(url)
        .header("User-Agent", "Rustudio-GitHub-Plugin-Importer")
        .header("Accept", accept)
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| format!("GitHub request failed: {e}"))?;
    response
        .body_mut()
        .with_config()
        .limit(limit as u64)
        .read_to_vec()
        .map_err(|e| format!("Could not read the GitHub response: {e}"))
}

fn request_json(url: &str) -> Result<serde_json::Value, String> {
    let bytes = request_bytes(url, "application/vnd.github+json", 2 * 1024 * 1024)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("GitHub returned invalid JSON: {e}"))
}

fn raw_file_url(owner: &str, repository: &str, branch: &str, path: &str) -> String {
    let encoded_path = path.split('/').map(encode_path_piece).collect::<Vec<_>>().join("/");
    format!(
        "https://raw.githubusercontent.com/{}/{}/{}/{}",
        encode_path_piece(owner),
        encode_path_piece(repository),
        encode_path_piece(branch),
        encoded_path
    )
}

fn validate_plugin_bytes(path: &str, bytes: &[u8]) -> Result<&'static str, String> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "lua" | "luau" => {
            let source = std::str::from_utf8(bytes)
                .map_err(|_| format!("{path}: plugin source is not valid UTF-8"))?;
            let source = source.trim_start_matches('\u{feff}').trim();
            if source.is_empty() {
                return Err(format!("{path}: plugin source is empty"));
            }
            let lower = source.to_ascii_lowercase();
            if lower.starts_with("<!doctype html") || lower.starts_with("<html") || lower.starts_with("version https://git-lfs.github.com/spec/v1") {
                return Err(format!("{path}: this is not a downloadable plugin source file"));
            }
            Ok("Luau/Lua source")
        }
        "rbxm" => {
            rbx_binary::from_reader(&bytes[..])
                .map_err(|e| format!("{path}: invalid Roblox binary model: {e}"))?;
            Ok("Roblox binary model plugin")
        }
        "rbxmx" => {
            rbx_xml::from_reader_default(&bytes[..])
                .map_err(|e| format!("{path}: invalid Roblox XML model: {e}"))?;
            Ok("Roblox XML model plugin")
        }
        _ => Err(format!("{path}: unsupported plugin type")),
    }
}

/// Starts a background GitHub inspection and download. The returned receiver
/// lets the UI poll for a preview without blocking the editor frame.
pub fn inspect(input: &str) -> Result<Receiver<Result<ImportPreview, String>>, String> {
    let target = parse_github_link(input)?;
    let (tx, rx) = channel();
    std::thread::Builder::new()
        .name("github-plugin-import".into())
        .spawn(move || {
            let _ = tx.send(inspect_and_download(target));
        })
        .map_err(|e| format!("Could not start the GitHub importer: {e}"))?;
    Ok(rx)
}

fn inspect_and_download(target: GithubTarget) -> Result<ImportPreview, String> {
    let api_root = format!(
        "https://api.github.com/repos/{}/{}",
        encode_path_piece(&target.owner),
        encode_path_piece(&target.repository)
    );
    let repo_info = request_json(&api_root)?;
    let branch = target.branch.clone().or_else(|| repo_info.get("default_branch").and_then(|v| v.as_str()).map(str::to_string))
        .ok_or("GitHub did not report a default branch for this repository.")?;
    let description = repo_info.get("description").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();

    let candidates: Vec<(String, Option<u64>)> = if let Some(path) = target.direct_path.clone() {
        vec![(path, None)]
    } else {
        let tree_url = format!("{api_root}/git/trees/{}?recursive=1", encode_path_piece(&branch));
        let tree_json = request_json(&tree_url)?;
        if tree_json.get("truncated").and_then(|v| v.as_bool()).unwrap_or(false) {
            return Err("GitHub's file tree is too large to inspect completely. Paste a direct link to the plugin file or its folder.".into());
        }
        let tree = tree_json.get("tree").and_then(|v| v.as_array()).ok_or("GitHub did not return a repository file tree.")?;
        if tree.len() > MAX_TREE_ITEMS {
            return Err("This repository contains too many files to inspect safely. Paste a direct plugin file or folder link.".into());
        }
        let prefix = target.prefix.as_deref();
        let mut found = Vec::new();
        for entry in tree {
            if entry.get("type").and_then(|v| v.as_str()) != Some("blob") {
                continue;
            }
            let Some(path) = entry.get("path").and_then(|v| v.as_str()) else { continue };
            if let Some(prefix) = prefix {
                if path != prefix && !path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/')) {
                    continue;
                }
            }
            if !is_plugin_path(path) {
                continue;
            }
            found.push((path.to_string(), entry.get("size").and_then(|v| v.as_u64())));
        }
        found.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
        found
    };

    if candidates.is_empty() {
        return Err("No Roblox plugin files were found. Supported files are .lua, .luau, .rbxm, and .rbxmx.".into());
    }
    if candidates.len() > MAX_PLUGIN_FILES {
        return Err(format!(
            "Found {} possible plugin files. The safe import limit is {MAX_PLUGIN_FILES}; paste a direct link to the plugin folder or file.",
            candidates.len()
        ));
    }

    let mut files = Vec::new();
    let mut total_bytes = 0usize;
    for (path, hinted_size) in candidates {
        if hinted_size.is_some_and(|n| n as usize > MAX_FILE_BYTES) {
            return Err(format!("{path}: file exceeds the 4 MiB plugin import limit."));
        }
        let bytes = if let Some(url) = target.release_url.as_deref() {
            request_bytes(url, "application/octet-stream", MAX_FILE_BYTES)?
        } else if let Some(url) = target.raw_url.as_deref() {
            request_bytes(url, "application/octet-stream", MAX_FILE_BYTES)?
        } else {
            request_bytes(
                &raw_file_url(&target.owner, &target.repository, &branch, &path),
                "application/octet-stream",
                MAX_FILE_BYTES,
            )?
        };
        total_bytes = total_bytes.saturating_add(bytes.len());
        if total_bytes > MAX_TOTAL_BYTES {
            return Err("The selected plugin files exceed the 12 MiB total import limit.".into());
        }
        let kind = validate_plugin_bytes(&path, &bytes)?;
        files.push(ImportedFile { path, bytes, kind });
    }

    Ok(ImportPreview {
        owner: target.owner,
        repository: target.repository,
        description: if description.is_empty() { "No repository description provided.".into() } else { description },
        branch,
        files,
        total_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_repository_tree_blob_and_raw_links() {
        let repo = parse_github_link("https://github.com/example/part-plugin").unwrap();
        assert_eq!(repo.owner, "example");
        assert_eq!(repo.repository, "part-plugin");
        assert!(repo.direct_path.is_none());

        let tree = parse_github_link("https://github.com/example/part-plugin/tree/main/plugin").unwrap();
        assert_eq!(tree.branch.as_deref(), Some("main"));
        assert_eq!(tree.prefix.as_deref(), Some("plugin"));

        let blob = parse_github_link("https://github.com/example/part-plugin/blob/main/plugin/init.lua").unwrap();
        assert_eq!(blob.direct_path.as_deref(), Some("plugin/init.lua"));

        let raw = parse_github_link("https://raw.githubusercontent.com/example/part-plugin/main/plugin/init.lua").unwrap();
        assert!(raw.raw_url.is_some());
        assert_eq!(raw.direct_path.as_deref(), Some("plugin/init.lua"));
    }

    #[test]
    fn rejects_non_github_and_unsafe_paths() {
        assert!(parse_github_link("https://example.com/plugin.lua").is_err());
        assert!(parse_github_link("http://github.com/example/plugin").is_err());
        assert!(!is_plugin_path("../escape.lua"));
        assert!(!is_plugin_path(".github/workflows/ci.lua"));
        assert!(!is_plugin_path("tests/plugin.spec.lua"));
        assert!(is_plugin_path("src/init.luau"));
        assert!(is_plugin_path("Plugin.rbxm"));
    }

    #[test]
    fn local_paths_are_loadable_by_the_plugin_store() {
        assert_eq!(
            local_install_relative_path("example", "repo", "src/init.luau").unwrap(),
            PathBuf::from("GitHub/example_repo/src/init.lua")
        );
        assert_eq!(
            local_install_relative_path("example", "repo", "Plugin.rbxm").unwrap(),
            PathBuf::from("GitHub_example_repo_Plugin.rbxm")
        );
        assert!(local_install_relative_path("example", "repo", "../escape.lua").is_err());
    }

    #[test]
    fn checks_downloaded_content_not_just_the_extension() {
        assert!(validate_plugin_bytes("plugin.lua", b"plugin:CreateToolbar('Tools')").is_ok());
        assert!(validate_plugin_bytes("plugin.lua", b"<html>not a plugin</html>").is_err());
        assert!(validate_plugin_bytes("plugin.rbxm", b"not a Roblox model").is_err());
        assert!(validate_plugin_bytes("plugin.rbxmx", b"<html>not a Roblox model</html>").is_err());
    }
}
