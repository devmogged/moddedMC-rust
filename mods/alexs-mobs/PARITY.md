# Alex's Mobs 1.22.9 parity
Source: release 1.22.9, Java source commit `4733c6f`; original assets withheld pending license verification.

- Gazelle: savanna spawn pools, herd panic and recovery, mutton/horn loot.
- Roadrunner and rattlesnake: desert/badlands spawn pools and floor/light checks, attributes, loot, timed melee and species-specific bite damage/poison; roadrunner periodic feathers (paused for juveniles), named Meep speed and environmental damage immunity, rattlesnake poison veto and warning/idle curl timing.
- Roadrunner passive behavior uses the existing saved entity snapshot for age/name once per 20 ticks because the host does not expose cheap native readers. Natural juvenile countdown is tracked between samples; external age/name changes may take up to one second to apply. The release's April Fools and super-secret configuration mode are not implemented.
- Rattlesnake warning/curl owns movement and look controls while curled, releases them for combat, and holds its curl after a predator leaves. The rabbit carrier does not provide the original travel override, model, rattle sound, or game event.
- Desert floor checks read the released species block tags and their shared am_spawns tag rather than hardcoded membership, so datapacks can adjust each species. Forge sand/gravel compatibility tags supply the vanilla 26.3 defaults. Default biome weights and group sizes match AMWorldRegistry (road 9/2–2, snake 12/1–2, gazelle 40/7–7); source rolls 1/0/0 are unconditional.
- Remaining for these three: exact entity geometry/animation/sounds, breeding/temptation and offspring, spawn eggs, item recipes/equipment (including roadrunner boots), roadrunner custom flutter, retaliation and target selection nuances, carrier-specific native behavior (including chicken egg laying), exact modded biome tag intersection and mod config reload.
- Remaining major release systems: all other species (overworld, aquatic, Nether, End and bosses), their per-species AI, interactions and progression, equipment and special items, Animal Dictionary, Citadel-based animation and rendering, spawn configuration, release data/assets and client parity.

Scenarios require coordinator runtime validation; carrier visuals do not establish client parity.
