#!/usr/bin/env python3
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
"""What each candidate donor rule would answer, counted over the real tree.

    python3 tools/borrow_census.py "APK:PODS/APK:BareMetal/SRC/Instruments:VISA"

`KomandRepository::donor` hands a model that does not declare a command another
model's spelling, whenever the surviving donors agree — and the only trace is one
line on stderr. Three positions are open (PLAN-811.02): borrow when the donors
agree, which is today's; borrow only inside the asking model's own family; refuse
every borrow. The ruling is the owner's and the code change behind any of them is
small; this is the instrument that says what each one costs.

IT MIRRORS `repository.rs` RATHER THAN CALLING IT, which is the honest weakness
of this file and the reason the rules are spelled out here: `*.komand` files,
the model taken from the table's own `model` key, the family taken as the first
path segment below the root with `_`-prefixed folders skipped, and the four verb
buckets merged first-wins on a duplicate name. If `donor`'s ranking changes, this
has to change with it — check it against the crate's own tests before quoting it.

IT COUNTS PAIRS THAT COULD BORROW, NOT BORROWS THAT HAPPEN. Every
(asking model, command) the rule would answer is one row here, whether or not any
panel ever asks for it. A rule change only bites where a panel asks, so these are
upper bounds — the shape of the difference between the rules, not a list of
things that would break.
"""
import json, os, sys
from collections import defaultdict

ROOT = sys.argv[1]
models = defaultdict(dict)   # model -> {command: (scpi, scpi_fast)}
families = {}

for dirpath, dirnames, filenames in os.walk(ROOT):
    for fn in filenames:
        if not fn.endswith('.komand'):
            continue
        p = os.path.join(dirpath, fn)
        try:
            t = json.load(open(p, encoding='utf-8'))
        except Exception:
            continue
        model = t.get('model')
        if not isinstance(model, str) or not model:
            continue
        rel = os.path.relpath(p, ROOT).split(os.sep)
        if len(rel) >= 2 and not rel[0].startswith('_'):
            families.setdefault(model, rel[0])
        bucket = models[model]
        for verb in ('set', 'do', 'rig', 'nab'):
            for name, entry in (t.get(verb) or {}).items():
                if name in bucket:
                    continue
                if not isinstance(entry, dict):
                    continue
                bucket[name] = (entry.get('scpi'), entry.get('scpi_fast'))

declarers = defaultdict(list)      # command -> [model]
for m, cmds in models.items():
    for c in cmds:
        declarers[c].append(m)

borrow_agree = borrow_same_family = borrow_cross_family = refused_ambiguous = 0
for asking in sorted(models):
    fam = families.get(asking)
    for command, owners in declarers.items():
        if command in models[asking]:
            continue
        donors = sorted(owners)
        narrowed = [m for m in donors if fam is not None and families.get(m) == fam]
        used = narrowed if narrowed else donors
        first = models[used[0]][command]
        if any(models[m][command] != first for m in used[1:]):
            refused_ambiguous += 1
            continue
        borrow_agree += 1
        if narrowed:
            borrow_same_family += 1
        else:
            borrow_cross_family += 1

print(f"models                        {len(models)}")
print(f"commands declared anywhere    {len(declarers)}")
print(f"rule 1 borrows (today)        {borrow_agree}")
print(f"  of which same-family        {borrow_same_family}")
print(f"  of which cross-family       {borrow_cross_family}")
print(f"refused as ambiguous today    {refused_ambiguous}")
print(f"rule 2 would stop             {borrow_cross_family}")
print(f"rule 3 would stop             {borrow_agree}")
