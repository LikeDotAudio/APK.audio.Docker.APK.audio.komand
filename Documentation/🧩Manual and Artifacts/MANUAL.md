# AUDIO.komand — manual

← [Wiki home](../README.md)

## Purpose

KOMAND changes a press on a control panel into a command for an instrument. The command language is SCPI (Standard Commands for Programmable Instruments). KOMAND sends the command to the VISA plugin. It changes the answer into named readings.

It also runs an hourly self-test, records spectrum sweeps, and repeats answered queries while the bench records.

## Before you start

- The MQTT broker must run.
- The VISA plugin must run and must know the instrument.
- The command tables must be in `INSTRUMENTS`.
- `config.ini` must have `enabled = true`.

## Start

In the product, the BareMetal supervisor starts KOMAND. To run it by hand:

1. Go to the `AUDIO.komand` folder.
2. Set `MQTT_HOST` if the broker is not on this computer.
3. Start the program:

```bash
cargo run
```

## Send a command

1. Open the panel of the instrument.
2. Read the unit name on the panel.
3. Push the control.
4. Read the line in the activity display.
5. Read the value that comes back.

There are four kinds of command.

| Verb | Use |
|---|---|
| DO | a command with no value |
| SET | a command with one value |
| NAB | a query. The answer becomes a reading |
| RIG | a command with more than one value, from other input fields |

## The command tables

Each model has one `.komand` file. The picture shows the number of commands of each kind for each model.

![Count of DO, SET, NAB and RIG commands for each of 18 models](../📸Shots/command-tables.png)

The picture shows some commands of the 34401A meter.

![SET commands and measure queries of the 34401A](../📸Shots/34401A-verbs.png)

## Check the tables

1. Run the local check:

```bash
./check.sh
```

2. To find one problem, run:

```bash
cargo run -- check-tables --strict
```

3. To write the generated files again, run `build-links`, `build-trees` and `build-list` without `--check`.

## The hour

WARNING: At 45 seconds after each hour, KOMAND sends `*RST` to each tested unit. The output of a power supply goes off. A scope goes back to its default setup. Disconnect loads that must stay powered, or set `hour_reset_commands` to empty.

At ten seconds before each hour, the bench stops for a short time. Each instrument with a self-test runs it at the top of the hour. The report goes to `<device>/SelfTest`.

## Repeat of queries

KOMAND asks answered queries again while the bench records. The setting `refresh_never` lists the queries that it never repeats.

CAUTION: Do not remove `SYST:ERR` or `*ESR` from `refresh_never`. A repeated read clears the errors that you need.

## Troubleshooting

| Problem | Cause | Action |
|---|---|---|
| `... refused — no command table in the repository declares it` | The command name is not in any table | Add the command to the table of the model |
| `... refused — ... disagree on the SCPI` | Other models spell this command in different ways | Add it to the table of this model |
| `... still unfilled` | A value field on the panel is empty | Fill the field and push again |
| The program stops at once | `enabled` is not `true`, or `config.ini` is not in the current folder | Run it from the folder of `config.ini` |
| No definitions load | KOMAND cannot find the `_komand` folder | Set `KOMAND_REPO_PATH` |
| A press does nothing after a broker restart | The value on the topic is retained | Push the control again |

## Limits

- KOMAND sends no command for a retained value.
- KOMAND keeps no time zone database. Set `utc_offset_minutes` for the time-of-day generator.
- The hour and the sweep recorder obey only models with the needed commands.
- KOMAND opens one local port, `127.0.0.1:8235`, for status.
