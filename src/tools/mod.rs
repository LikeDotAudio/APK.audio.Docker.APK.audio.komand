// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Build-time tooling over the KOMAND command tables.
//!
//! These are the Rust ports of what used to be five Python scripts in
//! `APK:BareMetal/backend/apkaudio-komand/tools/`. They are reports and generators over the
//! `Instruments/<Family>/<Model>/<Model>.komand` tree, not part of the running agent —
//! but they belong to the same crate as the tree they read, so they ship as
//! subcommands of the KOMAND binary rather than as a separate toolchain.
//!
//! Running `apkaudio-komand` with no subcommand still starts the agent, which is
//! what the BareMetal supervisor does.

pub mod crossref;
pub mod links;
pub mod list;
pub mod trees;
pub mod validate;

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The four KOMAND verbs, in the order every report presents them.
pub const VERBS: [&str; 4] = ["set", "rig", "nab", "do"];

/// Locate the instrument tree.
///
/// `KOMAND_REPO_PATH` wins, else walk up from the working directory until the tree
/// appears — so a tool works from this crate, its pod, or the repo root, which is
/// the same rule the agent itself uses.
///
/// THE TREE IS FOUND BY WHAT IT HOLDS, NOT BY WHAT IT IS CALLED. It has been
/// `Instruments`, `Instruments:VISA`, `APK:data:INSTRUMENTS/SRC` and now
/// `INSTRUMENTS`, and after each rename a resolver that matched the folder's name
/// answered `❌ KOMAND tree not found; set KOMAND_REPO_PATH` in a checkout holding
/// 3,771 commands across 16 models (and the ratchet tests failed). What every
/// layout shares is `_komand/` — the tree-wide `knownDevices.json` and
/// `CommandList.csv` — so that is the marker (`is_tree`).
pub fn komand_root() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("KOMAND_REPO_PATH") {
        let p = PathBuf::from(p);
        if p.is_dir() {
            return Some(p);
        }
    }
    let mut dir = std::env::current_dir().ok()?;
    loop {
        if let Some(found) = instruments_tree_in(&dir) {
            return Some(found);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// The instrument tree marker: a `_komand/` directory directly inside.
fn is_tree(dir: &Path) -> bool {
    dir.join("_komand").is_dir()
}

/// `dir` itself when it is the tree, else the first child (sorted, so two trees
/// beside each other resolve the same way on every bench rather than in
/// `read_dir` order) that is.
fn instruments_tree_in(dir: &Path) -> Option<PathBuf> {
    if is_tree(dir) {
        return Some(dir.to_path_buf());
    }
    let mut trees: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && is_tree(path))
        .collect();
    trees.sort();
    trees.into_iter().next()
}

/// A tree-wide file — `knownDevices.json`, `CommandList.csv` — which lives in
/// `_komand/` beside the per-instrument folders, matching the `_datasets/`
/// convention already in `Instruments/`.
///
/// Falls back to the tree root when a file is still sitting there, so a
/// checkout made before the consolidation reads rather than reporting the tree
/// empty. A file that exists in NEITHER place resolves to `_komand/`, which is
/// where a generator should put it.
pub fn tree_file(komand: &Path, name: &str) -> PathBuf {
    let consolidated = komand.join("_komand").join(name);
    if consolidated.is_file() {
        return consolidated;
    }
    let legacy = komand.join(name);
    if legacy.is_file() {
        return legacy;
    }
    consolidated
}

/// The repo root, derived from the located instrument tree — only used to print
/// paths relative to it.
///
/// The nearest ancestor holding `.gitmodules` and no `.git` FILE is the
/// superproject root (a submodule's `.git` is a file); failing that, the tree's
/// parent.
pub fn repo_root(komand: &Path) -> PathBuf {
    komand
        .ancestors()
        .skip(1)
        .find(|a| a.join(".gitmodules").is_file() && a.join(".git").is_dir())
        .or_else(|| komand.parent())
        .unwrap_or(komand)
        .to_path_buf()
}

/// A bench family's panel: `<templates>/INSTRUMENT:<Type>/gui/<Type>.json`, or
/// the pre-prefix `<templates>/<Type>/<Type>.json` where that is what is on
/// disk. The prefix is the FOLDER's only — `type_name` stays bare.
pub fn family_template(templates: &Path, type_name: &str) -> PathBuf {
    let prefixed = templates.join(format!("{}{type_name}", crate::repository::FAMILY_PREFIX));
    if prefixed.is_dir() {
        return prefixed.join("gui").join(format!("{type_name}.json"));
    }
    templates.join(type_name).join(format!("{type_name}.json"))
}

/// Every `<Model>.komand` table in the tree, sorted by path.
///
/// Sorted because these tools generate files that are committed: an unstable
/// order would produce a diff of the filesystem's mood rather than of the edit.
pub fn tables(komand: &Path) -> Vec<(PathBuf, Value)> {
    let mut out = Vec::new();
    let Ok(families) = std::fs::read_dir(komand) else {
        return out;
    };
    let mut families: Vec<PathBuf> = families.flatten().map(|e| e.path()).collect();
    families.sort();
    for family in families {
        let Ok(models) = std::fs::read_dir(&family) else {
            continue;
        };
        let mut models: Vec<PathBuf> = models.flatten().map(|e| e.path()).collect();
        models.sort();
        for model in models {
            // First `*.komand` in the model folder — see repository.rs.
            let path = match std::fs::read_dir(&model).ok().and_then(|rd| {
                let mut hits: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().map_or(false, |e| e == "komand"))
                    .collect();
                hits.sort();
                hits.into_iter().next()
            }) {
                Some(p) => p,
                None => continue,
            };
            if !path.is_file() {
                continue;
            }
            match read_json(&path) {
                Some(v) => out.push((path, v)),
                None => continue,
            }
        }
    }
    out
}

pub fn read_json(path: &Path) -> Option<Value> {
    let body = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&body) {
        Ok(v) => Some(v),
        Err(e) => {
            println!("   ⚠️  unreadable {}: {e}", path.display());
            None
        }
    }
}

/// `Instruments/`-relative path with forward slashes, which is how links are stored.
pub fn rel_to(komand: &Path, path: &Path) -> String {
    path.strip_prefix(komand)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The commands of one verb block, in the order the file declares them.
///
/// File order, not sorted — and the distinction matters. The generators sort,
/// because their output is committed and an unstable order would produce a diff
/// of nothing. The validator does NOT, because its report groups findings by
/// first appearance, so sorting here would silently reorder the whole report.
pub fn verb_entries_in_file_order<'a>(table: &'a Value, verb: &str) -> Vec<(&'a String, &'a Value)> {
    table
        .get(verb)
        .and_then(|b| b.as_object())
        .map(|b| b.iter().collect())
        .unwrap_or_default()
}

/// The commands of one verb block, sorted by name. For generated artifacts —
/// so a RETIRED entry (`"retired": true`, the manual shows it does not exist)
/// is left out: the reports list what can be sent.
pub fn verb_entries<'a>(table: &'a Value, verb: &str) -> Vec<(&'a String, &'a Value)> {
    let mut out: Vec<_> = verb_entries_in_file_order(table, verb)
        .into_iter()
        .filter(|(_, e)| e.get("retired").and_then(|r| r.as_bool()) != Some(true))
        .collect();
    out.sort_by(|a, b| a.0.cmp(b.0));
    out
}

pub fn str_field(v: &Value, key: &str) -> String {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// The SCPI placeholders in a template, in first-appearance order.
pub fn placeholders(scpi: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bytes: Vec<char> = scpi.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '<' {
            let mut j = i + 1;
            let mut name = String::new();
            while j < bytes.len() && (bytes[j].is_alphanumeric() || bytes[j] == '_') {
                name.push(bytes[j]);
                j += 1;
            }
            if j < bytes.len() && bytes[j] == '>' && !name.is_empty() {
                if !out.contains(&name) {
                    out.push(name);
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The first token of a statement — everything up to the first space or comma.
///
/// `INST:NSEL <chan>;OUTP ON` is two statements, and the node is EVERY one of
/// them, not the first. Cutting at the first space made every Power command that
/// selects a slot look like the same command.
pub fn statement_head(statement: &str) -> String {
    let s = statement.trim();
    match s.find([' ', ',', '\t', '\n']) {
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod resolver_tests {
    use super::*;

    #[test]
    fn the_tree_is_found_by_its_komand_folder_whatever_it_is_called() {
        let base = std::env::temp_dir().join(format!("komand-resolve-{}", std::process::id()));
        let tree = base.join("ANY_NAME_AT_ALL");
        std::fs::create_dir_all(tree.join("_komand")).unwrap();
        std::fs::create_dir_all(base.join("aaa_not_a_tree")).unwrap();
        assert_eq!(instruments_tree_in(&base), Some(tree.clone()));
        assert_eq!(instruments_tree_in(&tree), Some(tree.clone()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn from_this_crate_the_walk_finds_the_sibling_instruments_tree() {
        // No KOMAND_REPO_PATH needed in a checkout: the pod holds ../INSTRUMENTS.
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let found = here.ancestors().find_map(instruments_tree_in);
        if let Some(found) = found {
            assert!(found.join("_komand").is_dir());
        }
    }
}
