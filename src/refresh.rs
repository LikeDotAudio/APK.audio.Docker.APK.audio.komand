// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! REFRESH — re-ask every query an instrument has already answered.
//!
//! WHY. A reading is retained state, and state ages. The NMOS bridge turns
//! each `Reading/<command>` into an IS-07 source and a per-device tally that
//! is true only while every answered get is under five minutes old ("nothing
//! unverified for five minutes is trusted"). Nothing asked twice, so the tally
//! was true for five minutes after somebody clicked and false forever after.
//! This is what keeps it honest: every `refresh_seconds`, each query a device
//! has answered is sent to its `/Write` again.
//!
//! WHAT IS RE-ASKED, AND WHAT NEVER IS.
//! * Only what ANSWERED. A query is remembered from its attributed `/Reply`,
//!   so nothing is sent that the instrument has not already accepted — an
//!   unknown header makes a meter beep, and a blind ladder already did that to
//!   the four 34401As on this bench.
//! * Only a single plain query: one `?`, at the end, no `;`, no `<placeholder>`.
//! * Never a query with a side effect, by the operator's list in config.ini
//!   (`refresh_never`): `MEASure?` reconfigures the meter, `READ?` triggers,
//!   `*TST?` runs a self-test, `SYSTem:ERRor?` and any `…:EVENt?` register
//!   CLEAR when read, so polling them would eat the errors a person needs.
//!   A rule is a `:`-path of keyword prefixes, matched keyword by keyword —
//!   SCPI's own abbreviation rule (a long form starts with its short form), so
//!   `STAT:QUES:EVEN` also stops `STATus:QUEStionable:EVENt?`. A segment `+`
//!   matches any keyword, so `+:+:EVEN` stops every event register.
//! * Nothing at all when `refresh_seconds = 0` or the list is absent: the
//!   safety list is configuration, and without it this does not run.
//!
//! WHERE FROM AFTER A RESTART. Remembered queries live in this process, so on
//! connect the retained `Reading/<command>` topics are read back and each
//! command's own SCPI (from the repository) is remembered the same way.
//!
//! ONE HOST AT A PACE, NEVER A BURST. Measured 2026-11-09: everything sent at once
//! every 60 s put 181 queries on the 44.44.44.222 gateway, 59.8 s of its 60. A
//! `*TST?` was sent up to 81 s after the hour and read as a failed self-test, and
//! Certify read healthy units as hung. So each host (its modules share one bus)
//! gets one query at a time, spread evenly across `refresh_seconds`, and never
//! closer together than `refresh_min_gap_ms`.
//!
//! ONLY WHILE RECORDING. Stopped, nothing is asked: a reading then ages honestly and
//! the tally reads untrusted, rather than the instruments being kept busy unasked.
//!
//! NEVER A DEAD UNIT (owner, 2026-11-12: "the device should [stop] when the tombstone
//! publishes"). Only a unit whose VISA record says `connected: 1` is re-asked; a record
//! reaped (empty) or never seen is a tombstone — unreachable is dead, unknown unproven.
//! Measured before: SYST:VERS? kept going to the six 66xxx modules, both 6060Bs and both
//! 54641Ds while Plugin-VISA bounced every one ("no connected resource").
//!
//! NEVER A KILLED UNIT. K (KILL) on the Capture Timeline (owner, 2026-11-12: "kill the
//! recording and playing of this") is retained per unit on the recorder's
//! `capture-recorder/incoming/kill/<capture>` as `{device, on}`; while it holds, nothing
//! of that unit's is re-asked here either. Let go (an empty payload), it is again.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// RECORD / STOP (CAPTURE.Recorder topic.rs): stopped, the bench is silent. Owner,
/// 2026-11-09: "it should be silent". Retained, so a restart knows at once.
pub const RECORD_TOPIC: &str = "APK.audio/System/Protocols/capture-recorder/incoming/record";

/// K (KILL), retained per unit (CAPTURE.Recorder topic.rs KILL_ROOT): `{device, on: true}`.
pub const KILL_ROOT: &str = "APK.audio/System/Protocols/capture-recorder/incoming/kill";
pub const KILL_FILTER: &str = "APK.audio/System/Protocols/capture-recorder/incoming/kill/+";

/// A recorder unit key (`visa/DMM/34401A/DevttyUSB0`) as the device base topic it reads under.
pub fn base_of_unit(device: &str) -> Option<String> {
    let (proto, rest) = device.split_once('/')?;
    (!proto.is_empty() && !rest.is_empty()).then(|| format!("APK.audio/System/Protocols/{proto}/Device/{rest}"))
}

/// Whether a RECORD_TOPIC payload says record. Anything unreadable is STOP: off is safe.
pub fn record_on(payload: &str) -> bool {
    let t = payload.trim();
    if let Ok(doc) = serde_json::from_str::<serde_json::Value>(t) {
        if let Some(on) = doc.get("on") {
            return on.as_bool().unwrap_or(false) || on.as_i64() == Some(1);
        }
    }
    matches!(t.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "record")
}

/// Every remembered query, by device base topic.
#[derive(Debug, Default)]
pub struct Refresh {
    never: Vec<Vec<String>>,
    asked: BTreeMap<String, BTreeSet<String>>,
    /// Per host: when it may be asked next, and how far round its list it is.
    pace: HashMap<String, (f64, usize)>,
    /// KILL topic -> the device base it holds: never re-asked while it holds.
    killed: BTreeMap<String, String>,
    /// Device base -> connected, from VISA's records. Absent = reaped or never seen.
    connected: BTreeMap<String, bool>,
}

/// What a resource shares a bus with: the gateway's address, or the port itself.
pub fn host_of_resource(resource: &str) -> String {
    let mut parts = resource.split("::");
    match (parts.next(), parts.next()) {
        (Some(kind), Some(host)) if kind.to_ascii_uppercase().starts_with("TCPIP") => host.to_string(),
        _ => resource.to_string(),
    }
}

fn keywords(scpi: &str) -> Vec<String> {
    scpi.trim()
        .trim_start_matches(':')
        .trim_end_matches('?')
        .split(':')
        .map(|k| k.trim().to_ascii_uppercase())
        .collect()
}

impl Refresh {
    /// `never` is config.ini's comma-separated `refresh_never`.
    pub fn new(never: &str) -> Self {
        let never = never
            .split(',')
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(keywords)
            .collect();
        Refresh { never, asked: BTreeMap::new(), pace: HashMap::new(), killed: BTreeMap::new(), connected: BTreeMap::new() }
    }

    /// A VISA device record: `Some(connected)`, or None when it was reaped (an empty payload).
    pub fn record(&mut self, base: &str, connected: Option<bool>) {
        match connected {
            Some(c) => { self.connected.insert(base.to_string(), c); }
            None => { self.connected.remove(base); }
        }
    }

    /// Re-askable now: its record says connected, and no K holds it.
    pub fn live(&self, base: &str) -> bool {
        self.connected.get(base) == Some(&true) && !self.is_killed(base)
    }

    /// A message on KILL_FILTER (true), held or let go; anything else is not one (false).
    /// Anything unreadable lets go — the recorder reads it the same way.
    pub fn control(&mut self, topic: &str, payload: &[u8]) -> bool {
        let Some(seg) = topic.strip_prefix(KILL_ROOT).and_then(|r| r.strip_prefix('/')) else { return false };
        if seg.is_empty() || seg.contains('/') {
            return false;
        }
        let held = serde_json::from_slice::<serde_json::Value>(payload).ok()
            .filter(|v| v.get("on").and_then(serde_json::Value::as_bool).unwrap_or(false))
            .and_then(|v| v.get("device").and_then(serde_json::Value::as_str).and_then(base_of_unit));
        match held {
            Some(base) => { self.killed.insert(topic.to_string(), base); }
            None => { self.killed.remove(topic); }
        }
        true
    }

    /// Whether a device base is KILLed.
    pub fn is_killed(&self, base: &str) -> bool {
        self.killed.values().any(|b| b == base)
    }

    /// `(write topic, query)` for each host whose turn has come: at most one per host.
    /// `host_of` names a device's host; a device it does not know is its own host.
    pub fn paced(&mut self, now_s: f64, cycle_s: f64, min_gap_s: f64, write_leaf: &str,
                 host_of: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
        let mut hosts: BTreeMap<String, Vec<(&String, &String)>> = BTreeMap::new();
        for (base, qs) in &self.asked {
            if !self.live(base) {
                continue; // K holds it, or its record is reaped / not connected: a tombstone
            }
            let host = host_of(base).unwrap_or_else(|| base.clone());
            hosts.entry(host).or_default().extend(qs.iter().map(|q| (base, q)));
        }
        let mut out = Vec::new();
        for (host, list) in hosts {
            let (next, cursor) = self.pace.entry(host).or_insert((0.0, 0));
            if now_s < *next {
                continue;
            }
            let (base, q) = list[*cursor % list.len()];
            out.push((format!("{base}/{write_leaf}"), q.clone()));
            *cursor = (*cursor + 1) % list.len();
            *next = now_s + (cycle_s / list.len() as f64).max(min_gap_s);
        }
        out
    }

    /// True when there is a safety list to work from.
    pub fn armed(&self) -> bool {
        !self.never.is_empty()
    }

    /// A plain, single, side-effect-free query. See the header.
    pub fn allowed(&self, scpi: &str) -> bool {
        let s = scpi.trim();
        if !s.ends_with('?') || s.matches('?').count() != 1 || s.contains(';') || s.contains('<') || s.contains(' ') {
            return false;
        }
        let have = keywords(s);
        !self.never.iter().any(|rule| {
            rule.len() <= have.len() && rule.iter().zip(&have).all(|(r, k)| r == "+" || k.starts_with(r.as_str()))
        })
    }

    /// Remember a query a device answered. False when it is not re-askable.
    pub fn remember(&mut self, device_base: &str, scpi: &str) -> bool {
        if !self.allowed(scpi) {
            return false;
        }
        self.asked.entry(device_base.to_string()).or_default().insert(scpi.trim().to_string())
    }

    /// `(write topic, query)` for everything remembered.
    pub fn due(&self, write_leaf: &str) -> Vec<(String, String)> {
        self.asked
            .iter()
            .flat_map(|(base, qs)| qs.iter().map(move |q| (format!("{base}/{write_leaf}"), q.clone())))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.asked.values().map(BTreeSet::len).sum()
    }
}

/// `(device base, command name)` from a retained `…/Reading/<command>[/<field>]`.
pub fn reading_command(topic: &str) -> Option<(&str, &str)> {
    let (base, rest) = topic.split_once("/Reading/")?;
    let command = rest.split('/').next().filter(|c| !c.is_empty())?;
    Some((base, command))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEVER: &str = "MEAS, READ, FETC, INIT, *TST, *CAL, *RST, *TRG, *ESR, *OPC, CAL, SYST:ERR, +:+:EVEN, +:EVEN";

    #[test]
    fn plain_queries_are_reasked_and_side_effects_never() {
        let r = Refresh::new(NEVER);
        assert!(r.allowed("FUNC?"));
        assert!(r.allowed(":SENSe:VOLTage:DC:RANGe?"));
        assert!(r.allowed("*IDN?"));
        for no in [
            "MEASure:VOLTage:DC?", "MEAS:VOLT:DC?", "READ?", "*TST?", "SYSTem:ERRor?", "SYST:ERR?",
            "STATus:QUEStionable:EVENt?", "STAT:QUES:EVEN?", "*ESR?", "CALibration:COUNt?",
            "FUNC VOLT", "FUNC?;VOLT:RANG?", "TRAC<n>:DATA?", "VOLT? MAX",
        ] {
            assert!(!r.allowed(no), "{no} must not be re-asked");
        }
    }

    #[test]
    fn a_killed_unit_is_never_reasked_until_let_go() {
        let mut r = Refresh::new(NEVER);
        let base = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB2";
        let other = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3";
        r.remember(base, "FUNC?");
        r.remember(other, "FUNC?");
        r.record(base, Some(true));
        r.record(other, Some(true));
        let topic = format!("{KILL_ROOT}/visa-DMM-34401A-DevttyUSB2");
        assert!(r.control(&topic, br#"{"device":"visa/DMM/34401A/DevttyUSB2","on":true}"#));
        assert!(r.is_killed(base) && !r.is_killed(other));
        let due = r.paced(0.0, 60.0, 0.0, "Write", |_| None);
        assert_eq!(due, vec![(format!("{other}/Write"), "FUNC?".to_string())]);
        assert!(r.control(&topic, b""), "an empty retained payload lets go");
        assert!(!r.is_killed(base));
        let due = r.paced(100.0, 60.0, 0.0, "Write", |_| None);
        assert!(due.iter().any(|(t, _)| t == &format!("{base}/Write")));
        assert!(!r.control(RECORD_TOPIC, b"1"), "not a kill topic");
        assert_eq!(base_of_unit("visa/Power/66104A/Dev730-7").as_deref(), Some("APK.audio/System/Protocols/visa/Device/Power/66104A/Dev730-7"));
    }

    /// The tombstone: a unit whose record is reaped, says connected 0, or was never seen
    /// is not re-asked (SYST:VERS? went to every bounced 66xxx module); connected again, it is.
    #[test]
    fn a_dead_or_unproven_unit_is_never_reasked() {
        let mut r = Refresh::new(NEVER);
        let dead = "APK.audio/System/Protocols/visa/Device/Power/66104A/Dev730-7";
        let never = "APK.audio/System/Protocols/visa/Device/Load/6060B/Dev722";
        let live = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB2";
        for b in [dead, never, live] { r.remember(b, "SYST:VERS?"); }
        r.record(dead, Some(true));
        r.record(live, Some(true));
        r.record(dead, None); // reaped
        let due = r.paced(0.0, 60.0, 0.0, "Write", |_| None);
        assert_eq!(due, vec![(format!("{live}/Write"), "SYST:VERS?".to_string())]);
        r.record(dead, Some(false));
        assert!(!r.live(dead));
        r.record(dead, Some(true));
        assert!(r.paced(100.0, 60.0, 0.0, "Write", |_| None).iter().any(|(t, _)| t == &format!("{dead}/Write")));
    }

    #[test]
    fn nothing_runs_without_the_safety_list() {
        assert!(!Refresh::new("").armed());
        assert!(Refresh::new(NEVER).armed());
    }

    #[test]
    fn remembered_queries_go_to_their_device_write_topic_once() {
        let mut r = Refresh::new(NEVER);
        let base = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3";
        assert!(r.remember(base, "FUNC?"));
        assert!(!r.remember(base, "FUNC?"), "already remembered");
        assert!(!r.remember(base, "READ?"));
        assert_eq!(r.due("Write"), vec![(format!("{base}/Write"), "FUNC?".to_string())]);
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn a_shared_gateway_is_asked_one_query_at_a_pace_and_every_query_gets_its_turn() {
        let mut r = Refresh::new(NEVER);
        for (base, q) in [("a", "A?"), ("a", "B?"), ("b", "C?"), ("b", "D?"), ("usb", "E?")] {
            r.remember(base, q);
            r.record(base, Some(true));
        }
        let host = |b: &str| (b != "usb").then(|| "gw".to_string());
        let sent = |r: &mut Refresh, t: f64| r.paced(t, 40.0, 1.0, "Write", host);

        // First turn: one for the gateway, one for the port of its own.
        assert_eq!(sent(&mut r, 0.0).len(), 2);
        // Four queries over 40 s: the gateway's next turn is 10 s on, not sooner.
        assert!(sent(&mut r, 9.9).iter().all(|(t, _)| t.starts_with("usb")));
        // Round the whole list, in order, then round again.
        let mut asked = vec!["A?".to_string()];
        for t in [10.0, 20.0, 30.0, 40.0] {
            let got = sent(&mut r, t);
            asked.extend(got.into_iter().filter(|(t, _)| !t.starts_with("usb")).map(|(_, q)| q));
        }
        assert_eq!(asked, ["A?", "B?", "C?", "D?", "A?"]);
    }

    #[test]
    fn a_long_list_never_comes_closer_than_the_gap() {
        let mut r = Refresh::new(NEVER);
        for q in ["A?", "B?", "C?"] {
            r.remember("a", q);
        }
        r.record("a", Some(true));
        assert_eq!(r.paced(0.0, 1.0, 5.0, "Write", |_| None).len(), 1);
        assert!(r.paced(4.9, 1.0, 5.0, "Write", |_| None).is_empty());
        assert_eq!(r.paced(5.0, 1.0, 5.0, "Write", |_| None).len(), 1);
    }

    #[test]
    fn a_gateway_is_its_address_and_a_port_is_itself() {
        assert_eq!(host_of_resource("TCPIP::44.44.44.222::gpib7,30,3::INSTR"), "44.44.44.222");
        assert_eq!(host_of_resource("TCPIP::44.44.44.163::INSTR"), "44.44.44.163");
        assert_eq!(host_of_resource("ASRL/dev/ttyUSB0::INSTR"), "ASRL/dev/ttyUSB0::INSTR");
    }

    #[test]
    fn only_a_clear_record_is_record() {
        for on in ["1", "true", "ON", "record", "{\"on\":true}", "{\"on\":1}"] {
            assert!(record_on(on), "{on}");
        }
        for off in ["0", "false", "", "stop", "{\"on\":false}", "{}", "garbage"] {
            assert!(!record_on(off), "{off}");
        }
    }

    #[test]
    fn a_reading_topic_names_its_device_and_command() {
        let b = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3";
        assert_eq!(reading_command(&format!("{b}/Reading/Get_Func")), Some((b, "Get_Func")));
        assert_eq!(reading_command(&format!("{b}/Reading/Get_Bw/time")), Some((b, "Get_Bw")));
        assert_eq!(reading_command(b), None);
    }
}
