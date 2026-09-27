// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Turning tick boxes ticked while the agent was down into pending intents,
//! the companion (waveform) leaf of PLAN-810.02 included.

use super::instrument_input::{handler_input, instrument_input, owned_input, snapshot_instrument_input};
use super::ledger::ClockLedger;
use super::tick_boxes::{finest_ticked_tier, tier_ticked, TICK_LEAF};
use crate::time_of_day::Tier;
use apkaudio_contracts::komand_clock::ClockArm;
use std::collections::HashMap;

impl ClockLedger {
    /// Take the intents the LEDGER cannot carry: a box ticked while this agent
    /// was not running.
    ///
    /// THE SYMMETRIC HALF OF PLAN-736.01, and the one nobody had said out loud.
    /// The arming word is published NON-retained — it has to be, because KOMAND
    /// refuses a retained value on a bound topic as state rather than a command
    /// — so a tick made while this process was down was shouted at nobody. The
    /// box is retained and comes back ticked; the ledger has no entry for that
    /// control, because the agent that would have written one was not there.
    /// The result is the exact face of the reported defect reached by the other
    /// road: a ticked box over a generator that is not following the clock, and
    /// an instrument emitting a perfectly valid frequency that has stopped
    /// changing.
    ///
    /// A CONFIG IS REQUIRED AND A LEDGER ENTRY IS DISQUALIFYING. Without a
    /// config this agent does not know which instrument the box is about, and a
    /// pending intent it can never resolve is a leak; with a ledger entry the
    /// restore path already owns the decision, and `verdict` is where the
    /// operator's boxes get their VETO rather than a second vote.
    ///
    /// IT READS THE BOXES AND NEVER THE CONTROL'S OWN RETAINED VALUE. The
    /// boxes are bound to no `komand_handler`, which is why they may be read at
    /// all; the control's own topic carries commands, and reading a retained
    /// one — even only to disagree with it — is the rule this whole agent is
    /// built around.
    ///
    /// Called ONCE per connect, after the retained flood has settled, for the
    /// reason `RESTORE_SETTLE` gives: half the boxes is a coin toss.
    pub fn adopt_ticked_boxes(
        &mut self,
        topic_configs: &HashMap<String, crate::models::KomandHandler>,
        topic_values: &HashMap<String, serde_json::Value>,
    ) -> usize {
        let marker = format!("/{TICK_LEAF}/");
        // The controls that have boxes at all, derived from the retained values
        // rather than from a list: a panel this agent has never seen still
        // publishes its boxes, and a list would have to be kept in step with
        // every frame in the tree.
        let mut controls: Vec<&str> = Vec::new();
        for topic in topic_values.keys() {
            let Some(cut) = topic.rfind(&marker) else { continue };
            let leaf = &topic[cut + marker.len()..];
            if leaf.is_empty() || leaf.contains('/') || cut == 0 {
                continue;
            }
            let base = &topic[..cut];
            if !controls.contains(&base) {
                controls.push(base);
            }
        }
        // SORTED, because the retained values arrive in a HashMap and both
        // panels' boxes are in it. With the collapse below, the order decides
        // WHICH panel's tier survives a restart, and a restart that lands on a
        // different answer each time is not a bench anybody can debug.
        controls.sort_unstable();

        // The instrument inputs already spoken for, so a box-derived intent
        // cannot become the second arm on a knob (PLAN-1027.01). Read from the
        // CONFIG rather than from a write, because a box ticked while the agent
        // was down has no write behind it at all.
        let mut claimed: Vec<(String, String, String)> = self
            .armed
            .values()
            .filter_map(|entry| instrument_input(&entry.msg))
            .map(owned_input)
            .collect();
        claimed.extend(
            self.pending.values().filter_map(|arm| snapshot_instrument_input(&arm.message)),
        );

        let mut taken = 0;
        for base in &controls {
            let base = *base;
            if self.armed.contains_key(base) || self.pending.contains_key(base) {
                continue;
            }
            let Some(handler) = topic_configs.get(base) else { continue };
            let Some(tier) = finest_ticked_tier(base, topic_values.iter()) else { continue };
            let key = handler_input(handler).map(owned_input);
            if let Some(key) = &key {
                if claimed.contains(key) {
                    eprintln!(
                        "   🕰️  [KOMAND TIME] {base} has ticked boxes asking for '{}' on {} {}/{},                          and that instrument input is already following the clock from another                          panel — not arming it a second time. Its boxes are stale (PLAN-1027.01)",
                        tier.word(), key.0, key.1, key.2,
                    );
                    continue;
                }
            }
            self.pending.insert(base.to_string(), ClockArm::new(base, tier.word()));
            if let Some(key) = key {
                claimed.push(key);
            }
            taken += 1;
        }

        // THE SECOND ARM ONE TICK BOX CARRIES (PLAN-810.02).
        //
        // The hour box arms the control's frequency AND a waveform on a leaf
        // below it, and the leaf has no boxes of its own — so the loop above,
        // which finds controls BY their boxes, could never see it. Before this,
        // a bench that ticked the hour while the agent was down came back with
        // the frequency stepping and the waveform frozen, under a caption that
        // said it rotates: a partial restore, which is worse than none because
        // nothing about it looks wrong.
        //
        // The leaf is not named here and no constant crosses the seam for it.
        // A cached config one level under the control whose `input_name` is the
        // tier's companion IS that arm, which is a fact already on the bus.
        for base in &controls {
            let base = *base;
            for tier in Tier::ALL {
                let Some(input) = tier.companion_input() else { continue };
                // This tier's OWN box, not the finest — see `tier_ticked`.
                if tier_ticked(base, tier, topic_values.iter()) != Some(true) {
                    continue;
                }
                let mut leaves: Vec<&String> = topic_configs
                    .iter()
                    .filter(|(topic, cfg)| {
                        topic
                            .strip_prefix(base)
                            .and_then(|rest| rest.strip_prefix('/'))
                            .is_some_and(|leaf| !leaf.is_empty() && !leaf.contains('/'))
                            && cfg.input_name == input
                    })
                    .map(|(topic, _)| topic)
                    .collect();
                // Sorted for the same reason `controls` is: a HashMap's order
                // must not decide what a restart arms.
                leaves.sort_unstable();
                for topic in leaves {
                    if self.armed.contains_key(topic) || self.pending.contains_key(topic) {
                        continue;
                    }
                    let handler = &topic_configs[topic];
                    let key = handler_input(handler).map(owned_input);
                    if key.as_ref().is_some_and(|key| claimed.contains(key)) {
                        eprintln!(
                                "   🕰️  [KOMAND TIME] {topic} is the {} arm of {base} and that instrument                                  input is already following the clock from another panel — not arming                                  it a second time (PLAN-1027.01)",
                            input,
                        );
                        continue;
                    }
                    self.pending.insert(topic.clone(), ClockArm::new(topic, tier.word()));
                    if let Some(key) = key {
                        claimed.push(key);
                    }
                    taken += 1;
                }
            }
        }
        taken
    }
}

#[cfg(test)]
mod tests;
