// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! RIG — configure the system: the multi-argument verb.
//!
//! `APPLy:SINusoid <freq>, <amp>, <offset>` is one press and three sibling
//! widgets, so RIG depends more than any other verb on every placeholder being
//! filled from the folded-in `Input/*` values. Filling one and sending the rest
//! verbatim is a syntax error the panel has no way to show you, which is why
//! templates carrying multi-argument commands were never bound to anything.
//!
//! Publishes the correlation envelope when the payload carries a `full_id`, so
//! a reply can be matched to the press that caused it, and fires the control's
//! declared readback afterwards.

use crate::mqtt::Publisher;
use crate::config::Config;
use crate::models::IncomingMessage;
use crate::converters;
use crate::repository::KomandRepository;

/// Handles the RIG (System Configuration) construct
pub async fn handle(client: &impl Publisher, config: &Config, msg: &IncomingMessage, repo: &KomandRepository) {
    let komand = msg.komand_handler.as_ref().unwrap();
    eprintln!("   ⚙️ [KOMAND RIG] Handling RIG command: {}", komand.command);
    
    let raw_val = msg.extra.get("value").or_else(|| msg.extra.get(&komand.input_name));
    let converted_val = converters::apply_converter(&komand.converter, raw_val);
    
    // The instance's own model wins — see verbs::target_model.
    let target_model = super::target_model(msg, komand);
    let target_model = target_model.as_str();
    let template = match repo.get_scpi_form(target_model, &komand.command, config.prefer_short_scpi) {
        Ok(t) => t,
        Err(why) => {
            // On the bus, not only on stderr — see verbs::refuse.
            super::refuse(client, config, "RIG", &komand.command, target_model,
                          why.into(), Some(msg.source_topic.as_str())).await;
            return;
        }
    };

    // Per-instance constants first (see verbs::apply_params), then the value.
    let mut scpi_command = super::apply_params(&template, komand);
    // Every placeholder, not just one — see verbs::fill_placeholders. RIG
    // commands are the multi-argument ones by nature (APPLy:SINusoid takes
    // frequency, amplitude and offset together), so this verb is the one that
    // could never work before.
    scpi_command = match super::fill_placeholders(&scpi_command, msg, komand, &converted_val) {
        Ok(filled) => filled,
        Err(missing) => {
            // RIG is the multi-argument verb, so this is the refusal it hits
            // most, and the one the panel most needs named: the missing
            // placeholder IS the sibling widget that did not arrive.
            super::refuse(client, config, "RIG", &komand.command, target_model,
                          super::Refusal::Unfilled(&missing), Some(msg.source_topic.as_str())).await;
            return;
        }
    };

    let scpi_string = scpi_command;
    eprintln!("   📡 [KOMAND MQTT] ⮞ TX SCPI (Model: {}): {}", target_model, scpi_string);

    let payload = if let Some(cid) = msg.extra.get("full_id").and_then(|v| v.as_str()) {
        serde_json::json!({
            "correlation_id": cid,
            "command": scpi_string
        }).to_string()
    } else {
        scpi_string.clone()
    };

    super::dispatch(client, config, komand, &scpi_string, &payload, "RIG").await;

    // Close the loop: ask what actually stuck (see KomandHandler::readback).
    super::dispatch_readback(client, config, komand, repo, target_model,
                             Some(msg.source_topic.as_str())).await;
}
