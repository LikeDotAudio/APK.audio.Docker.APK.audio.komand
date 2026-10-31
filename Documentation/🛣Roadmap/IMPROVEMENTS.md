# 🛣 Improvements — AUDIO.komand (from the 2026-10-30 architecture audit)

What this repo should change to meet the standard, most valuable first. Source: [🔍Audits/ARCHITECTURE-AUDIT.md](../%F0%9F%94%8DAudits/ARCHITECTURE-AUDIT.md).
← [Roadmap](INDEX.md)

| # | Improvement | Category | Effort (S/M/L) | Evidence |
|---|---|---|---|---|
| 1 | Clear the 254 `check-tables --strict` findings in the INSTRUMENTS tables, then make `./check.sh` gate on `--strict` by default. **Needs owner**: each finding is a fact about an instrument (the legal values of 120 enums, the short form of 18 SCPI nodes, which aliases are real) that only the manuals or the bench can answer; guessing them would put invented values in the tables. Until then `./check.sh` reports them and the commands floor gates. | Testing & Contracts | M | `cargo run -- check-tables --strict` |
| 2 | Take `apkaudio-contracts` by SDK git tag once a tag carries 0.2.0. **Needs owner** (SDK publish). | Change management | S | `Cargo.toml` |

Delivered items: see [🌍Publishing/DELIVERY.md](../%F0%9F%8C%8DPublishing/DELIVERY.md).
