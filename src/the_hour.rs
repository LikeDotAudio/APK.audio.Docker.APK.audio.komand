// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! THE HOUR — the owner's law (2026-11-04): "in the ten seconds before the
//! hour: there is a full complete shut down, reconnection and pause of all
//! recording", and "if a device has a TST? like a self test command it should
//! run it at the top of every hour".
//!
//! OWNS the schedule and the self-test verdicts; holds no MQTT client. It is a
//! pure state machine: `mqtt.rs` calls [`TheHour::tick`] on a short interval
//! with the OFFICIAL time (`time_of_day::Clock::official_unix_ms`, NRC's offset
//! from the retained `Time/Mark`), and hands it every `/Reply`; it answers with
//! [`Action`]s, which `mqtt.rs` publishes.
//!
//!   H − lead          `boom`          announce; KOMAND pauses its refresh and
//!                                     clock sends; PLUGIN.VISA holds every
//!                                     write and shuts its sessions down
//!   H − lead + boom   `reconnecting`  VISA re-opens and re-identifies (*IDN?)
//!   H                 `self_test`     `*TST?` once to every connected
//!                                     instrument whose model's table has the
//!                                     self-test command (`Get_Tst`)
//!   H + 45 s          (self_test)     every unit that was tested is RESET — its
//!                                     own table's `Reset_Device` (owner, 2026-11-12:
//!                                     "at 45 second all devices that were tested reset")
//!   H + 1 min         (self_test)     every tested unit is CLEARED and BEEPS — its
//!                                     own `*CLS` and `Do_System_Beeper` ("then clear
//!                                     and beep at 1 min after the hour")
//!   all answered and  `running`       a report per device at `<device>/SelfTest`,
//!   every step sent,                  recording resumes
//!   or H + timeout
//!
//! THE STEPS AFTER THE TEST (`hour_reset_*`, `hour_clear_*`) are table command
//! names, like the calibration queries: a model is sent those its OWN table has,
//! at the step's second after the hour, whether or not it answered (it was
//! tested). The hold lasts until the last step is sent, so no other asker talks
//! to a unit while it resets — the self-test has an EXPECTED TIME, said in the
//! hour document (`selfTestSteps`), not just a timeout.
//!
//! ONE RETAINED DOCUMENT, `APK.audio/Time/Hour` (contracts `timeHour`,
//! payload `TimeHour`), and every held phase carries `until`: a reader treats a
//! held phase past its `until` as running, so this agent dying mid-boom cannot
//! pause the bench for ever.
//!
//! `*TST?` IS IN `refresh_never` ON PURPOSE — it has side effects — and the
//! hourly run here is the one sanctioned exception. Nothing here touches the
//! refresh list; the send goes straight to the device's `/Write`.
//!
//! *TST? answers 0 for pass. Anything else is the instrument's own failure
//! code, and the report carries the problems-catalogue code `self_test_failed`
//! so a reader can show the way back. No answer is `device_unreachable`.

use apkaudio_contracts::self_test::{Check, Depth, Report};
use apkaudio_contracts::time::iso_from_unix_ms;
use std::collections::BTreeMap;

/// The topic. Spelled here because this crate is pinned to the sdk-v2.0 tag,
/// which predates the family; contracts `topics::time_hour()` builds the same
/// string (`the_topic_is_the_contracts_one` will assert it once the tag moves).
pub const HOUR_TOPIC: &str = "APK.audio/Time/Hour";

/// The leaf under a device's base where its hourly self-test report is retained.
pub const REPORT_LEAF: &str = "SelfTest";

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// The table names of the calibration queries (every INSTRUMENT table spells them so):
/// a scope's date and time of its last calibration (`:CALibrate:DATE?` -> `+2003,+8,+11`,
/// `:CALibrate:TIME?` -> `+16,+23,+40`), a meter's or generator's calibration COUNT
/// (`CAL:COUNt?` -> `+35`), which moves by one at every calibration and says no date.
pub const CAL_DATE: &str = "Get_Calibrate_Date";
pub const CAL_TIME: &str = "Get_Calibrate_Time";
pub const CAL_COUNT: &str = "Get_Calibration_Count";

/// config.ini's `hour_*` keys.
#[derive(Clone, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub lead_ms: i64,
    pub boom_ms: i64,
    pub self_test: bool,
    pub self_test_timeout_ms: i64,
    /// The command name in each model's table (`Get_Tst`).
    pub self_test_command: String,
    /// CALIBRATION, asked with the self-test and kept in its report (owner, 2026-11-07:
    /// "time since last calibration is kept with the log of the device"). Command names
    /// in each model's table; a model asks those its own table has.
    pub calibration_commands: Vec<String>,
    /// THE STEPS AFTER THE TEST: (ms after the hour, table command names), in order.
    /// Every tested unit is sent the ones its own table has when the step falls due.
    pub after_steps: Vec<(i64, Vec<String>)>,
}

/// The defaults of the steps after the test (owner, 2026-11-12).
pub const RESET_AT_MS: i64 = 45_000;
pub const CLEAR_AT_MS: i64 = 60_000;
pub fn reset_commands() -> Vec<String> {
    vec!["Reset_Device".to_string()]
}
pub fn clear_commands() -> Vec<String> {
    // every table's own spelling of *CLS, then its beeper
    ["Clear_Status", "Do_Cls", "Do_Clear_Status", "Do_System_Beeper"].iter().map(|c| c.to_string()).collect()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: true,
            lead_ms: 10_000,
            boom_ms: 3_000,
            self_test: true,
            self_test_timeout_ms: 60_000,
            self_test_command: "Get_Tst".to_string(),
            calibration_commands: vec![CAL_DATE.to_string(), CAL_TIME.to_string(), CAL_COUNT.to_string()],
            after_steps: vec![(RESET_AT_MS, reset_commands()), (CLEAR_AT_MS, clear_commands())],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Boom,
    Reconnecting,
    SelfTest,
    Running,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Phase::Boom => "boom",
            Phase::Reconnecting => "reconnecting",
            Phase::SelfTest => "self_test",
            Phase::Running => "running",
        }
    }
}

/// A connected instrument the self-test may be sent to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// `APK.audio/System/Protocols/visa/Device/<family>/<model>/<dev>`
    pub base: String,
    pub model: String,
    /// The SCPI of the model's self-test command (`*TST?`).
    pub scpi: String,
    /// (table name, SCPI) of each calibration query the model's table has.
    pub cal: Vec<(String, String)>,
    /// The SCPI of each step after the test, one list per `Settings::after_steps`
    /// entry — the commands of that step this model's own table has.
    pub after: Vec<Vec<String>>,
}

/// What `mqtt.rs` must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Retained publish of the hour document on [`HOUR_TOPIC`].
    Announce(String),
    /// A non-retained publish of `scpi` on `topic` (a device's `/Write`).
    Send { topic: String, scpi: String },
    /// A retained self-test report.
    Report { topic: String, body: String },
}

/// What one instrument's self-test came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Pass,
    /// The instrument's own failure code (or what it said, unparsed).
    Failed(String),
    /// No answer, or the link refused.
    Silent(String),
}

/// Read a `*TST?` answer. `0` (any SCPI spelling of zero) is a pass.
pub fn tst_verdict(raw: &str) -> Verdict {
    let t = raw.trim().trim_matches('"');
    if t.is_empty() {
        return Verdict::Silent("answered nothing".to_string());
    }
    match t.parse::<f64>() {
        Ok(n) if n == 0.0 => Verdict::Pass,
        _ => Verdict::Failed(t.to_string()),
    }
}

/// The next whole hour of WALL time strictly after `now` (official unix ms),
/// in unix ms. `utc_offset_minutes` makes it the local hour where a zone is not
/// a whole number of hours from UTC.
pub fn next_hour_ms(now_ms: i64, utc_offset_minutes: i64) -> i64 {
    let off = utc_offset_minutes * 60_000;
    ((now_ms + off).div_euclid(HOUR_MS) + 1) * HOUR_MS - off
}

/// When the next boom falls: `lead` before the next hour — which is NOW when
/// `now` is already inside the lead window.
pub fn next_boom_ms(now_ms: i64, utc_offset_minutes: i64, lead_ms: i64) -> i64 {
    next_hour_ms(now_ms, utc_offset_minutes) - lead_ms
}

/// The hour's document. `official`: the clock was disciplined to NRC.
pub fn document(
    phase: Phase,
    hour_ms: i64,
    since_ms: i64,
    until_ms: Option<i64>,
    official: bool,
    summary: Option<(usize, usize, usize)>,
    rehearsal: bool,
) -> String {
    let mut doc = serde_json::json!({
        "phase": phase.word(),
        "hour": iso_from_unix_ms(hour_ms),
        "since": iso_from_unix_ms(since_ms),
        "official": official,
        "source": "komand",
        "schemaVersion": 1,
    });
    if let Some(until) = until_ms {
        doc["until"] = iso_from_unix_ms(until).into();
    }
    if let Some((tested, passed, failed)) = summary {
        doc["selfTest"] = serde_json::json!({"tested": tested, "passed": passed, "failed": failed});
    }
    if rehearsal {
        doc["rehearsal"] = true.into();
    }
    doc.to_string()
}

/// One device's report in the self-test shape (`incoming/selftest_report`'s
/// table), plus where and when. A failed check carries `problem` — the field
/// contracts 2.1.0 adds (`Check::fail_as`); this crate's sdk-v2.0 `Check` has
/// no such field, so it is written onto the JSON row, the same key.
pub fn device_report(target: &Target, verdict: &Verdict, hour_ms: i64) -> String {
    device_report_with(target, verdict, hour_ms, None)
}

/// [`device_report`] with the unit's `calibration` block beside its verdict.
pub fn device_report_with(target: &Target, verdict: &Verdict, hour_ms: i64, calibration: Option<&serde_json::Value>) -> String {
    let dev = target.base.rsplit('/').next().unwrap_or(&target.base);
    let mut report = Report::new(dev, Depth::Device);
    let (check, problem) = match verdict {
        Verdict::Pass => (
            Check::pass("instrument_self_test", Depth::Device,
                        &format!("{} answered 0: the instrument passed its own self-test", target.scpi)),
            None,
        ),
        Verdict::Failed(code) => (
            Check::fail("instrument_self_test", Depth::Device,
                        &format!("{} answered {code}: the instrument's own failure code — its manual names the test",
                                 target.scpi)),
            Some("self_test_failed"),
        ),
        Verdict::Silent(why) => (
            Check::fail("instrument_self_test", Depth::Device,
                        &format!("{} was not answered: {why}", target.scpi)),
            Some("device_unreachable"),
        ),
    };
    report.record(check);
    let mut json = report.to_json();
    if let Some(code) = problem {
        json["checks"][0]["problem"] = code.into();
    }
    json["device"] = target.base.clone().into();
    json["model"] = target.model.clone().into();
    json["hour"] = iso_from_unix_ms(hour_ms).into();
    if let Verdict::Failed(code) = verdict {
        json["code"] = code.clone().into();
    }
    if let Some(cal) = calibration {
        json["calibration"] = cal.clone();
    }
    json.to_string()
}

/// The numbers in an SCPI list answer: `+2003,+8,+11` -> [2003, 8, 11].
fn numbers(raw: &str) -> Vec<i64> {
    raw.trim().trim_matches('"').split(',').filter_map(|p| p.trim().parse::<f64>().ok()).map(|n| n as i64).collect()
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// THE UNIT'S CALIBRATION, kept with its hourly report: what it says, when it was last
/// calibrated, and how long ago that is at this hour.
///
/// - A unit that says its DATE (a scope's `:CALibrate:DATE?` / `TIME?`, its own clock,
///   read as the bench's local time) is believed: `last_from: "unit"`.
/// - A unit that says only a COUNT is calibrated at the hour its count is first seen to
///   MOVE (`last_from: "count_changed"`); until then `last` is unknown and `count_since`
///   says from when the count has held. Carried hour to hour off the previous report
///   (`previous`, the retained `<device>/SelfTest` read back on start).
///
/// `answers` holds (table name -> raw answer); a name missing from it was not answered.
pub fn calibration(answers: &BTreeMap<String, String>, previous: Option<&serde_json::Value>, hour_ms: i64,
                   utc_offset_minutes: i64) -> Option<serde_json::Value> {
    if answers.is_empty() {
        return None;
    }
    let prev = previous.and_then(|p| p.get("calibration"));
    let mut out = serde_json::json!({"answers": answers});
    let mut last: Option<(i64, &str)> = None;

    if let Some(n) = answers.get(CAL_COUNT).and_then(|r| numbers(r).first().copied()) {
        out["count"] = n.into();
        let prev_count = prev.and_then(|p| p.get("count")).and_then(|c| c.as_i64());
        let prev_since = prev.and_then(|p| p.get("count_since")).and_then(|c| c.as_str()).map(str::to_string);
        if prev_count.is_some() && prev_count != Some(n) {
            out["count_since"] = iso_from_unix_ms(hour_ms).into();
            out["count_was"] = prev_count.into();
            last = Some((hour_ms, "count_changed"));
        } else {
            out["count_since"] = prev_since.unwrap_or_else(|| iso_from_unix_ms(hour_ms)).into();
            if prev.and_then(|p| p.get("last_from")).and_then(|f| f.as_str()) == Some("count_changed") {
                if let Some(ms) = prev.and_then(|p| p.get("last_ms")).and_then(|m| m.as_i64()) {
                    last = Some((ms, "count_changed"));
                }
            }
        }
    }
    if let Some(date) = answers.get(CAL_DATE).map(|r| numbers(r)) {
        if let [y, m, d, ..] = date[..] {
            if (1980..=2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
                let t = answers.get(CAL_TIME).map(|r| numbers(r)).unwrap_or_default();
                let (hh, mm, ss) = match t[..] { [h, mi, se, ..] => (h, mi, se), _ => (0, 0, 0) };
                let local_ms = days_from_civil(y, m, d) * DAY_MS + ((hh * 60 + mm) * 60 + ss) * 1000;
                out["date"] = format!("{y:04}-{m:02}-{d:02}").into();
                if !t.is_empty() {
                    out["time"] = format!("{hh:02}:{mm:02}:{ss:02}").into();
                }
                last = Some((local_ms - utc_offset_minutes * 60_000, "unit"));
            }
        }
    }
    match last {
        Some((ms, from)) => {
            out["last"] = iso_from_unix_ms(ms).into();
            out["last_ms"] = ms.into();
            out["last_from"] = from.into();
            let days = (hour_ms - ms) as f64 / DAY_MS as f64;
            out["since_days"] = ((days * 10.0).round() / 10.0).into();
        }
        None => {
            out["last"] = serde_json::Value::Null;
            out["why"] = if out.get("count").is_some() {
                "the unit says only a calibration count: its date is the hour that count is first seen to move".into()
            } else {
                "the unit did not say when it was calibrated".into()
            };
        }
    }
    Some(out)
}

/// The schedule, as a state machine.
pub struct TheHour {
    s: Settings,
    utc_offset_minutes: i64,
    phase: Phase,
    /// The hour this cycle is for (or, while running, the coming one).
    hour_ms: i64,
    rehearsal: bool,
    pending: BTreeMap<String, Target>,
    results: Vec<(Target, Verdict)>,
    /// Calibration queries still unanswered, per device base: SCPI -> table name.
    cal_pending: BTreeMap<String, BTreeMap<String, String>>,
    /// Calibration answers this cycle, per device base: table name -> raw.
    cal_answers: BTreeMap<String, BTreeMap<String, String>>,
    /// Each device's last report (read back from the retained `<device>/SelfTest`).
    previous: BTreeMap<String, serde_json::Value>,
    /// Every unit sent the self-test this cycle (answered or not): the steps go to these.
    tested: Vec<Target>,
    /// How many of `after_steps` have been sent this cycle, and when each was.
    steps_done: Vec<i64>,
}

impl TheHour {
    pub fn new(s: Settings, utc_offset_minutes: i64, now_ms: i64) -> Self {
        let hour_ms = next_hour_ms(now_ms, utc_offset_minutes);
        TheHour { s, utc_offset_minutes, phase: Phase::Running, hour_ms, rehearsal: false,
                  pending: BTreeMap::new(), results: Vec::new(), cal_pending: BTreeMap::new(),
                  cal_answers: BTreeMap::new(), previous: BTreeMap::new(),
                  tested: Vec::new(), steps_done: Vec::new() }
    }

    /// A device's retained `<device>/SelfTest` report, read back: where its calibration
    /// history continues from. A report this agent already holds a newer one of is kept.
    pub fn remember(&mut self, base: &str, report: &str) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(report) {
            let newer = |a: &serde_json::Value| a.get("hour").and_then(|h| h.as_str()).unwrap_or("").to_string();
            if self.previous.get(base).map(|p| newer(p) <= newer(&v)).unwrap_or(true) {
                self.previous.insert(base.to_string(), v);
            }
        }
    }

    fn waiting(&self) -> bool {
        !self.pending.is_empty() || self.cal_pending.values().any(|m| !m.is_empty())
    }

    /// Every step after the test sent (or there was nothing tested to send them to).
    fn steps_finished(&self) -> bool {
        self.tested.is_empty() || self.steps_done.len() >= self.s.after_steps.len()
    }

    /// When the hold ends if every unit answers: the last step's second, or the hour.
    fn expected_end(&self) -> i64 {
        self.hour_ms + self.s.after_steps.last().map(|(at, _)| *at).unwrap_or(0)
    }

    /// Send every step that has fallen due to every tested unit, in order.
    fn due_steps(&mut self, now_ms: i64) -> Vec<Action> {
        let mut out = Vec::new();
        if self.tested.is_empty() {
            return out;
        }
        while let Some((at, _)) = self.s.after_steps.get(self.steps_done.len()) {
            if now_ms < self.hour_ms + at {
                break;
            }
            let i = self.steps_done.len();
            for t in &self.tested {
                let write = format!("{}/{}", t.base, apkaudio_contracts::topics::DEVICE_WRITE_LEAF);
                for scpi in t.after.get(i).into_iter().flatten() {
                    out.push(Action::Send { topic: write.clone(), scpi: scpi.clone() });
                }
            }
            self.steps_done.push(now_ms);
        }
        out
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn enabled(&self) -> bool {
        self.s.enabled
    }

    /// Recording (refresh, clock sends) is paused in every phase but running.
    pub fn held(&self) -> bool {
        self.phase != Phase::Running
    }

    /// The first word on connect: running, and when the next hour is — which
    /// also clears a stale held document a previous run left retained.
    pub fn announce(&self, now_ms: i64, official: bool) -> Action {
        Action::Announce(document(self.phase, self.hour_ms, now_ms, self.until(), official, None, self.rehearsal))
    }

    /// REHEARSE ONE CYCLE NOW (the `outgoing/command` gesture `hour_rehearse`):
    /// an "hour" that falls `lead` + `after_ms` from now, so the boom comes in
    /// `after_ms`. The documents say `rehearsal: true`. Ignored mid-cycle.
    pub fn rehearse(&mut self, now_ms: i64, after_ms: i64) -> bool {
        if self.phase != Phase::Running {
            return false;
        }
        self.hour_ms = now_ms + self.s.lead_ms + after_ms;
        self.rehearsal = true;
        true
    }

    fn until(&self) -> Option<i64> {
        match self.phase {
            Phase::Boom => Some(self.hour_ms - self.s.lead_ms + self.s.boom_ms),
            Phase::Reconnecting => Some(self.hour_ms),
            Phase::SelfTest => Some(self.hour_ms + self.s.self_test_timeout_ms.max(self.expected_end() - self.hour_ms)),
            Phase::Running => None,
        }
    }

    fn enter(&mut self, phase: Phase, now_ms: i64, official: bool, summary: Option<(usize, usize, usize)>) -> Action {
        self.phase = phase;
        let mut doc = document(phase, self.hour_ms, now_ms, self.until(), official, summary, self.rehearsal);
        if phase == Phase::SelfTest && !self.s.after_steps.is_empty() {
            if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&doc) {
                v["expected"] = iso_from_unix_ms(self.expected_end()).into();
                v["selfTestSteps"] = self.s.after_steps.iter()
                    .map(|(at, names)| serde_json::json!({"at": iso_from_unix_ms(self.hour_ms + at), "commands": names}))
                    .collect::<Vec<_>>().into();
                doc = v.to_string();
            }
        }
        Action::Announce(doc)
    }

    /// Advance to whatever `now` says. `targets` is asked only at the top of
    /// the hour, so the device list is the one VISA re-identified.
    pub fn tick(&mut self, now_ms: i64, official: bool, targets: impl FnOnce() -> Vec<Target>) -> Vec<Action> {
        let mut out = Vec::new();
        if !self.s.enabled {
            return out;
        }
        let mut targets = Some(targets);
        // A phase may be skipped over by a late tick (a suspended host); each
        // step is taken in order so the bus still hears every phase.
        loop {
            match self.phase {
                Phase::Running => {
                    if now_ms < self.hour_ms - self.s.lead_ms {
                        return out;
                    }
                    if now_ms >= self.hour_ms {
                        // The whole window was missed (started late, or the
                        // host slept through it): no boom after the fact.
                        self.hour_ms = next_hour_ms(now_ms, self.utc_offset_minutes);
                        self.rehearsal = false;
                        return out;
                    }
                    out.push(self.enter(Phase::Boom, now_ms, official, None));
                }
                Phase::Boom => {
                    if now_ms < self.hour_ms - self.s.lead_ms + self.s.boom_ms {
                        return out;
                    }
                    out.push(self.enter(Phase::Reconnecting, now_ms, official, None));
                }
                Phase::Reconnecting => {
                    if now_ms < self.hour_ms {
                        return out;
                    }
                    out.push(self.enter(Phase::SelfTest, now_ms, official, None));
                    self.results.clear();
                    self.pending.clear();
                    self.cal_pending.clear();
                    self.cal_answers.clear();
                    self.tested.clear();
                    self.steps_done.clear();
                    if self.s.self_test {
                        for t in targets.take().map(|f| f()).unwrap_or_default() {
                            let write = format!("{}/{}", t.base, apkaudio_contracts::topics::DEVICE_WRITE_LEAF);
                            out.push(Action::Send { topic: write.clone(), scpi: t.scpi.clone() });
                            // After the self-test, on the same unit's queue: its calibration.
                            for (name, scpi) in &t.cal {
                                out.push(Action::Send { topic: write.clone(), scpi: scpi.clone() });
                                self.cal_pending.entry(t.base.clone()).or_default().insert(scpi.trim().to_string(), name.clone());
                            }
                            self.tested.push(t.clone());
                            self.pending.insert(t.base.clone(), t);
                        }
                    }
                    out.extend(self.due_steps(now_ms));
                    if !self.waiting() && self.steps_finished() {
                        out.extend(self.finish(now_ms, official));
                        return out;
                    }
                }
                Phase::SelfTest => {
                    out.extend(self.due_steps(now_ms));
                    if !self.steps_finished() {
                        return out;
                    }
                    if !self.waiting() {
                        out.extend(self.finish(now_ms, official));
                        return out;
                    }
                    if now_ms < self.hour_ms + self.s.self_test_timeout_ms {
                        return out;
                    }
                    let silent: Vec<Target> = std::mem::take(&mut self.pending).into_values().collect();
                    for t in silent {
                        self.results.push((t, Verdict::Silent(format!(
                            "no reply within {} s of the hour", self.s.self_test_timeout_ms / 1000))));
                    }
                    out.extend(self.finish(now_ms, official));
                    return out;
                }
            }
        }
    }

    /// A `/Reply` from a device. Only a reply to the self-test this cycle sent,
    /// from a device still waited on, counts. `raw` is the answer; `error` is
    /// VISA's reason when there is none.
    pub fn on_reply(&mut self, base: &str, scpi: &str, raw: Option<&str>, error: Option<&str>,
                    now_ms: i64, official: bool) -> Vec<Action> {
        if self.phase != Phase::SelfTest {
            return Vec::new();
        }
        // A calibration answer (or its refusal: nothing kept, the query is no longer waited on).
        if let Some(name) = self.cal_pending.get_mut(base).and_then(|m| m.remove(scpi.trim())) {
            if let (None | Some(""), Some(raw)) = (error, raw) {
                self.cal_answers.entry(base.to_string()).or_default().insert(name, raw.trim().to_string());
            }
            if !self.waiting() && self.steps_finished() {
                return self.finish(now_ms, official);
            }
            return Vec::new();
        }
        let Some(target) = self.pending.get(base) else { return Vec::new() };
        if target.scpi.trim() != scpi.trim() {
            return Vec::new();
        }
        let target = self.pending.remove(base).expect("just found");
        let verdict = match (error, raw) {
            (Some(why), _) if !why.is_empty() => Verdict::Silent(why.to_string()),
            (_, Some(raw)) => tst_verdict(raw),
            _ => Verdict::Silent("the reply carried no answer".to_string()),
        };
        self.results.push((target, verdict));
        if !self.waiting() && self.steps_finished() {
            return self.finish(now_ms, official);
        }
        Vec::new()
    }

    fn finish(&mut self, now_ms: i64, official: bool) -> Vec<Action> {
        let mut out = Vec::new();
        let (mut passed, mut failed) = (0, 0);
        for (t, v) in &self.results {
            if *v == Verdict::Pass { passed += 1 } else { failed += 1 }
            let cal = self.cal_answers.get(&t.base)
                .and_then(|a| calibration(a, self.previous.get(&t.base), self.hour_ms, self.utc_offset_minutes));
            let mut body = device_report_with(t, v, self.hour_ms, cal.as_ref());
            if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&body) {
                // what the unit was sent after its test, and when
                let after: Vec<serde_json::Value> = self.steps_done.iter().enumerate()
                    .filter_map(|(i, at)| t.after.get(i).filter(|s| !s.is_empty())
                        .map(|sent| serde_json::json!({"at": iso_from_unix_ms(*at), "sent": sent})))
                    .collect();
                if !after.is_empty() {
                    v["after"] = after.into();
                    body = v.to_string();
                }
                self.previous.insert(t.base.clone(), v); // the next hour continues from this one
            }
            out.push(Action::Report { topic: format!("{}/{REPORT_LEAF}", t.base), body });
        }
        self.cal_pending.clear();
        let tested = self.results.len();
        self.hour_ms = next_hour_ms(now_ms, self.utc_offset_minutes);
        let summary = Some((tested, passed, failed));
        out.push(self.enter(Phase::Running, now_ms, official, summary));
        self.rehearsal = false;
        out
    }

    /// The results of the last cycle.
    #[cfg(test)]
    pub fn results(&self) -> &[(Target, Verdict)] {
        &self.results
    }
}

/// The self-test command's SCPI for `model`, when ITS OWN table has one that
/// is a query. `None` means this model has no self-test and is never sent one.
///
/// The model's own table, never the repository's donor fallback (`try_get`
/// borrows a command a sibling declares): a self-test is not a command to
/// guess at — the 53131A has no `*TST?` in its table and is not sent one just
/// because every 3446x has.
pub fn self_test_scpi(repo: &crate::repository::KomandRepository, model: &str, command: &str) -> Option<String> {
    let cmd = repo.models.get(model)?.get(command)?;
    let scpi = cmd.template(false).trim().to_string();
    (scpi.ends_with('?') && !scpi.contains('<')).then_some(scpi)
}

/// A command of `model`'s OWN table, by name, when it takes no argument — the
/// steps after the test (`Reset_Device`, `Clear_Status`, `Do_System_Beeper`). The
/// same rule as the self-test: never a donor's, never one with a `<value>`.
pub fn own_command_scpi(repo: &crate::repository::KomandRepository, model: &str, command: &str) -> Option<String> {
    let cmd = repo.models.get(model)?.get(command)?;
    let scpi = cmd.template(false).trim().to_string();
    (!scpi.is_empty() && !scpi.contains('<')).then_some(scpi)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-11-04T15:59:50Z and friends, as unix ms.
    const H16: i64 = 1_793_808_000_000; // 2026-11-04T16:00:00.000Z

    fn s() -> Settings {
        Settings::default()
    }

    fn phase_of(a: &Action) -> Option<String> {
        match a {
            Action::Announce(doc) => {
                let v: serde_json::Value = serde_json::from_str(doc).unwrap();
                Some(v["phase"].as_str().unwrap().to_string())
            }
            _ => None,
        }
    }

    fn sent(a: &[Action]) -> Vec<&str> {
        a.iter().filter_map(|x| match x { Action::Send { scpi, .. } => Some(scpi.as_str()), _ => None }).collect()
    }

    fn report_of(a: &[Action]) -> serde_json::Value {
        let body = a.iter().find_map(|x| match x { Action::Report { body, .. } => Some(body.clone()), _ => None }).unwrap();
        serde_json::from_str(&body).unwrap()
    }

    fn target(dev: &str) -> Target {
        Target {
            base: format!("APK.audio/System/Protocols/visa/Device/DMM/34401A/{dev}"),
            model: "34401A".into(),
            scpi: "*TST?".into(),
            cal: Vec::new(),
            after: vec![vec!["*RST".into()], vec!["*CLS".into(), "SYSTem:BEEPer".into()]],
        }
    }

    #[test]
    fn h16_is_a_whole_hour() {
        assert_eq!(iso_from_unix_ms(H16), "2026-11-04T16:00:00.000Z");
    }

    #[test]
    fn the_next_boom_is_ten_seconds_before_the_coming_hour() {
        let lead = 10_000;
        assert_eq!(next_boom_ms(H16 - 30 * 60_000, 0, lead), H16 - lead);
        // Inside the window the boom is now (already due), not an hour away.
        assert_eq!(next_boom_ms(H16 - 5_000, 0, lead), H16 - lead);
        // ON the hour, the next one is an hour on.
        assert_eq!(next_hour_ms(H16, 0), H16 + HOUR_MS);
        // A half-hour zone booms at its own top of the hour.
        assert_eq!(next_hour_ms(H16 + 1, 330), H16 + 30 * 60_000);
    }

    #[test]
    fn the_phases_come_in_order_and_each_is_announced() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        assert!(h.tick(H16 - 11_000, true, Vec::new).is_empty(), "nothing before :59:50");
        let a = h.tick(H16 - 10_000, true, Vec::new);
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["boom"]);
        assert!(h.held());
        let a = h.tick(H16 - 7_000, true, Vec::new);
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["reconnecting"]);
        let a = h.tick(H16, true, || vec![target("Dev1"), target("Dev2")]);
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["self_test"]);
        let sends: Vec<_> = a.iter().filter(|x| matches!(x, Action::Send { .. })).collect();
        assert_eq!(sends.len(), 2);
        assert_eq!(sends[0], &Action::Send {
            topic: "APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev1/Write".into(),
            scpi: "*TST?".into(),
        });
        assert!(h.on_reply(&target("Dev1").base, "*TST?", Some("+0"), None, H16 + 2_000, true).is_empty());
        assert!(h.on_reply(&target("Dev2").base, "*TST?", Some("12"), None, H16 + 3_000, true).is_empty(),
                "every unit answered, but the steps after the test are still to come");
        assert!(h.held());
        assert!(h.tick(H16 + 44_999, true, Vec::new).is_empty());
        let a = h.tick(H16 + 45_000, true, Vec::new);
        assert_eq!(sent(&a), ["*RST", "*RST"], "at 45 s every tested unit resets");
        assert!(h.held());
        let a = h.tick(H16 + 60_000, true, Vec::new);
        assert_eq!(sent(&a), ["*CLS", "SYSTem:BEEPer", "*CLS", "SYSTem:BEEPer"], "at 1 min: clear and beep");
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["running"]);
        assert_eq!(a.iter().filter(|x| matches!(x, Action::Report { .. })).count(), 2);
        assert!(!h.held());
        let Action::Announce(doc) = a.last().unwrap() else { panic!() };
        let v: serde_json::Value = serde_json::from_str(doc).unwrap();
        assert_eq!(v["selfTest"], serde_json::json!({"tested": 2, "passed": 1, "failed": 1}));
        assert_eq!(v["hour"], "2026-11-04T17:00:00.000Z", "running names the NEXT hour");
        assert!(v.get("until").is_none());
    }

    #[test]
    fn every_held_phase_says_when_it_ends() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        let mut docs = Vec::new();
        for (t, targets) in [(H16 - 10_000, false), (H16 - 7_000, false), (H16, true)] {
            for a in h.tick(t, true, || if targets { vec![target("Dev1")] } else { vec![] }) {
                if let Action::Announce(d) = a { docs.push(d) }
            }
        }
        let until: Vec<String> = docs.iter()
            .map(|d| serde_json::from_str::<serde_json::Value>(d).unwrap()["until"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(until, ["2026-11-04T15:59:53.000Z", "2026-11-04T16:00:00.000Z", "2026-11-04T16:01:00.000Z"]);
    }

    #[test]
    fn zero_is_a_pass_and_anything_else_is_the_instruments_code() {
        for pass in ["0", "+0", " 0\n", "+0.00000000E+00", "\"0\""] {
            assert_eq!(tst_verdict(pass), Verdict::Pass, "{pass:?}");
        }
        assert_eq!(tst_verdict("1"), Verdict::Failed("1".into()));
        assert_eq!(tst_verdict("+512"), Verdict::Failed("+512".into()));
        assert_eq!(tst_verdict("FAIL"), Verdict::Failed("FAIL".into()));
        assert!(matches!(tst_verdict(""), Verdict::Silent(_)));
    }

    #[test]
    fn a_failure_report_carries_the_problems_code() {
        let r: serde_json::Value = serde_json::from_str(&device_report(&target("Dev1"), &Verdict::Failed("12".into()), H16)).unwrap();
        assert_eq!(r["verdict"], "fail");
        assert_eq!(r["depth"], "device");
        assert_eq!(r["checks"][0]["problem"], "self_test_failed");
        assert_eq!(r["code"], "12");
        let r: serde_json::Value = serde_json::from_str(&device_report(&target("Dev1"), &Verdict::Pass, H16)).unwrap();
        assert_eq!(r["verdict"], "pass");
        assert!(r["checks"][0].get("problem").is_none());
        let r: serde_json::Value = serde_json::from_str(&device_report(&target("Dev1"), &Verdict::Silent("bounced".into()), H16)).unwrap();
        assert_eq!(r["checks"][0]["problem"], "device_unreachable");
    }

    #[test]
    fn a_device_that_never_answers_is_reported_at_the_timeout() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        h.tick(H16 - 10_000, true, Vec::new);
        h.tick(H16 - 7_000, true, Vec::new);
        h.tick(H16, true, || vec![target("Dev1")]);
        assert!(h.tick(H16 + 59_000, true, Vec::new).iter().all(|x| phase_of(x).is_none()));
        let a = h.tick(H16 + 60_000, true, Vec::new);
        assert_eq!(sent(&a), ["*CLS", "SYSTem:BEEPer"], "a silent unit is cleared too: it was tested");
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["running"]);
        assert!(matches!(h.results()[0].1, Verdict::Silent(_)));
    }

    #[test]
    fn only_the_self_test_reply_from_a_waited_on_device_counts() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        h.tick(H16 - 10_000, true, Vec::new);
        h.tick(H16 - 7_000, true, Vec::new);
        h.tick(H16, true, || vec![target("Dev1")]);
        assert!(h.on_reply(&target("Dev1").base, "FUNC?", Some("0"), None, H16 + 1, true).is_empty());
        assert!(h.on_reply(&target("Dev9").base, "*TST?", Some("0"), None, H16 + 1, true).is_empty());
        assert_eq!(h.phase(), Phase::SelfTest);
        assert!(h.on_reply(&target("Dev1").base, "*TST?", None, Some("timed out"), H16 + 2, true).is_empty());
        let a = h.tick(H16 + 60_000, true, Vec::new);
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["running"]);
    }

    #[test]
    fn no_targets_goes_straight_back_to_running() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        let a = h.tick(H16 + 1, true, Vec::new);
        // A late tick still walks boom → reconnecting → self_test → running.
        // (H16 + 1 is past the window only for a cycle that had not begun.)
        assert!(a.is_empty(), "a window missed entirely is skipped, not booming after the fact");
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        h.tick(H16 - 10_000, true, Vec::new);
        let a = h.tick(H16 + 1, true, Vec::new);
        assert_eq!(a.iter().filter_map(phase_of).collect::<Vec<_>>(), ["reconnecting", "self_test", "running"]);
    }

    #[test]
    fn self_test_off_still_booms_and_reconnects() {
        let mut h = TheHour::new(Settings { self_test: false, ..s() }, 0, H16 - 60_000);
        h.tick(H16 - 10_000, true, Vec::new);
        h.tick(H16 - 7_000, true, Vec::new);
        let a = h.tick(H16, true, || vec![target("Dev1")]);
        assert!(!a.iter().any(|x| matches!(x, Action::Send { .. })));
        assert_eq!(h.phase(), Phase::Running);
    }

    #[test]
    fn disabled_never_booms() {
        let mut h = TheHour::new(Settings { enabled: false, ..s() }, 0, H16 - 60_000);
        assert!(h.tick(H16 - 10_000, true, Vec::new).is_empty());
        assert!(!h.held());
    }

    #[test]
    fn a_rehearsal_booms_after_the_delay_and_says_so() {
        let now = H16 - 30 * 60_000;
        let mut h = TheHour::new(s(), 0, now);
        assert!(h.rehearse(now, 2_000));
        assert!(h.tick(now + 1_000, true, Vec::new).is_empty());
        let a = h.tick(now + 2_000, true, Vec::new);
        let Action::Announce(doc) = &a[0] else { panic!() };
        let v: serde_json::Value = serde_json::from_str(doc).unwrap();
        assert_eq!(v["phase"], "boom");
        assert_eq!(v["rehearsal"], true);
        assert!(!h.rehearse(now + 2_000, 0), "not mid-cycle");
    }

    #[test]
    fn the_steps_after_the_test_are_each_models_own_commands() {
        let root = crate::tools::komand_root().expect("the INSTRUMENTS tree beside this crate");
        let repo = crate::repository::KomandRepository::new(&root.to_string_lossy());
        assert_eq!(own_command_scpi(&repo, "54641D", "Reset_Device").as_deref(), Some("*RST"));
        assert_eq!(own_command_scpi(&repo, "54641D", "Do_Clear_Status").as_deref(), Some("*CLS"));
        assert_eq!(own_command_scpi(&repo, "34401A", "Do_System_Beeper").as_deref(), Some("SYSTem:BEEPer"));
        assert_eq!(own_command_scpi(&repo, "54641D", "Do_System_Beeper"), None, "a scope with no beeper is sent none");
    }

    #[test]
    fn only_models_whose_table_has_the_self_test_get_one() {
        let root = crate::tools::komand_root().expect("the INSTRUMENTS tree beside this crate");
        let repo = crate::repository::KomandRepository::new(&root.to_string_lossy());
        assert_eq!(self_test_scpi(&repo, "34401A", "Get_Tst").as_deref(), Some("*TST?"));
        assert_eq!(self_test_scpi(&repo, "53131A", "Get_Tst"), None, "a counter with no *TST? in its table");
        assert_eq!(self_test_scpi(&repo, "no-such-model", "Get_Tst"), None);
        assert_eq!(self_test_scpi(&repo, "34401A", "No_Such_Command"), None);
    }

    fn answers(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_scope_says_its_own_calibration_date_and_the_days_since_are_counted() {
        // the 54641D's real answers, 2026-11-07
        let c = calibration(&answers(&[(CAL_DATE, "+2003,+8,+11"), (CAL_TIME, "+16,+23,+40")]), None, H16, 0).unwrap();
        assert_eq!(c["date"], "2003-08-11");
        assert_eq!(c["time"], "16:23:40");
        assert_eq!(c["last"], "2003-08-11T16:23:40.000Z");
        assert_eq!(c["last_from"], "unit");
        let days = c["since_days"].as_f64().unwrap();
        assert_eq!(days, 8486.0, "8485.98 days, to a tenth");
        // read as the bench's local time: five hours west, five hours later in UTC
        let west = calibration(&answers(&[(CAL_DATE, "+2003,+8,+11"), (CAL_TIME, "+16,+23,+40")]), None, H16, -300).unwrap();
        assert_eq!(west["last"], "2003-08-11T21:23:40.000Z");
    }

    #[test]
    fn a_meters_count_dates_its_calibration_the_hour_it_moves_and_carries_it() {
        let first = calibration(&answers(&[(CAL_COUNT, "+35")]), None, H16, 0).unwrap();
        assert_eq!(first["count"], 35);
        assert!(first["last"].is_null(), "a count alone says no date");
        assert_eq!(first["count_since"], "2026-11-04T16:00:00.000Z");
        let wrap = |c: &serde_json::Value| serde_json::json!({"calibration": c});
        let held = calibration(&answers(&[(CAL_COUNT, "+35")]), Some(&wrap(&first)), H16 + HOUR_MS, 0).unwrap();
        assert_eq!(held["count_since"], "2026-11-04T16:00:00.000Z", "the count has held since it was first seen");
        let moved = calibration(&answers(&[(CAL_COUNT, "+36")]), Some(&wrap(&held)), H16 + 2 * HOUR_MS, 0).unwrap();
        assert_eq!(moved["last_from"], "count_changed");
        assert_eq!(moved["last"], "2026-11-04T18:00:00.000Z");
        assert_eq!(moved["count_was"], 35);
        let later = calibration(&answers(&[(CAL_COUNT, "+36")]), Some(&wrap(&moved)), H16 + 50 * HOUR_MS, 0).unwrap();
        assert_eq!(later["last"], "2026-11-04T18:00:00.000Z", "carried, hour to hour");
        assert_eq!(later["since_days"], 2.0);
    }

    #[test]
    fn the_hour_waits_for_the_calibration_and_writes_it_in_the_report() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        let mut t = target("Dev1");
        t.cal = vec![(CAL_COUNT.to_string(), "CAL:COUNt?".to_string())];
        h.tick(H16 - 10_000, true, Vec::new);
        h.tick(H16 - 7_000, true, Vec::new);
        let a = h.tick(H16, true, || vec![t.clone()]);
        let sent: Vec<_> = a.iter().filter_map(|x| match x { Action::Send { scpi, .. } => Some(scpi.as_str()), _ => None }).collect();
        assert_eq!(sent, ["*TST?", "CAL:COUNt?"], "the calibration right after the self-test");
        let doc = a.iter().find_map(|x| match x { Action::Announce(d) => Some(d.clone()), _ => None }).unwrap();
        let doc: serde_json::Value = serde_json::from_str(&doc).unwrap();
        assert_eq!(doc["expected"], "2026-11-04T16:01:00.000Z", "the self-test's expected end is said");
        assert!(h.on_reply(&t.base, "*TST?", Some("+0"), None, H16 + 1_000, true).is_empty(), "still waiting on CAL");
        assert!(h.on_reply(&t.base, "CAL:COUNt?", Some("+35"), None, H16 + 2_000, true).is_empty());
        h.tick(H16 + 45_000, true, Vec::new);
        let v = report_of(&h.tick(H16 + 60_000, true, Vec::new));
        assert_eq!(v["verdict"], "pass");
        assert_eq!(v["calibration"]["count"], 35);
        assert_eq!(v["after"][0]["sent"], serde_json::json!(["*RST"]));
        assert_eq!(v["after"][0]["at"], "2026-11-04T16:00:45.000Z");
        assert_eq!(v["after"][1]["sent"], serde_json::json!(["*CLS", "SYSTem:BEEPer"]));
    }

    #[test]
    fn a_refused_calibration_query_is_not_waited_on_and_not_kept() {
        let mut h = TheHour::new(s(), 0, H16 - 60_000);
        let mut t = target("Dev1");
        t.cal = vec![(CAL_DATE.to_string(), ":CALibrate:DATE?".to_string())];
        h.tick(H16 - 10_000, true, Vec::new);
        h.tick(H16 - 7_000, true, Vec::new);
        h.tick(H16, true, || vec![t.clone()]);
        h.on_reply(&t.base, "*TST?", Some("+0"), None, H16 + 1_000, true);
        h.on_reply(&t.base, ":CALibrate:DATE?", None, Some("-113"), H16 + 2_000, true);
        assert!(report_of(&h.tick(H16 + 60_000, true, Vec::new)).get("calibration").is_none());
    }
}
