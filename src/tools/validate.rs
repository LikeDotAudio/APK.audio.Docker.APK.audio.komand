// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Check the command tables against their own invariants.
//!
//! Written after a multi-step edit pass silently dropped ten hand-authored
//! commands: the tables are large enough now that a regression is invisible in a
//! diff, and "3646 loaded" reads the same whether or not the right 3646 are
//! there.
//!
//! THE GUARD THAT ANSWERS THAT IS `no_model_may_lose_commands` AT THE BOTTOM OF
//! THIS FILE, and it is a `#[test]` on purpose. It was a lane over a baseline
//! file in `.apk.scripts/`; that whole tree was deleted on 2026-09-10 and took
//! the baseline, the checker and the lane with it, so for a while the count
//! regression this tool exists to catch was guarded by nothing at all — which
//! is the state PLAN-552.03 found and the state this file used to describe as
//! "enforced repository-wide". `cargo test` is what actually runs here, so the
//! floor lives beside the code it guards, in `command_count.floor.json`, and is
//! read with `include_str!` so it cannot go missing without a compile error.
//!
//! FLOORS, NOT EQUALITIES. A model that gains commands needs no edit; a model
//! that loses one fails the test naming the model, the floor and what it holds
//! now. Lowering a number in that file is a decision, and the file says so.
//!
//! `--snapshot` and `--against` STAY, and they are not the same tool. The floor
//! is a ratchet against the committed tree; these two compare a WORKING tree to
//! any other point, which is what an author wants mid-edit and what no test can
//! give them:
//!
//! ```text
//! git stash && apkaudio-komand check-tables --snapshot /tmp/before.json && git stash pop
//! apkaudio-komand check-tables --against /tmp/before.json
//! ```

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::{statement_head, str_field, tables, verb_entries_in_file_order};

/// This tool's own verb order, which is NOT the generators' order.
///
/// The report groups findings by first appearance, so the order commands are
/// visited decides the order of every summary line. Sharing the generators'
/// `set, rig, nab, do` reshuffled the whole "by kind" section for no reason.
const VERBS: [&str; 4] = ["set", "do", "rig", "nab"];

const VOWELS: [char; 5] = ['A', 'E', 'I', 'O', 'U'];

/// One thing wrong: `(model, where, message)`.
type Finding = (String, String, String);

/// `VOLTage` -> `VOLT`, `LLINe1` -> `LLIN1`, `RESISTANCE` -> `RES`.
///
/// The trailing index has to survive: `CALCulate:LLINe1` addresses limit line 1,
/// and dropping the `1` turns it into a different command.
fn short_keyword(word: &str) -> String {
    if word.chars().any(|c| c.is_lowercase()) {
        let caps: String = word
            .chars()
            .filter(|c| c.is_uppercase() || c.is_numeric())
            .collect();
        if !caps.is_empty() {
            return caps;
        }
    }
    let letters: String = word.chars().filter(|c| c.is_alphabetic()).collect();
    // The Python slices the ORIGINAL word by the letter count, so this is the
    // remainder after that many characters, not "the non-letters".
    let trailing: String = word.chars().skip(letters.chars().count()).collect();
    let chars: Vec<char> = letters.chars().collect();
    if chars.len() <= 4 {
        return format!("{letters}{trailing}");
    }
    let take = if VOWELS.contains(&chars[3].to_ascii_uppercase()) {
        3
    } else {
        4
    };
    let base: String = chars[..take].iter().collect();
    format!("{base}{trailing}")
}

/// The `commands` links in knownDevices.json must resolve and be complete.
///
/// A dangling link reads as coverage, and a model with a table but no entry is
/// unreachable by discovery however complete its vocabulary is.
fn check_known_devices(komand: &Path, findings: &mut Vec<Finding>) {
    let known_path = super::tree_file(komand, "knownDevices.json");
    let Some(known) = super::read_json(&known_path) else {
        findings.push((
            "knownDevices".into(),
            known_path.display().to_string(),
            "unreadable".into(),
        ));
        return;
    };
    let Some(known) = known.as_object() else { return };

    let mut on_disk: BTreeMap<String, String> = BTreeMap::new();
    for (path, table) in tables(komand) {
        on_disk.insert(str_field(&table, "model"), super::rel_to(komand, &path));
    }

    for (model, rec) in known {
        let link = rec.get("commands").and_then(|c| c.as_str());
        match link {
            Some(link) if !komand.join(link).is_file() => findings.push((
                model.clone(),
                "knownDevices.commands".into(),
                format!("link points at nothing: {link}"),
            )),
            Some(link) if on_disk.get(model).map(|s| s.as_str()) != Some(link) => findings.push((
                model.clone(),
                "knownDevices.commands".into(),
                format!(
                    "link is {link}, table is at {}",
                    on_disk.get(model).cloned().unwrap_or_else(|| "None".into())
                ),
            )),
            None if on_disk.contains_key(model) => findings.push((
                model.clone(),
                "knownDevices.commands".into(),
                format!("has a table ({}) but no link", on_disk[model]),
            )),
            _ => {}
        }
    }
    for (model, rel) in &on_disk {
        if !known.contains_key(model) {
            findings.push((
                model.clone(),
                rel.clone(),
                "command table with no knownDevices entry — discovery cannot reach it".into(),
            ));
        }
    }
}

fn check(komand: &Path) -> (Vec<Finding>, BTreeMap<String, usize>) {
    let mut findings: Vec<Finding> = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();

    for (path, table) in tables(komand) {
        let model = table
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or("?")
            .to_string();
        let folder = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut bad = |m: &str, w: String, msg: String| findings.push((m.to_string(), w, msg));

        if model != folder {
            bad(
                &model,
                path.display().to_string(),
                format!("declared model does not match its folder '{folder}'"),
            );
        }

        let mut seen_names: BTreeMap<String, String> = BTreeMap::new();
        let mut per_verb_scpi: BTreeMap<String, Vec<(Vec<AliasKey>, String)>> = BTreeMap::new();
        let mut n = 0;

        for verb in VERBS {
            for (name, e) in verb_entries_in_file_order(&table, verb) {
                n += 1;
                let where_ = format!("{verb}/{name}");
                // A RETIRED ENTRY is a command the vendor manual shows does not
                // exist (owner decision 2026-10-31). It still counts toward the
                // model's command floor — retiring is not losing — but no other
                // rule applies to it, and it must say why it was retired.
                if e.get("retired").and_then(|r| r.as_bool()) == Some(true) {
                    if str_field(e, "retired_because").trim().is_empty() {
                        bad(&model, where_, "retired with no retired_because citation".into());
                    }
                    continue;
                }
                if let Some(first) = seen_names.get(name) {
                    bad(
                        &model,
                        where_.clone(),
                        format!("name also used in '{first}' — repository.rs keeps the first and warns"),
                    );
                }
                seen_names.insert(name.clone(), verb.to_string());

                let scpi = e.get("scpi").and_then(|s| s.as_str()).unwrap_or("");
                if scpi.trim().is_empty() {
                    bad(&model, where_.clone(), "no scpi".into());
                    continue;
                }

                // AN ALIAS SENDS THE SAME THING: the same node AND the same
                // literal arguments. `OUTP ON` and `OUTP OFF` are one node with
                // two values of its boolean (SCPI-99 Vol 1 §7.3, "Boolean
                // program data"; every vendor manual writes OUTPut {OFF|ON}),
                // so two `do` presses that differ only in a literal argument
                // are two commands, not an alias. Placeholders (`<x>`) still
                // count as "no literal", so two `set`s on one node collide.
                let head: Vec<AliasKey> = scpi.split(';').map(alias_key).collect();
                // A DECLARED ALIAS IS NOT A FINDING. Two names that send the
                // same command are legitimate (a panel may address either),
                // as long as the table says which is the alias:
                // `"alias_of": "<first name>"` on the later entry. The first
                // name on a node is the canonical one.
                let slot = per_verb_scpi.entry(verb.to_string()).or_default();
                let alias_of = str_field(e, "alias_of");
                let first = slot.iter().find(|(k, _)| same_command(k, &head)).map(|(_, n)| n.clone());
                match first.as_ref() {
                    Some(first) if alias_of == first.as_str() => {}
                    Some(first) => bad(
                        &model,
                        where_.clone(),
                        format!("same SCPI node as '{first}' — one is an alias (declare \"alias_of\": \"{first}\")"),
                    ),
                    None => {
                        if !alias_of.is_empty() {
                            bad(
                                &model,
                                where_.clone(),
                                format!("alias_of '{alias_of}' is not an earlier {verb} on the same SCPI node"),
                            );
                        }
                        slot.push((head, name.clone()));
                    }
                }

                if str_field(e, "description").trim().is_empty() {
                    bad(&model, where_.clone(), "no description".into());
                }

                // A verb must match the shape of its template. A HOYI frame
                // reply is a question with no '?': the N9340B's undocumented
                // `:DEBug:REMote TRACe1` answers with one binary frame, and the
                // VISA plugin reads it (its `reply_without_query`).
                let frame = e
                    .get("returns")
                    .and_then(|r| r.get("type"))
                    .and_then(|t| t.as_str())
                    == Some("HOYI");
                let q = scpi.contains('?') || frame;
                if verb == "nab" && !q {
                    bad(&model, where_.clone(), "in nab but asks nothing".into());
                }
                if verb != "nab" && q {
                    bad(
                        &model,
                        where_.clone(),
                        "carries a '?' but is not in nab".into(),
                    );
                }

                let r = e.get("returns");
                if verb == "nab" {
                    match r.and_then(|r| r.as_object()) {
                        None => bad(&model, where_.clone(), "nab with no returns block".into()),
                        Some(r) => {
                            let want = if frame { 1 } else { scpi.matches('?').count() as u64 };
                            let got = r.get("count").and_then(|c| c.as_u64());
                            if got != Some(want) {
                                bad(
                                    &model,
                                    where_.clone(),
                                    format!(
                                        "returns.count is {}, but the template asks {want} question(s)",
                                        got.map(|g| g.to_string()).unwrap_or_else(|| "None".into())
                                    ),
                                );
                            }
                            let fields = r.get("fields").and_then(|f| f.as_array());
                            if got.unwrap_or(0) > 1
                                && fields.map(|f| f.len() as u64) != Some(want)
                            {
                                bad(
                                    &model,
                                    where_.clone(),
                                    "chained query without one field per answer".into(),
                                );
                            }
                        }
                    }
                } else if r.is_some() && r != Some(&Value::Null) {
                    bad(
                        &model,
                        where_.clone(),
                        format!("{verb} should not carry a returns block"),
                    );
                }

                if verb == "set" || verb == "rig" {
                    match e.get("arg").and_then(|a| a.as_object()) {
                        None => bad(&model, where_.clone(), "set/rig with no arg block".into()),
                        Some(a) => {
                            let is_enum = a.get("kind").and_then(|k| k.as_str()) == Some("enum");
                            let has_values = a
                                .get("values")
                                .and_then(|v| v.as_array())
                                .map(|v| !v.is_empty())
                                .unwrap_or(false);
                            if is_enum && !has_values {
                                bad(
                                    &model,
                                    where_.clone(),
                                    "enum with no choice list — nothing can generate a legal value"
                                        .into(),
                                );
                            }
                            if let (Some(lo), Some(hi)) = (
                                a.get("min").and_then(|x| x.as_f64()),
                                a.get("max").and_then(|x| x.as_f64()),
                            ) {
                                if lo >= hi {
                                    bad(
                                        &model,
                                        where_.clone(),
                                        format!("min {} is not below max {}", fmt_num(lo), fmt_num(hi)),
                                    );
                                }
                            }
                        }
                    }
                }

                if let Some(fast) = e.get("scpiFast").and_then(|f| f.as_str()) {
                    if fast == scpi {
                        bad(
                            &model,
                            where_.clone(),
                            "scpiFast repeats scpi — drop the field".into(),
                        );
                    }
                    // Per STATEMENT: a chained template holds several, and
                    // checking only the first compared statement 1 against the
                    // whole chain.
                    //
                    // THE SHORT FORM IS THE LONG FORM'S CAPITALS. Every vendor
                    // guide states the rule (Rigol MSO1000Z/DS1000Z
                    // Programming Guide p.1-6 "Command Abbreviation": "all the
                    // capital letters in the command must be written
                    // completely"; SCPI-99 Vol 1 §6.2.1), so `scpiFast` is
                    // checked against the capitals of the SAME keyword in
                    // `scpi` — `DURATion` is `DURAT`, not the 4-letter guess an
                    // all-caps word would get. Only where `scpi` gives no
                    // capitals to read (a keyword written all in caps) does the
                    // generic SCPI truncation apply.
                    if !fast_is_short_form(scpi, fast) {
                        bad(
                            &model,
                            where_.clone(),
                            "scpiFast is not the short form of its keywords".into(),
                        );
                    }
                }
            }
        }
        counts.insert(model, n);
    }

    check_known_devices(komand, &mut findings);
    (findings, counts)
}

/// Render a JSON number the way Python's `str()` would, so messages match.
fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Is every keyword of `fast` the short form of the matching keyword of
/// `scpi`? Statement by statement, keyword by keyword; an index (`CHANnel1`)
/// and a placeholder (`CHAN<n>`) are kept as they are.
fn fast_is_short_form(scpi: &str, fast: &str) -> bool {
    let long: Vec<&str> = scpi.split(';').collect();
    let short: Vec<&str> = fast.split(';').collect();
    if long.len() != short.len() {
        return false;
    }
    long.iter().zip(&short).all(|(l, f)| {
        let lh = statement_head(l);
        let fh = statement_head(f);
        let lk: Vec<&str> = lh.trim_start_matches(':').trim_end_matches('?').split(':').collect();
        let fk: Vec<&str> = fh.trim_start_matches(':').trim_end_matches('?').split(':').collect();
        lk.len() == fk.len()
            && lk.iter().zip(&fk).all(|(l, f)| {
                if l.contains('<') || f.contains('<') {
                    // `CHANnel<n>` -> `CHAN<n>`: the word before the placeholder.
                    let (lw, lt) = l.split_at(l.find('<').unwrap_or(l.len()));
                    let (fw, ft) = f.split_at(f.find('<').unwrap_or(f.len()));
                    return lt == ft && short_keyword(lw).eq_ignore_ascii_case(fw);
                }
                short_keyword(l).eq_ignore_ascii_case(f)
            })
    })
}

/// One SCPI statement as alias detection sees it: its keywords as written
/// (the `?` kept on the last) and its literal arguments, upper-cased. A
/// `<placeholder>` argument is not literal and contributes nothing.
#[derive(Debug, Clone)]
struct AliasKey {
    keywords: Vec<String>,
    literals: Vec<String>,
}

fn alias_key(statement: &str) -> AliasKey {
    let s = statement.trim();
    let head = statement_head(s);
    let keywords = head.trim_start_matches(':').split(':').map(str::to_string).collect();
    let literals = s[head.len()..]
        .split([' ', ','])
        .map(str::trim)
        .filter(|a| !a.is_empty() && !a.contains('<') && !a.contains('{'))
        .map(|a| a.to_ascii_uppercase())
        .collect();
    AliasKey { keywords, literals }
}

/// Two keywords name the same node level. Mixed case carries its own short
/// form (the capitals), so `OUTPut` = `OUTP` = `OUTPUT`; two keywords written
/// ALL in capitals are compared as written, because a vendor that writes
/// `SLOPA` and `SLOPB` (Rigol, :TRIGger:DELay) means two nodes, and the
/// generic 4-letter truncation would merge them.
fn same_keyword(a: &str, b: &str) -> bool {
    let caps = |w: &str| !w.chars().any(|c| c.is_lowercase());
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    match (caps(a), caps(b)) {
        (true, true) => false,
        (false, false) => short_keyword(a).eq_ignore_ascii_case(&short_keyword(b)),
        (true, false) => a.eq_ignore_ascii_case(&short_keyword(b)),
        (false, true) => b.eq_ignore_ascii_case(&short_keyword(a)),
    }
}

/// Two commands send the same thing: every statement is the same node with the
/// same literal arguments.
fn same_command(a: &[AliasKey], b: &[AliasKey]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.literals == y.literals
                && x.keywords.len() == y.keywords.len()
                && x.keywords.iter().zip(&y.keywords).all(|(p, q)| same_keyword(p, q))
        })
}

/// `(model, where)` pairs the owner accepted, from accepted_residue.json.
fn accepted_residue() -> Vec<(String, String)> {
    let doc: Value = serde_json::from_str(include_str!("accepted_residue.json"))
        .expect("accepted_residue.json parses");
    doc["accepted"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| Some((r["model"].as_str()?.to_string(), r["where"].as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

pub fn run(strict: bool, snapshot: Option<String>, against: Option<String>) -> i32 {
    let Some(komand) = super::komand_root() else {
        println!("❌ KOMAND tree not found; set KOMAND_REPO_PATH");
        return 1;
    };
    let (findings, counts) = check(&komand);
    let total: usize = counts.values().sum();

    if let Some(path) = snapshot {
        let map: serde_json::Map<String, Value> = counts
            .iter()
            .map(|(k, v)| (k.clone(), Value::from(*v)))
            .collect();
        let body = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
        if let Err(e) = std::fs::write(&path, body) {
            println!("❌ could not write {path}: {e}");
            return 1;
        }
        println!("snapshot: {total} commands across {} models", counts.len());
        return 0;
    }

    if let Some(path) = against {
        let Some(before) = super::read_json(Path::new(&path)).and_then(|v| v.as_object().cloned())
        else {
            println!("❌ could not read {path}");
            return 1;
        };
        let mut lost: Vec<(String, u64, u64)> = Vec::new();
        for (model, n) in &before {
            let b = n.as_u64().unwrap_or(0);
            let a = counts.get(model).copied().unwrap_or(0) as u64;
            if a < b {
                lost.push((model.clone(), b, a));
            }
        }
        lost.sort();
        for (m, b, a) in &lost {
            println!("❌ {m}: {b} -> {a} commands ({} lost)", b - a);
        }
        if !lost.is_empty() {
            return 1;
        }
        println!("no model lost commands ({total} total)");
    }

    // Counted the same two ways the Python did: the leading clause of each
    // message is its kind, which groups 3600 findings into a readable handful.
    //
    // Ties keep FIRST-SEEN order, not alphabetical — that is what
    // `collections.Counter.most_common` does, and with hundreds of kinds sharing
    // a count of 1 the tie-break decides most of the report's shape.
    let mut by_model: Vec<(&str, usize)> = Vec::new();
    let mut kinds: Vec<(String, usize)> = Vec::new();
    let bump = |list: &mut Vec<(String, usize)>, key: String| {
        match list.iter_mut().find(|(k, _)| *k == key) {
            Some((_, n)) => *n += 1,
            None => list.push((key, 1)),
        }
    };
    for (m, _w, msg) in &findings {
        match by_model.iter_mut().find(|(k, _)| *k == m.as_str()) {
            Some((_, n)) => *n += 1,
            None => by_model.push((m.as_str(), 1)),
        }
        let kind = msg
            .split(" —")
            .next()
            .unwrap_or(msg)
            .split(',')
            .next()
            .unwrap_or(msg)
            .to_string();
        bump(&mut kinds, kind);
    }

    println!(
        "{total} commands across {} models, {} finding(s)",
        counts.len(),
        findings.len()
    );
    let rendered_commands: Vec<String> = counts.iter().map(|(m, c)| format!("'{m}': {c}")).collect();
    println!("commands by model: {{{}}}", rendered_commands.join(", "));
    if !findings.is_empty() {
        // Stable sort on count alone, so equal counts stay in first-seen order.
        kinds.sort_by(|a, b| b.1.cmp(&a.1));
        println!("\nby kind:");
        for (k, c) in &kinds {
            println!("   {c:>5}  {k}");
        }
        by_model.sort_by(|a, b| b.1.cmp(&a.1));
        let rendered: Vec<String> = by_model.iter().map(|(m, c)| format!("'{m}': {c}")).collect();
        println!("\nby model: {{{}}}", rendered.join(", "));
        // KOMAND_ALL_FINDINGS=1 lists every finding (the research worklist);
        // the default stays a readable first 25.
        let all = std::env::var("KOMAND_ALL_FINDINGS").is_ok_and(|v| v == "1");
        println!("\n{}:", if all { "all findings" } else { "first 25" });
        for (m, w, msg) in findings.iter().take(if all { usize::MAX } else { 25 }) {
            println!("   {m:<10} {w:<44} {msg}");
        }
    }

    // OWNER-ACCEPTED RESIDUE: findings the owner chose to keep (no obtainable
    // manual), listed with their reasons in src/tools/accepted_residue.json.
    // --strict fails on anything else, and on an allow-list entry that no
    // longer matches a finding (a fixed residue must leave the list).
    let accepted = accepted_residue();
    let unexpected: Vec<&Finding> = findings
        .iter()
        .filter(|(m, w, _)| !accepted.iter().any(|(am, aw)| am == m && aw == w))
        .collect();
    let stale: Vec<&(String, String)> = accepted
        .iter()
        .filter(|(am, aw)| !findings.iter().any(|(m, w, _)| m == am && w == aw))
        .collect();
    if strict {
        println!(
            "\nstrict: {} finding(s) accepted as owner residue, {} not accepted, {} stale allow-list entr(ies)",
            findings.len() - unexpected.len(),
            unexpected.len(),
            stale.len()
        );
        for (m, w, msg) in &unexpected {
            println!("   ❌ {m:<10} {w:<44} {msg}");
        }
        for (m, w) in &stale {
            println!("   ❌ allow-list entry {m} {w} matches no finding — remove it");
        }
    }
    if strict && (!unexpected.is_empty() || !stale.is_empty()) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::{alias_key, check, fast_is_short_form, same_command, short_keyword};
    use std::collections::BTreeMap;

    /// The regression this whole tool was commissioned for, as the thing that
    /// runs on this tree rather than as a lane that does not exist.
    ///
    /// A multi-step edit pass silently dropped ten hand-authored commands, and
    /// `3646 loaded` reads the same whether or not the right 3646 are there. So
    /// does `3771`. The answer was `--snapshot`/`--against`, which only ever
    /// ran when somebody remembered, and then a lane over a baseline in
    /// `.apk.scripts/`, which was deleted on 2026-09-10 and took the guard with
    /// it. `cargo test` is what runs here. PLAN-552.03.
    ///
    /// A MISSING TREE IS A FAILURE, NOT A SKIP. The whole subject of this plan
    /// is a guard that quietly does nothing, and a test that returns early when
    /// it cannot find the tables would be a fresh one. `komand_root()` resolves
    /// `Instruments:VISA` from the crate directory, which is where `cargo test`
    /// starts.
    #[test]
    fn no_model_may_lose_commands() {
        #[derive(serde::Deserialize)]
        struct Floor {
            total: usize,
            models: BTreeMap<String, usize>,
        }

        let floor: Floor = serde_json::from_str(include_str!("command_count.floor.json"))
            .expect("command_count.floor.json parses");
        let komand = crate::tools::komand_root().expect(
            "no Instruments tree found from the crate directory -- the floor cannot be \
             asserted, and a guard that cannot look is not a guard that passes",
        );

        let (_findings, counts) = check(&komand);

        let mut lost: Vec<String> = Vec::new();
        for (model, least) in &floor.models {
            match counts.get(model) {
                Some(now) if now >= least => {}
                Some(now) => lost.push(format!("{model}: {least} -> {now} ({} lost)", least - now)),
                // A model that has left the tree is the same fact as a model
                // that has lost every command: the tables no longer answer for
                // it, and the floor is the record that they once did.
                None => lost.push(format!("{model}: {least} -> gone from the tree")),
            }
        }
        assert!(
            lost.is_empty(),
            "commands disappeared from the KOMAND tables:\n  {}\n\
             If this is deliberate, lower the number in \
             src/tools/command_count.floor.json in the same commit and say why.",
            lost.join("\n  ")
        );

        let now: usize = counts.values().sum();
        assert!(
            now >= floor.total,
            "the tree holds {now} commands and the floor is {floor}; no single model \
             fell, so a whole model has left the tree",
            floor = floor.total
        );
    }

    #[test]
    fn the_short_form_is_read_off_the_long_forms_capitals() {
        assert!(fast_is_short_form(":TRIGger:DURATion:SOURce <s>", ":TRIG:DURAT:SOUR <s>"));
        assert!(fast_is_short_form(":CURSor:MANual:IXDELta?", ":CURS:MAN:IXDEL?"));
        assert!(fast_is_short_form("CHANnel<n>:COUPling <c>", "CHAN<n>:COUP <c>"));
        assert!(fast_is_short_form("CALCulate:LLINe1 <x>", "CALC:LLIN1 <x>"));
        assert!(!fast_is_short_form("MARKer:X1Position <p>", "MARK:X1Position <p>"));
        assert!(!fast_is_short_form("A:B;C:D", "A:B"));
    }

    #[test]
    fn an_alias_is_the_same_node_and_the_same_literal_arguments() {
        let same = |a: &str, b: &str| same_command(&[alias_key(a)], &[alias_key(b)]);
        assert!(!same("OUTP ON", "OUTP OFF"));
        assert!(same("OUTPut ON", "OUTP on"));
        assert!(same(":VOLTage <v>", "VOLT <level>"));
        assert!(same("CALC:LLINe1 <x>", "CALC:LLIN1 <y>"));
        assert!(same(":SENSE:POWer?", ":SENSe:POWer?"));
        assert!(!same(":TRIGger:DELay:SLOPA <v>", ":TRIGger:DELay:SLOPB <v>"));
    }

    #[test]
    fn keywords_shorten_the_way_scpi_does() {
        // Mixed case: the capitals ARE the short form.
        assert_eq!(short_keyword("VOLTage"), "VOLT");
        assert_eq!(short_keyword("SENSe"), "SENS");
        // The trailing index has to survive — CALCulate:LLINe1 addresses limit
        // line 1, and dropping the 1 makes it a different command.
        assert_eq!(short_keyword("LLINe1"), "LLIN1");
        // All caps: truncate to 4, or 3 when the 4th letter is a vowel.
        assert_eq!(short_keyword("RESISTANCE"), "RES");
        assert_eq!(short_keyword("CURRENT"), "CURR");
        // Four or fewer letters are already short.
        assert_eq!(short_keyword("DC"), "DC");
        assert_eq!(short_keyword("MODE"), "MODE");
    }
}
