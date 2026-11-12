// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The KOMAND command vocabulary, loaded once and answered from memory.
//!
//! Owns `Instruments/<Family>/<Model>/<Model>.komand` — the whole SCPI
//! vocabulary for one instrument model, sitting beside the panel that drives it
//! — and answers in both directions: a command name to the template that goes
//! on the wire, and a query that came back to the command it belongs to.
//!
//! It reads the tree and never writes it. Generating and auditing those files
//! is `tools/`, which parses the same JSON as a raw `Value` because it needs
//! the fields the runtime deliberately skips.
//!
//! The model is DECLARED in the table, never inferred from where the file sits,
//! and a name declared twice for one model keeps the first and says so.
//! Resolving either quietly left it to directory walk order, which on the
//! 66000A modules was the difference between addressing your slot and slot 1.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use serde::Deserialize;
use log::error;

/// The folder prefix a bench family carries in the instrument library:
/// `INSTRUMENTS/INSTRUMENT.Generator/33220A/33220A.komand`.
pub const FAMILY_PREFIX: &str = "INSTRUMENT.";

/// `INSTRUMENT.Generator` -> `Generator`; a bare folder name comes back as is.
/// The prefix is the directory's only — the family everywhere it is data is bare.
pub fn family_name(directory_name: &str) -> &str {
    directory_name.strip_prefix(FAMILY_PREFIX).unwrap_or(directory_name)
}

/// One command: the SCPI template plus the verb whose bucket it was declared in.
#[derive(Debug, Clone)]
pub struct Command {
    /// Long form — every keyword spelled out.
    pub scpi: String,
    /// Short form, where it differs. The 6060B programming manual: *"The short
    /// form provides the fastest program execution."* Absent when the long form
    /// is already short, so callers read `scpi_fast.unwrap_or(scpi)`.
    pub scpi_fast: Option<String>,
    /// "set" | "do" | "rig" | "nab" — which handler the table says owns this.
    pub verb: &'static str,
    /// How to read the reply apart, for a query that has one.
    ///
    /// A compound query — `:FREQ:STAR?;:FREQ:STOP?;:FREQ:CENT?;:FREQ:SPAN?` —
    /// comes back as one separator-joined string. `returns.fields` names each
    /// value and declares its unit, which is what lets a reply be published as
    /// individually addressable readings instead of a blob nobody can index
    /// safely. Absent for commands that answer nothing.
    pub returns: Option<Returns>,
}

/// The declared shape of a query's reply.
///
/// `count` is in the JSON too, but the runtime never needs it — the reply is
/// split on `separator` and zipped against `fields`. Only the tools care, and
/// `validate`, `trees` and `list` read it off the raw `Value`.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct Returns {
    /// Defaults to ";" — the SCPI convention for chained replies.
    #[serde(default)]
    pub separator: Option<String>,
    #[serde(default)]
    pub fields: Vec<ReturnField>,
    /// Unit for a SINGLE-value reply, where there are no named fields.
    #[serde(default)]
    pub unit: Option<String>,
    /// The SCPI response type of a single-value reply (`NR1`, `NR3`, `BOOL`,
    /// `CRD`…). Only `BOOL` changes what is published — see readings.rs.
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReturnField {
    pub name: String,
    #[serde(default)]
    pub unit: Option<String>,
}

impl Command {
    /// The template to put on the wire, given whether speed was asked for.
    pub fn template(&self, prefer_fast: bool) -> &str {
        match (prefer_fast, &self.scpi_fast) {
            (true, Some(f)) => f,
            _ => &self.scpi,
        }
    }
}

/// `scpi` and `scpiFast` are read at runtime. `description`, `arg`, `returns`,
/// `group`, `args` and `subsystem` are in the file for the panel author, the
/// generated CommandList sheet and the test harness; serde skips what it is not
/// asked for.
#[derive(Debug, Deserialize)]
struct Entry {
    scpi: String,
    /// The vendor manual shows this command does not exist (owner decision
    /// 2026-10-31). Kept in the table, cited in `retired_because`, never sent:
    /// a retired name resolves like an undeclared one.
    #[serde(default)]
    retired: bool,
    #[serde(default, rename = "scpiFast")]
    scpi_fast: Option<String>,
    #[serde(default)]
    returns: Option<Returns>,
}

/// `Instruments/<Family>/<Model>/<Model>.komand` — the whole vocabulary for one
/// model, sitting beside the panel that drives it.
///
/// The model is DECLARED here rather than inferred from where the file sits.
/// It used to be read off the file's grandparent directory, so anything nested
/// one level deeper than `<Model>/<Subsystem>/` was filed under a folder name
/// ("_Legacy_Commands", "CHANnel") instead of a model — 391 commands reachable
/// only through get_scpi's search-every-model fallback.
#[derive(Debug, Deserialize)]
struct ModelTable {
    model: String,
    #[serde(default)]
    set: HashMap<String, Entry>,
    #[serde(default, rename = "do")]
    do_: HashMap<String, Entry>,
    #[serde(default)]
    rig: HashMap<String, Entry>,
    #[serde(default)]
    nab: HashMap<String, Entry>,
}

/// Why a command name did not resolve to a template.
///
/// TWO FAULTS, NOT ONE. "No table anywhere declares this name" is a table that
/// was never written, and it is fixed by writing one. "Several models declare it
/// and spell it differently" is a table that exists twice, and it is fixed by
/// declaring the command in the ASKING model's own table so no borrowing is
/// needed. `donor` has always known which it was — rule 3 prints the entire
/// finding to stderr — and it used to answer `None` to both, so the panel was
/// told "refused" without being told which cure it needed. PLAN-1114.01.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupRefusal {
    /// No command table in the repository declares this name, for any model.
    Undeclared,
    /// Models declare it and disagree on the SCPI, so `donor` refused to rank
    /// them — rule 3. `donors` and `spellings` are index-aligned: donor `i`
    /// writes spelling `i`.
    Ambiguous { donors: Vec<String>, spellings: Vec<String> },
}

pub struct KomandRepository {
    // Model Name -> (Command Name -> Command)
    pub models: HashMap<String, HashMap<String, Command>>,
    /// Model Name -> device family (`Generator`, `DMM`, `Power`…).
    ///
    /// The ONLY thing read off the tree layout rather than declared in the
    /// table, and it is taken as the first path segment below the tree root —
    /// not as the file's grandparent — because a table nested one level deeper
    /// than `<Family>/<Model>/` would otherwise report a subsystem folder as a
    /// device family, which is the same mistake that once filed 391 commands
    /// under "CHANnel" instead of a model.
    ///
    /// It exists for one purpose: `get`'s fallback prefers a donor of the
    /// asking model's own family, so a generator's missing command is never
    /// sourced from a DMM. Nothing else may read it — the family is a
    /// tiebreaker, never an identity.
    families: HashMap<String, String>,
    /// Absolute-ish root the tables were scanned from, kept only so
    /// `load_table` can measure a table's depth below it.
    root: std::path::PathBuf,
}

impl KomandRepository {
    pub fn new(root_path: &str) -> Self {
        let mut repository = KomandRepository {
            models: HashMap::new(),
            families: HashMap::new(),
            root: PathBuf::from(root_path),
        };
        eprintln!("   🔍 [KOMAND REPO] Scanning KOMAND repository at: {}", root_path);
        repository.scan_directory(Path::new(root_path));

        let total: usize = repository.models.values().map(|c| c.len()).sum();
        eprintln!("   ✅ [KOMAND REPO] Loaded {} models and {} total command definitions.",
                  repository.models.len(), total);
        repository
    }

    fn scan_directory(&mut self, path: &Path) {
        let entries = match fs::read_dir(path) {
            Ok(e) => e,
            Err(e) => {
                error!("Failed to read directory {:?}: {}", path, e);
                return;
            }
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                self.scan_directory(&p);
            // `<Model>.komand` — the vocabulary, named for the instrument it
            // belongs to so a folder reads as a set: `34401A.gui` beside
            // `34401A.komand`. Matched by EXTENSION rather than by a fixed
            // filename, so the model in the name never has to agree with a
            // constant in here.
            } else if p.extension().map_or(false, |e| e == "komand") {
                self.load_table(&p);
            }
            // `model.json` beside it is the capability sheet — channel counts and
            // voltage/current ranges, read by the orchestrator's instruments.rs
            // to clamp widgets. What the model IS, not what it accepts.
        }
    }

    fn load_table(&mut self, path: &Path) {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("   ❌ [KOMAND REPO] {:?}: {}", path, e);
                return;
            }
        };
        let table: ModelTable = match serde_json::from_str(&text) {
            Ok(t) => t,
            Err(e) => {
                // Loud, because a table that fails to parse is a whole
                // instrument that silently stops responding to its panel.
                eprintln!("   ❌ [KOMAND REPO] malformed {:?}: {}", path, e);
                return;
            }
        };

        // The device family, for `get`'s fallback and nothing else. First
        // segment below the tree root: `<root>/Generator/33220A/33220A.komand`
        // is a Generator however deep the file sits under `33220A/`.
        // A table sitting AT the root has no family — the first component would
        // be the file itself — and `_komand`/`_datasets` are tree-wide folders,
        // not device families.
        if let Some(family) = path
            .strip_prefix(&self.root)
            .ok()
            .filter(|rel| rel.components().count() >= 2)
            .and_then(|rel| rel.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .filter(|f| !f.starts_with('_'))
            // `INSTRUMENT.Generator/` is the folder, `Generator` the family.
            .map(|f| family_name(&f).to_string())
        {
            self.families.entry(table.model.clone()).or_insert(family);
        }

        let bucket = self.models.entry(table.model.clone()).or_default();
        for (verb, commands) in [("set", table.set), ("do", table.do_),
                                 ("rig", table.rig), ("nab", table.nab)] {
            for (name, entry) in commands {
                // A name declared twice for one model is a table bug, not a
                // merge to resolve quietly: whichever won used to be decided by
                // directory walk order, and on the Power modules that was the
                // difference between addressing your slot and addressing slot 1.
                if entry.retired {
                    continue;
                }
                if let Some(prev) = bucket.get(&name) {
                    eprintln!("   ⚠️ [KOMAND REPO] {} declares '{}' twice ({} / {}) — keeping the first",
                              table.model, name, prev.verb, verb);
                    continue;
                }
                bucket.insert(name, Command {
                    scpi: entry.scpi,
                    scpi_fast: entry.scpi_fast,
                    verb,
                    returns: entry.returns,
                });
            }
        }
    }

    #[allow(dead_code)]
    pub fn get_scpi(&self, model_name: &str, command_name: &str) -> Option<String> {
        self.get_scpi_form(model_name, command_name, false).ok()
    }

    /// `prefer_fast` picks the short-form spelling where the table carries one.
    /// Same command, same instrument, fewer bytes on a 1980s GPIB link.
    ///
    /// ANSWERS WHY, NOT JUST NO. This used to be an `Option`, and the two ways
    /// it could be `None` — nobody declares the command anywhere, and several
    /// models declare it and disagree — have different cures. `donor` knew
    /// which it was, printed the whole finding to stderr and then threw it away;
    /// the caller had to walk `models` a second time to guess it back, which
    /// was only ever correct because `get` happened to have exactly two ways to
    /// fail. PLAN-1114.01.
    pub fn get_scpi_form(&self, model_name: &str, command_name: &str,
                         prefer_fast: bool) -> Result<String, LookupRefusal> {
        self.try_get(model_name, command_name)
            .map(|c| c.template(prefer_fast).to_string())
    }

    /// Which command produced this SCPI string.
    ///
    /// The VISA daemon reports the query it executed, not the name it was asked
    /// for, so attributing a reply means matching the text back to a template.
    /// Both spellings are checked because `prefer_short_scpi` decides which one
    /// actually went on the wire. Queries have no placeholders, so an exact
    /// match is sound here in a way it would not be for a parameterised set.
    pub fn command_for_scpi(&self, model_name: &str, scpi: &str) -> Option<&str> {
        let needle = scpi.trim();
        let bucket = self.models.get(model_name)?;

        // Exact first — the overwhelmingly common case, and unambiguous.
        if let Some((name, _)) = bucket.iter().find(|(_, c)| {
            c.scpi.trim() == needle
                || c.scpi_fast.as_deref().map(|f| f.trim() == needle).unwrap_or(false)
        }) {
            return Some(name.as_str());
        }

        // Then allow for substituted placeholders. A parameterised query goes on
        // the wire as `:SENSe:AVERage:TRACe1:COUNt?` while the table stores
        // `:SENSe:AVERage:TRACe<trace_number>:COUNt?`, so an exact match can
        // never attribute one — its reply was dropped with "no command matches",
        // and the control that asked for it never heard back.
        fn matches(template: &str, actual: &str) -> bool {
            let mut rest = actual;
            let mut first = true;
            for lit in template.split(|c| c == '<' || c == '>').step_by(2) {
                if lit.is_empty() {
                    first = false;
                    continue;
                }
                match if first { rest.starts_with(lit).then_some(0) } else { rest.find(lit) } {
                    Some(i) => rest = &rest[i + lit.len()..],
                    None => return false,
                }
                first = false;
            }
            // A trailing placeholder may consume the remainder; a template that
            // ended in a literal must have consumed everything.
            template.ends_with('>') || rest.is_empty()
        }

        bucket
            .iter()
            .find(|(_, c)| {
                (c.scpi.contains('<') && matches(c.scpi.trim(), needle))
                    || c.scpi_fast.as_deref()
                        .map(|f| f.contains('<') && matches(f.trim(), needle))
                        .unwrap_or(false)
            })
            .map(|(name, _)| name.as_str())
    }

    pub fn get(&self, model_name: &str, command_name: &str) -> Option<&Command> {
        self.try_get(model_name, command_name).ok()
    }

    /// The same lookup, carrying the refusal — see `get_scpi_form`.
    pub fn try_get(&self, model_name: &str, command_name: &str)
                   -> Result<&Command, LookupRefusal> {
        if let Some(cmd) = self.models.get(model_name).and_then(|c| c.get(command_name)) {
            return Ok(cmd);
        }
        self.donor(model_name, command_name).map(|(_, c)| c)
    }

    /// Borrow a command from another model's table, or refuse to.
    ///
    /// This is the search-every-model fallback, and it is reached far more
    /// often than "hand-authored panels" implies: the shipped panels are
    /// per-FAMILY, so a family's thinnest table falls back for anything its
    /// siblings declare and it does not — 120 of 319 control/model pairs on
    /// this bench.
    ///
    /// It used to iterate `self.models` directly, which is a `HashMap`, so the
    /// donor was whatever the process's hash seed put first. Replayed over the
    /// whole `Instruments:VISA` tree — 38,917 fallback decisions — two
    /// consecutive launches of one binary disagreed on 11,678 of them, and on
    /// **203** the disagreement reached the wire as different SCPI bytes for
    /// the same (model, command) pair. The rule below decides 37,795 of those
    /// and was byte-identical across five launches. Sorting alone would only
    /// have made the coin flip repeatable, so the resolution is three rules,
    /// in order:
    ///
    /// 1. **Sorted**, so the answer is a property of the tree and not of this
    ///    process. Necessary, and on its own meaningless.
    /// 2. **The asking model's own device family wins.** Not a heuristic: every
    ///    one of those 120 live pairs already has a same-family donor and NONE
    ///    has only a cross-family one, so the family is where the answer
    ///    actually is. It settles 44 of the 88 command names whose donors
    ///    disagree on the wire.
    ///
    /// 3. **Disagreement is refused, not ordered.** If the surviving donors do
    ///    not write the same bytes there is no defensible first, so this
    ///    answers None and says which models disagree. 44 (family, command)
    ///    pairs are in that state; one is reachable from a shipped panel
    ///    (`Set_Marker_X_position`, whose two Spectrum donors name the
    ///    placeholder `<x_value>` and `<hz_value>`, so the substitution
    ///    already failed on whichever boot picked wrong). Donors that agree
    ///    are not ambiguous at all and still resolve — 452 of the 540
    ///    multi-owner names.
    ///
    /// The cure for a refusal is to declare the command in the asking model's
    /// own table, which the message says.
    ///
    /// Returns the donor's MODEL NAME beside its command, because that is what
    /// the log line names and what a bench engineer reads. Two donors that
    /// spell one command identically put the same bytes on the wire whichever
    /// is picked, so bytes alone cannot witness the ordering — the name can,
    /// and `tests::the_donor_is_the_same_model_on_every_boot` asserts on it.
    fn donor(&self, model_name: &str, command_name: &str)
             -> Result<(&str, &Command), LookupRefusal> {
        let answer = self.resolve_donor(model_name, command_name);
        match &answer {
            Err(LookupRefusal::Ambiguous { donors, spellings }) => {
                let first = donors.first().map(String::as_str).unwrap_or("?");
                let first_scpi = spellings.first().map(String::as_str).unwrap_or("?");
                // Recomputed rather than taken off the payload, so this line
                // names exactly the donors the RULE found disagreeing -- a
                // donor that differs only in the short form counts, and the
                // payload carries long forms alone. The payload is what the
                // panel draws (PLAN-1045.01); this is what stderr says.
                let head = donors.first().and_then(|m| self.models.get(m))
                    .and_then(|c| c.get(command_name));
                let rest: Vec<&str> = donors
                    .iter()
                    .skip(1)
                    .filter(|m| match (head, self.models.get(*m).and_then(|c| c.get(command_name))) {
                        (Some(a), Some(b)) => a.scpi != b.scpi || a.scpi_fast != b.scpi_fast,
                        _ => true,
                    })
                    .map(String::as_str)
                    .collect();
                eprintln!(
                    "   ❌ [KOMAND REPO] '{}' is not declared for model '{}', and the models that do \
                     declare it do not agree on the SCPI — refusing rather than guessing. \
                     {} says {:?}; {} disagree. Declare '{}' in {}'s own table.",
                    command_name, model_name, first, first_scpi,
                    rest.join(", "), command_name, model_name
                );
            }
            Ok((first_model, _)) => {
                eprintln!("   ⚠️ [KOMAND REPO] '{}' not found for model '{}' — falling back to {}'s",
                          command_name, model_name, first_model);
            }
            Err(_) => {}
        }
        answer
    }

    /// The donor rule itself, and NOTHING SAID OUT LOUD.
    ///
    /// Split out of `donor` under PLAN-1115.01 so the 44 unresolvable pairs can
    /// be ENUMERATED rather than counted: walking every (model, command) miss
    /// to find them calls this thousands of times, and a rule that printed a
    /// line per call would bury its own answer. `donor` is this plus the two
    /// messages, so there is still one implementation of the rule and the
    /// message cannot describe a decision the code did not make.
    fn resolve_donor(&self, model_name: &str, command_name: &str)
                     -> Result<(&str, &Command), LookupRefusal> {
        let mut donors: Vec<(&str, &Command)> = self
            .models
            .iter()
            .filter_map(|(m, cmds)| cmds.get(command_name).map(|c| (m.as_str(), c)))
            .collect();
        if donors.is_empty() {
            return Err(LookupRefusal::Undeclared);
        }
        donors.sort_by_key(|(m, _)| *m);

        // Narrow to the family, when there is one to narrow to. An unknown or
        // empty model (`verbs::target_model` yields "" for a panel that names
        // none) has no family, and then every donor stays a candidate — which
        // is exactly when rule 3 does the work.
        if let Some(family) = self.families.get(model_name) {
            let same: Vec<(&str, &Command)> = donors
                .iter()
                .copied()
                .filter(|(m, _)| self.families.get(*m) == Some(family))
                .collect();
            if !same.is_empty() {
                donors = same;
            }
        }

        let (first_model, first) = donors[0];
        let disagreeing: Vec<&str> = donors
            .iter()
            .skip(1)
            .filter(|(_, c)| c.scpi != first.scpi || c.scpi_fast != first.scpi_fast)
            .map(|(m, _)| *m)
            .collect();
        if !disagreeing.is_empty() {
            // THE SAME FINDING, HANDED BACK RATHER THAN ONLY PRINTED. Everything
            // above this line went to the agent's stderr, where the bench
            // engineer holding the panel cannot read it. Every donor is named —
            // the one whose spelling would have been taken first included, since
            // "33220A and Porta_one disagree" is the sentence that sends someone
            // to the two tables — with each model's own spelling beside it.
            let mut named: Vec<(String, String)> = donors
                .iter()
                .map(|(m, c)| ((*m).to_string(), c.scpi.clone()))
                .collect();
            named.sort();
            named.dedup_by(|a, b| a.0 == b.0);
            return Err(LookupRefusal::Ambiguous {
                donors: named.iter().map(|(m, _)| m.clone()).collect(),
                spellings: named.into_iter().map(|(_, scpi)| scpi).collect(),
            });
        }

        Ok((first_model, first))
    }

    /// Every `(family, command)` pair the donor rule REFUSES, with the donors
    /// and each donor's own spelling.
    ///
    /// PLAN-811.01 measured 44 of these and PLAN-1045.01 made each one loud on
    /// the panel that trips it. Neither produced the LIST, so the repair had a
    /// number and no input; this is that list, derived rather than written
    /// down, so it cannot go stale against the tables it describes.
    ///
    /// KEYED BY FAMILY AND NOT BY MODEL, because that is the granularity of the
    /// decision: rule 2 narrows to the asking model's own family, so every
    /// model in a family that does not declare the command gets the same
    /// refusal for the same reason, and listing them one per model would report
    /// one defect many times. The `asking` model is a witness — a model that
    /// really is refused this command today — not the only one.
    ///
    /// The cure is the one the refusal message names: declare the command in
    /// the asking model's own table.
    pub fn unresolvable_pairs(&self) -> Vec<UnresolvablePair> {
        use std::collections::{BTreeMap, BTreeSet};

        // family -> its models, sorted, so the witness is the same on every run.
        let mut by_family: BTreeMap<String, Vec<&String>> = BTreeMap::new();
        for model in self.models.keys() {
            by_family
                .entry(self.families.get(model).cloned().unwrap_or_default())
                .or_default()
                .push(model);
        }
        for models in by_family.values_mut() {
            models.sort();
        }

        let mut names: BTreeSet<&str> = BTreeSet::new();
        for commands in self.models.values() {
            for name in commands.keys() {
                names.insert(name.as_str());
            }
        }

        let mut out: Vec<UnresolvablePair> = Vec::new();
        for (family, models) in &by_family {
            for name in &names {
                // Rule 2's narrowing, done here rather than through
                // `resolve_donor`: that function needs a model to ask on behalf
                // of, and most of these 44 have nobody asking. The comparison
                // below is rule 3 on the narrowed set -- `scpi` and `scpi_fast`,
                // first against the rest, donors sorted by model name -- and
                // `reachable` re-asks the real rule wherever there IS an asker,
                // so the two cannot claim different things about the same pair.
                let donors: Vec<(&str, &Command)> = models
                    .iter()
                    .filter_map(|m| self.models[*m].get(*name).map(|c| (m.as_str(), c)))
                    .collect();
                if donors.len() < 2 {
                    // THE FAMILY MUST OWN THE COMMAND TWICE OVER FOR THIS TO BE
                    // ONE OF THE 44. With no in-family donor at all, rule 2
                    // cannot narrow and every donor in the tree stays a
                    // candidate -- a spectrum analyser asking a scope for
                    // `waveform_1` is refused, and rightly, but the cure there
                    // is not "the donors disagree", it is that the command does
                    // not belong to that family. That population is an order of
                    // magnitude larger and is other ground; this is the 44
                    // PLAN-811.01 measured, where a family's OWN tables
                    // disagree with each other.
                    continue;
                }
                let (_, first) = donors[0];
                if !donors.iter().skip(1)
                    .any(|(_, c)| c.scpi != first.scpi || c.scpi_fast != first.scpi_fast)
                {
                    continue;
                }
                // Who, if anyone, actually trips it. `donor` runs only on a
                // MISS, so a command every model in the family declares is a
                // disagreement no press can reach -- still owed a repair,
                // because the next model added to the family inherits whichever
                // spelling sorts first, but not a defect on the bench today.
                let reachable = models
                    .iter()
                    .find(|m| !self.models[**m].contains_key(*name))
                    .filter(|m| matches!(self.resolve_donor(m, name), Err(LookupRefusal::Ambiguous { .. })))
                    .map(|m| (*m).clone());
                out.push(UnresolvablePair {
                    family: family.clone(),
                    command: (*name).to_string(),
                    reachable,
                    donors: donors.iter().map(|(m, _)| (*m).to_string()).collect(),
                    spellings: donors.iter().map(|(_, c)| c.scpi.clone()).collect(),
                });
            }
        }
        out
    }
}

/// WHICH PILE A REFUSAL IS IN, and the two piles are not the same job.
///
/// PLAN-1115.01 step 2: some of the 44 are one command spelled two ways for
/// genuinely different instruments, and each of those is owed a real
/// declaration in the asking model's own table. Some are a placeholder renamed
/// in one donor and nothing else -- the same SCPI, the same keywords, the same
/// arguments in the same places -- and one of the two tables can simply be
/// corrected once somebody with the manual says which.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    /// The spellings are identical once every `<placeholder>` is blanked. A
    /// rename in one table, not two instruments. Cheap to fix and impossible to
    /// fix by guessing: `<x_value>` and `<hz_value>` are both defensible names
    /// for a marker position and only the manual says which this model means.
    PlaceholderOnly,
    /// The keywords themselves differ -- `:MEASure:VPP?` against
    /// `:MEASure:ITEM? VPP,CHANnel1`. Two instruments that answer the same
    /// question differently, and the asking model owes its own declaration.
    DifferentCommands,
}

/// One refusal, as data. See [`KomandRepository::unresolvable_pairs`].
#[derive(Debug, Clone)]
pub struct UnresolvablePair {
    /// The device family that cannot resolve the command.
    pub family: String,
    pub command: String,
    /// The model that actually trips this today, when there is one: a model in
    /// `family` that does not declare the command and is therefore refused it.
    /// `None` means every model in the family declares it, so no press reaches
    /// the disagreement -- until the next model is added to the family and
    /// inherits whichever spelling sorts first.
    pub reachable: Option<String>,
    /// The models that DO declare it, in the order the rule considered them.
    pub donors: Vec<String>,
    /// Each donor's own SCPI, index for index with `donors`. Two spellings that
    /// differ only in a placeholder name are a rename in one table; two that
    /// differ in the command word are two instruments and owe two declarations.
    pub spellings: Vec<String>,
}

impl UnresolvablePair {
    /// Blank every `<placeholder>` and ask whether the spellings still differ.
    ///
    /// Deliberately blunt. It answers "is this only a name?" and nothing else;
    /// it does not know which name is right, and neither does anything else in
    /// this tree -- the manual does.
    pub fn kind(&self) -> RefusalKind {
        fn blanked(scpi: &str) -> String {
            let mut out = String::with_capacity(scpi.len());
            let mut inside = false;
            for c in scpi.chars() {
                match c {
                    '<' => { inside = true; out.push_str("<>"); }
                    '>' => inside = false,
                    _ if inside => {}
                    _ => out.push(c),
                }
            }
            out
        }
        let mut shapes = self.spellings.iter().map(|s| blanked(s));
        let first = shapes.next().unwrap_or_default();
        if shapes.all(|s| s == first) {
            RefusalKind::PlaceholderOnly
        } else {
            RefusalKind::DifferentCommands
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Distinct `RandomState`s per repository, and that is the whole point.
    ///
    /// `RandomState::new()` seeds from a thread-local pair and bumps it on every
    /// call, so two `HashMap`s built in one process iterate their identical keys
    /// in DIFFERENT orders. That is what lets a single `cargo test` process
    /// stand in for a hundred boots of the agent: build the same bench N times
    /// and the hash order is N fresh draws.
    const BOOTS: usize = 64;

    fn command(scpi: &str) -> Command {
        Command { scpi: scpi.to_string(), scpi_fast: None, verb: "set", returns: None }
    }

    /// This bench in miniature: three Generators and a DMM.
    ///
    /// `Set_Output` is spelled the same by both Generators that declare it, so
    /// it resolves. `Set_Frequency` is spelled two different ways by those same
    /// two, so it is refused. `Nab_Reading` is declared by one Generator and one
    /// DMM with different SCPI, so only the family rule can settle it.
    /// `SMB100A` declares nothing — it is the thin table every case asks from.
    fn bench() -> KomandRepository {
        let mut repository = KomandRepository {
            models: HashMap::new(),
            families: HashMap::new(),
            root: PathBuf::from("/nonexistent"),
        };
        for (model, family, commands) in [
            ("33220A", "Generator", vec![
                ("Set_Output", "OUTPut <on_off>"),
                ("Set_Frequency", "FREQuency <hz_value>"),
                ("Nab_Reading", "MEASure:VOLTage?"),
            ]),
            ("Porta_one", "Generator", vec![
                ("Set_Output", "OUTPut <on_off>"),
                ("Set_Frequency", ":GFREquency <hz_value>"),
            ]),
            ("SMB100A", "Generator", vec![]),
            ("34401A", "DMM", vec![
                ("Nab_Reading", "READ?"),
            ]),
        ] {
            repository.families.insert(model.to_string(), family.to_string());
            let bucket = repository.models.entry(model.to_string()).or_default();
            for (name, scpi) in commands {
                bucket.insert(name.to_string(), command(scpi));
            }
        }
        repository
    }

    /// What the fallback used to be, kept here and nowhere else.
    ///
    /// Three lines, and they are the defect verbatim: take the first model the
    /// `HashMap` happens to yield that carries the command. It is in the test
    /// file so the fix can be measured AGAINST something rather than asserted
    /// about — a determinism claim with no counterfactual behind it is the
    /// shape this repository is most often bitten by.
    fn first_in_hash_order<'a>(repository: &'a KomandRepository, command_name: &str) -> Option<&'a str> {
        repository.models
            .iter()
            .find(|(_, cmds)| cmds.contains_key(command_name))
            .map(|(m, _)| m.as_str())
    }

    #[test]
    fn the_donor_is_the_same_model_on_every_boot() {
        let mut sorted_answers = std::collections::BTreeSet::new();
        let mut hash_answers = std::collections::BTreeSet::new();
        for _ in 0..BOOTS {
            let repository = bench();
            hash_answers.insert(first_in_hash_order(&repository, "Set_Output").unwrap().to_string());
            sorted_answers.insert(
                repository.donor("SMB100A", "Set_Output").ok().map(|(m, _)| m.to_string()),
            );
        }
        // The counterfactual, reported rather than asserted: the old rule is
        // free to agree with itself by luck on a short run, and a flaky test
        // that proves a bug is worse than no test at all.
        eprintln!("   [BOOTS={}] hash order chose {:?}; the rule chose {:?}",
                  BOOTS, hash_answers, sorted_answers);
        assert_eq!(
            sorted_answers.len(), 1,
            "the donor changed across {} boots: {:?}", BOOTS, sorted_answers,
        );
        assert_eq!(sorted_answers.iter().next().unwrap().as_deref(), Some("33220A"));
    }

    /// THE 44, AS A LIST AND AS A CEILING.
    ///
    /// PLAN-811.01 counted them, PLAN-1045.01 made each one loud on the panel
    /// that trips it, and PLAN-1115.01 found that nothing had been repaired and
    /// nothing held the number. This is the ratchet: the count may fall, and a
    /// table edit that adds a disagreement pushes it up and turns this red.
    ///
    /// IT IS ALSO THE ENUMERATION. `cargo test --offline unresolvable -- --nocapture`
    /// prints every pair with its donors and each donor's spelling, which is the
    /// input the repair needs and which nothing in this tree produced before.
    /// Derived from the tables on every run rather than committed as a file, so
    /// it cannot describe a table that has since changed.
    ///
    /// A MISSING TREE IS A FAILURE, NOT A SKIP -- the same rule
    /// `no_model_may_lose_commands` states. A ratchet that quietly passes when
    /// it cannot find the thing it ratchets is worse than no ratchet.
    #[test]
    fn the_unresolvable_donor_pairs_can_only_fall() {
        /// Measured 2026-09-10 against the 16 models in `Instruments:VISA`
        /// (44). 2026-11-12 (ROAD-3780): the selector individuals had pushed it
        /// to 53; root-anchoring fourteen of the 54641D's headers so they read
        /// as the DS1104Z's brought it to 39.
        /// Lower it when a repair lands; raising it is a decision, in a plan.
        const CEILING: usize = 39;

        let root = crate::tools::komand_root().expect(
            "no Instruments tree found -- the pairs cannot be enumerated, and a ratchet \
             that cannot look is not a ratchet that passes",
        );
        let repository = KomandRepository::new(root.to_str().unwrap_or_default());
        let pairs = repository.unresolvable_pairs();

        for pair in &pairs {
            let who = pair.reachable.as_deref().unwrap_or("-- nobody asks");
            let kind = match pair.kind() {
                RefusalKind::PlaceholderOnly => "placeholder",
                RefusalKind::DifferentCommands => "two commands",
            };
            eprintln!("   {:<12} {:<34} {:<12} tripped by {:<12} donors:",
                      pair.family, pair.command, kind, who);
            for (model, scpi) in pair.donors.iter().zip(pair.spellings.iter()) {
                eprintln!("        {model:<12} {scpi:?}");
            }
        }
        let reachable = pairs.iter().filter(|p| p.reachable.is_some()).count();
        let placeholder = pairs.iter().filter(|p| p.kind() == RefusalKind::PlaceholderOnly).count();
        eprintln!("   {} unresolvable (family, command) pair(s), {reachable} reachable today; \
                   {placeholder} are a placeholder rename and {} are two different commands; \
                   ceiling {CEILING}", pairs.len(), pairs.len() - placeholder);

        // The one PLAN-811.01 and this file's own header both name. If it stops
        // being in the list the repair landed, and the ceiling comes down with it.
        assert!(
            pairs.iter().any(|p| p.command == "Set_Marker_X_position"),
            "the known instance is gone from the list but the ceiling was not lowered",
        );

        assert!(
            pairs.len() <= CEILING,
            "{} unresolvable donor pairs, up from {CEILING}. A command declared two ways in two \
             tables is refused on every press -- see the list above, and declare it in the \
             asking model's own table.",
            pairs.len(),
        );
    }

    #[test]
    fn a_generator_never_borrows_from_a_dmm() {
        for _ in 0..BOOTS {
            let repository = bench();
            let (model, command) = repository.donor("SMB100A", "Nab_Reading").expect("a Generator declares it");
            assert_eq!(model, "33220A", "a Generator's reading came from a DMM");
            assert_eq!(command.scpi, "MEASure:VOLTage?");
        }
    }

    #[test]
    fn donors_that_disagree_are_refused_rather_than_ordered() {
        for _ in 0..BOOTS {
            let repository = bench();
            let refused = repository.donor("SMB100A", "Set_Frequency").expect_err(
                "two spellings of one command were ranked instead of refused",
            );
            // AND THE REFUSAL CARRIES THE FINDING, on every boot. The donors
            // are hash-ordered before the rule sorts them, so a detail assembled
            // from an unsorted walk would name them in a different order each
            // time — which is exactly what `BOOTS` is here to catch.
            let LookupRefusal::Ambiguous { donors, spellings } = refused else {
                panic!("a disagreement was reported as nobody declaring it");
            };
            assert_eq!(donors, vec!["33220A".to_string(), "Porta_one".to_string()]);
            assert_eq!(spellings, vec!["FREQuency <hz_value>".to_string(),
                                       ":GFREquency <hz_value>".to_string()]);
        }
    }

    #[test]
    fn a_command_no_model_declares_is_still_none() {
        let repository = bench();
        assert_eq!(
            repository.donor("SMB100A", "Set_Nothing_At_All").unwrap_err(),
            LookupRefusal::Undeclared,
        );
    }
}
