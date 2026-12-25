# AUDIO.komand

**Read:** [Manual](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/MANUAL.md) · [Contracts](Documentation/%F0%9F%A4%9DStandards%20and%20Protocols/CONTRACTS.md) · [Character](Documentation/%F0%9F%8F%9BPhilosophy/CHARACTER.md) · [Ideas](Documentation/%F0%9F%92%A1Notes%20and%20Ideas/DEVELOPMENT-IDEAS.md)

**Wiki:** [Documentation/README.md](Documentation/README.md) — principles, architecture, delivery.

KOMAND — the definition plane. One Rust binary, `apkaudio-komand`, with two jobs:

- **No subcommand: the agent.** An MQTT client that turns a GUI control press into a vendor SCPI command, using the per-model command tables (`*.komand`) in `../INSTRUMENTS`, sends it to the instrument's VISA `…/Write` topic, and turns the instrument's `…/Reply` back into named readings.
- **A subcommand: build-time tooling** over those command tables (checks, generated reports), then exit.

| | |
|---|---|
| **Recipe** | none of its own — built and run inside the `NODE.BareMetal` image (`NODE.BareMetal/Docker/Dockerfile` copies this folder, builds `--manifest-path PODS/POD.THICK/AUDIO.komand/Cargo.toml`, and copies `config.ini` to `/app/komand/config.ini`) |
| **Started by** | the BareMetal supervisor: the `komand` entry in `NODE.BareMetal/SRC/agents.json` (`argv: apkaudio-komand`, cwd `/app/komand`, `KOMAND_REPO_PATH=/app/Instruments`, `restart: always`) |
| **Source** | this repository (https://github.com/LikeDotAudio/APK.audio.Docker.APK.audio.komand.git) — crate `apkaudio-komand`, its own empty `[workspace]`, plus `apkaudio-contracts` and `apk-plugin-runner` from the APK.plugin.SDK tag `sdk-v2.5` |
| **Reads** | `config.ini` from the current directory · the command tables from `KOMAND_REPO_PATH`, else the first directory holding `_komand/` found walking up from the current directory — `../INSTRUMENTS` in a checkout (`src/tools/mod.rs`, `komand_root`) |
| **Talks to** | the broker only: `MQTT_HOST` (default `localhost`), `MQTT_PORT` (default 1883), credentials from `APK_MQTT_USERNAME` / `APK_MQTT_PASSWORD` via `apkaudio_contracts::broker_auth` |
| **Publishes** | no ports |

## On the bus

| Topic | Direction | Retained | What |
|---|---|---|---|
| `topic_listen` (`APK.audio/Gui/#`) | in | — | every control: `…/config` topics carry the `komand_handler` (verb, command, converter, `target`, `model`, `params`); value topics are cached and fire the handler. A **retained** value never fires a command |
| `APK.audio/System/Protocols/visa/Device/+/+/+/Reply` | in | — | instrument answers, matched back to a command and split |
| `<device>/Write` (the handler's `target`) | out | no | to a VISA unit: `{command, correlation_id}`; to another target: the SCPI string |
| `<device>/Reading/<Command>[/<field>]` | out | yes | `{"schemaVersion":1,"value",…,"unit","origin":"visa:<model>"}` |
| `config.topic_publish` (`APK.audio/System/Protocols/komand/pub`) | out | no | the enveloped command, for a handler that names no `target` |
| `APK.audio/System/Protocols/komand/Activity` | out | no | one narration line per press or refusal (`level`, `message`, optional `control_topic`) |
| `APK.audio/Komand/monitor/in`, `…/monitor/out` | out | no | every GUI payload seen / every SCPI sent — built by `topics::komand_monitor`, the contract's `komandMonitor` leaf |
| `APK.audio/System/Protocols/komand/outgoing/selftest`, `…/outgoing/selftest_run` | in | yes / no | the self-test inputs; answered on this session by `src/self_test.rs` (engage first, then run) |
| `APK.audio/System/Protocols/komand/incoming/selftest{,_result,_report}` | out | yes | the withdrawal and the verdict + per-check table (`apkaudio_contracts::self_test`) |
| `APK.audio/Komand/Clock/Armed` | in + out | yes | the ledger of generators following the TIME OF DAY clock, re-read at connect |
| `APK.audio/Time/Mark` | in | yes | `TIME.SynchNTP-NRCtimeSignal`'s measured `offsetMs` (only that field is read) |
| `APK.audio/System/Agents/komand` | out | yes | `AgentHeartbeat` every `BEAT_INTERVAL_MS`, with a Last Will |

The four verbs are **DO** (no argument), **SET** (one value through a converter), **NAB** (query, reply becomes a reading) and **RIG** (several arguments from sibling `Input/*` widgets) — `src/verbs/`.

## config.ini

`[komand]`: `enabled` (default **false** if missing), `topic`, `topic_listen`, `topic_publish`, `topic_ignore`, `prefer_short_scpi` (send `scpiFast` where a table carries one), `utc_offset_minutes` (for the TIME OF DAY preset; 0 = UTC). `topic_listen` is the GUI filter the agent subscribes to (default `apkaudio_contracts::topics::gui_wildcard()`, i.e. `APK.audio/Gui/#`).

## Run and test

```bash
./check.sh                                             # THE check: tests, check-tables, every build-* --check
cargo test --offline                                   # unit tests
cargo run -- --help
cargo run -- check-tables [--strict] [--snapshot F] [--against F]
cargo run -- build-links  [--check]   # knownDevices.json → tables
cargo run -- build-trees  [--check]   # every commands_tree.md
cargo run -- build-list   [--check]   # _komand/CommandList.csv + .xlsx
cargo run -- crossref [TYPE] [-v] [--emit]
```

Measured 2026-10-30: 96 of 96 tests pass from this folder with no environment, `check-tables` reports 3 771 commands across 16 models, and `build-list`, `build-trees` and `build-links --check` all report current.

Other folders:

| Path | What |
|---|---|
| `Documentation/🤝Standards and Protocols/CONTRACTS.md` | the topics and retain rules this agent actually uses, against `apkaudio-contracts` |
| `captures/` | wire captures and the scripts that provoked them (PLAN-22.01): `OBSERVED-MESSAGE-SHAPES.md`, `KOMANDLABEL-RECONCILIATION.md`, `measure-the-rig.sh`, `provoke-*.sh` |
| `tools/borrow_census.py` | counts what each candidate donor-borrowing rule would answer over the real tree (`python3 tools/borrow_census.py ../INSTRUMENTS`) |
| `tools/sony_apr_p2.py` | standalone Sony APR 9-pin (P2 / RS-422) transport + LTC reader; `--simulate` runs without hardware, `--broker` listens on `APK.audio/System/Protocols/sony_apr/<unit>/outgoing/command`. Not started by anything |

## Philosophy

- **Refusal over fabrication.** A command no table declares, donors that disagree, or a placeholder nothing filled is refused and narrated to the panel — never half-built and sent (`src/verbs/mod.rs`, `Refusal`, `refuse`).
- **State is not a command.** A retained GUI value is state and must not fire, or a reconnect would replay `*RST` (`src/mqtt.rs`, module doc); readings, the armed ledger and the heartbeat are retained, narration and SCPI are not.
- **Off unless told.** `enabled` defaults to false: "an agent that cannot read its own configuration must not conclude it is in charge of the instruments" (`src/config.rs`).
- **Decimals are strings.** Unit scaling moves a decimal point in the digit string, never an `f64` multiply (`src/converters.rs`, `time_of_day::khz_decimal`) — 2057.515 MHz once went out as `2057514999.9999998`.
- **One authority per fact, checked.** Topic strings come from `apkaudio-contracts` and tests assert they match (`time_of_day.rs`, `the_topic_this_subscribes_is_the_one_the_contract_declares`); generated reports (`CommandList.csv`, `commands_tree.md`) are derived from the tables, never edited (`src/tools/list.rs`).
- **A ratchet that cannot look fails.** Floors and ceilings over the tables panic when the tree is missing rather than pass (`no_model_may_lose_commands`, `the_unresolvable_donor_pairs_can_only_fall`).
- **Remember across restarts.** Armed TIME OF DAY clocks are written to a retained ledger and re-adopted at connect, after the operator's tick boxes have had a chance to veto (`src/clock_ledger/`).
- **A tick, not a mark.** The generator is driven by the agent's own 1 s interval and only disciplined by the time signal, so a closed browser tab cannot freeze it (`src/time_of_day.rs`).
- **Keep going on errors.** A missing tree loads zero definitions and logs it; a bad publish is logged and the loop continues (`src/main.rs`, `src/mqtt.rs`).

Plans for this repo live in the house roadmap, `Documentation/🛣Roadmap/roadmap.htm` in APK.audio.

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

<!-- wiki:smoke -->
**Smoke test** — ✅ PASS 1/1 since 2026-10-30 13:37 EDT — [results](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md)
<!-- /wiki:smoke -->
