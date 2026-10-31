// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! SET — write a component parameter, then ask what actually stuck.
//!
//! The verb whose payload IS the value: a converter runs over it, and both
//! edges of a control are legitimate because `false` is a thing to send. That
//! is what separates it from DO and NAB upstream in mqtt.rs.
//!
//! Owns one fallback nothing else has. A boolean SET whose command is absent
//! resolves to the `_ON`/`_OFF` pair, because not every instrument spells a
//! toggle as one parameterised command. Strictly after an exact miss, and only
//! for a genuinely boolean payload — no command that resolves today can be
//! re-routed by it.

use crate::mqtt::Publisher;
use crate::config::Config;
use crate::models::IncomingMessage;
use crate::converters;
use crate::repository::KomandRepository;

/// Handles the SET (Component Parameters) construct
/// Used for channel-specific settings like Vertical Scale or Offset.
pub async fn handle(client: &impl Publisher, config: &Config, msg: &IncomingMessage, repo: &KomandRepository) {
    let komand = msg.komand_handler.as_ref().unwrap();
    eprintln!("   ⚙️ [KOMAND SET] Handling SET command: {}", komand.command);
    
    // Extract the raw value based on 'value' (standard UI payload) or input_name
    let raw_val = msg.extra.get("value").or_else(|| msg.extra.get(&komand.input_name));
    
    // Apply the converter (if any)
    let converted_val = converters::apply_converter(&komand.converter, raw_val);
    
    // Lookup SCPI template. The instance's own model wins — see verbs::target_model.
    let target_model = super::target_model(msg, komand);
    let target_model = target_model.as_str();
    let template = match repo.get_scpi_form(target_model, &komand.command, config.prefer_short_scpi) {
        Ok(t) => t,
        // A boolean SET may name a command that exists only as an _ON/_OFF pair.
        //
        // Not every instrument spells a toggle as one parameterised command. The
        // N9340B's preamp is `:POWer:GAIN ON` and `:POWer:GAIN OFF` — two
        // zero-arg DO entries, no `<value>` anywhere — while the panel publishes
        // the single command `Set_Power_Gain` carrying value ON. Direct lookup
        // misses, and before this the toggle just logged "not found" on every
        // press: the button moved, the preamp never did.
        //
        // Strictly a fallback: it runs only after the exact name misses, so no
        // command that resolves today can be re-routed by it, and it only fires
        // when the payload is genuinely boolean. Anything else still errors.
        Err(why) => {
            let resolved = converters::as_bool(&converted_val)
                .or_else(|| raw_val.and_then(converters::as_bool))
                .and_then(|on| {
                    let paired = format!("{}_{}", komand.command, if on { "ON" } else { "OFF" });
                    // The pair's own refusal is DISCARDED on purpose: the fault
                    // reported below is the one the panel published, under the
                    // name it published, and `Set_Power_Gain_ON` being undeclared
                    // is not a finding about `Set_Power_Gain`.
                    repo.get_scpi_form(target_model, &paired, config.prefer_short_scpi)
                        .ok()
                        .map(|t| (paired, t))
                });
            match resolved {
                Some((paired, t)) => {
                    eprintln!("   🔀 [KOMAND SET] '{}' is an ON/OFF pair on {} — resolved to '{}'",
                              komand.command, target_model, paired);
                    t
                }
                None => {
                    // On the bus, not only on stderr — see verbs::refuse. The
                    // ON/OFF fallback missing too means the plain name never
                    // resolved, so the refusal is reported under the name the
                    // panel actually published.
                    super::refuse(client, config, "SET", &komand.command, target_model,
                                  why.into(), Some(msg.source_topic.as_str())).await;
                    return;
                }
            }
        }
    };

    // Per-instance constants first (see verbs::apply_params), then the value.
    let mut scpi_command = super::apply_params(&template, komand);
    // Every placeholder, not just one — see verbs::fill_placeholders.
    scpi_command = match super::fill_placeholders(&scpi_command, msg, komand, &converted_val) {
        Ok(filled) => filled,
        Err(missing) => {
            super::refuse(client, config, "SET", &komand.command, target_model,
                          super::Refusal::Unfilled(&missing), Some(msg.source_topic.as_str())).await;
            return;
        }
    };
    
    eprintln!("   📡 [KOMAND MQTT] ⮞ TX SCPI (Model: {}): {}", target_model, scpi_command);

    // SET has no correlation envelope of its own, so both destinations carry
    // the same raw command.
    super::dispatch(client, config, komand, &scpi_command, &scpi_command, "SET").await;

    // Close the loop: ask what actually stuck (see KomandHandler::readback).
    super::dispatch_readback(client, config, komand, repo, target_model,
                             Some(msg.source_topic.as_str())).await;
}
