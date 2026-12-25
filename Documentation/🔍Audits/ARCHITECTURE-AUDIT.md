# 🔍 Architecture audit — AUDIO.komand (2026-10-30)

Audited against the APK.audio multi-repo architecture standard: coupling, boundaries, duplication, contracts.
← [Audits](INDEX.md) · Improvements: [🛣Roadmap/IMPROVEMENTS.md](../%F0%9F%9B%A3Roadmap/IMPROVEMENTS.md)

## Bounded context
The definition plane: turns a GUI control press on the bus into a vendor SCPI string (per-model `*.komand` tables), sends it to the VISA `…/Write` topic, and turns the `…/Reply` back into named, retained readings; plus build-time table tooling (`check-tables`, `build-links`, `build-trees`, `build-list`, `crossref`). Rust 2024, one binary `apkaudio-komand`, ~7.9 k lines, 88 tests (all passing on 2026-10-30). Sampled: `Cargo.toml`, `config.ini`, `README.md`, `Documentation/CONTRACTS.md`, `src/mqtt.rs`, `src/config.rs`, `src/verbs/*`, `src/clock_ledger/bus.rs`, `src/readings.rs`, `src/tools/mod.rs`, test counts, NODE.BareMetal's Dockerfile lines that build it.

## Context map
| Talks to | How (topic / endpoint / file / import) | Relationship |
|---|---|---|
| apkaudio-contracts (APK.plugin.SDK) | Cargo git `tag = "sdk-v0.7"` — topics, `AgentHeartbeat`, `ArmedLedger`, `ControlValue`, `broker_auth` | Conformist to the SDK tag |
| INSTRUMENTS (`_komand/`, `*.komand`, `knownDevices.json`) | file read via `KOMAND_REPO_PATH`, else walk up to `../INSTRUMENTS` (`src/tools/mod.rs`); tooling also writes generated reports there | Customer–Supplier (INSTRUMENTS supplies the tables; komand writes derived files back) |
| GUI panels | sub `APK.audio/Gui/#` — `…/config` carries `komand_handler` | Customer (consumes panel config as Published Language) |
| VISA protocol agent | pub `<device>/Write`, sub `APK.audio/System/Protocols/visa/Device/+/+/+/Reply` (`topics::visa_reply_wildcard`) | Customer–Supplier |
| Panels / any reader | pub retained `<device>/Reading/<Command>[/<field>]` `{schemaVersion:1,…}` | Published Language |
| TIME.SynchNTP-NRCtimeSignal | sub retained `APK.audio/Time/Mark` (`offsetMs` only) | Conformist |
| NODE.BareMetal | its Dockerfile `COPY ["PODS/POD.THICK/AUDIO.komand", …]` builds it; supervisor `agents.json` starts it | Hosted by (build + run) |

## Scorecard
| Category | Score (0–3) | Finding |
|---|---|---|
| Coupling & Cohesion | 3 | Runtime only via the bus; contracts by SDK tag; in-image build and the INSTRUMENTS reports are deliberate and written down. |
| Boundary Integrity | 3 | `rumqttc` only in `src/mqtt.rs`; verbs and the clock ledger take `&impl Publisher`. |
| Duplication Control | 3 | Topics (incl. config defaults and the monitor) and the reading envelope come from the contract. |
| Testing & Contracts | 3 | 101 tests (2026-10-31) incl. the panel `/config` fixture and the envelope; one local `./check.sh`. `check-tables --strict` gates by default; only owner-accepted residue is allowed. |
| Change management | 3 | Reading payload is the versioned `ControlValue`; contracts reach komand only when the SDK tag is moved here. |
Score key: 3 meets the standard · 2 minor gaps · 1 significant gaps · 0 absent / violated.

## Findings
1. **Good — contract-first topics.** [CONTRACTS.md](../%F0%9F%A4%9DStandards%20and%20Protocols/CONTRACTS.md) separates "from the contract" vs "spelled in this crate"; the VISA reply filter, monitor, config defaults and the reading envelope come from `apkaudio-contracts`; heartbeat + Last Will from `heartbeat::heartbeat_lwt`.
2. **Good — tunables in config.ini, no device lists in code**; `enabled` defaults false; retained value never fires a command (documented in README).
3. **Good — smoke page present** — [SMOKE.md](../%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md); `captures/measure-the-rig.sh` is a real end-to-end probe.
4. **Good — `--strict` is the default gate.** 254 findings were cleared (checker fixes, declared aliases, manual-cited table fixes, 23 commands retired with citations); the 59 left are owner-accepted residue with reasons in `src/tools/accepted_residue.json` (54641D: guide behind Keysight's form; Porta_one: no public reference; 4263A: no 4263A manual). A new finding or a stale allow-list entry fails `./check.sh`.

Delivered and kept-by-design findings are recorded in [🌍Publishing/DELIVERY.md](../%F0%9F%8C%8DPublishing/DELIVERY.md).
