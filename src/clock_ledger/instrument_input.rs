// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Which instrument input a write lands on — the `(target, command, input)`
//! key and the three ways of reading it. Nothing else.

use crate::models::IncomingMessage;

/// WHICH INSTRUMENT INPUT A WRITE LANDS ON — the VISA `Write` topic, the command
/// sent on it, and the placeholder the value fills. Two controls agreeing on all
/// three are the same knob on the same box, whatever panel drew them and
/// whatever GUI topic they arrived under.
///
/// `None` when the write carries no `komand_handler`, or a handler with no
/// `target`. Such an arm cannot be attributed to an instrument, so it displaces
/// nothing and is displaced by nothing — it stays keyed by its topic alone,
/// exactly as every arm was before PLAN-1027.01.
///
/// The three fields are the ones `Generator.json` duplicates verbatim across the
/// two panels; `converter` and `readback` are deliberately not in the key,
/// because two panels disagreeing about those are still writing one knob and the
/// second arm's whole message is what gets replayed anyway.
pub(super) fn instrument_input(msg: &IncomingMessage) -> Option<(&str, &str, &str)> {
    handler_input(msg.komand_handler.as_ref()?)
}

/// The same three fields taken straight off a cached `/config`, for the connect
/// path — which knows the handler for a control long before any write for it
/// exists.
pub(super) fn handler_input(handler: &crate::models::KomandHandler) -> Option<(&str, &str, &str)> {
    let target = handler.target.as_deref()?;
    Some((target, handler.command.as_str(), handler.input_name.as_str()))
}

/// An owned copy of an input key, for the two call sites that have to hold one
/// across a mutation of the maps it was read from.
pub(super) fn owned_input(key: (&str, &str, &str)) -> (String, String, String) {
    (key.0.to_string(), key.1.to_string(), key.2.to_string())
}

/// The same question asked of a ledger entry read back off the bus, whose write
/// is still an un-deserialised snapshot. A snapshot this build cannot read is
/// `None` — the same answer a missing handler gets, and for the same reason.
pub(super) fn snapshot_instrument_input(message: &serde_json::Value) -> Option<(String, String, String)> {
    let msg: IncomingMessage = serde_json::from_value(message.clone()).ok()?;
    instrument_input(&msg).map(owned_input)
}
