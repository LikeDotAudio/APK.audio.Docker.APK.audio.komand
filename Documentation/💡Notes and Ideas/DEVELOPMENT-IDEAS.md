# Design ideas and directions — AUDIO.komand

← [Wiki home](../README.md)

Ideas that the code, its comments and its history show. Roadmap items live only in the root `Documentation/🛣Roadmap/roadmap.htm`.

- **A definition plane.** GUI intent becomes vendor SCPI through data tables, not code. A new model is a new table.
- **Talk and listen share one name.** A control sends its command and listens to the reading of the same name; neither knows the other (`src/readings.rs`).
- **Capability from the table, never a model list.** The sweep recorder drives any analyzer whose table can do the whole recipe.
- **The hour as a maintenance window.** Boom, reconnect, self-test, reset, clear: a shared held phase that every asker obeys, with an `until` so a dead agent cannot pause the bench.
- **Honest data for NMOS tally.** The refresh exists because nothing unverified for five minutes is trusted.
- **Ratchets on the tables.** A floor on the command count of each model and a ceiling on unresolvable donor pairs (ROAD-3780).
