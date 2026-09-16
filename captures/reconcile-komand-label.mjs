// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
/* Run the SHIPPING OS.komandLabel() over a real wire capture, and print what a
   K-menu row would actually say for every message the daemon put on a monitor
   topic.

   Loads APK:OS/Komands/ingest/ingest-komand.js verbatim into a bare `OS` global
   rather than reimplementing it: the whole point of PLAN-22.01 is that the
   parser has only ever been reasoned about, never executed against the wire.
   Nothing here may edit that file — a mismatch is the finding.

   Input is `mosquitto_sub -v` output: `<topic> <payload>` one per line, so a
   payload containing a newline would split. None of the daemon's monitor
   payloads do; if that changes, capture with -F instead.

   Usage: node reconcile-komand-label.mjs <capture.log> [more.log ...] */

import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../../../../..');
const ingestPath = path.join(repo, 'APK:OS/Komands/ingest/ingest-komand.js');

const OS = {};
const sandbox = { OS, console };
vm.createContext(sandbox);
vm.runInContext(readFileSync(ingestPath, 'utf8'), sandbox, { filename: ingestPath });

const files = process.argv.slice(2);
if (!files.length) { console.error('usage: node reconcile-komand-label.mjs <capture.log>...'); process.exit(2); }

let rows = 0, fallback = 0, named = 0;
const seen = new Map();

for (const file of files) {
    for (const line of readFileSync(file, 'utf8').split('\n')) {
        if (!line) continue;
        const gap = line.indexOf(' ');
        const topic = gap === -1 ? line : line.slice(0, gap);
        const payload = gap === -1 ? '' : line.slice(gap + 1);
        const direction = OS.komandDirection(topic);
        if (!direction) continue;

        rows += 1;
        const { name, note } = OS.komandLabel(direction, payload);
        /* The row falls back to raw text exactly when the label it produced is
           the payload it was handed — that is what ingest-komand.js returns on
           every one of its three give-up paths. */
        const isFallback = name === String(payload).trim() && direction === 'in';
        if (isFallback) fallback += 1; else if (direction === 'in') named += 1;

        const key = `${direction}|${isFallback}|${name.slice(0, 40)}|${note}`;
        if (!seen.has(key)) seen.set(key, { direction, payload, name, note, isFallback, count: 0 });
        seen.get(key).count += 1;
    }
}

console.log(`# OS.komandLabel() over ${rows} captured monitor messages`);
console.log(`# inbound rendered as a command name : ${named}`);
console.log(`# inbound fell back to RAW TEXT      : ${fallback}`);
console.log('');
for (const r of seen.values()) {
    console.log(`--- ${r.direction.toUpperCase()}  x${r.count}${r.isFallback ? '   ⚠️ RAW-TEXT FALLBACK' : ''}`);
    console.log(`    payload : ${r.payload}`);
    console.log(`    name    : ${JSON.stringify(r.name)}`);
    console.log(`    note    : ${JSON.stringify(r.note)}`);
}
