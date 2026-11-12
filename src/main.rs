// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The KOMAND binary: one entry point, two jobs.
//!
//! With NO subcommand this starts the agent — the MQTT client that translates
//! GUI intent into vendor SCPI — which is the `komand` entry in
//! `PODS/POD.THICK/NODE.BareMetal/SRC/agents.json`, started by the supervisor.
//! With a subcommand it runs one build-time tool over the command
//! tables and exits with that tool's code, so `tools/` could be added without
//! changing how anything starts the agent.
//!
//! The definition tree is never a hard-coded path: `KOMAND_REPO_PATH` wins,
//! else walk up to the first directory holding `_komand/` (`tools::komand_root`). The config path is relative, so the
//! agent reads the `config.ini` of wherever it was launched from.

mod config;
mod mqtt;
mod verbs;
mod models;
mod converters;
mod repository;
mod readings;
mod refresh;
mod time_of_day;
mod the_hour;
mod clock_ledger;
mod tools;
mod self_test;
mod sweep;
mod asker;
mod sweep_record;

use clap::{Parser, Subcommand};
use log::{info, error};
use std::sync::Arc;

/// The KOMAND agent, plus the build-time tooling over its command tables.
///
/// With no subcommand this starts the agent, which is what the BareMetal
/// supervisor launches — so the tools could be added without changing how
/// anything runs it.
#[derive(Parser)]
#[command(name = "apkaudio-komand", about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Check the command tables against their own invariants.
    CheckTables {
        /// Exit 1 on any finding.
        #[arg(long)]
        strict: bool,
        /// Write {model: command count} and exit.
        #[arg(long, value_name = "FILE")]
        snapshot: Option<String>,
        /// Fail if any model lost commands since that snapshot.
        #[arg(long, value_name = "FILE")]
        against: Option<String>,
    },
    /// Point each known device at its command table.
    BuildLinks {
        /// Report drift without writing; exit 1 if stale.
        #[arg(long)]
        check: bool,
    },
    /// Rewrite every commands_tree.md from its table.
    BuildTrees {
        /// Report drift without writing; exit 1 if stale.
        #[arg(long)]
        check: bool,
    },
    /// Rewrite Instruments/_komand/CommandList.csv and .xlsx from the tables.
    BuildList {
        /// Report drift without writing; exit 1 if stale.
        #[arg(long)]
        check: bool,
    },
    /// Cross-reference panel controls against the command vocabulary.
    Crossref {
        /// Instrument type (default: all).
        type_name: Option<String>,
        /// Full per-control tables.
        #[arg(long, short)]
        verbose: bool,
        /// Print komand_handler stubs.
        #[arg(long)]
        emit: bool,
    },
}

#[tokio::main]
async fn main() {
    // Initialize logging for anything we didn't manually port to println
    env_logger::init();

    // Tooling runs and exits; only the no-subcommand path starts the agent.
    if let Some(command) = Cli::parse().command {
        let code = match command {
            Command::CheckTables { strict, snapshot, against } => {
                tools::validate::run(strict, snapshot, against)
            }
            Command::BuildLinks { check } => tools::links::run(check),
            Command::BuildTrees { check } => tools::trees::run(check),
            Command::BuildList { check } => tools::list::run(check),
            Command::Crossref { type_name, verbose, emit } => {
                tools::crossref::run(type_name, verbose, emit)
            }
        };
        std::process::exit(code);
    }

    eprintln!("🚀 [AGENT] Launching Native KOMAND Agent...");

    // Load KOMAND configuration
    let app_config = match config::load_config("config.ini") {
        Ok(c) => c,
        Err(e) => {
            error!("Failed to load config: {}", e);
            return;
        }
    };

    if !app_config.enabled {
        info!("Komand protocol is disabled in config. Exiting.");
        return;
    }

    // THE LOOPBACK TELEMETRY (ROAD-3478): GET /status and GET /telemetry on
    // 127.0.0.1 at agent.toml's port (8235; agents.json `komand` names the same
    // one), served by apk-plugin-runner's loopback — the same document every
    // plugin serves. `running` until the first executed press or attributed
    // reply (mqtt.rs), `serving` after. A taken port is said on stderr and
    // komand runs on; the supervisor then reads `unknown`, which is the truth.
    apk_plugin_runner::__declare_manifest!("agent.toml");
    let config_text = std::fs::read_to_string("config.ini").unwrap_or_default();
    apk_plugin_runner::loopback::start("komand", &apk_plugin_runner::ini_to_json(&config_text));

    // Load the KOMAND Repository. Phase 0 item 1: never a hard-coded path —
    // KOMAND_REPO_PATH wins, else walk up from cwd until the tree is found, so
    // the agent works from apkaudio-komand/, APK:BareMetal/backend/, or the repo root.
    let repo_path = std::env::var("KOMAND_REPO_PATH").unwrap_or_else(|_| {
        find_komand_tree().unwrap_or_else(|| {
            error!("KOMAND tree not found from cwd; set KOMAND_REPO_PATH. Loading zero definitions.");
            String::from("Instruments")
        })
    });
    info!("KOMAND repository path: {}", repo_path);
    let repo = Arc::new(repository::KomandRepository::new(&repo_path));

    // Start the MQTT client loop which acts as the hub
    if let Err(e) = mqtt::start_mqtt_client(app_config, repo).await {
        error!("MQTT client encountered a fatal error: {:?}", e);
        apk_plugin_runner::loopback::fatal(format!("MQTT client: {e:?}"));
    }
}

/// Walk up from the current directory looking for the KOMAND definition tree.
///
/// The same walk the tools use, not a second copy of it: this one knew only the
/// bare `Instruments`, so on a checkout — where the tree is the data stack
/// beside this crate — the agent loaded zero
/// definitions while every subcommand of the same binary found them.
fn find_komand_tree() -> Option<String> {
    tools::komand_root().map(|found| found.to_string_lossy().into_owned())
}
