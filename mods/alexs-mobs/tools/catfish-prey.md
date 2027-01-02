# Large Catfish prey

The [1.22.9 food goal](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityCatfish.java#L530-L536) excludes a small mob by its actual species, not by the vanilla shape other clients see. The [feeding code](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityCatfish.java#L596-L619) checks whether the fish can see its target.

The port checks the registered species and uses the host’s sight test for both living prey and loose food, just as the original goal does. It deliberately refuses prey that is riding or carrying another actor. The host’s existing single-mob save/restore does not preserve a whole riding group. It also continues to refuse vanilla prey other than villagers, which this restore interface cannot reconstruct. Smaller Catfish still store loose item stacks with their count and components.

## Reproduce the gameplay checks

Run the named scenario using an ordinary package built from the same checkout, a matching server and test client, and one fresh world per case.

| Scenario under `tests/scenarios/` | What to observe |
| --- | --- |
| `alexs-mobs-catfish-prey-type` | The datapack ignores pigs and registered Cockroaches. An eligible Banana Slug with a pig carrier is swallowed; the piglet and Cockroach remain. Block the mouth once, then release the same UUID and gold name at 2 health with a Survival sea pickle. |
| `alexs-mobs-catfish-mounted-prey` | Both actors remain while the slug carries an armor stand and while it rides the stand. After dismount the same slug can be swallowed and restored. |
| `alexs-mobs-catfish-prey-sight` | A glass wall blocks feeding. Removing the wall and bringing the actors within reach permits swallowing and release. |
| `alexs-mobs-catfish-small-prey-control` | A small fish eats one stack of three marked diamonds. Two ordinary uses return only one matching stack; the sea pickle is not consumed. |

These prey tests do not establish support for every mod’s save format, a pickup delay, bucket hand placement, or rendered animation.

## Time before a returned item can be picked up

The [1.22.9 Catfish spit method](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityCatfish.java#L491-L520) returns the first stored item with zero initial motion and a 30-tick pickup delay. The port uses the optional `moddedmc:delayed_item_drop` table to set this when the item is created. A host without the table keeps the old delay. A host that refuses a drop keeps the cargo: the mod must not retry using the old call. This is not a crash-atomic transaction.

Run `alexs-mobs-catfish-pickup-delay` with a matching server, regular Alex’s Mobs package, one Survival player and a fresh world. The small Catfish must actually swallow and return one stack of three marked diamonds. Read age, remaining delay, daytime and absolute game time at creation, just before eligibility and on the first eligible tick. Check the player has no diamonds early, then obtains all three once. Shear a Bison in the same world: its fur must still start at 10 ticks. The separate prey scenarios above cover the unchanged targeting and riding behavior. No rendering or media is needed.

## Additional historical draft cargo coverage

The separate `alexs-mobs-catfish-cargo` fixture also took the exact marked three-diamond stack through capture, bucket, server restart and return, with the measured ordinary Bison 10-tick drop control. The earlier draft controls specifically distinguished a carrier-tag avoidance error from swallowed rider/vehicle custody. These are separate historical results; the current combined tree requires its own qualification.
