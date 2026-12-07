# Chunky — native world pregeneration port

This crate ports the core task workflow of [**Chunky 1.5.66**](https://modrinth.com/mod/chunky)
to the native modding API. It keeps the release's built-in selection shapes, default 64-chunk-wide ring
ordering, per-dimension task ownership, bounded asynchronous generation,
progress reporting, pause, continue, cancel and restart recovery.

Generation goes through the host's `Chunks::ensure_generated` interface for
the selected dimension. The server's active generator and dynamic registries
remain authoritative, so custom dimensions, biome overrides and placed
features supplied by enabled datapacks participate in normal chunk generation.
The port does not synthesize terrain or substitute a vanilla generator.
Each in-flight request holds a non-ticking chunk lease until its completion
callback, including interrupted requests. Pause and cancellation drain accepted
requests and release their leases; tickets are never persisted.

Each task checkpoint stores its center, radii, shape and completed prefix.
The worker checkpoints only the contiguous prefix before its lowest in-flight
chunk, so out-of-order completions cannot advance the saved cursor past missing
work. New tasks seek directly to the release iterator's position, counting skipped
circle corners as processed without generating them. Legacy tasks keep their
original filtered one-chunk-ring order so an old checkpoint cannot skip terrain
after the upgrade. Pause requests an immediate safe-prefix
checkpoint; shutdown stops new submissions, drains accepted chunk requests and
writes the final prefix. After restart, the task can continue from that
checkpoint. A saved task can be cancelled without first starting it. Cancelling
a running task removes its checkpoint before accepted requests drain, so a
later restart cannot resurrect cancelled work. Progress reports also expose
saved tasks.

Task filenames encode the complete dimension identifier, avoiding collisions
and path interpretation from datapack-defined dimension names. Existing safe
legacy filenames remain readable and are migrated when the rename succeeds.
Malformed checkpoints, unknown selection shapes, out-of-range centers and
progress beyond the selection are rejected.

The default ordering was checked against the released Fabric jar (Modrinth
86FKD9qx, SHA-1 f78eca46c3882ee637d3ba3982da217776f55fc7) and
the upstream source at c4274bd539d1d79a15fe1e73afb2eface64d625f.
Pure tests cover square/circle selection counts and ordering, checkpoint
round-tripping (including legacy whitespace), invalid checkpoint rejection,
safe dimension filenames and contiguous-prefix recovery. The gameplay
scenario `tests/scenarios/chunky-datapack-worldgen-restart.txt` checks a custom
datapack dimension and placed feature, pause, shutdown/resume, and cancellation
of running and saved tasks. All checks passed on the shared native server
(`f94ab9d9845e`, seed 20261126); a paused prefix of 50/4225 was recovered,
then all 4225 chunks completed. The marker was verified after force-loading
its chunk, and both cancellation paths remained cancelled after restart.

Use `/chunky pattern <pattern>` to select `ring` (the default), `loop`,
`spiral`, `concentric`, `strip`, `region`, or `world`. Region traversal
follows the release's Hilbert order for full regions and column order for
clipped regions. The `world` pattern scans the selected dimension's saved
regions and visits full chunks plus partial chunks enclosed by generated
terrain. It skips partial chunks connected to the ungenerated exterior and
exports its selection to a CSV in `config/port-chunky/data/`. Vanilla
dimensions use names such as `overworld.csv`. Datapack dimension IDs are
hex-encoded so names remain distinct and safe as filenames.

`/chunky center` uses the player's current position. Explicit centers and
radii accept decimals and the `c` (chunk), `r` (region) and `k` (thousand)
suffixes. Radius arguments also accept relative `+` and `-` adjustments.
Use `/chunky radius <x> [z]` for separate axes or `/chunky corners <x1> <z1>
<x2> <z2>` to select a square or rectangle from opposing points.
`/chunky selection` reports the active selection. Rectangle and ellipse
tasks use the release's strip order by default, with separate depth and
width, or their selected loop or world pattern.

`/chunky pattern csv <name>` reads `config/port-chunky/data/<name>.csv`, falling
back to `config/port-chunky/<name>.csv`. Use one chunk X,Z pair per line.
Valid rows retain their file order and duplicates. The selection's shape
still applies. CSV and world tasks freeze their input in the task directory,
so a restart resumes at the same position even if the original CSV or world
has changed.

`/chunky limit <chunks-per-second>` updates the selection and the task in the
current dimension, including saved tasks. Zero disables throttling. The worker
paces requests and budgets both in-flight work and recent completions on a
rolling 30-second window. The per-task region cache identifies full chunks
before acquiring tickets and lets partial chunks continue to full generation.

`/chunky world <dimension>` selects an explicit dimension. `spawn` and
`worldborder [dimension]` read the server's live world settings. `start`
also accepts the dimension, shape, center and radii as arguments. With
no dimension argument, pause, continue, progress and cancellation consider
the loaded dimensions. `/chunky confirm` authorizes cancellation or replacing
a saved task, and a stale confirmation cannot cancel a newer task.

The host invokes Chunky after world startup. Configure `continueOnRestart`,
`forceLoadExistingChunks`, `silent`, `updateInterval` and `playerPauseCount`
in `config/port-chunky/chunky.json`. By default, tasks wait for a manual
continue after a restart. `quiet` and `silent` change live reporting without
changing how often checkpoints are saved. `reload config` applies a valid
file, and `reload tasks` clears confirmations and re-reads tasks from disk.
The embedded host supports a dedicated server process lifecycle.
Running generation tasks publish a progress bar with the dimension, percentage
and estimated time to players with gamemaster permission (operator level 2 or
higher), matching the release's default. Losing permission removes the bar.
Pausing, cancelling or finishing a task, or toggling silent mode, expires it.

`/chunky debug map` scans the saved terrain in the current selection and
writes a PNG under `config/port-chunky/debug/`. The map uses the host's full,
partial, missing and unknown region statuses and preserves the selection
outline. Large selections are reduced to at most 4096 pixels per axis.

`/chunky trim` removes inactive saved chunks outside the current selection
after `/chunky confirm`. Choose `inside` to trim the selected area instead.
Run trim from the console with the target dimension empty. Trim skips
retained or loaded chunks and refuses to run over a saved generation
checkpoint. The `inhabited=<min>..<max>` filter uses ticks by default and
accepts `s`, `m`, `h` and `d`. Use `unmodified=<age>` to require an older
per-chunk save timestamp. Chunks without a recorded timestamp are skipped
when that filter is set. Anvil, Linear and Pump store per-chunk timestamps.
Existing Pump chunks acquire a timestamp on their next terrain write. An age
filter skips older records that have never been rewritten, even if neighboring
chunks in the same region have timestamps.

The Pump format smoke check reopened a region containing a v1 chunk and
two chunks saved at distinct times. It verified the legacy timestamp was
absent, decoded all three payloads, and removed one stamped chunk while
preserving its neighbor. On the server built with the timestamp change,
`chunky-trim-pump.txt` passes: the one-hour age filter preserves fresh chunks,
the zero-age filter removes the selected uninhabited chunk, and after restart
the removed chunk stays absent while the neighboring chunk can be trimmed.

The optimized server and native package passed `chunky-selection.txt`
(live border and spawn, unit suffixes, and a 35-position ellipse),
`chunky-auto-resume.txt` (25-position task recovered after restart), and
`chunky-trim-saved.txt` (Anvil preserves a recent chunk with a one-hour
cutoff, removes it with the zero-age and uninhabited filters, and removes
zero on a repeated trim). The debug-map check also decoded a 5 by 7 PNG
for a saved ellipse after restart.

The command selection is shared across dimensions, matching the release's
selection builder. Selecting a world preserves the center, radii, shape,
pattern and rate limit; worldborder changes the bounds without resetting the
shape. Start and trim arguments update the shared selection before execution,
and confirmation uses its captured task selection without overwriting later edits.
