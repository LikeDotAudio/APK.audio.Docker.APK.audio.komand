// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The `[komand]` section of `config.ini`, and the defaults that stand in for it.
//!
//! Owns nothing but the read. Every field has a default so a missing or partial
//! file starts the agent rather than stopping it, and the topic strings spelled
//! out here are what the bus expects — move them with the bus, not alone.
//!
//! `enabled` defaults to FALSE: an agent that cannot read its own configuration
//! must not conclude it is in charge of the instruments. `prefer_short_scpi`
//! defaults to false too, because the long form is what the command tables were
//! swept as and what a log stays readable in.

use ini::Ini;
use std::error::Error;

pub struct Config {
    pub enabled: bool,
    pub topic: String,
    #[allow(dead_code)]
    pub topic_listen: String,
    pub topic_publish: String,
    pub topic_ignore: String,
    /// Send the short-form spelling of a command where the table carries one.
    /// The 6060B manual: *"The short form provides the fastest program
    /// execution."* Off by default — the long form is what the tables were
    /// swept as and what a log is readable in.
    pub prefer_short_scpi: bool,
    /// Minutes east of UTC for the TIME OF DAY generator preset (PLAN-458.01).
    ///
    /// Zero, and therefore UTC, unless somebody says otherwise. There is no
    /// guess to be made here: this crate carries no tz database — the rule for
    /// `apkaudio-contracts` is serde and serde_json only, and it holds one step
    /// down for the same reason — and a wrong offset is a generator confidently
    /// announcing the wrong hour, which is worse than one announcing UTC. The
    /// agent logs which it is using on the first arm.
    pub utc_offset_minutes: i64,
}

pub fn load_config(path: &str) -> Result<Config, Box<dyn Error>> {
    let conf = Ini::load_from_file(path)?;
    let section = conf.section(Some("komand")).ok_or("Missing [komand] section in config.ini")?;
    
    let enabled = section.get("enabled").unwrap_or("false").parse::<bool>().unwrap_or(false);
    let topic = section.get("topic").unwrap_or("APK.audio/System/Protocols/komand").to_string();
    let topic_listen = section.get("topic_listen").unwrap_or("APK.audio/System/Protocols/komand/sub").to_string();
    let topic_publish = section.get("topic_publish").unwrap_or("APK.audio/System/Protocols/komand/pub").to_string();
    let topic_ignore = section.get("topic_ignore").unwrap_or("APK.audio/System/Protocols/komand/ignore").to_string();
    let prefer_short_scpi = section.get("prefer_short_scpi")
        .unwrap_or("false").parse::<bool>().unwrap_or(false);
    let utc_offset_minutes = section.get("utc_offset_minutes")
        .unwrap_or("0").parse::<i64>().unwrap_or(0);

    Ok(Config {
        enabled,
        topic,
        topic_listen,
        topic_publish,
        topic_ignore,
        prefer_short_scpi,
        utc_offset_minutes,
    })
}
