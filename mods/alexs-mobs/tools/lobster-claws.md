# Lobster pincers and snap

A blue Lobster that retaliates now closes both claws over five ticks and opens them over the next five. The attack offsets add to the supplied model's rest pose and walking animation; they do not change damage, range, or skin. The original [entity clock](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityLobster.java) emits one snap on the fourth tick even if the target disappears. The matching [1.22.9 model](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/client/model/ModelLobster.java) gives the left/right arms offsets of +45°/−45° at full closure and the hands −30°/+30°.

## What the live clients saw

The old mod dealt its initial hit but sent no claw movement. A first candidate could get stuck halfway closed when AI was disabled. Separating the short gesture from the AI scheduler fixed that, revealing a second issue: disabling AI skipped the original snap. On the corrected native package (SHA-256 `9a2dceacba41191bb6092937ec7e00b1e30547ddcb905fabb696c49e00682dca`), six isolated scenarios passed 55 server/harness assertions. Eleven real headless player captures were also decoded independently:

| Control | Observation |
| --- | --- |
| Ordinary retaliation | Four signed joint rotations followed 0,1,2,3,4,5,4,3,2,1,0, then cleared. One positional snap arrived between rising poses 3 and 4. A second untreated Lobster never pinched. |
| Target removed mid-pinch | The animation and sound continued. A second player who joined before the snap saw the remaining movement and received it once. |
| AI disabled mid-pinch | The claws returned to neutral and both nearby players received the snap exactly once. |
| AI enabled again | No second snap was emitted when the old goal resumed after the gesture. |
| Late observer | A player who joined after the snap saw 3,2,1,0 and then neutral, without hearing the previous snap. |
| Saved before the snap | The original player had seen 0,1,2. After restart, the new observer got neutral only; no stale sound or attack was replayed. |

The isolated acceptance used the public stock Linux server and headless bot. These packets establish **what the server sent**, not what a speaker played or how Minecraft interpolated frames. The 57 mod unit tests include independent four-joint math and a duplicate/missed-tick/identity control. A fresh exact-head CI run is separate.

The host keeps only active ten-tick gestures, scoped by world, runtime entity ID, UUID and start age. On older hosts without a usable actor clock, or if the bounded cosmetic queue is full, the native goal keeps its old sound timing. That exceptional path is not a claim of interrupted-AI parity. The optional model presentation API does not gate sound or damage.

## Replay

Use the ordinary `scripts/scenario.ps1` runner against a matched server, bot and source-built mod. Set `MODDEDMC_BOT_CAPTURE=1` and give each case a fresh game directory, packet capture directory and port pair. The `alexs-mobs-lobster-pinch-{ordinary,removed,noai,restart,reenable,late-after}` scenarios await a per-player fence. A green console log alone is not enough.

- `python scripts/check_alex_lobster_pinch_packets.py ordinary bot-pinchwitness.packets --snap timed` checks all four joints and the rising snap.
- For a second observer, use `late bot-latepinch.packets --snap nearby`, or `--snap silent` in the late-after case.
- For restart, use `interrupted bot-pinchwitness.packets --snap silent` on the old connection and `restored bot-rewatch.packets --snap silent` on the new one.
- `tests/client/alexs-mobs-lobster-pinch.txt` is the separate graphical check. Run it with a real installed Minecraft client, matching Companion and the version-matched source rig. `scripts/check_alex_lobster_claws.py <report.json>` checks final rendered joint rotations rather than treating packets as screenshots. This graphical gate remains open.

A separate private, self-contained package (`0f966d177eeebc5ae32b0a4049f52bb923cf65be64abab5db5d25c0858c68d56`) passed the interrupted-AI test with the original six source-matched PNGs. The joining client fetched ZIP `aa2d44d3a11fe90225054512a0e347dcc17811e0`. Its six exact texture hashes, 12-part rig, 11 idle/walk channels and original source notice matched the package. No overlay was used.

The pull request contains code, reproducible fixtures and the staging recipe only. It does not publish the original image or sound files.
