// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The two wire shapes KOMAND reads off the bus.
//!
//! `KomandHandler` is what a GUI frame declares on its `/config` topic: which
//! verb, which command, which converter, plus the per-instance stamps
//! (`target`, `model`, `params`) the orchestrator writes when it builds a panel
//! for a discovered instrument. `IncomingMessage` is one control publishing.
//!
//! Every field carries `#[serde(default)]`, and that is load-bearing: panels
//! are hand-authored and long-lived, so a frame written before a field existed
//! must still parse. A handler that fails to deserialize is a control that
//! silently stops working, which is why mqtt.rs names the parse error.
//!
//! `extra` is flattened rather than typed because the argument values arrive
//! there — sibling `Input/*` widgets are folded in before dispatch, and their
//! names come from the SCPI template, not from this file.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KomandHandler {
    #[serde(default)]
    pub enable: bool,
    #[serde(default)]
    pub komand_type: String, // "set", "rig", "nab", "do"
    #[serde(default)]
    pub sub_path: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub input_name: String,
    #[serde(default)]
    pub converter: String,

    /// A NAB command to fire immediately after this control writes.
    ///
    /// A panel that only ever sends is a panel that drifts. Setting the centre
    /// frequency moves start, stop and span too, and nothing told the GUI — so
    /// the boxes kept showing what the operator last typed rather than what the
    /// instrument is doing. Naming a readback here closes that loop: the write
    /// goes out, then the query, and the reply lands on the device's `/Read`
    /// topic where `komand_readout` widgets are already listening.
    ///
    /// The write queue never drops a query, so the readback cannot be coalesced
    /// away by the next drag sample — it always reflects the value that actually
    /// stuck. Empty means no readback, which stays the default.
    #[serde(default)]
    pub readback: String,

    /// Where this control's SCPI goes — the VISA daemon's Write topic for ONE
    /// instrument (`.../visa/Device/DMM/34401A/Dev3/Write`).
    ///
    /// Stamped per instance by the orchestrator's instruments.rs, so eight
    /// discovered 34401As get eight panels that each drive their own meter.
    /// Absent on hand-authored panels, which fall back to the global publish
    /// topic — historically the only path, and one nothing subscribes to, which
    /// is why panels never actually moved an instrument.
    #[serde(default)]
    pub target: Option<String>,

    /// The instrument model this instance is bound to, so SCPI lookup uses that
    /// model's command table rather than borrowing one.
    ///
    /// Naming no model does not mean "no table" — it means `repository.rs`'s
    /// donor rule answers instead, and what it answers is a property of the
    /// TREE, not of the boot. It was the other way round until PLAN-811.01:
    /// the donor was the first model a `HashMap` happened to yield, and Rust
    /// seeds its hasher per process, so 203 (model, command) pairs on this
    /// bench put different SCPI bytes on the wire between two consecutive
    /// launches of one binary. The donor is now sorted, prefers the asking
    /// model's own device family, and refuses outright when the surviving
    /// donors disagree — so a borrowed command is reproducible, and an
    /// ambiguous one is a refusal a bench engineer can read rather than a
    /// Rigol's syntax arriving at an Agilent on every other boot.
    #[serde(default)]
    pub model: Option<String>,

    /// Constants this panel instance was stamped with, substituted into the
    /// SCPI template before the widget's value goes in: the mainframe slot a
    /// module sits in, a scope channel number — anything fixed for one panel
    /// but different on the next panel built from the same template.
    ///
    /// The command table is per MODEL, and four of the eight 66000A modules on
    /// this bench are 66104As. With no per-instance channel there was nowhere
    /// to put the slot except the table itself, which is why every module
    /// command read `INST:NSEL 1` — one table, eight modules, all of them
    /// addressing slot 1. Stamped by the orchestrator's instruments.rs from
    /// the VISA resource (`gpib7,30,4::INSTR` → `chan = 5`).
    #[serde(default)]
    pub params: std::collections::HashMap<String, String>,

    /// Who is asking, said back on the unit's `/Reply` (`correlation_id`,
    /// ROAD-3684): a panel that asks through KOMAND names itself here (the
    /// OS panel-live loop sends `panel-live:<client>`). Absent: `komand`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingMessage {
    #[serde(default)]
    pub handler: String,
    pub komand_handler: Option<KomandHandler>,
    
    // Optional metadata to identify the target model
    pub model: Option<String>,
    pub device: Option<String>,
    
    /// The GUI topic this press arrived on — the control's address.
    ///
    /// Filled by `mqtt.rs` from the packet, not by the panel, and NOT the
    /// `full_id` the payload carries: that is one random GUID per page load,
    /// stamped identically on every widget in the tab so self-echoes can be
    /// dropped, so it names the browser and never the slider. A refusal has to
    /// say WHICH control it is about, and this topic is the thing a widget
    /// binds to. Empty when the message was not built from a live packet.
    /// PLAN-1113.01.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_topic: String,

    // Capture any additional fields, such as the actual value to set (e.g. hz_value)
    #[serde(flatten)]
    pub extra: Value,
}

/// THE PANEL'S `/config` IS A CONTRACT THIS CRATE CONSUMES (audit 2026-10-30
/// #5). Every `komand_handler` a real panel published, captured off the bus in
/// `captures/komand-capture-all.txt`, must parse, and its key set must be the
/// one `KomandHandler` knows: every field here is `#[serde(default)]`, so a
/// renamed or added panel key would otherwise be dropped in silence.
#[cfg(test)]
mod panel_config_fixture {
    use super::*;
    use std::collections::BTreeSet;

    const CAPTURE: &str = include_str!("../captures/komand-capture-all.txt");

    fn configs() -> Vec<(&'static str, serde_json::Value)> {
        CAPTURE
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter(|(topic, body)| topic.ends_with("/config") && body.contains("\"komand_handler\""))
            .map(|(topic, body)| (topic, serde_json::from_str(body).unwrap_or_else(|e| panic!("{topic}: {e}"))))
            .collect()
    }

    #[test]
    fn every_captured_panel_config_parses_with_exactly_the_known_keys() {
        let found = configs();
        assert!(!found.is_empty(), "the capture holds no panel /config with a komand_handler");
        for (topic, doc) in found {
            let msg: IncomingMessage = serde_json::from_value(doc.clone()).unwrap_or_else(|e| panic!("{topic}: {e}"));
            let handler = msg.komand_handler.unwrap_or_else(|| panic!("{topic}: no komand_handler"));
            assert!(!handler.command.is_empty() && !handler.komand_type.is_empty(), "{topic}");
            let panel: BTreeSet<String> = doc["komand_handler"].as_object().unwrap().keys().cloned().collect();
            let ours: BTreeSet<String> = serde_json::to_value(&handler).unwrap().as_object().unwrap().keys().cloned().collect();
            let unknown: Vec<_> = panel.difference(&ours).collect();
            assert!(unknown.is_empty(), "{topic}: the panel sends keys KomandHandler drops: {unknown:?}");
        }
    }
}
