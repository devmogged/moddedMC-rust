# Chunky — native world pregeneration port

This crate ports the core task workflow of [**Chunky 1.5.66**](https://modrinth.com/mod/chunky)
to the native modding API. It keeps the square and circle selections, default 64-chunk-wide ring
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

Each task checkpoint stores its center, radius, shape and completed prefix.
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

The current port exposes square and circle shapes and one task per dimension.
It does not yet implement Chunky's full pattern/rate-limit configuration,
region status cache, alternate spiral/row patterns or graphical progress UI.
The current lifecycle API exposes a shutdown hook but no matching server-start
hook, so task admission is re-armed by a process restart; an in-process
integrated-server restart needs a host lifecycle extension.
