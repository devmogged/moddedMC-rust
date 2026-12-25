mod stew;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, ContentEvent, NEIGHBOR_CHANGED, UNLOADED_STATE},
    block_fire, block_physics,
    content::{Block, Content, NeighborShape, Placement, State, World},
    fluid_world::{self, FluidWorld},
    interaction::BlockItemPlaced,
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;

use crate::{
    crops::{at, offset, update},
    pot::Stack,
};

pub(super) const SHRUB: &str = "farmersdelight:sandy_shrub";
pub(super) const RICE: &str = "farmersdelight:wild_rice";
pub(super) const PLANTS: [(&str, &str); 7] = [
    (SHRUB, "Sandy Shrub"),
    ("farmersdelight:wild_cabbages", "Wild Cabbages"),
    ("farmersdelight:wild_onions", "Wild Onions"),
    ("farmersdelight:wild_tomatoes", "Wild Tomatoes"),
    ("farmersdelight:wild_carrots", "Wild Carrots"),
    ("farmersdelight:wild_potatoes", "Wild Potatoes"),
    ("farmersdelight:wild_beetroots", "Wild Beetroots"),
];
const SPREAD_LIMIT: usize = 10;
const PLANT_OUTLINE: CollisionBox = CollisionBox {
    min: [2.0 / 16.0, 0.0, 2.0 / 16.0],
    max: [14.0 / 16.0, 13.0 / 16.0, 14.0 / 16.0],
};

struct Host {
    tags: Tags,
    fluids: FluidWorld,
    stacks: ItemStacks,
}
static HOST: OnceLock<Host> = OnceLock::new();

struct States {
    air: u32,
    other_air: [Option<u32>; 2],
    plants: [Option<u32>; PLANTS.len()],
    rice: [[Option<u32>; 2]; 2],
}
static STATES: OnceLock<States> = OnceLock::new();

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_state_shapes()?;
    block_fire::require()?;
    block_physics::require()?;
    let _ = HOST.set(Host {
        tags: tags::require()?,
        fluids: fluid_world::require()?,
        stacks: stacks::require()?,
    });
    Ok(())
}

fn states() -> Option<&'static States> {
    if let Some(ids) = STATES.get() {
        return Some(ids);
    }
    let content = crate::CONTENT.get()?;
    let states = States {
        air: content.state("minecraft:air")?,
        other_air: ["minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id)),
        plants: PLANTS.map(|(id, _)| content.state(id)),
        rice: ["lower", "upper"].map(|half| {
            [false, true].map(|waterlogged| {
                content.state(&format!("{RICE}[half={half},waterlogged={waterlogged}]"))
            })
        }),
    };
    Some(STATES.get_or_init(|| states))
}

fn state<'a>(properties: &'a str, physical: &'a str, model: &'a str) -> State<'a> {
    State {
        properties,
        physical,
        model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[],
    }
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    stew::register(registry)?;
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, display_name) in PLANTS {
        let path = id
            .split_once(':')
            .ok_or(RegistrationError::InvalidDefinition)?
            .1;
        let model = format!("farmersdelight:block/{path}");
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: "",
                item_model: &format!("farmersdelight:item/{path}"),
                states: &[state(
                    "",
                    if id == SHRUB {
                        "minecraft:short_grass"
                    } else {
                        "minecraft:dandelion"
                    },
                    &model,
                )],
            },
            None,
        )?;
        content.set_state_shapes(registry, id, &[], &[PLANT_OUTLINE], None)?;
        if id != SHRUB {
            fire.set(registry, id, 60, 100, false, false)?;
        }
    }
    // WildRiceBlock#getFluidState depends on HALF alone, even if a
    // structure placed a nonstandard WATERLOGGED value. Keep all four
    // selectors distinct. Unlike seagrass and tall grass, these two
    // collision-free templates also reject placing another block into
    // their cells (WildRiceBlock#canBeReplaced returns false).
    let states = [
        state(
            "half=lower,waterlogged=true",
            "minecraft:kelp_plant",
            "farmersdelight:block/wild_rice_bottom",
        ),
        state(
            "half=lower,waterlogged=false",
            "minecraft:kelp_plant",
            "farmersdelight:block/wild_rice_bottom",
        ),
        state(
            "half=upper,waterlogged=false",
            "minecraft:rose_bush[half=upper]",
            "farmersdelight:block/wild_rice_top",
        ),
        state(
            "half=upper,waterlogged=true",
            "minecraft:rose_bush[half=upper]",
            "farmersdelight:block/wild_rice_top",
        ),
    ];
    content.add_block(
        registry,
        &Block {
            id: RICE,
            display_name: "Wild Rice",
            entity: "",
            item_model: "farmersdelight:item/wild_rice",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    // The release copies TALL_GRASS, including its sounds on both halves.
    block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, RICE, 0.0, 0.0, false, "minecraft:tall_grass")
}

fn soil(state: u32, tag: &str) -> bool {
    let Some((host, content)) = HOST.get().zip(crate::CONTENT.get()) else {
        return false;
    };
    content.describe_state(state).is_some_and(|selector| {
        host.tags
            .contains("block", tag, selector.split('[').next().unwrap_or_default())
    })
}

fn floor_supported(state: u32, sandy: bool) -> bool {
    soil(state, "minecraft:sand") || (!sandy && soil(state, "farmersdelight:dirt"))
}

/// Same loaded-cell predicate as Level.isEmptyBlock in cultivated and wild crop growth.
pub(super) fn empty_plant_space(state: u32) -> bool {
    states().is_some_and(|ids| ids.is_air(state))
}

fn upper(pos: Pos) -> Pos {
    offset(pos, 0, 1, 0)
}

fn lower(pos: Pos) -> Pos {
    offset(pos, 0, -1, 0)
}

pub(super) fn place_rice(context: Placement<'_>) -> Option<u32> {
    let ids = states()?;
    let source = HOST
        .get()?
        .fluids
        .inspect(context.world, context.position)?;
    if source.source
        && source.fluid.as_deref() == Some("minecraft:water")
        && at(context.world, upper(context.position)).is_some_and(|top| ids.is_air(top))
    {
        return ids.rice[0][1];
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RiceHalf {
    Lower,
    Upper,
}

impl States {
    // WildRiceBlock.getStateForPlacement uses BlockState.isAir, not
    // replaceability. Only loaded cells reach this predicate.
    fn is_air(&self, state: u32) -> bool {
        state == self.air || self.other_air.contains(&Some(state))
    }

    // WildCropBlock uses LevelReader.isEmptyBlock. The sandy shrub's
    // patch_sandy_shrub feature instead matches minecraft:air explicitly.
    fn can_spread_into(&self, state: u32, sandy: bool) -> bool {
        if sandy {
            state == self.air
        } else {
            self.is_air(state)
        }
    }

    fn rice_half(&self, state: u32) -> Option<RiceHalf> {
        if self.rice[0].contains(&Some(state)) {
            Some(RiceHalf::Lower)
        } else if self.rice[1].contains(&Some(state)) {
            Some(RiceHalf::Upper)
        } else {
            None
        }
    }
}

impl RiceHalf {
    fn survives_update(
        self,
        direction: u8,
        neighbor: Option<Self>,
        ground: impl FnOnce() -> bool,
    ) -> bool {
        const DOWN: u8 = 0;
        const UP: u8 = 1;
        match (self, direction) {
            (Self::Lower, UP) => neighbor == Some(Self::Upper),
            (Self::Upper, DOWN) => neighbor == Some(Self::Lower),
            (Self::Lower, DOWN) => ground(),
            _ => true,
        }
    }
}

pub(super) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let ids = states()?;
    if ids.plants.contains(&Some(state)) {
        return Some(
            at(world, lower(pos))
                .is_some_and(|base| floor_supported(base, Some(state) == ids.plants[0])),
        );
    }
    let half = ids.rice_half(state)?;
    // The host calls this placement check before *every* neighbor update.
    // The installed plant must instead check only the face that changed.
    if at(world, pos) == Some(state) {
        return Some(true);
    }
    if half == RiceHalf::Upper {
        return Some(
            at(world, lower(pos)).is_some_and(|bottom| ids.rice[0].contains(&Some(bottom))),
        );
    }
    let below = at(world, lower(pos)).is_some_and(|base| floor_supported(base, false));
    let upper_fits = at(world, upper(pos))
        .is_some_and(|top| ids.is_air(top) || ids.rice[1].contains(&Some(top)));
    let water = HOST
        .get()?
        .fluids
        .inspect(world, pos)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some("minecraft:water"));
    Some(below && upper_fits && water)
}

pub(super) fn neighbor_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let ids = states()?;
    let half = ids.rice_half(query.state)?;
    if query.neighbor_state == UNLOADED_STATE {
        return Some(query.state);
    }
    if !half.survives_update(query.direction, ids.rice_half(query.neighbor_state), || {
        floor_supported(query.neighbor_state, false)
    }) {
        // Use the host break path: restore the source water and let the
        // paired-half predicate in the release loot table decide the drop.
        return Some(ids.air);
    }
    HOST.get()?
        .fluids
        .schedule_default_tick(query.world, query.position, "minecraft:water");
    Some(query.state)
}

pub(super) fn placed(context: &BlockItemPlaced<'_>) -> Option<()> {
    let ids = states()?;
    if !ids.rice[0].contains(&Some(context.state)) {
        return None;
    }
    let top = upper(context.position);
    let previous = at(context.world, top).filter(|&state| ids.is_air(state))?;
    context
        .world
        .compare_transition(update(top, ids.rice[1][0]?), previous, None)
        .then_some(())
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some(ids) = states() else { return };
    for event in events {
        let pos = event.position;
        if event.reason == NEIGHBOR_CHANGED
            && ids.plants.contains(&Some(event.state))
            && at(world, pos) == Some(event.state)
            && can_survive(world, pos, event.state) == Some(false)
        {
            world.destroy(pos, true);
        }
    }
}

fn spread_site(world: World<'_>, pos: Pos, ids: &States, sandy: bool) -> Option<u32> {
    let previous = at(world, pos).filter(|&state| ids.can_spread_into(state, sandy))?;
    floor_supported(at(world, lower(pos))?, sandy).then_some(previous)
}

pub(super) fn bonemeal(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let ids = states()?;
    if ids.rice.iter().flatten().any(|&id| id == Some(state)) {
        if rand::rng().random::<f32>() < 0.3 {
            HOST.get()?.stacks.spawn(
                world,
                [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.25,
                    f64::from(pos.z) + 0.5,
                ],
                [0.0, 0.1, 0.0],
                &Stack::plain(RICE).bytes()?,
            );
        }
        return Some(true);
    }
    let kind = ids.plants.iter().position(|&id| id == Some(state))?;
    let mut rng = rand::rng();
    if kind == 0 {
        for _ in 0..32 {
            let dx = rng.random_range(0..3) - rng.random_range(0..3);
            let dy = rng.random_range(0..4) - rng.random_range(0..4);
            let dz = rng.random_range(0..3) - rng.random_range(0..3);
            let candidate = offset(upper(pos), dx, dy, dz);
            if let Some(previous) = spread_site(world, candidate, ids, true) {
                world.compare_transition(update(candidate, state), previous, None);
            }
        }
        return Some(true);
    }
    if rng.random::<f32>() >= 0.8 {
        return Some(true);
    }
    let mut local = 0;
    for z in -4..=4 {
        for y in -1..=1 {
            for x in -4..=4 {
                if at(world, offset(pos, x, y, z)) == Some(state) {
                    local += 1;
                    if local >= SPREAD_LIMIT {
                        return Some(true);
                    }
                }
            }
        }
    }
    let adjacent = |origin, rng: &mut rand::rngs::ThreadRng| {
        offset(
            origin,
            rng.random_range(-1..=1),
            rng.random_range(0..2) - rng.random_range(0..2),
            rng.random_range(-1..=1),
        )
    };
    let mut origin = pos;
    let mut next = adjacent(origin, &mut rng);
    for _ in 0..4 {
        if spread_site(world, next, ids, false).is_some() {
            origin = next;
        }
        next = adjacent(origin, &mut rng);
    }
    if let Some(previous) = spread_site(world, next, ids, false) {
        world.compare_transition(update(next, state), previous, None);
    }
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::RiceHalf::{Lower, Upper};

    #[test]
    fn rice_and_wild_crops_accept_all_resolved_air_variants_but_shrubs_do_not() {
        let ids = super::States {
            air: 0,
            other_air: [Some(17), Some(27)],
            plants: [None; super::PLANTS.len()],
            rice: [[None; 2]; 2],
        };
        for air in [0, 17, 27] {
            assert!(ids.is_air(air));
            assert!(ids.can_spread_into(air, false));
            assert_eq!(ids.can_spread_into(air, true), air == 0);
        }
        for blocked in [8, super::UNLOADED_STATE] {
            assert!(!ids.is_air(blocked));
            assert!(!ids.can_spread_into(blocked, false));
            assert!(!ids.can_spread_into(blocked, true));
        }
        let partial = super::States {
            other_air: [None, Some(27)],
            ..ids
        };
        assert!(!partial.is_air(17));
        assert!(partial.is_air(27));
    }

    #[test]
    fn rice_rechecks_only_the_changed_vertical_face() {
        for half in [Lower, Upper] {
            for direction in 2..6 {
                assert!(half.survives_update(direction, None, || panic!("side checked ground")));
            }
        }
        assert!(Upper.survives_update(1, None, || false));
        assert!(Lower.survives_update(0, None, || true));
        assert!(!Lower.survives_update(0, None, || false));
        for neighbor in [None, Some(Lower), Some(Upper)] {
            assert_eq!(
                Lower.survives_update(1, neighbor, || false),
                neighbor == Some(Upper)
            );
            assert_eq!(
                Upper.survives_update(0, neighbor, || false),
                neighbor == Some(Lower)
            );
        }
    }
}
