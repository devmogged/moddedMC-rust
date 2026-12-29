# Block Spout: detect a lossy result before the machine spends anything

This opt-in experiment exercises the real recipe parser, item-stack host and two paid Block Spouts. It has not been run. Its purpose is to distinguish rejection **before selecting the recipe** from a later rejection when the output journal validates the stack. A machine that first starts the invalid recipe but later refuses to publish the output must fail this test.

Start each arm in its own clean world with the matching host, Create and Create: More Recipes packages. Use the exact same two authored DATA 129 recipes and seed `1798114744109725866`, which is also used by the existing Block Spout checkpoint control. Enable harness failure reporting, keep the logs, and do not reuse a half-completed run. The fixture deliberately uses two distinct block inputs so the matching recipes do not compete; neither input occurs as a result.

| Machine | Good input | Output and expected behavior |
| --- | --- | --- |
| (1026, 202, 1026) | Cobblestone and 1,000 mB water | The gold byproduct contains `floats: [1.25]`. JSON lowering produces an NBT Double whereas the native codec reads only Float list elements. A working preflight must reject the entire recipe and leave cobblestone, 1,000 mB, no item, and an idle machine. |
| (1033, 202, 1026) | Andesite and 1,000 mB water | Same output fields except `floats: []`: one smooth-stone work block, exactly one dropped stack of two gold ingots with the marker, `strings: ["kept"]` and the other three empty lists. Exactly 250 mB is spent. |

After 25 stepped ticks, the valid machine must be at `ProcessingTicks:76` with no debit or drop. Then read the invalid machine's **actual numeric** `ProcessingTicks` in that frozen world: the unpatched build is expected to show **76**, the candidate **-1**. The unpatched FAIL is valid only if the positive witness succeeded, the same fixture and packages were loaded, and that raw value was 76. A timeout or an unrelated startup failure is inconclusive. On the candidate, advance both machines and verify the paid positive and untouched negative state. Repeat after a clean cold boot without reseeding: check both cells and balances, the gold stack's raw count, marker and component lists, and compare its two raw UUIDs to make sure the saved item is the same one. Retain source/pin/package hashes and both normal stop/save receipts. A late publication refusal on baseline is not the claim.

The original `tests/scenarios/cmr-block-spout-results-checkpoint.txt` stays unchanged. This does not test the Custom Fan path, rendering, or model-data floats that the common JSON lowering cannot represent. It is not release or runtime evidence by itself.
