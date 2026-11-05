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

use std::collections::{BTreeMap, BTreeSet};

/// Every remembered query, by device base topic.
#[derive(Debug, Default)]
pub struct Refresh {
    never: Vec<Vec<String>>,
    asked: BTreeMap<String, BTreeSet<String>>,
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
        Refresh { never, asked: BTreeMap::new() }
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
    fn a_reading_topic_names_its_device_and_command() {
        let b = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB3";
        assert_eq!(reading_command(&format!("{b}/Reading/Get_Func")), Some((b, "Get_Func")));
        assert_eq!(reading_command(&format!("{b}/Reading/Get_Bw/time")), Some((b, "Get_Bw")));
        assert_eq!(reading_command(b), None);
    }
}
