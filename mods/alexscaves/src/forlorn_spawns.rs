//! The exact 2.0.2 Forlorn pool. Native energy uses the biome's named spawn_costs.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW, UNLOADED_STATE,
        vanilla_spawn_reason,
    },
    content::{Content, World, WorldExtension},
    entities::{self, Entity},
    equipment::SpawnRandom,
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

use crate::{
    CONTENT,
    corrodent::ID as CORRODENT,
    underzealot::{GLOOMOTH, ID as UNDERZEALOT, VESPER},
};

const BIOME: &str = "alexscaves:forlorn_hollows";
const VESPER_CEILING: &str = "alexscaves:vesper_birth_ceiling";
const DOWN: u8 = 0;
const POOL: [Spawn<'_>; 4] = [
    ground(UNDERZEALOT, SpawnCategory::Monster, 100, 1, 1),
    ground(CORRODENT, SpawnCategory::Monster, 90, 3, 4),
    ground(VESPER, SpawnCategory::Monster, 60, 2, 3),
    ground(GLOOMOTH, SpawnCategory::Ambient, 20, 4, 4),
];

const fn ground(
    kind: &'static str,
    category: SpawnCategory,
    weight: i32,
    min_count: i32,
    max_count: i32,
) -> Spawn<'static> {
    Spawn {
        kind,
        biomes: BIOME,
        category,
        weight,
        min_count,
        max_count,
        location: SpawnLocation::OnGroundDefaultMob,
        carrier_rules: false,
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::MonsterSpawnDark,
        WorldExtension::FaceSturdy,
        WorldExtension::Dimension,
        WorldExtension::Random,
        WorldExtension::RawBrightness,
        WorldExtension::SkyLight,
        WorldExtension::WeatherState,
    ] {
        content.require_extension(extension)?;
    }
    entities::require_dimension_destinations()?;
    let native = mobs::require()?;
    native.require_extension(MobsExtension::NaturalSpawns)?;
    native.require_extension(MobsExtension::SpawnContext)
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    rule: mobs::SpawnRule,
) -> Result<(), RegistrationError> {
    let native = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for entry in &POOL {
        native.add_spawn(reg, entry, rule)?;
    }
    native.on_spawn_context(reg, UNDERZEALOT, natural_birth)?;
    native.on_spawn_context(reg, GLOOMOTH, moth_birth)?;
    native.on_spawn_context(reg, VESPER, vesper_birth)?;
    mobs::require_behavior()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure_move_control(reg, VESPER, crate::mob_catalog::move_control)
}

pub(crate) fn owns(kind: &str) -> bool {
    matches!(kind, UNDERZEALOT | CORRODENT | GLOOMOTH | VESPER)
}

pub(crate) fn allows(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    match check.kind {
        UNDERZEALOT | CORRODENT => world.monster_spawn_dark(check.position) == Some(true),
        VESPER => {
            world.monster_spawn_dark(check.position) == Some(true)
                && clear_column::<6>(world, check.position)
        }
        GLOOMOTH => moth_light(world, check.position) && clear_column::<5>(world, check.position),
        _ => false,
    }
}

fn clear_column<const N: usize>(world: World<'_>, position: Pos) -> bool {
    let Some(air) = air_states() else {
        return false;
    };
    let cells: [Pos; N] = std::array::from_fn(|i| Pos {
        y: position.y + i as i32,
        ..position
    });
    let mut states = [u32::MAX; N];
    world.read(&cells, &mut states) && states.into_iter().all(|state| air.contains(&Some(state)))
}

fn air_states() -> Option<&'static [Option<u32>; 3]> {
    static AIR: OnceLock<[Option<u32>; 3]> = OnceLock::new();
    let content = CONTENT.get()?;
    Some(AIR.get_or_init(|| {
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id))
    }))
}

pub(crate) fn is_air(world: World<'_>, pos: Pos) -> Option<bool> {
    let air = air_states()?;
    let mut state = [UNLOADED_STATE];
    (world.read(&[pos], &mut state) && state[0] != UNLOADED_STATE)
        .then(|| air.contains(&Some(state[0])))
}

fn birth_column(
    start: Pos,
    maximum: i32,
    max_y: i32,
    mut observe_air: impl FnMut(Pos) -> Option<bool>,
) -> Option<(Pos, bool)> {
    if start.y > max_y {
        return None;
    }
    let mut pos = start;
    for step in 0..=maximum {
        // Java returns air outside its exclusive build height, but the
        // loaded-cell interface correctly refuses that address.
        if pos.y == max_y {
            return Some((pos, true));
        }
        let is_air = observe_air(pos)?;
        if !is_air || step == maximum {
            return Some((pos, is_air));
        }
        pos.y = pos.y.checked_add(1)?;
    }
    None
}

fn spawn_column(world: World<'_>, start: Pos, climb: i32) -> Option<(Pos, bool)> {
    let height = entities::require_dimension_destinations()
        .ok()?
        .destination(world.dimension_id()?)?
        .max_y;
    birth_column(start, climb, height, |pos| is_air(world, pos))
}

fn feet_cell(mob: Entity<'_>) -> Option<Pos> {
    let [x, y, z] = mob.view()?.position.map(|axis| axis.floor() as i32);
    Some(Pos { x, y, z })
}

fn centered(cell: Pos, height: f64) -> [f64; 3] {
    [
        f64::from(cell.x) + 0.5,
        f64::from(cell.y) - height,
        f64::from(cell.z) + 0.5,
    ]
}

fn moth_birth(world: World<'_>, moth: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if reason != vanilla_spawn_reason::NATURAL {
        return;
    }
    let (Some(start), Some(extra)) = (feet_cell(moth), random.below(5)) else {
        return;
    };
    // The released Gloomoth samples 3–7 steps and stops at the first
    // non-air cell without choosing another column or a fixed height.
    if let Some((end, _)) = spawn_column(world, start, 3 + extra as i32) {
        moth.set_position(centered(end, 0.0));
        crate::gloomoth_light::set_flying(moth, true);
    }
}

fn vesper_birth(world: World<'_>, vesper: Entity<'_>, reason: u32, _: SpawnRandom<'_>) {
    if reason != vanilla_spawn_reason::NATURAL {
        return;
    }
    let (Some(start), Some(body), Ok(mobs)) = (feet_cell(vesper), vesper.body(), mobs::require())
    else {
        return;
    };
    // The end cell may still be air at the 100-step limit. Air starts
    // flight; a ceiling starts physical roosting beneath the cell.
    let Some((end, open)) = spawn_column(world, start, 100) else {
        return;
    };
    vesper.set_position(centered(end, body.max[1] - body.min[1]));
    mobs.set_no_gravity(vesper, true);
    if !open {
        set_vesper_ceiling(vesper, end);
    }
}

pub(crate) fn set_vesper_ceiling(vesper: Entity<'_>, cell: Pos) {
    let anchor = [cell.x, cell.y, cell.z].map(i32::to_le_bytes).concat();
    vesper.set_opaque_data(VESPER_CEILING, &anchor);
}

fn vesper_ceiling(vesper: Entity<'_>) -> Option<Pos> {
    let field = vesper.opaque_data(VESPER_CEILING)?;
    let field = <[u8; 12]>::try_from(field).ok()?;
    Some(Pos {
        x: i32::from_le_bytes(field[0..4].try_into().ok()?),
        y: i32::from_le_bytes(field[4..8].try_into().ok()?),
        z: i32::from_le_bytes(field[8..12].try_into().ok()?),
    })
}

pub(crate) fn vesper_is_roosting(vesper: Entity<'_>) -> bool {
    vesper_ceiling(vesper).is_some()
}

pub(crate) fn clear_vesper_roost(vesper: Entity<'_>) {
    if vesper_is_roosting(vesper) {
        vesper.set_opaque_data(VESPER_CEILING, &[]);
    }
}

pub(crate) fn pose_ceiling(vesper: Entity<'_>) -> Option<Pos> {
    let (view, body) = (vesper.view()?, vesper.body()?);
    Some(Pos {
        x: view.position[0].floor() as i32,
        y: (body.max[1] + f64::from(0.1_f32)).floor() as i32,
        z: view.position[2].floor() as i32,
    })
}

pub(crate) fn can_roost_at(world: World<'_>, above: Pos) -> bool {
    world.face_sturdy(above, DOWN)
        && [1, 2].into_iter().all(|offset| {
            above
                .y
                .checked_sub(offset)
                .is_some_and(|y| is_air(world, Pos { y, ..above }) == Some(true))
        })
}

pub(crate) fn maintain_vesper_roost(world: World<'_>, vesper: Entity<'_>) {
    let Some(anchor) = vesper_ceiling(vesper) else {
        return;
    };
    let (Some(view), Some(above)) = (vesper.view(), pose_ceiling(vesper)) else {
        return;
    };
    let mounted = vesper.vehicle().is_some();
    // The original validates posAbove(), not the initial spawn block. If an
    // actor gets bumped under another ceiling, do not hold it to empty air.
    let valid = can_roost_at(world, above);
    if mounted || !valid {
        clear_vesper_roost(vesper);
        if let Ok(mobs) = mobs::require() {
            mobs.set_no_gravity(vesper, false);
        }
        return;
    }
    if anchor != above {
        set_vesper_ceiling(vesper, above);
    }
    if let Ok(mobs) = mobs::require() {
        mobs.set_no_gravity(vesper, true);
    }
    // Let actual travel/collision hold the body against the ceiling.
    // VesperEntity.tick damps motion and adds this small upward lift.
    let motion = [
        view.motion[0] * f64::from(0.1_f32),
        view.motion[1] * f64::from(0.3_f32) + 0.08,
        view.motion[2] * f64::from(0.1_f32),
    ];
    vesper.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn moth_light(world: World<'_>, position: Pos) -> bool {
    let Some(sky) = world.sky_light(position) else {
        return false;
    };
    if world
        .random_int(32)
        .is_none_or(|sample| i32::from(sky) > sample)
    {
        return false;
    }
    let sky_darken = match world.weather_state() {
        Some(weather) if weather.thundering => Some(10),
        Some(_) => world.sky_darken(),
        None => None,
    };
    let light = sky_darken.and_then(|darken| world.raw_brightness(position, darken));
    light.is_some_and(|light| {
        world
            .random_int(8)
            .is_some_and(|sample| i32::from(light) <= sample)
    })
}

fn natural_birth(world: World<'_>, parent: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    if reason != vanilla_spawn_reason::NATURAL {
        return;
    }
    let (Ok(native), Ok(entities), Some(pose)) =
        (mobs::require(), entities::require(), parent.view())
    else {
        return;
    };
    // The source finalizer creates three recruits, possibly four. These are
    // direct births at the parent (not independent density candidates).
    let mut added = 0;
    while random.below(2).is_some_and(|extra| added < 3 + extra) {
        if let Some(id) = native.spawn(world, UNDERZEALOT, pose.position) {
            entities.with_entity(world, id, |recruit| {
                recruit.change(&EntityChange {
                    mask: SET_YAW | SET_BODY_YAW | SET_HEAD_YAW,
                    yaw: pose.yaw,
                    body_yaw: pose.body_yaw,
                    head_yaw: pose.head_yaw,
                    ..Default::default()
                });
            });
        }
        added += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{Pos, birth_column};

    #[test]
    fn release_birth_columns_stop_at_the_ceiling_the_bound_or_missing_terrain() {
        let start = Pos {
            x: 12,
            y: -40,
            z: 7,
        };
        let ceiling = Pos { y: -34, ..start };
        assert_eq!(
            birth_column(start, 100, 320, |pos| Some(pos.y < ceiling.y)),
            Some((ceiling, false))
        );
        assert_eq!(
            birth_column(start, 100, 320, |_| Some(true)),
            Some((Pos { y: 60, ..start }, true))
        );
        assert_eq!(
            birth_column(start, 3, 320, |_| Some(true)),
            Some((Pos { y: -37, ..start }, true))
        );
        assert_eq!(
            birth_column(start, 7, 320, |pos| Some(pos.y < ceiling.y)),
            Some((ceiling, false))
        );
        assert_eq!(
            birth_column(start, 100, 320, |pos| (pos.y < -38).then_some(true)),
            None
        );
        assert_eq!(
            birth_column(start, 100, -38, |pos| (pos.y < -38).then_some(true)),
            Some((Pos { y: -38, ..start }, true))
        );
    }
}
