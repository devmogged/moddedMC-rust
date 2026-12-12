import assert from "node:assert/strict";
import test from "node:test";
import { findTripwires } from "./behaviour-tripwires.mjs";

test("flags throttles, changed constants and removed output, not moved or commented code", () => {
  const patch = [
    "@@ -1,9 +1,9 @@",
    "-const TRAIL_CADENCE: u32 = 1;",
    "+const TRAIL_CADENCE: u32 = 4;",
    "-const RANGE: f64 = 8.0;",
    "+const RANGE: f64 = 8.0;",
    "+    if age % 10 != 0 { return; }",
    "+    // every age % 20 == 0 in vanilla",
    "-    if !tick.is_multiple_of(20) { return; }",
    "+    if !tick.is_multiple_of(20) || idle { return; }",
    "-    publish_visual(world, mob);",
    "+    player.send_packet(&packet);",
  ].join("\n");
  const hits = findTripwires([
    { filename: "mods/x/src/lib.rs", patch },
    { filename: "tests/bench/lag.txt", patch: "@@ -1 +0,0 @@\n-probe items execute if entity @e" },
  ]);
  assert.deepEqual(hits.map(h => h.rule).sort(), [
    "constant TRAIL_CADENCE changed from 1",
    "game-state probe removed",
    "removed a packet, sound, particle or publish call",
    "work now runs only every Nth tick",
  ]);
});
