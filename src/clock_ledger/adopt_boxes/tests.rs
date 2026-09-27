// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Tests for `adopt_ticked_boxes`, kept beside it in a file of their own.

use super::*;
use crate::clock_ledger::test_support::*;
use crate::clock_ledger::tick_boxes::any_box_ticked;
use crate::clock_ledger::verdict::{verdict, Restore};

/// THE WHOLE PLAN, AS A TEST. The operator ticked a box while the agent was
/// down: the arming word went out non-retained and was lost, the retained
/// box came back ticked, and the ledger has no entry at all for the control
/// because the agent that would have written one was not there.
#[test]
fn a_box_ticked_while_the_agent_was_down_becomes_a_pending_arm() {
    let mut ledger = ClockLedger::new();
    let configs: HashMap<String, crate::models::KomandHandler> =
        [("APK.audio/Gui/Gen1/Freq".to_string(), handler())].into_iter().collect();
    let v = values(&[
        ("APK.audio/Gui/Gen1/Freq/Tick/minute", serde_json::json!(true)),
        ("APK.audio/Gui/Gen1/Freq/Tick/second", serde_json::json!(false)),
    ]);

    assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
    assert_eq!(ledger.awaiting()[0].word, "tod:1m");
    // And the intent it produced survives the veto it is about to be asked
    // for: the boxes that made it are the boxes that judge it.
    assert_eq!(verdict("tod:1m", any_box_ticked("APK.audio/Gui/Gen1/Freq", v.iter())),
               Restore::Rearm(Tier::Minute));
}

/// THE OTHER HALF OF THE SAME TICK BOX (PLAN-810.02). The waveform arm hangs
/// on a leaf that has no boxes of its own, so the control-finding loop —
/// which finds controls BY their boxes — can never see it. Before this it
/// came back frozen while the frequency stepped, under a caption saying it
/// rotates.
#[test]
fn the_hour_box_also_arms_the_waveform_leaf_below_the_control() {
    let mut ledger = ClockLedger::new();
    let configs: HashMap<String, crate::models::KomandHandler> = [
        ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
        ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), shape_handler()),
    ]
    .into_iter()
    .collect();
    let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true))]);

    assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 2);
    let mut words: Vec<(String, String)> = ledger
        .awaiting()
        .into_iter()
        .map(|arm| (arm.topic, arm.word))
        .collect();
    words.sort();
    assert_eq!(
        words,
        vec![
            ("APK.audio/Gui/Gen1/Freq".to_string(), "tod:1h".to_string()),
            ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), "tod:1h".to_string()),
        ]
    );
}

/// THE HOUR BOX CARRIES THE WAVEFORM WHETHER OR NOT IT WON, which is the
/// sentence beside `toggle` in `ClockSync.jsx` and the reason this asks
/// `tier_ticked` and never `finest_ticked_tier`. A second box beside the
/// hour takes the frequency and leaves the shape exactly where it was.
#[test]
fn an_hour_box_that_lost_the_frequency_still_owns_the_waveform() {
    let mut ledger = ClockLedger::new();
    let configs: HashMap<String, crate::models::KomandHandler> = [
        ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
        ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), shape_handler()),
    ]
    .into_iter()
    .collect();
    let v = values(&[
        ("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true)),
        ("APK.audio/Gui/Gen1/Freq/Tick/second", serde_json::json!(true)),
    ]);

    assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 2);
    let words: HashMap<String, String> = ledger
        .awaiting()
        .into_iter()
        .map(|arm| (arm.topic, arm.word))
        .collect();
    assert_eq!(words["APK.audio/Gui/Gen1/Freq"], "tod:1s");
    assert_eq!(words["APK.audio/Gui/Gen1/Freq/Shape"], "tod:1h");
}

/// A LEAF IS NOT A SECOND ARM JUST FOR BEING A LEAF. The pairing is stated
/// once, as `Tier::companion_input`, and a config below the control whose
/// input the clock does not answer is left alone — `value_for_input` would
/// refuse it later, and an intent that can only be refused is the leak
/// `a_ticked_box_with_no_config_is_not_adopted` is about.
#[test]
fn a_leaf_the_hour_does_not_arm_is_not_adopted() {
    let mut ledger = ClockLedger::new();
    let amp = crate::models::KomandHandler {
        command: "Set_Amplitude".to_string(),
        input_name: "amp".to_string(),
        ..handler()
    };
    let configs: HashMap<String, crate::models::KomandHandler> = [
        ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
        ("APK.audio/Gui/Gen1/Freq/Amp".to_string(), amp),
    ]
    .into_iter()
    .collect();
    let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true))]);

    assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
    assert_eq!(ledger.awaiting()[0].topic, "APK.audio/Gui/Gen1/Freq");
    // And the clock agrees: `shape` is answered, `amp` is not.
    assert!(crate::time_of_day::Tier::Hour.companion_input().is_some());
}

/// Only the tier that has one gets a second arm, and only when its own box
/// is ticked. A minute box arms the frequency and nothing else.
#[test]
fn a_tier_with_no_companion_arms_only_the_control() {
    let mut ledger = ClockLedger::new();
    let configs: HashMap<String, crate::models::KomandHandler> = [
        ("APK.audio/Gui/Gen1/Freq".to_string(), handler()),
        ("APK.audio/Gui/Gen1/Freq/Shape".to_string(), shape_handler()),
    ]
    .into_iter()
    .collect();
    let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/minute", serde_json::json!(true))]);

    assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
    assert_eq!(ledger.awaiting()[0].topic, "APK.audio/Gui/Gen1/Freq");
    assert_eq!(tier_ticked("APK.audio/Gui/Gen1/Freq", Tier::Hour, v.iter()), Some(false));
}

/// NO CONFIG, NO INTENT. Without one this agent does not know which
/// instrument the box is about, and a pending entry it can never resolve is
/// a leak rather than a restore.
#[test]
fn a_ticked_box_with_no_config_is_not_adopted() {
    let mut ledger = ClockLedger::new();
    let v = values(&[("APK.audio/Gui/Gen1/Freq/Tick/hour", serde_json::json!(true))]);
    assert_eq!(ledger.adopt_ticked_boxes(&HashMap::new(), &v), 0);
    assert_eq!(ledger.pending_count(), 0);
}

/// THE LEDGER OUTRANKS THE BOXES WHERE IT HAS AN OPINION. An entry already
/// pending owns the restore decision — `verdict` is where the boxes get a
/// VETO, and adopting the same control twice would give them a second vote
/// that cannot be vetoed at all.
#[test]
fn a_control_the_ledger_already_names_is_not_adopted_again() {
    let configs: HashMap<String, crate::models::KomandHandler> =
        [("APK.audio/Gui/a".to_string(), handler())].into_iter().collect();
    let v = values(&[("APK.audio/Gui/a/Tick/second", serde_json::json!(true))]);

    let mut pending = ClockLedger::new();
    pending.adopt(vec![ClockArm::new("APK.audio/Gui/a", "tod:1h")]);
    assert_eq!(pending.adopt_ticked_boxes(&configs, &v), 0);
    assert_eq!(pending.awaiting()[0].word, "tod:1h", "the ledger's word, not the box's");

    // And one that is already ticking is not re-armed either: that would
    // re-fire at the instrument on every reconnect.
    let mut live = ClockLedger::new();
    live.arm("APK.audio/Gui/a", Tier::Hour, 0, msg("tod:1h"));
    assert_eq!(live.adopt_ticked_boxes(&configs, &v), 0);
}

/// The boxes are found by the same one-level rule `any_box_ticked` reads
/// them by, so a topic that merely contains the leaf is not a control.
#[test]
fn adoption_finds_controls_by_the_same_one_level_rule() {
    let mut ledger = ClockLedger::new();
    let configs: HashMap<String, crate::models::KomandHandler> =
        [("APK.audio/Gui/a".to_string(), handler()),
         ("APK.audio/Gui/a/Tick".to_string(), handler())].into_iter().collect();
    let v = values(&[
        ("APK.audio/Gui/a/Tick/second/extra", serde_json::json!(true)),
        ("APK.audio/Gui/a/Tick/hour", serde_json::json!(true)),
    ]);
    assert_eq!(ledger.adopt_ticked_boxes(&configs, &v), 1);
    assert_eq!(ledger.awaiting()[0].topic, "APK.audio/Gui/a");
}

/// Step 4 of PLAN-1027.01: the connect path CAN reach the same pair on its
/// own. Both panels' tick boxes are retained on the bus with no browser
/// open, so a restart adopts two intents for one knob unless the config
/// says they are one knob.
#[test]
fn two_panels_ticked_boxes_adopt_one_intent_for_one_instrument_input() {
    let handler = gen1_handler();
    let configs = HashMap::from([
        (INSTRUMENTS.to_string(), handler.clone()),
        (CONSOLE.to_string(), handler),
    ]);
    let values = HashMap::from([
        (format!("{INSTRUMENTS}/Tick/second"), serde_json::json!(true)),
        (format!("{CONSOLE}/Tick/hour"), serde_json::json!(true)),
    ]);

    let mut ledger = ClockLedger::new();
    assert_eq!(ledger.adopt_ticked_boxes(&configs, &values), 1,
               "one instrument input, one restored intent");
    // Sorted control order makes it the same panel every restart.
    assert!(ledger.is_pending(INSTRUMENTS));
    assert!(!ledger.is_pending(CONSOLE));
}

/// And a control already armed from the ledger is not adopted a second time
/// under its sibling's topic.
#[test]
fn a_ticked_box_on_the_other_panel_does_not_re_arm_a_live_instrument_input() {
    let handler = gen1_handler();
    let configs = HashMap::from([(CONSOLE.to_string(), handler)]);
    let values = HashMap::from([
        (format!("{CONSOLE}/Tick/hour"), serde_json::json!(true)),
    ]);

    let mut ledger = ClockLedger::new();
    ledger.arm(INSTRUMENTS, Tier::Second, 0, msg_for("tod:1s", GEN1, "Set_Frequency", "freq"));
    assert_eq!(ledger.adopt_ticked_boxes(&configs, &values), 0);
    assert_eq!(ledger.pending_count(), 0);
}
