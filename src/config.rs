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
    /// The closest two refresh queries to one host ever come. See refresh.rs.
    pub refresh_min_gap_ms: u64,
    /// Comma-separated SCPI keyword-prefix paths never re-asked. Empty = the
    /// refresh does not run at all: the safety list is configuration.
    pub refresh_never: String,
    /// THE HOUR (`the_hour.rs`): the `hour_*` keys.
    pub hour: crate::the_hour::Settings,
    /// THE SWEEP RECORDER (`sweep.rs`): the `sweep_*` keys.
    pub sweep: crate::sweep::Settings,
    /// Where the recording goes (`sweep_record_dir`; empty = the log volume).
    pub sweep_record_dir: String,
    pub sweep_record: bool,
    pub sweep_record_max_mb: u64,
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
    let refresh_min_gap_ms = section.get("refresh_min_gap_ms")
        .unwrap_or("1000").trim().parse::<u64>().unwrap_or(1000);
    let refresh_never = section.get("refresh_never").unwrap_or("").to_string();

    // THE HOUR. Absent keys take the law's own numbers (`Settings::default`):
    // on, ten seconds of lead, a self-test at the top of every hour.
    let d = crate::the_hour::Settings::default();
    let flag = |k: &str, dflt: bool| section.get(k).map(|v| v.trim().parse::<bool>().unwrap_or(dflt)).unwrap_or(dflt);
    let secs = |k: &str, dflt_ms: i64| section.get(k)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .map(|v| (v * 1000.0).round() as i64)
        .unwrap_or(dflt_ms);
    let hour = crate::the_hour::Settings {
        enabled: flag("hour_enabled", d.enabled),
        lead_ms: secs("hour_lead_seconds", d.lead_ms).max(1_000),
        boom_ms: secs("hour_boom_seconds", d.boom_ms).max(0),
        self_test: flag("hour_self_test", d.self_test),
        self_test_timeout_ms: secs("hour_self_test_timeout_seconds", d.self_test_timeout_ms).max(1_000),
        self_test_command: section.get("hour_self_test_command").map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()).unwrap_or(d.self_test_command),
        calibration_commands: section.get("hour_calibration_commands")
            .map(|v| v.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect())
            .unwrap_or(d.calibration_commands.clone()),
        after_steps: {
            let names = |k: &str, dflt: Vec<String>| section.get(k)
                .map(|v| v.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect())
                .unwrap_or(dflt);
            let mut steps = vec![
                (secs("hour_reset_seconds", crate::the_hour::RESET_AT_MS).max(0),
                 names("hour_reset_commands", crate::the_hour::reset_commands())),
                (secs("hour_clear_seconds", crate::the_hour::CLEAR_AT_MS).max(0),
                 names("hour_clear_commands", crate::the_hour::clear_commands())),
            ];
            steps.retain(|(_, n)| !n.is_empty()); // an empty list turns that step off
            steps.sort_by_key(|(at, _)| *at);
            steps
        },
    };
    let hour = crate::the_hour::Settings { boom_ms: hour.boom_ms.min(hour.lead_ms), ..hour };

    // THE SWEEP RECORDER. Absent keys take `sweep::Settings::default()` — the
    // N9340B Programmer's Guide spellings; an empty SCPI key turns that step off
    // where it is optional (rbw, sweep time, full span) and stops the recorder
    // where it is not (a table can never match an empty command).
    let sd = crate::sweep::Settings::default();
    let text = |k: &str, dflt: &str| section.get(k).map(|v| v.trim().to_string()).unwrap_or_else(|| dflt.to_string());
    let sweep = crate::sweep::Settings {
        enabled: flag("sweep_enabled", sd.enabled),
        full_span_on_start: flag("sweep_full_span_on_start", sd.full_span_on_start),
        full_span_scpi: text("sweep_full_span_scpi", &sd.full_span_scpi),
        single_scpi: text("sweep_single_scpi", &sd.single_scpi),
        trigger_scpi: text("sweep_trigger_scpi", &sd.trigger_scpi),
        trace_scpi: text("sweep_trace_scpi", &sd.trace_scpi),
        start_scpi: text("sweep_start_scpi", &sd.start_scpi),
        stop_scpi: text("sweep_stop_scpi", &sd.stop_scpi),
        center_scpi: text("sweep_center_scpi", &sd.center_scpi),
        span_scpi: text("sweep_span_scpi", &sd.span_scpi),
        rbw_scpi: text("sweep_rbw_scpi", &sd.rbw_scpi),
        sweep_time_scpi: text("sweep_time_scpi", &sd.sweep_time_scpi),
        unit: text("sweep_unit", &sd.unit),
        pause_ms: secs("sweep_pause_seconds", sd.pause_ms).max(0),
        reply_timeout_ms: secs("sweep_reply_timeout_seconds", sd.reply_timeout_ms).max(1_000),
        retry_ms: secs("sweep_retry_seconds", sd.retry_ms).max(100),
    };
    let sweep_record = flag("sweep_record", true);
    let sweep_record_dir = text("sweep_record_dir", "");
    let sweep_record_max_mb = section.get("sweep_record_max_mb")
        .and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(64).max(1);

    Ok(Config {
        hour,
        sweep,
        sweep_record,
        sweep_record_dir,
        sweep_record_max_mb,
        refresh_seconds,
        refresh_min_gap_ms,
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

    /// A file of its own for every call (ROAD-3780). The name used to be the
    /// body's LENGTH, so the three tests loading "[komand]\nenabled = true\n"
    /// shared one path under cargo's parallel runner: one truncated it while
    /// another read it, and load_config saw no [komand] section.
    fn load(body: &str) -> Config {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("komand-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}.ini", NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&path, body).unwrap();
        let config = load_config(path.to_str().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        config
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
    fn the_hour_keys_are_read_and_default_to_the_law() {
        let c = load("[komand]\nenabled = true\n");
        assert!(c.hour.enabled && c.hour.self_test);
        assert_eq!((c.hour.lead_ms, c.hour.self_test_command.as_str()), (10_000, "Get_Tst"));
        let c = load("[komand]\nhour_enabled = false\nhour_lead_seconds = 20\nhour_boom_seconds = 30\n");
        assert!(!c.hour.enabled);
        assert_eq!((c.hour.lead_ms, c.hour.boom_ms), (20_000, 20_000), "the boom fits inside the lead");
        let shipped = load_config(concat!(env!("CARGO_MANIFEST_DIR"), "/config.ini")).unwrap();
        assert!(shipped.hour.enabled && shipped.hour.self_test);
        assert_eq!(shipped.hour.lead_ms, 10_000, "the owner's ten seconds");
    }

    #[test]
    fn the_sweep_keys_are_read_and_default_to_the_recipe() {
        let c = load("[komand]\nenabled = true\n");
        assert!(c.sweep.enabled && c.sweep.full_span_on_start && c.sweep_record);
        assert_eq!(c.sweep.trigger_scpi, ":INITiate:IMMediate;*OPC?");
        assert_eq!((c.sweep.pause_ms, c.sweep_record_max_mb), (0, 64));
        let c = load("[komand]\nsweep_enabled = false\nsweep_pause_seconds = 0.25\nsweep_full_span_on_start = false\nsweep_rbw_scpi =\n");
        assert!(!c.sweep.enabled && !c.sweep.full_span_on_start);
        assert_eq!((c.sweep.pause_ms, c.sweep.rbw_scpi.as_str()), (250, ""));
        let shipped = load_config(concat!(env!("CARGO_MANIFEST_DIR"), "/config.ini")).unwrap();
        assert!(shipped.sweep.enabled, "the owner wants it going hard");
    }

    #[test]
    fn the_shipped_config_listens_where_the_gui_publishes() {
        let c = load_config(concat!(env!("CARGO_MANIFEST_DIR"), "/config.ini")).unwrap();
        assert_eq!(c.topic_listen, apkaudio_contracts::topics::gui_wildcard());
    }
}
