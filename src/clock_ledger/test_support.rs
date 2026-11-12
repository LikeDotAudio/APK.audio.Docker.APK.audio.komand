// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Test fixtures shared by the clock ledger's test modules. Compiled only
//! under `cfg(test)`.

use crate::models::IncomingMessage;
use std::collections::HashMap;

pub(super) fn msg(word: &str) -> IncomingMessage {
    IncomingMessage {
        handler: String::new(),
        komand_handler: None,
        model: None,
        device: None,
        source_topic: String::new(),
        extra: serde_json::json!({ "value": word }),
    }
}

/// A write that names an instrument input, the way both panels' copies of
/// `Generator.json` do — identical handler, different GUI topic.
pub(super) fn msg_for(word: &str, target: &str, command: &str, input: &str) -> IncomingMessage {
    IncomingMessage {
        komand_handler: Some(crate::models::KomandHandler {
            enable: true,
            komand_type: "set".to_string(),
            sub_path: String::new(),
            command: command.to_string(),
            input_name: input.to_string(),
            converter: String::new(),
            readback: String::new(),
            target: Some(target.to_string()),
            model: Some("33500B".to_string()),
            params: Default::default(),
            asker: None,
        }),
        ..msg(word)
    }
}

pub(super) const GEN1: &str = "APK.audio/System/Protocols/visa/Device/GEN/33500B/Dev1/Write";
pub(super) const INSTRUMENTS: &str =
    "APK.audio/Gui/Gui_Frames/1_Instruments/left_100/3_Generator/33500B_Dev1/0_output/Time_Of_Day";
pub(super) const CONSOLE: &str =
    "APK.audio/Gui/Gui_Frames/7_Device_Consoles/33500B_Dev1/0_output/Time_Of_Day";

pub(super) fn handler() -> crate::models::KomandHandler {
    crate::models::KomandHandler {
        enable: true,
        komand_type: "set".to_string(),
        sub_path: String::new(),
        command: "Set_Frequency".to_string(),
        input_name: "freq".to_string(),
        converter: "khz_to_hz".to_string(),
        readback: "Get_Frequency".to_string(),
        target: None,
        model: None,
        params: Default::default(),
        asker: None,
    }
}

pub(super) fn values(pairs: &[(&str, serde_json::Value)]) -> HashMap<String, serde_json::Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

pub(super) fn shape_handler() -> crate::models::KomandHandler {
    crate::models::KomandHandler {
        command: "Set_Function_Shape".to_string(),
        input_name: "shape".to_string(),
        converter: String::new(),
        readback: "Get_Function_Shape".to_string(),
        ..handler()
    }
}

/// The handler both panels' copies of `Generator.json` carry for GEN1's
/// frequency — byte-identical, which is what makes two GUI topics one
/// instrument input.
pub(super) fn gen1_handler() -> crate::models::KomandHandler {
    crate::models::KomandHandler {
        enable: true,
        komand_type: "set".to_string(),
        sub_path: String::new(),
        command: "Set_Frequency".to_string(),
        input_name: "freq".to_string(),
        converter: String::new(),
        readback: String::new(),
        target: Some(GEN1.to_string()),
        model: Some("33500B".to_string()),
        params: Default::default(),
        asker: None,
    }
}
