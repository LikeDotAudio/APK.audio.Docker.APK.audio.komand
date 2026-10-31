#!/usr/bin/env bash
# AUDIO.komand — THE local check (audit 2026-10-30 #1). No CI here by the root's
# rule (checks run by hand before push); this is the one command:
#   ./check.sh                       # from this folder, INSTRUMENTS beside it
#   KOMAND_REPO_PATH=/path/to/INSTRUMENTS ./check.sh
# 1. cargo test --locked             unit tests, incl. the panel /config fixture
# 2. check-tables                   the command tables' own invariants. Reported,
#    and gating only with KOMAND_STRICT=1: on 2026-10-31 the INSTRUMENTS tables
#    carry 82 findings no obtainable manual confirms (was 254; see each
#    INSTRUMENT.*/<Model>/SOURCES.md), which --strict refuses. The no-model-loses-commands floor gates in step 1.
# 3. build-links/-trees/-list --check  the derived files in INSTRUMENTS are current
set -euo pipefail
cd "$(dirname "$0")"
export KOMAND_REPO_PATH="${KOMAND_REPO_PATH:-$(cd ../INSTRUMENTS && pwd)}"
echo "== KOMAND_REPO_PATH=$KOMAND_REPO_PATH"
cargo test --locked
run() { cargo run --locked -q -- "$@"; }
if [ "${KOMAND_STRICT:-0}" = 1 ]; then run check-tables --strict; else run check-tables | sed -n '1p;/^by kind/,/^$/p'; fi
run build-links --check
run build-trees --check
run build-list --check
echo "✅ AUDIO.komand check passed"
