// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! KOMAND's self test — what this agent can prove about itself without a broker.
//!
//! Owns: the checks THIS crate can make about itself, and the answer to the two
//! self-test inputs on its own session. The contract in
//! `apkaudio_contracts::self_test` owns the inputs, the withdrawal they perform
//! and the words the answer may carry; this file owns what is actually true.
//!
//! WHY THIS AGENT ANSWERS ITS OWN MAILBOX
//!
//! A plugin is hosted by apk-plugin-runner, which answers `selftest_run` for it.
//! KOMAND is not a plugin: it is its own workspace, started by the BareMetal
//! supervisor, with its own broker session (`mqtt.rs`). Nothing else would
//! ever answer `APK.audio/System/Protocols/komand/outgoing/selftest_run`, so
//! [`respond`] does it here, with the runner's steps — engage first, THEN run,
//! a retained press ignored — written as a pure function the event loop
//! publishes the result of. BM-07.
//!
//! At [`Depth::Own`] a check here touches nothing outside the process: the
//! config is the copy baked in at compile time, never the one on disk.

use apkaudio_contracts::self_test::{self as st, Check, Depth, Engaged, Engagement, Report};

/// The name this agent's mailbox and report are filed under — the `{proto}` in
/// `APK.audio/System/Protocols/{proto}/…`, and the `[komand]` section of
/// `config.ini` (`config_section_still_names_this_module` asserts the two agree).
pub const MODULE: &str = "komand";

/// This crate's `config.ini`, baked in so the check does not depend on the
/// directory the agent was launched from.
const CONFIG_INI: &str = include_str!("../config.ini");

/// Everything this crate can prove about itself at `depth`.
pub fn self_test(depth: Depth) -> Report {
    let mut report = Report::new(MODULE, depth);
    report.record(Check::from_result(
        "landing_spots_build",
        Depth::Own,
        "both inputs and both readbacks address a legal topic",
        landing_spots(),
    ));
    report.record(Check::from_result(
        "config_section_still_names_this_module",
        Depth::Own,
        "config.ini declares this module under the name the bus knows it by",
        config_declares_module(),
    ));
    report.record(Check::from_result(
        "the_monitor_mirror_is_the_contracts",
        Depth::Own,
        "monitor/in and monitor/out are built by topics::komand_monitor",
        monitor_topics().map(|_| ()),
    ));
    report.record(Check::from_result(
        "the_compiled_in_config_parses",
        Depth::Own,
        "config.ini parses and its [komand] section is enabled",
        compiled_in_config(),
    ));
    report
}

/// The same self test as JSON — the one door every crate exposes.
pub fn self_test_json(depth_word: &str) -> String {
    st::run_as_json(MODULE, depth_word, self_test)
}

/// The mirror topics, from the contract builder and nowhere else.
pub fn monitor_topics() -> Result<(String, String), String> {
    let inbound = apkaudio_contracts::topics::komand_monitor("in").map_err(|e| format!("{e:?}"))?;
    let outbound = apkaudio_contracts::topics::komand_monitor("out").map_err(|e| format!("{e:?}"))?;
    Ok((inbound, outbound))
}

/// The two inputs this agent subscribes to: `outgoing/selftest` (retained
/// setpoint) and `outgoing/selftest_run` (the momentary press).
pub fn inputs() -> Result<[String; 2], String> {
    let (engage, _) = st::engage_topic(MODULE).map_err(|e| format!("{e:?}"))?;
    let (run, _) = st::run_topic(MODULE).map_err(|e| format!("{e:?}"))?;
    Ok([engage, run])
}

fn landing_spots() -> Result<(), String> {
    inputs()?;
    apkaudio_contracts::baremetal_io::module_incoming(MODULE, st::LEAF_RESULT).map_err(|e| format!("{e:?}"))?;
    apkaudio_contracts::baremetal_io::module_incoming(MODULE, st::LEAF_REPORT).map_err(|e| format!("{e:?}"))?;
    Ok(())
}

fn config_declares_module() -> Result<(), String> {
    let wanted = format!("[{MODULE}]");
    if CONFIG_INI.lines().any(|line| line.trim() == wanted) {
        Ok(())
    } else {
        Err(format!("config.ini does not declare {wanted}"))
    }
}

fn compiled_in_config() -> Result<(), String> {
    let ini = ini::Ini::load_from_str(CONFIG_INI).map_err(|e| e.to_string())?;
    let section = ini.section(Some(MODULE)).ok_or_else(|| format!("no [{MODULE}] section"))?;
    match section.get("enabled").map(str::trim) {
        Some("true") => Ok(()),
        other => Err(format!("enabled = {other:?} — the shipped agent would refuse every press")),
    }
}

/// What a publish on one of the two inputs puts on the bus.
///
/// `None` when the topic is not one of this agent's inputs. The steps are the
/// runner's (`perform`/`engage` in DISCOVERY.Engine/SRC/RUNNER/src/lib.rs): a
/// retained run is a reconnect replaying, not a press, and is ignored; a run
/// against an item that was never withdrawn is `refused`, with the reason.
pub fn respond(
    register: &mut Engagement,
    topic: &str,
    payload: &str,
    retained: bool,
) -> Option<Vec<(String, Vec<u8>, bool)>> {
    let [engage, run] = inputs().ok()?;
    if topic == engage {
        let withdrawal = register.set(MODULE, Engaged::parse(payload)).ok()??;
        let mut out = withdrawal.publications().unwrap_or_default();
        if let Some(state) = withdrawal.agent_state() {
            if let Ok(report) = apkaudio_contracts::agent_state::AgentReport::new(
                MODULE,
                state,
                "withdrawn onto the workbench — commands are not live",
            ) {
                out.extend(report.publications().unwrap_or_default());
            }
        }
        return Some(out);
    }
    if topic != run {
        return None;
    }
    if !st::is_live_run(retained) {
        return Some(Vec::new());
    }
    let mut report = match Depth::parse(payload) {
        None => Report::refused(
            MODULE,
            Depth::Own,
            &format!("`{}` is not a depth — use self, bus, device or all", payload.trim()),
        ),
        Some(depth) => match register.permit(MODULE, depth) {
            Err(refusal) => refusal,
            Ok(()) => self_test(depth),
        },
    };
    report.record(Check::pass(
        "the_broker_session_carried_this_press",
        Depth::Bus,
        "the run request arrived over the session that answers it",
    ));
    Some(report.publications().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use apkaudio_contracts::self_test::{Outcome, Verdict};

    #[test]
    fn the_self_test_passes_against_this_build() {
        let report = self_test(Depth::Own);
        assert_eq!(report.verdict(), Verdict::Pass, "{}", report.headline());
    }

    #[test]
    fn a_self_depth_run_reaches_no_hardware() {
        for check in self_test(Depth::Own).checks() {
            if check.depth == Depth::Device {
                assert_eq!(check.outcome, Outcome::Skipped, "{} ran at self depth", check.name);
            }
        }
    }

    #[test]
    fn the_module_name_is_a_legal_topic_segment() {
        assert!(apkaudio_contracts::topics::is_segment(MODULE));
        assert_eq!(landing_spots(), Ok(()));
    }

    #[test]
    fn the_json_door_answers_what_the_typed_one_does() {
        let typed = self_test(Depth::Own);
        let parsed = Report::from_json(&self_test_json("self")).expect("the door emits a readable report");
        assert_eq!(parsed.verdict(), typed.verdict());
        assert_eq!(parsed.counts(), typed.counts());
    }

    #[test]
    fn the_monitor_mirror_is_the_contract_leaf() {
        let (i, o) = monitor_topics().unwrap();
        assert_eq!(i, "APK.audio/Komand/monitor/in");
        assert_eq!(o, "APK.audio/Komand/monitor/out");
    }

    fn verdict_of(out: &[(String, Vec<u8>, bool)]) -> String {
        let (result, _) = apkaudio_contracts::baremetal_io::module_incoming(MODULE, st::LEAF_RESULT).unwrap();
        out.iter()
            .find(|(t, _, _)| *t == result)
            .map(|(_, p, _)| String::from_utf8_lossy(p).into_owned())
            .expect("a run writes its verdict")
    }

    #[test]
    fn a_run_before_engaging_is_refused_and_after_it_passes() {
        let [engage, run] = inputs().unwrap();
        let mut register = Engagement::new();
        let refused = respond(&mut register, &run, "self", false).unwrap();
        assert_eq!(verdict_of(&refused), "refused");

        let withdrawn = respond(&mut register, &engage, "engaged", true).unwrap();
        assert!(!withdrawn.is_empty(), "engaging puts the withdrawal on the bus");

        let passed = respond(&mut register, &run, "self", false).unwrap();
        assert_eq!(verdict_of(&passed), "pass");
    }

    #[test]
    fn a_retained_run_is_a_replay_not_a_press() {
        let [_, run] = inputs().unwrap();
        let mut register = Engagement::new();
        assert_eq!(respond(&mut register, &run, "self", true), Some(Vec::new()));
    }

    #[test]
    fn other_topics_are_not_answered() {
        let mut register = Engagement::new();
        assert_eq!(respond(&mut register, "APK.audio/Gui/x", "1", false), None);
    }
}
