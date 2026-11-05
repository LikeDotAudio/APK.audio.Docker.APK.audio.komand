// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! THE RECORDING of every sweep (`sweep.rs`): one NDJSON line per sweep — the
//! very `SpectrumSweep` document retained on the bus — in one file per device
//! per run, on the bench-wide log volume.
//!
//! WHERE. `sweep_record_dir` in config.ini; empty means `$APKAUDIO_LOG_DIR/
//! Spectrum-Sweeps` — inside NODE.BareMetal that is `/logs/Node-BareMetal`,
//! the `apk-audio-logs` volume DATABASE.volume.Log-STORAGE binds onto the
//! checkout's `Documentation/LOGS` (Documentation/LOGS/INDEX.md: the one place
//! a log file may land). With neither, `$APKAUDIO_REPO/Documentation/LOGS/
//! komand/Spectrum-Sweeps`; with none of the three, nothing is recorded and
//! the agent says so once.
//!
//! WHICH FILE. `<dir>/<dev>/<run>_<hour>_<part>.ndjson`: `run` is when this
//! agent started (one run = one process), `hour` the UTC hour of the line, and
//! `part` counts size rotations inside one hour. A new hour is a new file —
//! which is also where THE HOUR's pause falls, so a file never spans a boom.
//! A file past `sweep_record_max_mb` is closed and the next part opened.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct Recorder {
    dir: Option<PathBuf>,
    max_bytes: u64,
    run: String,
    open: BTreeMap<String, Open>,
}

struct Open {
    hour: String,
    part: u32,
    path: PathBuf,
    bytes: u64,
}

/// `2026-11-05T14:12:03.412Z` → `2026-11-05T14` (the UTC hour, from the ISO stamp).
fn hour_of(iso: &str) -> String {
    iso.get(..13).unwrap_or(iso).to_string()
}

/// A path-safe spelling of a stamp or device segment.
fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect()
}

/// Where the recording goes, from the config key and the environment.
pub fn resolve_dir(configured: &str, log_dir: Option<String>, repo: Option<String>) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        return Some(PathBuf::from(configured));
    }
    if let Some(d) = log_dir.filter(|d| !d.trim().is_empty()) {
        return Some(Path::new(&d).join("Spectrum-Sweeps"));
    }
    repo.filter(|r| !r.trim().is_empty())
        .map(|r| Path::new(&r).join("Documentation/LOGS/komand/Spectrum-Sweeps"))
}

impl Recorder {
    /// `run_iso`: when this agent started.
    pub fn new(dir: Option<PathBuf>, max_mb: u64, run_iso: &str) -> Self {
        Recorder { dir, max_bytes: max_mb.max(1) * 1024 * 1024, run: format!("run-{}", run_iso.get(..19).unwrap_or(run_iso).replace(['-', ':'], "")), open: BTreeMap::new() }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Append one sweep document for `device` (its base topic); `ts` its ISO stamp.
    /// `Ok(path)` is the file the line went to.
    pub fn record(&mut self, device: &str, ts: &str, line: &str) -> Result<PathBuf, String> {
        let Some(dir) = self.dir.clone() else { return Err("no recording directory".into()) };
        let dev = safe(device.rsplit('/').next().unwrap_or(device));
        let hour = hour_of(ts);
        let need = line.len() as u64 + 1;
        let max = self.max_bytes;
        let run = self.run.clone();
        let open = self.open.entry(dev.clone()).or_insert_with(|| Open { hour: String::new(), part: 0, path: PathBuf::new(), bytes: 0 });
        if open.hour != hour || (open.bytes > 0 && open.bytes + need > max) {
            open.part = if open.hour == hour { open.part + 1 } else { 1 };
            open.hour = hour.clone();
            let folder = dir.join(&dev);
            std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            open.path = folder.join(format!("{run}_{}_{:03}.ndjson", safe(&hour), open.part));
            open.bytes = std::fs::metadata(&open.path).map(|m| m.len()).unwrap_or(0);
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&open.path)
            .map_err(|e| format!("{}: {e}", open.path.display()))?;
        f.write_all(line.as_bytes()).and_then(|_| f.write_all(b"\n"))
            .map_err(|e| format!("{}: {e}", open.path.display()))?;
        open.bytes += need;
        Ok(open.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("komand-sweep-record-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    const DEV: &str = "APK.audio/System/Protocols/visa/Device/Spectrum/N9340B/DevCN03480580";

    #[test]
    fn the_directory_is_the_key_then_the_log_volume_then_the_checkout() {
        assert_eq!(resolve_dir("/x", Some("/logs/Node-BareMetal".into()), None), Some(PathBuf::from("/x")));
        assert_eq!(resolve_dir("", Some("/logs/Node-BareMetal".into()), Some("/r".into())),
                   Some(PathBuf::from("/logs/Node-BareMetal/Spectrum-Sweeps")));
        assert_eq!(resolve_dir("", None, Some("/r".into())),
                   Some(PathBuf::from("/r/Documentation/LOGS/komand/Spectrum-Sweeps")));
        assert_eq!(resolve_dir(" ", None, None), None);
    }

    #[test]
    fn every_sweep_is_a_line_and_a_new_hour_is_a_new_file() {
        let d = scratch("hour");
        let mut r = Recorder::new(Some(d.clone()), 64, "2026-11-05T14:00:07.000Z");
        let a = r.record(DEV, "2026-11-05T14:12:03.412Z", r#"{"sweep":1}"#).unwrap();
        let b = r.record(DEV, "2026-11-05T14:12:03.900Z", r#"{"sweep":2}"#).unwrap();
        assert_eq!(a, b);
        assert!(a.starts_with(d.join("DevCN03480580")));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "{\"sweep\":1}\n{\"sweep\":2}\n");
        let c = r.record(DEV, "2026-11-05T15:00:11.000Z", r#"{"sweep":3}"#).unwrap();
        assert_ne!(a, c, "the hour rotates");
        assert!(c.to_string_lossy().contains("2026-11-05T15"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_full_file_rotates_to_the_next_part() {
        let d = scratch("size");
        let mut r = Recorder::new(Some(d.clone()), 1, "2026-11-05T14:00:07.000Z");
        let big = "x".repeat(700 * 1024);
        let a = r.record(DEV, "2026-11-05T14:01:00.000Z", &big).unwrap();
        let b = r.record(DEV, "2026-11-05T14:01:01.000Z", &big).unwrap();
        assert_ne!(a, b);
        assert!(a.to_string_lossy().ends_with("_001.ndjson") && b.to_string_lossy().ends_with("_002.ndjson"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_directory_records_nothing() {
        let mut r = Recorder::new(None, 64, "2026-11-05T14:00:07.000Z");
        assert!(r.record(DEV, "2026-11-05T14:01:00.000Z", "{}").is_err());
    }
}
