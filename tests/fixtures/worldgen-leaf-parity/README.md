# Java 26.3 leaf parity fixtures (issue #5)

All reference captures use seed `20261120`. The engine's
`assets/tests/leaf_litter_decoration_order.csv` and `leaf_litter_java.csv`
are respectively the serial Java decoration order and the complete litter
states in the original inclusive X/Z box `(976,1008)` to `(1023,1055)`.
The latter records `x,y,z,facing,segment_amount`, in X/Z/Y order. The engine
test `leaf_litter_matches_serial_java_decoration` reconstructs the terrain
and replays this order, then checks the entire height of that box. Decoration
can write into adjacent chunks, so independently scheduled worlds are not
an appropriate exact-position oracle for this test.

To capture another Java order, compile `DecorationTrace.java` with JDK 25
and ASM 9 on the classpath. Package the class files into a Java agent with
manifest `Premain-Class: DecorationTrace` and a `Class-Path` entry pointing
to the ASM jar beside the agent. Start the official 26.3 server in a fresh
normal world with `-Dmax.bg.threads=1 -javaagent:<agent.jar>`, seed 20261120,
view and simulation distances 4. Disable random ticks, force-load
`944 976 1087 1087`, wait for generation to finish, then stop. Keep the
`MMCREPLAY_BEGIN` entries for chunk X 56..70 and Z 58..70 in emitted order;
check each has a matching `MMCREPLAY_END` and that the calls do not overlap.
The recorded trace contains 195 distinct chunks. Read the saved Java Anvil
region and enumerate the full-height litter states in the original box.
Keep Java jars and captures out of Git.

The `tree/` datapack reconstructs the E2d named-provider oak at chunk
`(64,64)` with a gold foundation. `tests/scenarios/worldgen-leaf-distance.txt`
checks all 54 generated leaves, the five trunk blocks and the foundation
at frozen tick 0 and after exactly 4 and 8 steps. The same console scenario
is valid on Java 26.3 and Pumpkin; pass `-Seed 20261120` to `scripts/scenario.ps1`.
`tests/scenarios/worldgen-leaf-chain.txt` independently exercises scheduled
distance propagation over a chunk boundary after 1, 4 and 8 ticks.

`tests/client/worldgen-leaf-parity.txt` exercises the live subject through
the isolated companion client. It uses litter coordinates common to the
Java and live Pumpkin captures, plus the generated oak. The barrier camera
supports are outside the observed blocks. Model checks and screenshots
complement the exact server-state comparisons; they do not replace them.
