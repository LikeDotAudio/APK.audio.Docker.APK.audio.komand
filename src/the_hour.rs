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
//!   all answered,     `running`       a report per device at `<device>/SelfTest`,
//!   or H + timeout                    recording resumes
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
    json.to_string()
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
}

impl TheHour {
    pub fn new(s: Settings, utc_offset_minutes: i64, now_ms: i64) -> Self {
        let hour_ms = next_hour_ms(now_ms, utc_offset_minutes);
        TheHour { s, utc_offset_minutes, phase: Phase::Running, hour_ms, rehearsal: false,
                  pending: BTreeMap::new(), results: Vec::new() }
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
            Phase::SelfTest => Some(self.hour_ms + self.s.self_test_timeout_ms),
            Phase::Running => None,
        }
    }

    fn enter(&mut self, phase: Phase, now_ms: i64, official: bool, summary: Option<(usize, usize, usize)>) -> Action {
        self.phase = phase;
        Action::Announce(document(phase, self.hour_ms, now_ms, self.until(), official, summary, self.rehearsal))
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
                    if self.s.self_test {
                        for t in targets.take().map(|f| f()).unwrap_or_default() {
                            out.push(Action::Send {
                                topic: format!("{}/{}", t.base, apkaudio_contracts::topics::DEVICE_WRITE_LEAF),
                                scpi: t.scpi.clone(),
                            });
                            self.pending.insert(t.base.clone(), t);
                        }
                    }
                    if self.pending.is_empty() {
                        out.extend(self.finish(now_ms, official));
                        return out;
                    }
                }
                Phase::SelfTest => {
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
        if self.pending.is_empty() {
            return self.finish(now_ms, official);
        }
        Vec::new()
    }

    fn finish(&mut self, now_ms: i64, official: bool) -> Vec<Action> {
        let mut out = Vec::new();
        let (mut passed, mut failed) = (0, 0);
        for (t, v) in &self.results {
            if *v == Verdict::Pass { passed += 1 } else { failed += 1 }
            out.push(Action::Report {
                topic: format!("{}/{REPORT_LEAF}", t.base),
                body: device_report(t, v, self.hour_ms),
            });
        }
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

    fn target(dev: &str) -> Target {
        Target {
            base: format!("APK.audio/System/Protocols/visa/Device/DMM/34401A/{dev}"),
            model: "34401A".into(),
            scpi: "*TST?".into(),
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
        let a = h.on_reply(&target("Dev2").base, "*TST?", Some("12"), None, H16 + 3_000, true);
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
        assert!(h.tick(H16 + 59_000, true, Vec::new).is_empty());
        let a = h.tick(H16 + 60_000, true, Vec::new);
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
        let a = h.on_reply(&target("Dev1").base, "*TST?", None, Some("timed out"), H16 + 2, true);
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
    fn only_models_whose_table_has_the_self_test_get_one() {
        let root = crate::tools::komand_root().expect("the INSTRUMENTS tree beside this crate");
        let repo = crate::repository::KomandRepository::new(&root.to_string_lossy());
        assert_eq!(self_test_scpi(&repo, "34401A", "Get_Tst").as_deref(), Some("*TST?"));
        assert_eq!(self_test_scpi(&repo, "53131A", "Get_Tst"), None, "a counter with no *TST? in its table");
        assert_eq!(self_test_scpi(&repo, "no-such-model", "Get_Tst"), None);
        assert_eq!(self_test_scpi(&repo, "34401A", "No_Such_Command"), None);
    }
}
