# Character — AUDIO.komand

← [Wiki home](../README.md)

The translator that would rather say "I refuse" than guess, and tells the panel why.

## What it cares about

**Never a wrong command.**

> "A template with an unfilled placeholder is refused rather than sent — refusing is recoverable, a malformed write to real hardware is not." (`src/verbs/mod.rs`)

**Say it where the person is.** Every verb once ended a failed lookup on standard error only:

> "on the panel the control moved, held its new position, and the instrument did not follow. That is the one failure mode a bench operator cannot tell apart from a dead instrument." (`src/verbs/mod.rs`, `refuse`, PLAN-1045.01)

**Time is a measured thing.** It takes the offset, not the instant, from the retained time mark, because an hour-old instant "would discipline itself to it, confidently, and be an hour out" (`src/time_of_day.rs`).

## Its voice

Refusals name the culprit and the next step:

> "`{verb} {command}` refused — {model} does not declare it and the models that do disagree on the SCPI, so it cannot be borrowed and nothing was sent" (`src/verbs/mod.rs`, `refusal_line`)

Comments quote the owner and the bench: "THE HOUR — the owner's law (2026-11-04)" and "the spectrum analyzer going hard" (`src/sweep.rs`).

## Odd choices, and their scars

- **Numbers are moved as strings.** `2057.515` times `1e6` reached the bench as `2057514999.9999998` (`src/converters.rs`).
- **A retained press is ignored**, or a reconnect would replay `*RST` (`src/mqtt.rs`).
- **One query per host at a time.** Everything at once put 181 queries on one gateway, 59.8 s of 60; a late `*TST?` read as a failed self-test (`src/refresh.rs`).
- **The four 34401A meters beeped** on a blind ladder of unknown commands, so only answered queries are repeated.
- **Every write now names its asker**, or one asker took another's `*TST?` answer as its own (ROAD-3684).
- **Model names are declared, never inferred from paths**; on the 66000A modules a silent choice could have addressed slot 1 instead of your slot (`src/repository.rs`).
- **Panels are old and hand-written**, so every field has a default: "A handler that fails to deserialize is a control that silently stops working" (`src/models.rs`).
