# Enderiophage spawn eggs

The released 1.22.9 [spawn finalizer and dimension selector](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityEnderiophage.java) select variant 1 in the Overworld, 2 in the Nether and 0 otherwise for an ordinary AI-enabled actor. The native natural-spawn callback did not run for a real Survival egg. The old package consumed an egg in the Overworld but saved 0.

The new spawn-context callback handles only item use on a fresh registered Enderiophage with AI enabled and no saved state. It does not reroll natural spawns, command-created mobs or restored actors. Carrier-compatible authored NoAI eggs keep the prior native behavior; arbitrary Java entity-data variants are not qualified.

In an earlier isolated build of the broad port, a Linux server and actual protocol client used the candidate package (SHA-256 66cabf28973487db3e7fc4d45fe9135c301d6544a4db45ee2428ec06b2399177). Three ordinary eggs each cost one item and produced the expected registered species and variant, still present after restart. An aqua named NoAI egg and a non-egg command spawn both kept 0. The combined [scenario](../../../tests/scenarios/alexs-mobs-enderiophage-spawn-eggs.txt) passed all 41 checks. It marks already measured mobs persistent only so leaving their dimension does not despawn them during the shared restart.

This proves saved variant and item behavior, not that a graphical client displays the right skin. The separate Capsid vertical End Rod/Ender Eye conversion remains missing; an egg result does not qualify that path.

The independent before/after acceptance runner is [qualify-alex-enderiophage.sh](../../../scripts/qualify-alex-enderiophage.sh). Each side uses its own packaged native library and the same pinned server and client.
