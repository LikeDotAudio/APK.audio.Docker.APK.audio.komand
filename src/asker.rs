// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! WHO ASKED (ROAD-3684). PLUGIN.VISA's `/Write` takes
//! `{"command", "correlation_id"}` and says the id back on every `/Reply` of
//! that job (ROAD-3616, write_daemon/envelope.rs). Certify, the instrument page
//! and the recorder already sent one; KOMAND did not, so its own askers — the
//! hour's self-test and the sweep recorder — claimed a `/Reply` by its command
//! text, and Certify's `*TST?` (or anyone's `:SWE:POIN?`) on the same unit was
//! taken as theirs.
//!
//! Every KOMAND write to a VISA unit now carries its asker's id, and the hour
//! and the sweep take only a `/Reply` that says their own. The id names the
//! ASKER, not the press: the plugin folds a byte-identical pending query, so
//! one asker's repeats still fold while two askers' are two jobs. A panel that
//! asks through KOMAND (the OS panel-live loop) names itself in its handler's
//! `asker`; a press that names nobody is `komand`.
//!
//! A reading is still published from EVERY `/Reply` KOMAND can attribute,
//! whoever asked: a reading is the unit's state, and that is true whoever
//! asked for it.

use serde_json::{json, Value};

/// A control press with no asker of its own.
pub const KOMAND: &str = "komand";
/// The hour's self-test (the_hour.rs).
pub const HOUR: &str = "komand:hour";
/// The sweep recorder (sweep.rs).
pub const SWEEP: &str = "komand:sweep";
/// The re-asks while recording (refresh.rs).
pub const REFRESH: &str = "komand:refresh";

/// Is `topic` a VISA unit's `…/visa/Device/<Family>/<Model>/<Dev>/Write`?
/// Only that daemon reads the envelope; any other target gets the bare SCPI.
pub fn is_visa_write(topic: &str) -> bool {
    let Some((_, rest)) = topic.split_once("/Protocols/visa/Device/") else { return false };
    let parts: Vec<&str> = rest.split('/').collect();
    parts.len() == 4 && parts[3] == apkaudio_contracts::topics::DEVICE_WRITE_LEAF && parts[..3].iter().all(|p| !p.is_empty())
}

/// What to publish on `topic` for `scpi` asked by `asker`.
pub fn write_payload(topic: &str, scpi: &str, asker: &str) -> Vec<u8> {
    if is_visa_write(topic) && !asker.is_empty() {
        json!({"command": scpi, "correlation_id": asker}).to_string().into_bytes()
    } else {
        scpi.as_bytes().to_vec()
    }
}

/// Is this `/Reply` envelope `asker`'s own answer?
pub fn is_mine(reply: &Value, asker: &str) -> bool {
    reply.get("correlation_id").and_then(Value::as_str) == Some(asker)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = "APK.audio/System/Protocols/visa/Device/DMM/34401A/DevttyUSB0/Write";

    #[test]
    fn a_visa_write_carries_its_asker_and_any_other_target_the_bare_scpi() {
        let doc: Value = serde_json::from_slice(&write_payload(W, ":READ?", HOUR)).unwrap();
        assert_eq!(doc, json!({"command": ":READ?", "correlation_id": "komand:hour"}));
        assert_eq!(write_payload("APK.audio/System/Protocols/chromecast/Device/X/Write", "play", KOMAND), b"play");
        assert_eq!(write_payload("APK.audio/Gui/Komands/publish", "*IDN?", KOMAND), b"*IDN?");
        assert!(!is_visa_write("APK.audio/System/Protocols/visa/Device/DMM/34401A/Write"));
        assert!(!is_visa_write("APK.audio/System/Protocols/visa/Device/DMM/34401A/Dev1/Reply"));
    }

    #[test]
    fn a_reply_is_mine_only_when_it_says_my_id() {
        assert!(is_mine(&json!({"command": "*TST?", "raw": "0", "correlation_id": "komand:hour"}), HOUR));
        assert!(!is_mine(&json!({"command": "*TST?", "raw": "0", "correlation_id": "gui-certificate-4-1"}), HOUR));
        assert!(!is_mine(&json!({"command": "*TST?", "raw": "0"}), HOUR), "a bare /Write's answer is nobody's in particular");
    }
}
