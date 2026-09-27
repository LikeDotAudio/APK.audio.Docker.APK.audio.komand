// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Reading the operator's retained tick boxes — `<control>/Tick/<tier>` — off
//! a value map. Nothing else.

use crate::time_of_day::Tier;

/// The leaf a `ClockSync` tick box publishes its retained boolean under —
/// `<control topic>/Tick/<tier id>`.
///
/// THE ONE STRING THIS MODULE SHARES WITH THE WIDGET, and it is deliberately
/// the only one: the tier ids below it (`second`, `minute`, `quarter`, `hour`)
/// and the rule that the finest ticked tier wins are the widget's, and a copy
/// of them here would be a fifth statement of a vocabulary that already has
/// four and a lane holding them together. This asks one question — *is ANY box
/// under this control still ticked* — which needs the prefix and nothing else.
/// `check.sh clocksync` holds it to `ClockSync.jsx`.
pub(super) const TICK_LEAF: &str = "Tick";

/// Is any tick box under this control still ticked?
///
/// `None` when the control has no tick boxes on the bus at all — no opinion,
/// which is not the same as unticked and must not be read as one.
///
/// The truthiness test is `is_truthy_trigger`'s, the agent's one reader of a
/// two-state payload, and not a second list beside it: a broker really does
/// retain a bare `on`, and the widget's own `oaClockTicked` reads exactly those
/// words (PLAN-11.04, PLAN-727.01).
pub(super) fn any_box_ticked<'a, I>(topic: &str, gui_values: I) -> Option<bool>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    ticked_leaves(topic, gui_values).map(|on| !on.is_empty())
}

/// WHICH TIER THE BOXES ARE ASKING FOR — the finest one that is ticked.
///
/// `None` when the control has no tick boxes on the bus, when every box is
/// clear, and when the only ticked leaves are not tiers this build knows. The
/// last of those is the same refusal `read_arm` makes of a word it never
/// learned, taken one layer earlier: guessing a tier from a leaf spelled by a
/// newer widget would arm an instrument on a boundary nobody asked for.
///
/// THE RANKING IS `Tier::ALL`'s ORDER and not a number here, so there is one
/// place to get it wrong rather than two. `armFor` in `ClockSync.jsx` is the
/// same reduction over the same set; `check.sh clocksync` holds the two to each
/// other.
pub(super) fn finest_ticked_tier<'a, I>(topic: &str, gui_values: I) -> Option<Tier>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    let on = ticked_leaves(topic, gui_values)?;
    Tier::ALL.into_iter().find(|tier| on.iter().any(|leaf| *leaf == tier.id()))
}

/// IS THIS PARTICULAR TIER'S BOX TICKED — which is a different question from
/// which tier won, and the difference is the whole of `PLAN-810.02`.
///
/// `finest_ticked_tier` answers what the control's own topic is armed with. A
/// tier with a [`Tier::companion_input`] arms a second leaf as well, and it does
/// so whether or not it won: an hour box ticked beside a second box gives the
/// frequency to the second and the waveform to the hour. Asking the finest here
/// would leave the waveform standing still on exactly the bench that ticked
/// both.
///
/// `None` when the control has no tick boxes on the bus at all, on the same
/// terms as [`any_box_ticked`] — no opinion is not the same as unticked.
pub(super) fn tier_ticked<'a, I>(topic: &str, tier: Tier, gui_values: I) -> Option<bool>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    ticked_leaves(topic, gui_values).map(|on| on.iter().any(|leaf| *leaf == tier.id()))
}

/// The leaves of this control's ticked boxes, or `None` when it has no boxes.
///
/// The empty vector and `None` are DIFFERENT ANSWERS and both callers depend on
/// it: every box clear is a veto, and no boxes at all is no opinion — the
/// nineteenth frequency preset arms with a bare `tod` and publishes none.
fn ticked_leaves<'a, I>(topic: &str, gui_values: I) -> Option<Vec<&'a str>>
where
    I: IntoIterator<Item = (&'a String, &'a serde_json::Value)>,
{
    let prefix = format!("{topic}/{TICK_LEAF}/");
    let mut seen = false;
    let mut on = Vec::new();
    for (t, v) in gui_values {
        let Some(leaf) = t.strip_prefix(&prefix) else { continue };
        if leaf.is_empty() || leaf.contains('/') {
            continue;
        }
        seen = true;
        if crate::mqtt::is_truthy_trigger(v) {
            on.push(leaf);
        }
    }
    if seen {
        Some(on)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock_ledger::test_support::*;
    use std::collections::HashMap;

    /// The boxes are read by prefix, one level deep, and a neighbouring control
    /// whose topic merely starts the same way is not this control's evidence.
    #[test]
    fn the_boxes_are_this_controls_own_and_one_level_deep() {
        let t = |s: &str| s.to_string();
        let on = serde_json::json!(true);
        let off = serde_json::json!(false);

        let values = [
            (t("APK.audio/Gui/Gen1/Freq/Tick/second"), off.clone()),
            (t("APK.audio/Gui/Gen1/Freq/Tick/hour"), on.clone()),
        ];
        let borrowed: Vec<(&String, &serde_json::Value)> = values.iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(any_box_ticked("APK.audio/Gui/Gen1/Freq", borrowed.clone()), Some(true));

        // A sibling's boxes are not this control's.
        assert_eq!(any_box_ticked("APK.audio/Gui/Gen1/Amp", borrowed.clone()), None);

        // Anything deeper than one leaf is not a tick box.
        let deep = [(t("APK.audio/Gui/Gen1/Freq/Tick/second/extra"), on.clone())];
        let deep: Vec<(&String, &serde_json::Value)> = deep.iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(any_box_ticked("APK.audio/Gui/Gen1/Freq", deep), None);
    }

    /// THE FINEST TICKED TIER WINS, which is `armFor`'s rule stated on this
    /// side. A control meant to move every second is not also standing still
    /// for an hour.
    #[test]
    fn the_finest_ticked_box_is_the_tier_that_wins() {
        let v = values(&[
            ("APK.audio/Gui/a/Tick/hour", serde_json::json!(true)),
            ("APK.audio/Gui/a/Tick/quarter", serde_json::json!(true)),
            ("APK.audio/Gui/a/Tick/second", serde_json::json!(false)),
        ]);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", v.iter()), Some(Tier::Quarter));
    }

    /// Every box clear is not a tier, and neither is no boxes at all — the two
    /// differ for `any_box_ticked`'s veto and agree here.
    #[test]
    fn no_ticked_box_asks_for_no_tier() {
        let clear = values(&[("APK.audio/Gui/a/Tick/hour", serde_json::json!(false))]);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", clear.iter()), None);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", HashMap::new().iter()), None);
    }

    /// A leaf this build does not know is refused rather than guessed at — the
    /// same answer `read_arm` gives a word it never learned.
    #[test]
    fn a_box_under_a_tier_this_build_never_learned_arms_nothing() {
        let v = values(&[("APK.audio/Gui/a/Tick/fortnight", serde_json::json!(true))]);
        assert_eq!(finest_ticked_tier("APK.audio/Gui/a", v.iter()), None);
    }

    /// A broker really does retain a bare `on`, and reading it as untrue is the
    /// mirror bug — the reason this asks `is_truthy_trigger` rather than a list
    /// of its own. PLAN-727.01 is the same defect on the widget's side.
    #[test]
    fn a_retained_bare_on_is_a_ticked_box() {
        let values = [("APK.audio/Gui/a/Tick/second".to_string(), serde_json::json!("on"))];
        let borrowed: Vec<(&String, &serde_json::Value)> = values.iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(any_box_ticked("APK.audio/Gui/a", borrowed), Some(true));
    }
}
