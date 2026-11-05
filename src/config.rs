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
    /// The filter the agent subscribes to for GUI controls (`/config` handlers
    /// and their values). Defaults to `apkaudio_contracts::topics::gui_wildcard()`.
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
    /// Re-ask every answered, side-effect-free query this often. 0 = never.
    /// See refresh.rs.
    pub refresh_seconds: u64,
    /// Comma-separated SCPI keyword-prefix paths never re-asked. Empty = the
    /// refresh does not run at all: the safety list is configuration.
    pub refresh_never: String,
}

pub fn load_config(path: &str) -> Result<Config, Box<dyn Error>> {
    let conf = Ini::load_from_file(path)?;
    let section = conf.section(Some("komand")).ok_or("Missing [komand] section in config.ini")?;
    
    let enabled = section.get("enabled").unwrap_or("false").parse::<bool>().unwrap_or(false);
    // Defaults from the contract (audit #6), not hand-spelled: the protocols
    // family builds `System/Protocols/komand[/pub|/ignore]`.
    let proto = |path: &[&str]| apkaudio_contracts::topics::protocols("komand", path)
        .expect("constant segments are legal topic levels");
    let topic = section.get("topic").map(str::to_string).unwrap_or_else(|| proto(&[]));
    let topic_listen = section.get("topic_listen").map(str::to_string)
        .unwrap_or_else(apkaudio_contracts::topics::gui_wildcard);
    let topic_publish = section.get("topic_publish").map(str::to_string).unwrap_or_else(|| proto(&["pub"]));
    let topic_ignore = section.get("topic_ignore").map(str::to_string).unwrap_or_else(|| proto(&["ignore"]));
    let prefer_short_scpi = section.get("prefer_short_scpi")
        .unwrap_or("false").parse::<bool>().unwrap_or(false);
    let utc_offset_minutes = section.get("utc_offset_minutes")
        .unwrap_or("0").parse::<i64>().unwrap_or(0);

    let refresh_seconds = section.get("refresh_seconds")
        .unwrap_or("0").trim().parse::<u64>().unwrap_or(0);
    let refresh_never = section.get("refresh_never").unwrap_or("").to_string();

    Ok(Config {
        refresh_seconds,
        refresh_never,
        enabled,
        topic,
        topic_listen,
        topic_publish,
        topic_ignore,
        prefer_short_scpi,
        utc_offset_minutes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(body: &str) -> Config {
        let dir = std::env::temp_dir().join(format!("komand-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.ini", body.len()));
        std::fs::write(&path, body).unwrap();
        load_config(path.to_str().unwrap()).unwrap()
    }

    #[test]
    fn topic_listen_defaults_to_the_contracts_gui_wildcard() {
        let c = load("[komand]\nenabled = true\n");
        assert_eq!(c.topic_listen, apkaudio_contracts::topics::gui_wildcard());
    }

    #[test]
    fn topic_listen_is_read_from_the_file() {
        let c = load("[komand]\ntopic_listen = APK.audio/Gui/Bench/#\n");
        assert_eq!(c.topic_listen, "APK.audio/Gui/Bench/#");
    }

    /// The manifest the binary compiles in parses, names its loopback port
    /// (NODE.BareMetal agents.json `komand` must say the same 8235) and lists
    /// every key of config.ini's [komand] (ROAD-3478).
    #[test]
    fn the_compiled_in_manifest_parses_and_reads_every_config_key() {
        let manifest = apkaudio_contracts::embedded_manifest!().expect("agent.toml parses");
        assert_eq!(manifest.name, "komand");
        assert_eq!(manifest.telemetry_port, 8235);
        let config = apk_plugin_runner::ini_to_json(include_str!("../config.ini"));
        let keys: Vec<&str> = config["komand"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(manifest.unread_config_keys(keys), Some(0), "a [komand] key nothing reads");
    }

    #[test]
    fn the_shipped_config_listens_where_the_gui_publishes() {
        let c = load_config(concat!(env!("CARGO_MANIFEST_DIR"), "/config.ini")).unwrap();
        assert_eq!(c.topic_listen, apkaudio_contracts::topics::gui_wildcard());
    }
}
