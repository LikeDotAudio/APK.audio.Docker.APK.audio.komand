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

/// Locate the `Instruments*/` tree.
///
/// `KOMAND_REPO_PATH` wins, else walk up from the working directory until the tree
/// appears — so a tool works from `apkaudio-komand/`, the node root, or the repo root,
/// which is the same rule the agent itself uses.
///
/// THE FOLDER IS `Instruments:VISA`, NOT `Instruments`, AND THAT IS WHY THIS
/// MATCHES A PREFIX. The 2026-09-04 taxonomy flatten put every tree on
/// `<Kind>:<token>`, and this resolver kept testing the bare name — so from
/// 2026-09-04 until PLAN-552.03 every subcommand of this binary answered
/// `❌ KOMAND tree not found; set KOMAND_REPO_PATH` in a checkout that holds
/// 3,771 commands across 16 models. A resolver that names a folder is a
/// resolver that goes quiet on the next rename, which is the third time this
/// repository has paid for that shape — see `broker::protocol_token`, whose
/// header counts the other two.
///
/// ONLY the consolidated tree. A legacy candidate here matched
/// `apkaudio-komand/Komand` while walking up — before the loop ever reached the
/// level where the real tree lives — so the tools silently read an empty
/// leftover directory instead of the real one.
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

/// The `Instruments` or `Instruments:<token>` directory directly under `dir`.
///
/// The bare name wins, then the kinds in sorted order, so two trees beside each
/// other resolve the same way on every bench rather than in `read_dir` order.
///
/// AND THE DATA STACK. The tree is its own repository since every stack became
/// one — `<pod>/APK:data:INSTRUMENTS/SRC`, a SIBLING of this crate's stack — and
/// no ancestor of `APK:audio:komand/` holds an `Instruments*` child any more, so
/// the walk up found nothing and every subcommand answered "tree not found".
/// Tried after the bare name, before the prefixed ones.
fn instruments_tree_in(dir: &Path) -> Option<PathBuf> {
    let exact = dir.join("Instruments");
    if exact.is_dir() {
        return Some(exact);
    }
    let stack = dir.join("APK:data:INSTRUMENTS").join("SRC");
    if stack.is_dir() {
        return Some(stack);
    }
    let mut kinds: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("Instruments:"))
        })
        .collect();
    kinds.sort();
    kinds.into_iter().next()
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

/// The repo root, derived from the located instrument tree.
///
/// `<root>/Instruments` is one level down, where the old `<root>/APK:BareMetal/backend/
/// apkaudio-komand/Komand` was three. Counting ancestors by a hard-coded depth is why
/// this needed touching at all — it is kept because the alternative (searching
/// upward for a marker file) is a bigger change than this move warrants.
///
/// `<root>/APK:PODS/POD:APK/APK:data:INSTRUMENTS/SRC` is four.
pub fn repo_root(komand: &Path) -> PathBuf {
    let depth = if komand.ends_with("Instruments") {
        1
    } else if komand.ends_with("APK:data:INSTRUMENTS/SRC") {
        4
    } else {
        3
    };
    komand.ancestors().nth(depth).unwrap_or(komand).to_path_buf()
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

/// The commands of one verb block, sorted by name. For generated artifacts.
pub fn verb_entries<'a>(table: &'a Value, verb: &str) -> Vec<(&'a String, &'a Value)> {
    let mut out = verb_entries_in_file_order(table, verb);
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
