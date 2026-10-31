#!/usr/bin/env bash
# AUDIO.komand — THE local check (audit 2026-10-30 #1). No CI here by the root's
# rule (checks run by hand before push); this is the one command:
#   ./check.sh                       # from this folder, INSTRUMENTS beside it
#   KOMAND_REPO_PATH=/path/to/INSTRUMENTS ./check.sh
# 1. cargo test --locked             unit tests, incl. the panel /config fixture
# 2. check-tables --strict          the command tables' own invariants, GATING by
#    default (2026-10-31): every finding fails except the owner-accepted
#    residue in src/tools/accepted_residue.json (54641D, Porta_one, 4263A —
#    no obtainable manual), and an allow-list entry that no longer matches a
#    finding fails too. KOMAND_STRICT=0 reports without gating.
# 3. build-links/-trees/-list --check  the derived files in INSTRUMENTS are current
set -euo pipefail
cd "$(dirname "$0")"
export KOMAND_REPO_PATH="${KOMAND_REPO_PATH:-$(cd ../INSTRUMENTS && pwd)}"
echo "== KOMAND_REPO_PATH=$KOMAND_REPO_PATH"
cargo test --locked
run() { cargo run --locked -q -- "$@"; }
if [ "${KOMAND_STRICT:-1}" = 1 ]; then run check-tables --strict | sed -n '1p;/^strict:/,$p'; else run check-tables | sed -n '1p;/^by kind/,/^$/p'; fi
run build-links --check
run build-trees --check
run build-list --check
echo "✅ AUDIO.komand check passed"
