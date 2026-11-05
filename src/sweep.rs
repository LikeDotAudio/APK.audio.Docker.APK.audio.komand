// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! THE SWEEP RECORDER — every connected spectrum analyzer, going hard.
//!
//! The owner (2026-11-05): "i would also like to see the spectrum analyzer
//! going hard" — "I want to see start stops and full spectrum sweeps to record".
//!
//! WHO. Any connected VISA instrument whose model's OWN command table holds
//! every command of the recipe in config.ini (`sweep_*_scpi`). No model list:
//! a table either can do it or is never sent a byte of it. Matched segment by
//! segment, SCPI's own way (a keyword is its long or its short form, a `<n>`
//! suffix in the table is any number), so `:INITiate:CONTinuous OFF` finds
//! `:INITiate:CONTinuous <state_bool>` and `:TRACe1:DATA?` finds the
//! `trace_data_1` stack. The resolution bandwidth and sweep time queries are
//! optional: asked when the table has them.
//!
//! WHAT, per device:
//!   appear    `sweep_full_span_scpi` once (when `sweep_full_span_on_start`),
//!             then `sweep_single_scpi` — single-sweep mode, so every trace
//!             is one complete sweep, never half of a free-running one
//!   loop      ONE write: trigger, wait for the sweep (`*OPC?`), the trace and
//!             the axis it was taken on — so the axis and the samples are one
//!             answer and nobody's span change can fall between them. The
//!             reply is one document (contracts `SpectrumSweep`) retained at
//!             `<device>/Reading/Sweep`, and one NDJSON line of the recording
//!             (`sweep_record.rs`). Then `sweep_pause_ms` and again.
//!   failure   a refused or silent sweep backs off (`sweep_retry_seconds`,
//!             doubling to a minute) — unreachable is dead, asked again later.
//!
//! THE HOUR. While the hour holds (`the_hour.rs` — boom, reconnecting,
//! self-test) nothing is sent and nothing recorded; a sweep answering into the
//! hold is dropped. On resume single mode is set again (VISA re-opened the
//! session) and the loop goes on. Not full span again: that is "once when it
//! appears", and a person may have narrowed it since.
//!
//! A pure state machine like `the_hour.rs`: `mqtt.rs` hands it the device
//! records, the replies and a short tick, and publishes the [`Action`]s.

use std::collections::BTreeMap;

/// config.ini's `sweep_*` keys.
#[derive(Clone, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub full_span_on_start: bool,
    pub full_span_scpi: String,
    pub single_scpi: String,
    pub trigger_scpi: String,
    pub trace_scpi: String,
    pub start_scpi: String,
    pub stop_scpi: String,
    pub center_scpi: String,
    pub span_scpi: String,
    pub rbw_scpi: String,
    pub sweep_time_scpi: String,
    /// The trace's Y unit when the table's field does not declare one.
    pub unit: String,
    pub pause_ms: i64,
    pub reply_timeout_ms: i64,
    pub retry_ms: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            full_span_on_start: true,
            full_span_scpi: ":SENSe:FREQuency:SPAN:FULL".into(),
            single_scpi: ":INITiate:CONTinuous OFF".into(),
            trigger_scpi: ":INITiate:IMMediate;*OPC?".into(),
            trace_scpi: ":TRACe1:DATA?".into(),
            start_scpi: ":FREQuency:STARt?".into(),
            stop_scpi: ":FREQuency:STOP?".into(),
            center_scpi: ":FREQuency:CENTer?".into(),
            span_scpi: ":FREQuency:SPAN?".into(),
            rbw_scpi: ":SENSe:BANDwidth:RESolution?".into(),
            sweep_time_scpi: ":SENSe:SWEep:TIME?".into(),
            unit: "dBm".into(),
            pause_ms: 0,
            reply_timeout_ms: 45_000,
            retry_ms: 5_000,
        }
    }
}

/// What one answer of the sweep's compound query is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// A query of the trigger (`*OPC?`): answered, ignored.
    Wait,
    Trace,
    Start,
    Stop,
    Center,
    Span,
    Rbw,
    SweepTime,
}

/// What a model's table lets the recorder do — `None` from [`recipe`] when it
/// cannot do all of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    /// Sent once, one at a time, before the loop (and single mode again after the hour).
    pub setup: Vec<String>,
    /// Sent again after a hold: setup less the full span.
    pub resume: Vec<String>,
    /// The one write per sweep.
    pub sweep: String,
    /// Each answer of `sweep`, in order.
    pub slots: Vec<Slot>,
    pub unit: String,
}

/// What `mqtt.rs` must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A non-retained write to a device's `/Write`.
    Send { topic: String, scpi: String },
    /// The sweep document, retained at `<device>/Reading/Sweep`, and a line of the recording.
    Sweep { topic: String, device: String, body: String },
    /// Something a person should read in the log.
    Say(String),
}

// ── matching a recipe against a table ──────────────────────────────────────

/// `(keyword letters, numeric suffix)`; a `<…>` suffix is `Some("<>")`.
fn split_keyword(k: &str) -> (String, String) {
    if let Some(at) = k.find('<') {
        return (k[..at].to_string(), "<>".to_string());
    }
    let cut = k.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    (k[..cut].to_string(), k[cut..].to_string())
}

/// The short form of a mixed-case long keyword: its upper-case letters.
fn short_form(long: &str) -> String {
    long.chars().filter(|c| !c.is_ascii_lowercase()).collect::<String>().to_ascii_uppercase()
}

fn keyword_matches(asked: &str, table: &str) -> bool {
    let (a, an) = split_keyword(asked);
    let (t, tn) = split_keyword(table);
    let a = a.to_ascii_uppercase();
    let letters = a == t.to_ascii_uppercase() || a == short_form(&t);
    let one = |n: &str| if n.is_empty() { "1".to_string() } else { n.to_string() };
    letters && (tn == "<>" || one(&an) == one(&tn))
}

/// `(header keywords, is a query, has an argument)` of one `;`-segment.
fn header(segment: &str) -> (Vec<String>, bool, bool) {
    let s = segment.trim();
    let (head, arg) = match s.split_once(char::is_whitespace) {
        Some((h, a)) => (h, !a.trim().is_empty()),
        None => (s, false),
    };
    let query = head.ends_with('?');
    let words = head.trim_start_matches(':').trim_end_matches('?').split(':').map(str::to_string).collect();
    (words, query, arg)
}

/// Does a table segment declare the segment asked for?
pub fn segment_matches(asked: &str, table: &str) -> bool {
    let (a, aq, aa) = header(asked);
    let (t, tq, ta) = header(table);
    aq == tq && aa == ta && a.len() == t.len() && a.iter().zip(&t).all(|(x, y)| keyword_matches(x, y))
}

/// Every `;`-segment of every template of `model`'s OWN table — never a donor's.
fn table_segments(repo: &crate::repository::KomandRepository, model: &str) -> Vec<(String, Option<String>)> {
    let Some(table) = repo.models.get(model) else { return Vec::new() };
    let mut out = Vec::new();
    for cmd in table.values() {
        for template in std::iter::once(cmd.scpi.as_str()).chain(cmd.scpi_fast.as_deref()) {
            let mut q = 0;
            for seg in template.split(';') {
                // The unit the table declares for this answer, when it is a query.
                let unit = if header(seg).1 {
                    let fields = cmd.returns.as_ref().map(|r| r.fields.as_slice()).unwrap_or(&[]);
                    let u = fields.get(q).and_then(|f| f.unit.clone())
                        .or_else(|| if fields.is_empty() { cmd.returns.as_ref().and_then(|r| r.unit.clone()) } else { None });
                    q += 1;
                    u
                } else {
                    None
                };
                out.push((seg.trim().to_string(), unit));
            }
        }
    }
    out
}

fn segments(scpi: &str) -> Vec<String> {
    scpi.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// What `model`'s own table lets the recorder do. `None` = this model is never
/// sent a sweep.
pub fn recipe(repo: &crate::repository::KomandRepository, model: &str, s: &Settings) -> Option<Recipe> {
    let table = table_segments(repo, model);
    if table.is_empty() {
        return None;
    }
    let has = |asked: &str| table.iter().any(|(t, _)| segment_matches(asked, t));
    let all = |scpi: &str| { let seg = segments(scpi); !seg.is_empty() && seg.iter().all(|x| has(x)) };

    let required = [&s.single_scpi, &s.trigger_scpi, &s.trace_scpi, &s.start_scpi, &s.stop_scpi, &s.center_scpi, &s.span_scpi];
    if required.iter().any(|r| !all(r)) {
        return None;
    }
    if [&s.trace_scpi, &s.start_scpi, &s.stop_scpi, &s.center_scpi, &s.span_scpi]
        .iter().any(|q| segments(q).len() != 1 || !header(&segments(q)[0]).1) {
        return None; // each axis/trace key must be ONE query
    }
    let mut setup = Vec::new();
    if s.full_span_on_start && !s.full_span_scpi.trim().is_empty() {
        if !all(&s.full_span_scpi) {
            return None;
        }
        setup.push(s.full_span_scpi.trim().to_string());
    }
    setup.push(s.single_scpi.trim().to_string());
    let resume = vec![s.single_scpi.trim().to_string()];

    let mut parts: Vec<String> = segments(&s.trigger_scpi);
    let mut slots: Vec<Slot> = parts.iter().filter(|p| header(p).1).map(|_| Slot::Wait).collect();
    for (scpi, slot) in [(&s.trace_scpi, Slot::Trace), (&s.start_scpi, Slot::Start), (&s.stop_scpi, Slot::Stop),
                         (&s.center_scpi, Slot::Center), (&s.span_scpi, Slot::Span)] {
        parts.push(scpi.trim().to_string());
        slots.push(slot);
    }
    for (scpi, slot) in [(&s.rbw_scpi, Slot::Rbw), (&s.sweep_time_scpi, Slot::SweepTime)] {
        let seg = segments(scpi);
        if seg.len() == 1 && header(&seg[0]).1 && has(&seg[0]) {
            parts.push(seg[0].clone());
            slots.push(slot);
        }
    }
    let unit = table.iter()
        .find(|(t, u)| u.is_some() && segment_matches(s.trace_scpi.trim(), t))
        .and_then(|(_, u)| u.clone())
        .unwrap_or_else(|| s.unit.clone());
    Some(Recipe { setup, resume, sweep: parts.join(";"), slots, unit })
}

// ── reading the answer ──────────────────────────────────────────────────────

/// One sweep's answer, read.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub trace: Vec<f64>,
    pub start_hz: f64,
    pub stop_hz: f64,
    pub center_hz: f64,
    pub span_hz: f64,
    pub rbw_hz: Option<f64>,
    pub sweep_time_s: Option<f64>,
}

fn number(s: &str) -> Option<f64> {
    s.trim().trim_matches('"').parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Read the compound answer: one `;`-separated answer per slot, the trace a
/// comma-separated ASCII list (`:TRACe:DATA?`, the N9340B's 461 points).
pub fn parse(raw: &str, slots: &[Slot]) -> Result<Parsed, String> {
    let answers: Vec<&str> = raw.trim().split(';').collect();
    if answers.len() != slots.len() {
        return Err(format!("{} answer(s) for {} question(s)", answers.len(), slots.len()));
    }
    let mut p = Parsed { trace: Vec::new(), start_hz: f64::NAN, stop_hz: f64::NAN, center_hz: f64::NAN,
                         span_hz: f64::NAN, rbw_hz: None, sweep_time_s: None };
    for (answer, slot) in answers.iter().zip(slots) {
        let need = |what: &str| number(answer).ok_or_else(|| format!("{what} answered {:?}", answer.trim()));
        match slot {
            Slot::Wait => {}
            Slot::Trace => {
                if answer.trim_start().starts_with('#') {
                    return Err("the trace came back as a binary block — set the trace format to ASCII".into());
                }
                p.trace = answer.split(',').map(|v| number(v).ok_or_else(|| format!("trace sample {:?}", v.trim())))
                    .collect::<Result<_, _>>()?;
            }
            Slot::Start => p.start_hz = need("start")?,
            Slot::Stop => p.stop_hz = need("stop")?,
            Slot::Center => p.center_hz = need("center")?,
            Slot::Span => p.span_hz = need("span")?,
            Slot::Rbw => p.rbw_hz = number(answer).filter(|v| *v > 0.0),
            Slot::SweepTime => p.sweep_time_s = number(answer).filter(|v| *v >= 0.0),
        }
    }
    if p.trace.len() < 2 {
        return Err(format!("{} trace point(s) is not a sweep", p.trace.len()));
    }
    if p.stop_hz < p.start_hz || p.start_hz < 0.0 {
        return Err(format!("start {} Hz / stop {} Hz is not an axis", p.start_hz, p.stop_hz));
    }
    Ok(p)
}

/// The contracts `SpectrumSweep` document. Built with serde_json because this
/// crate is pinned to the sdk-v2.0 tag, which predates the payload (the
/// vectors under contracts/vectors/payloads/SpectrumSweep hold the shape).
pub fn document(device: &str, model: &str, unit: &str, p: &Parsed, sweep: u64, at_ms: i64, sweep_ms: i64) -> String {
    let mut doc = serde_json::json!({
        "schemaVersion": 1,
        "device": device,
        "model": model,
        "startHz": p.start_hz,
        "stopHz": p.stop_hz,
        "centerHz": p.center_hz.max(0.0),
        "spanHz": p.span_hz.max(0.0),
        "points": p.trace.len(),
        "unit": unit,
        "trace": p.trace,
        "sweep": sweep,
        "ts": apkaudio_contracts::time::iso_from_unix_ms(at_ms),
        "sweepMs": sweep_ms.max(0),
    });
    if let Some(rbw) = p.rbw_hz {
        doc["rbwHz"] = rbw.into();
    }
    if let Some(t) = p.sweep_time_s {
        doc["sweepTimeS"] = t.into();
    }
    doc.to_string()
}

// ── the machine ─────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// Setup write `n` of the recipe's list is out (or due at `at`).
    Setup { list: Vec<String>, n: usize, sent_at: Option<i64> },
    /// Due to sweep at `at`.
    Idle { at: i64 },
    /// The sweep write is out since `sent_at`.
    Sweeping { sent_at: i64 },
    /// Held by the hour; set single mode again on resume.
    Held,
}

struct Unit {
    model: String,
    recipe: Recipe,
    step: Step,
    sweeps: u64,
    failures: u32,
}

/// Every analyzer the recorder is driving, by device base topic.
pub struct Sweeper {
    s: Settings,
    units: BTreeMap<String, Unit>,
    /// Models already judged, so a table is matched once.
    judged: BTreeMap<String, Option<Recipe>>,
}

impl Sweeper {
    pub fn new(s: Settings) -> Self {
        Sweeper { s, units: BTreeMap::new(), judged: BTreeMap::new() }
    }

    pub fn enabled(&self) -> bool {
        self.s.enabled
    }

    pub fn driving(&self) -> usize {
        self.units.len()
    }

    /// The model's recipe, matched once per model.
    pub fn judge(&mut self, repo: &crate::repository::KomandRepository, model: &str) -> Option<Recipe> {
        let s = &self.s;
        self.judged.entry(model.to_string()).or_insert_with(|| recipe(repo, model, s)).clone()
    }

    /// The device list changed: start every connected one that has a recipe,
    /// forget every one that went away. `recipes(model)` is `judge`.
    pub fn sync(&mut self, connected: &[(String, String, Option<Recipe>)], now_ms: i64) -> Vec<Action> {
        let mut out = Vec::new();
        if !self.s.enabled {
            return out;
        }
        let gone: Vec<String> = self.units.keys().filter(|b| !connected.iter().any(|(c, _, r)| c == *b && r.is_some())).cloned().collect();
        for base in gone {
            self.units.remove(&base);
            out.push(Action::Say(format!("{base} left — its sweeps stop")));
        }
        for (base, model, recipe) in connected {
            let Some(recipe) = recipe else { continue };
            if self.units.contains_key(base) {
                continue;
            }
            out.push(Action::Say(format!("{base} ({model}) can sweep — {} then `{}`",
                                         recipe.setup.join(", "), recipe.sweep)));
            self.units.insert(base.clone(), Unit {
                model: model.clone(),
                step: Step::Setup { list: recipe.setup.clone(), n: 0, sent_at: None },
                recipe: recipe.clone(),
                sweeps: 0,
                failures: 0,
            });
        }
        let _ = now_ms;
        out
    }

    fn write(base: &str, scpi: &str) -> Action {
        Action::Send { topic: format!("{base}/{}", apkaudio_contracts::topics::DEVICE_WRITE_LEAF), scpi: scpi.to_string() }
    }

    /// Advance every unit. `held`: the hour holds recording.
    pub fn tick(&mut self, now_ms: i64, held: bool) -> Vec<Action> {
        let mut out = Vec::new();
        if !self.s.enabled {
            return out;
        }
        let timeout = self.s.reply_timeout_ms;
        for (base, u) in self.units.iter_mut() {
            if held {
                if u.step != Step::Held {
                    u.step = Step::Held;
                    out.push(Action::Say(format!("{base}: the hour holds — sweeping paused")));
                }
                continue;
            }
            match &mut u.step {
                Step::Held => {
                    out.push(Action::Say(format!("{base}: the hour is over — sweeping again")));
                    u.step = Step::Setup { list: u.recipe.resume.clone(), n: 0, sent_at: None };
                    if let Step::Setup { list, sent_at, .. } = &mut u.step {
                        out.push(Self::write(base, &list[0]));
                        *sent_at = Some(now_ms);
                    }
                }
                Step::Setup { list, n, sent_at } => match sent_at {
                    None => {
                        out.push(Self::write(base, &list[*n]));
                        *sent_at = Some(now_ms);
                    }
                    Some(at) if now_ms - *at >= timeout => {
                        // A setup write nobody answered: go on — the sweep says
                        // whether the instrument is there.
                        out.push(Action::Say(format!("{base}: no answer to {} — sweeping anyway", list[*n])));
                        u.step = Step::Idle { at: now_ms };
                    }
                    _ => {}
                },
                Step::Idle { at } if now_ms >= *at => {
                    out.push(Self::write(base, &u.recipe.sweep));
                    u.step = Step::Sweeping { sent_at: now_ms };
                }
                Step::Idle { .. } => {}
                Step::Sweeping { sent_at } if now_ms - *sent_at >= timeout => {
                    u.failures += 1;
                    let wait = backoff(self.s.retry_ms, u.failures);
                    out.push(Action::Say(format!("{base}: sweep not answered in {} s — again in {} s",
                                                 timeout / 1000, wait / 1000)));
                    u.step = Step::Idle { at: now_ms + wait };
                }
                Step::Sweeping { .. } => {}
            }
        }
        out
    }

    /// A `/Reply` from `base` to `command`. `raw` is the answer; `error` is
    /// VISA's reason when there is none. True when the reply was the
    /// recorder's (so nothing else should read it).
    pub fn on_reply(&mut self, base: &str, command: &str, raw: Option<&str>, error: Option<&str>,
                    now_ms: i64, held: bool) -> (bool, Vec<Action>) {
        let mut out = Vec::new();
        let pause = self.s.pause_ms;
        let retry = self.s.retry_ms;
        let Some(u) = self.units.get_mut(base) else { return (false, out) };
        let command = command.trim();
        let error = error.filter(|e| !e.is_empty());
        match &mut u.step {
            Step::Setup { list, n, sent_at: Some(_) } if list[*n] == command => {
                if let Some(why) = error {
                    out.push(Action::Say(format!("{base}: {command} refused: {why}")));
                }
                *n += 1;
                if *n < list.len() {
                    out.push(Self::write(base, &list[*n]));
                    u.step = Step::Setup { list: list.clone(), n: *n, sent_at: Some(now_ms) };
                } else {
                    u.step = Step::Idle { at: now_ms };
                }
                (true, out)
            }
            Step::Sweeping { sent_at } if u.recipe.sweep == command => {
                let took = now_ms - *sent_at;
                let parsed = match (error, raw) {
                    (Some(why), _) => Err(why.to_string()),
                    (None, Some(raw)) => parse(raw, &u.recipe.slots),
                    (None, None) => Err("the reply carried no answer".to_string()),
                };
                match parsed {
                    Ok(p) if !held => {
                        u.sweeps += 1;
                        u.failures = 0;
                        let leaf = "Sweep";
                        out.push(Action::Sweep {
                            topic: format!("{base}/Reading/{leaf}"),
                            device: base.to_string(),
                            body: document(base, &u.model, &u.recipe.unit, &p, u.sweeps, now_ms, took),
                        });
                        u.step = Step::Idle { at: now_ms + pause };
                    }
                    Ok(_) => u.step = Step::Held, // answered into the hold: not recorded
                    Err(why) => {
                        u.failures += 1;
                        let wait = backoff(retry, u.failures);
                        out.push(Action::Say(format!("{base}: sweep {}: {why} — again in {} s",
                                                     u.sweeps + 1, wait / 1000)));
                        u.step = Step::Idle { at: now_ms + wait };
                    }
                }
                (true, out)
            }
            // A late answer to a write this unit has moved past is still ours.
            _ => (u.recipe.sweep == command || u.recipe.setup.iter().any(|s| s == command), out),
        }
    }
}

/// `retry`, doubling per failure, to a minute.
fn backoff(retry_ms: i64, failures: u32) -> i64 {
    (retry_ms.max(100) << failures.saturating_sub(1).min(10)).min(60_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "APK.audio/System/Protocols/visa/Device/Spectrum/N9340B/DevCN03480580";

    fn repo() -> crate::repository::KomandRepository {
        let root = crate::tools::komand_root().expect("the INSTRUMENTS tree beside this crate");
        crate::repository::KomandRepository::new(&root.to_string_lossy())
    }

    /// An N9340B answer in the Programmer's Guide shape (N9340-90010,
    /// :TRACe[1]|2|3|4:DATA? — 461 comma-separated ASCII amplitudes in the
    /// current Y unit), stacked with the frequency answers the way a compound
    /// query returns them: `;` between answers, NR3 numbers.
    fn n9340b_answer(points: usize) -> String {
        let trace: Vec<String> = (0..points).map(|i| format!("{:.3E}", -88.0 + ((i * 37) % 11) as f64 * 0.41)).collect();
        format!("1;{};+1.000000000E+05;+3.000000000E+09;+1.500050000E+09;+2.999900000E+09;+1.000000E+06;+2.820000E-01\n",
                trace.join(","))
    }

    #[test]
    fn segments_match_scpi_s_own_way() {
        assert!(segment_matches(":INITiate:CONTinuous OFF", ":INITiate:CONTinuous <state_bool>"));
        assert!(segment_matches(":INIT:CONT OFF", ":INITiate:CONTinuous <state_bool>"));
        assert!(segment_matches(":TRACe1:DATA?", ":TRACe1:DATA?"));
        assert!(segment_matches(":TRAC1:DATA?", ":TRACe<trace_number>:DATA?"));
        assert!(segment_matches(":TRACe:DATA?", ":TRACe1:DATA?"), "an absent suffix is 1");
        assert!(!segment_matches(":TRACe2:DATA?", ":TRACe1:DATA?"));
        assert!(!segment_matches(":INITiate:CONTinuous?", ":INITiate:CONTinuous <state_bool>"), "a query is not a set");
        assert!(!segment_matches(":INITiate:CONTinuous", ":INITiate:CONTinuous <state_bool>"), "a set needs its argument");
        assert!(segment_matches("*OPC?", "*OPC?"));
        assert!(!segment_matches(":FREQ:STAR?", ":SENSe:FREQuency:STARt?"), "no implied root here");
    }

    #[test]
    fn the_n9340b_table_can_sweep_and_says_dbm() {
        let r = recipe(&repo(), "N9340B", &Settings::default()).expect("the N9340B's own table has the recipe");
        assert_eq!(r.setup, vec![":SENSe:FREQuency:SPAN:FULL", ":INITiate:CONTinuous OFF"]);
        assert_eq!(r.resume, vec![":INITiate:CONTinuous OFF"]);
        assert_eq!(r.sweep, ":INITiate:IMMediate;*OPC?;:TRACe1:DATA?;:FREQuency:STARt?;:FREQuency:STOP?;\
                             :FREQuency:CENTer?;:FREQuency:SPAN?;:SENSe:BANDwidth:RESolution?;:SENSe:SWEep:TIME?");
        assert_eq!(r.slots, vec![Slot::Wait, Slot::Trace, Slot::Start, Slot::Stop, Slot::Center, Slot::Span,
                                 Slot::Rbw, Slot::SweepTime]);
        assert_eq!(r.unit, "dBm", "the trace_data_1 field's own unit");
    }

    #[test]
    fn a_table_without_the_recipe_is_never_swept() {
        let repo = repo();
        assert_eq!(recipe(&repo, "34401A", &Settings::default()), None, "a meter");
        assert_eq!(recipe(&repo, "no-such-model", &Settings::default()), None);
        let none = Settings { full_span_scpi: ":SENSe:FREQuency:SPAN:WHOLE".into(), ..Settings::default() };
        assert_eq!(recipe(&repo, "N9340B", &none), None, "full span on start needs its command in the table");
        let off = Settings { full_span_on_start: false, ..none };
        assert_eq!(recipe(&repo, "N9340B", &off).unwrap().setup, vec![":INITiate:CONTinuous OFF"]);
    }

    #[test]
    fn a_real_shaped_trace_parses_into_the_contract_document() {
        let r = recipe(&repo(), "N9340B", &Settings::default()).unwrap();
        let p = parse(&n9340b_answer(461), &r.slots).unwrap();
        assert_eq!(p.trace.len(), 461);
        assert_eq!((p.start_hz, p.stop_hz), (1.0e5, 3.0e9));
        assert_eq!(p.rbw_hz, Some(1.0e6));
        let doc: serde_json::Value = serde_json::from_str(&document(BASE, "N9340B", &r.unit, &p, 1, 1_793_887_923_412, 412)).unwrap();
        for k in ["schemaVersion", "device", "startHz", "stopHz", "centerHz", "spanHz", "points", "unit", "trace",
                  "sweep", "ts", "sweepMs"] {
            assert!(doc.get(k).is_some(), "the contract's required {k}");
        }
        assert_eq!(doc["points"], 461);
        assert_eq!(doc["unit"], "dBm");
        assert_eq!(doc["trace"].as_array().unwrap().len(), 461);
        assert!(doc["ts"].as_str().unwrap().ends_with('Z'));
        // The same document passes the contract's own vector shape: every key
        // it carries is one the schema declares.
        let vector: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../contracts/vectors/payloads/SpectrumSweep/valid/n9340b-full-span.json")).unwrap();
        for k in doc.as_object().unwrap().keys() {
            assert!(vector.get(k).is_some(), "{k} is not in the contract's vector");
        }
    }

    #[test]
    fn a_short_or_binary_answer_is_refused_with_the_reason() {
        let r = recipe(&repo(), "N9340B", &Settings::default()).unwrap();
        assert!(parse("1;-80,-81;1e5", &r.slots).unwrap_err().contains("answer(s)"));
        assert!(parse("1;#3461xxxx;1e5;3e9;1.5e9;3e9;1e6;0.28", &r.slots).unwrap_err().contains("ASCII"));
        assert!(parse("1;-80,abc;1e5;3e9;1.5e9;3e9;1e6;0.28", &r.slots).unwrap_err().contains("sample"));
        assert!(parse("1;-80,-81;3e9;1e5;1.5e9;3e9;1e6;0.28", &r.slots).unwrap_err().contains("axis"));
    }

    fn driven() -> (Sweeper, Recipe) {
        let r = recipe(&repo(), "N9340B", &Settings::default()).unwrap();
        let mut s = Sweeper::new(Settings { pause_ms: 100, ..Settings::default() });
        s.sync(&[(BASE.into(), "N9340B".into(), Some(r.clone()))], 0);
        (s, r)
    }

    fn sends(a: &[Action]) -> Vec<String> {
        a.iter().filter_map(|a| match a { Action::Send { scpi, .. } => Some(scpi.clone()), _ => None }).collect()
    }

    #[test]
    fn full_span_then_single_then_sweep_after_sweep() {
        let (mut s, r) = driven();
        assert_eq!(sends(&s.tick(0, false)), vec![":SENSe:FREQuency:SPAN:FULL"]);
        assert!(sends(&s.tick(10, false)).is_empty(), "one write at a time");
        let (mine, a) = s.on_reply(BASE, ":SENSe:FREQuency:SPAN:FULL", None, None, 20, false);
        assert!(mine);
        assert_eq!(sends(&a), vec![":INITiate:CONTinuous OFF"]);
        let (_, a) = s.on_reply(BASE, ":INITiate:CONTinuous OFF", None, None, 30, false);
        assert!(a.is_empty());
        assert_eq!(sends(&s.tick(40, false)), vec![r.sweep.clone()]);
        let (mine, a) = s.on_reply(BASE, &r.sweep, Some(&n9340b_answer(461)), None, 452, false);
        assert!(mine);
        let Action::Sweep { topic, body, .. } = &a[0] else { panic!("{a:?}") };
        assert_eq!(topic, &format!("{BASE}/Reading/Sweep"));
        let doc: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!((doc["sweep"].as_u64(), doc["sweepMs"].as_i64()), (Some(1), Some(412)));
        assert!(sends(&s.tick(500, false)).is_empty(), "the pause");
        assert_eq!(sends(&s.tick(552, false)), vec![r.sweep.clone()], "and again");
        let (_, a) = s.on_reply(BASE, &r.sweep, Some(&n9340b_answer(461)), None, 900, false);
        let Action::Sweep { body, .. } = &a[0] else { panic!() };
        assert!(body.contains("\"sweep\":2"));
    }

    #[test]
    fn the_hour_stops_the_sweeps_and_resume_sets_single_mode_not_full_span() {
        let (mut s, r) = driven();
        s.tick(0, false);
        s.on_reply(BASE, ":SENSe:FREQuency:SPAN:FULL", None, None, 1, false);
        s.on_reply(BASE, ":INITiate:CONTinuous OFF", None, None, 2, false);
        assert_eq!(sends(&s.tick(3, false)), vec![r.sweep.clone()]);
        // BOOM: the sweep in flight answers into the hold and is NOT recorded.
        assert!(sends(&s.tick(4, true)).is_empty());
        let (mine, a) = s.on_reply(BASE, &r.sweep, Some(&n9340b_answer(461)), None, 5, true);
        assert!(mine && !a.iter().any(|a| matches!(a, Action::Sweep { .. })), "{a:?}");
        for t in (10..20_000).step_by(250) {
            assert!(sends(&s.tick(t, true)).is_empty(), "nothing is sent while the hour holds");
        }
        // Running again: single mode, then sweeps.
        assert_eq!(sends(&s.tick(20_000, false)), vec![":INITiate:CONTinuous OFF"]);
        s.on_reply(BASE, ":INITiate:CONTinuous OFF", None, None, 20_010, false);
        assert_eq!(sends(&s.tick(20_020, false)), vec![r.sweep.clone()]);
    }

    #[test]
    fn a_refused_or_silent_sweep_backs_off_and_a_departure_stops_it() {
        let (mut s, r) = driven();
        s.tick(0, false);
        s.on_reply(BASE, ":SENSe:FREQuency:SPAN:FULL", None, None, 1, false);
        s.on_reply(BASE, ":INITiate:CONTinuous OFF", None, None, 2, false);
        s.tick(3, false);
        let (_, a) = s.on_reply(BASE, &r.sweep, None, Some("no such USB instrument"), 10, false);
        assert!(matches!(&a[0], Action::Say(m) if m.contains("no such USB instrument")));
        assert!(sends(&s.tick(4_000, false)).is_empty(), "backing off");
        assert_eq!(sends(&s.tick(5_010, false)), vec![r.sweep.clone()]);
        // Silent: the timeout, doubled.
        assert!(sends(&s.tick(50_010, false)).is_empty());
        assert!(sends(&s.tick(55_000, false)).is_empty(), "10 s after the second failure");
        assert_eq!(sends(&s.tick(60_011, false)), vec![r.sweep.clone()]);
        // Unplugged.
        s.sync(&[], 61_000);
        assert_eq!(s.driving(), 0);
        assert!(s.tick(70_000, false).is_empty());
    }

    #[test]
    fn a_model_without_a_recipe_is_not_driven() {
        let mut s = Sweeper::new(Settings::default());
        s.sync(&[("APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3".into(), "34401A".into(), None)], 0);
        assert_eq!(s.driving(), 0);
        let (mine, _) = s.on_reply("APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3", "READ?", Some("1"), None, 1, false);
        assert!(!mine, "another agent's reply is not the recorder's");
    }
}
