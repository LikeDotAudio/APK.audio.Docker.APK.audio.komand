# 🛣 Improvements — AUDIO.komand (from the 2026-10-30 architecture audit)

What this repo should change to meet the standard, most valuable first. Source: [🔍Audits/ARCHITECTURE-AUDIT.md](../%F0%9F%94%8DAudits/ARCHITECTURE-AUDIT.md).
← [Roadmap](INDEX.md)

| # | Improvement | Category | Effort (S/M/L) | Evidence |
|---|---|---|---|---|
| 1 | Clear the last 82 `check-tables --strict` findings, then make `./check.sh` gate on `--strict` by default. **Needs owner**: each needs the model's manual or a bench answer, and none was obtainable — 54641D 46 (its manual, Keysight's 54620/40-series Programmer's Guide, is behind Keysight's download form), Porta_one 10 (no Audio Precision Portable One GPIB command reference found), 4263A 7 (only 4263B documents found), 66101A–66104A 12 (3 each: `STAT:OPER <value>` and two VOLT:ALC/SENS:SOUR set entries the MPS guide shows are query-only), 34401A 6 (bare `RANG`, `:DB:REF`, `SENS:VOLT:NPLC`, `DATA:POIN? ALL`, `READ:ALL?` — nodes the user's guide pages read do not have), 6060B 1 (`MEAS:ALL?`, no such query). What was searched is in each model's `SOURCES.md`; several entries name nodes the manuals do not have, and retiring them is the owner's call (the commands floor). | Testing & Contracts | M | `KOMAND_ALL_FINDINGS=1 cargo run -- check-tables` |

Delivered items: see [🌍Publishing/DELIVERY.md](../%F0%9F%8C%8DPublishing/DELIVERY.md).
