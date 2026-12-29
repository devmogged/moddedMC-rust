# Synthetic paid Minecraft rocket custody fixture

This test-only native mod exercises the actual `MachineFireworksV1` SDK through
one unchanged tick-owned machine site and a second owned cell, then through a
committed mod archive. It is not a production package. It creates only ordinary
in-game Minecraft firework entities; the fixture owns all of its synthetic
stock and replaces exactly one unit in the same durable decision.

The stationary and mounted scenarios use distinct fresh disposable worlds.
Both establish a real default native flight, exact one-unit payment, stale
preimage and invalid stack refusals; the mounted case separately witnesses an
unloaded destination and refuses it without loading or debiting it. The marked
cases exercise the actual existing host commit, external retirement and
publication acknowledgement boundaries (including repeated faults), then two
frozen cold boots, lifetime/UUID identity, expiry and a final cold reboot. A
receipt checker verifies that the observations refer to the same single
published native entity, not merely two equal-looking selections. The mounted
scenario tests the generic archive + activation path, not rail movement; the
actual cart/train/client coverage in #4659 remains separate.

Build a matching native cdylib with
`cargo build --locked --manifest-path tests/fixtures/host-machine-fireworks/Cargo.toml`.
Package it as the sole fixture MMC (id `abi_machine_fireworks`, ABI 1, version
0.1.0, the matching platform native library). Then run
`scripts/qualify-machine-fireworks.sh PACK-DEV BOT FIXTURE-MMC` in an isolated
Linux checkout with matching official host/bot and no other mods. The script
uses fresh directories under its owned run folder and distinct loopback ports.
It checks only the in-game feature; no graphical or broad gameplay parity claim.
