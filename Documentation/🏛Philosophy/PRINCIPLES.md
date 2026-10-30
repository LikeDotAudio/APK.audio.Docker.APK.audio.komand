# Principles — AUDIO.komand

The rules this agent keeps, each with the code that keeps it. The ecosystem rules it follows live in the monorepo's root philosophy — cited here, not copied: [Refusal over fabrication](../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Doctrine/readme.Refusal%20over%20fabrication.md), [Bare Metal](../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Bare%20Metal/goldenrule.md), [Data handoff](../../../../../Documentation/%F0%9F%8F%9BPhilosophy/DATA%20HANDOFF%20PHILOSOPHY.md).

← [Wiki home](../README.md)

| Principle | Kept by | Where it breaks |
|---|---|---|
| **Refusal over fabrication.** A command no table declares, donors that disagree, or a placeholder nothing filled is refused and narrated to the panel — never half-built and sent. | `src/verbs/mod.rs` `refuse()` (line 206) writes a `level:error` line to `<topic>/Activity` carrying the `control_topic` | — |
| **State is not a command.** A retained GUI value is state; firing on it would replay `*RST` at every instrument on reconnect. | `src/mqtt.rs` module doc (lines 10–13) and the `if p.retain { … continue; }` guard (line 478) | — |
| **Off unless told.** An agent that cannot read its own configuration must not conclude it is in charge of the instruments. | `src/config.rs` — `enabled` defaults to `false` (line 45); `src/main.rs` exits when disabled | The shipped `config.ini` sets `enabled = true`, so in the image the default never applies |
| **One authority per fact.** Topic strings come from `apkaudio-contracts`; tests assert this crate's copies match. | `time_of_day.rs` `the_topic_this_subscribes_is_the_one_the_contract_declares`; `config.rs` `topic_listen` defaults to `topics::gui_wildcard()` (test `the_shipped_config_listens_where_the_gui_publishes`) | `src/mqtt.rs` still spells the VISA reply filter `APK.audio/System/Protocols/visa/Device/+/+/+/Reply` and the `komand` topics inline |
| **Decimals are strings.** Unit scaling moves the decimal point in the digit string; never an `f64` multiply (2057.515 MHz once went out as `2057514999.9999998`). | `src/converters.rs` `shift_decimal()` (line 57), `time_of_day::Clock::khz_decimal()` (line 262) | — |
| **Find things by what they hold, not what they are called.** The instrument tree is the directory holding `_komand/`; four renames each broke a name-matching resolver. | `src/tools/mod.rs` `komand_root()` / `is_tree()`; test `the_tree_is_found_by_its_komand_folder_whatever_it_is_called` | — |
| **Generated reports are derived, never edited.** `CommandList.csv/.xlsx` and every `commands_tree.md` come from the tables, and each generator has a `--check`. | `src/tools/list.rs`, `src/tools/trees.rs`, `src/tools/links.rs` | Nothing runs the `--check`s automatically (see [Delivery](../%F0%9F%8C%8DPublishing/DELIVERY.md)) |
| **A ratchet that cannot look fails.** Floors over the tables panic when the tree is missing rather than pass. | `src/tools/validate.rs` `no_model_may_lose_commands` (line 470), `src/repository.rs` `the_unresolvable_donor_pairs_can_only_fall` (line 777) | — |
| **Remember across restarts.** Armed TIME OF DAY clocks are a retained ledger re-adopted at connect, after the operator's tick boxes may veto. | `src/clock_ledger/ledger.rs` `adopt()` (line 146), `adopt_boxes.rs` `adopt_ticked_boxes()` | — |
| **A tick, not a mark.** The generator runs on the agent's own 1 s interval and is only disciplined by `APK.audio/Time/Mark`, so a closed browser tab cannot freeze it. | `src/time_of_day.rs` module doc (line 30) and the `ticker.tick()` arm in `src/mqtt.rs` | — |
| **Keep going on errors.** A missing tree loads zero definitions and logs it; a failed publish is logged and the loop continues. | `src/main.rs` (line 130), `src/mqtt.rs` event loop | — |
