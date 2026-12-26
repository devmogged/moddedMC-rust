# What a large Catfish can safely swallow

The [1.22.9 food goal](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityCatfish.java#L530-L536) checks a small mob’s actual type against the ignore tag. A Banana Slug does not become a pig just because players see a pig-shaped network actor. The [approach and feeding code](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityCatfish.java#L596-L619) checks that the fish can see its target. The port now uses the host's entity sight check rather than starting a ray at the fish's feet on the floor.

The existing storage interface can restore registered mobs and ordinary villagers. The port deliberately leaves other vanilla mobs alone, and does not swallow a vehicle or rider: the stored record does not preserve a whole riding group. The same exclusions apply while chasing and before committing custody. If the host refuses to return an occupied mouth position, the Catfish keeps its stored prey. No new host interface or engine pin is needed.

## Real server controls

| Scenario | What it proves |
| --- | --- |
| `alexs-mobs-catfish-prey-type` | The test pack excludes vanilla pigs and actual Cockroaches. A large Catfish swallows the eligible registered Banana Slug but leaves the other two actors. A Survival sea-pickle use facing a solid wall cannot publish the slug there; after removing the wall, another use returns one slug with its original UUID, gold custom name and 2 health. |
| `alexs-mobs-catfish-mounted-prey` | The slug can carry an armor stand, or ride it, without either being removed. Once dismounted, the same slug is edible and can be restored with its original UUID. |
| `alexs-mobs-catfish-prey-sight` | The slug survives a feeding window behind a solid glass partition. Removing the barrier allows a real capture and return. |
| `alexs-mobs-catfish-cargo` | The existing small-fish regression still transfers an exact custom-data diamond stack through capture, bucket, server restart and return. |

Each scenario starts with a fresh world, an ordinary Alex’s Mobs package, and a player using the real bucket. The two pre-fix controls failed in different ways: the old fish avoided the slug when its carrier was tagged, and removed the slug even while it carried the armor stand when that tag was absent. This coverage does not qualify other vanilla prey, arbitrary third-party save formats, or graphical animation.

## Small Catfish: returning a stored item

The [same release's spit method](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/entity/EntityCatfish.java#L491-L520) publishes the first stored stack with zero initial motion and a pickup delay of 30 ticks. The optional `moddedmc:delayed_item_drop` host call sets that delay at creation. It uses the same validation, plugin spawn event and refusal path as ordinary item drops. A refusal retains the stored stack; only a host without the optional interface uses its old 10-tick default. This is not a new transactional guarantee across process crashes.

The cargo scenario puts three custom-data diamonds through capture, bucketing and a cold restart. A Survival player calls the Catfish, stands on its returned stack and cannot take it with one tick still remaining. The test observes the first eligible tick separately before moving the player onto it and checking that the player receives exactly three tagged diamonds. In the same world, unrelated Bison shearing must still drop fur with the ordinary 10-tick pickup delay. A separate old-host control confirms the compatibility path. No client rendering or original media are involved.
