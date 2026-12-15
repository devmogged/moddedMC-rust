//! AnimalBreedEggsGoal and AnimalLayEggGoal from Alex's Caves 2.0.2.

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{BlockUpdate, Content, UPDATE_ALL, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, StatefulGoal},
    mobs::{self, Mobs, MobsExtension},
    tags,
};

use crate::{CONTENT, cave_eggs, dinosaur_chops};

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::BlockSolid)?;
    content.require_extension(WorldExtension::CompareState)?;
    content.require_extension(WorldExtension::CompareTransition)?;
    entities::require()?.require_extension(EntitiesExtension::Players)?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    entities::require()?.require_opaque_data()?;
    mob_ai::require()?.require_land_teleport_clear()?;
    effects::require()?.require_particle_options()?;
    mobs::require_custom_breeding()?;
    mobs::require_policies()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    mobs.require_extension(MobsExtension::AgeAndBreeding)?;
    mobs.require_extension(MobsExtension::LogicalBreeding)?;
    mobs.require_extension(MobsExtension::PetsSeats)?;
    mobs.require_native_pet_state()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let breeding = mobs::require_custom_breeding().map_err(missing)?;
    let use_mob = interaction::require().map_err(missing)?;
    for kind in cave_eggs::species() {
        breeding.enable(registry, kind)?;
        use_mob.on_use_mob(registry, kind, crate::mob_catalog::interact)?;
    }
    mobs::require_policies()
        .map_err(missing)?
        .set_daylight_burning(registry, "alexscaves:subterranodon", false)
}

#[derive(serde::Deserialize)]
struct Held {
    id: String,
}

fn food(kind: &str, item: &str, tame: bool) -> bool {
    match kind {
        "alexscaves:atlatitan" | "alexscaves:relicheirus" | "alexscaves:grottoceratops" => {
            item == "alexscaves:tree_star"
        }
        "alexscaves:subterranodon" => matches!(item, "minecraft:cod" | "minecraft:cooked_cod"),
        "alexscaves:tremorsaurus" => {
            tame && matches!(item, dinosaur_chops::RAW | dinosaur_chops::COOKED)
        }
        "alexscaves:vallumraptor" => tame && item == "alexscaves:dinosaur_nugget",
        "alexscaves:tremorzilla" => item == "alexscaves:nuclear_bomb",
        _ => false,
    }
}

pub(crate) fn feed(ctx: &mut UseMob<'_>) -> UseResult {
    let (Ok(mobs), Some(mob), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Pass;
    };
    let Some(kind) = mobs.kind(mob) else {
        return UseResult::Pass;
    };
    let item = ctx
        .stack
        .read()
        .and_then(|s| fastnbt::from_bytes::<Held>(&s).ok());
    let id = item.as_ref().map_or("", |item| item.id.as_str());
    let owner = mobs.pet_owner(mob);
    if food(kind, id, owner.is_some()) {
        if mobs.feed_breeding(mob, player, &mut ctx.stack) {
            mobs.make_persistent(mob);
            return UseResult::Success;
        }
        return UseResult::Fail;
    }
    if kind == "alexscaves:subterranodon"
        && owner.is_none()
        && matches!(
            id,
            "alexscaves:trilocaris_tail" | "alexscaves:cooked_trilocaris_tail"
        )
        && let Some(uuid) = mobs.uuid(player)
    {
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        let tame = ctx.world.random_int(3) == Some(0) && mobs.update_native_pet(mob, uuid, false);
        mobs.make_persistent(mob);
        mobs.tame_effect(ctx.world, mob, tame);
        return UseResult::Success;
    }
    if let Some(owner) = owner
        && mobs.uuid(player) == Some(owner)
        && crate::dinosaur_pets::command(mobs, mob, player, owner, ctx.sneaking)
    {
        return UseResult::Success;
    }
    // A wolf carrier must never accept vanilla wolf taming or food.
    if kind == "alexscaves:vallumraptor" {
        return UseResult::Fail;
    }
    UseResult::Pass
}

const EGG: &[u8] = b"Egg";

fn carrying(mobs: Mobs, mob: Entity<'_>) -> bool {
    mobs.state(mob).is_some_and(|state| state == EGG)
}

pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn width(mob: Entity<'_>) -> Option<f64> {
    let body = mob.body()?;
    Some(body.max[0] - body.min[0])
}

fn ready(mobs: Mobs, mob: Entity<'_>) -> bool {
    mobs.love_ticks(mob).is_some_and(|ticks| ticks > 0)
        && mobs.age(mob) == Some(0)
        && !carrying(mobs, mob)
}

#[derive(Default)]
pub(crate) struct Courtship {
    mate: i32,
    elapsed: u32,
}

impl StatefulGoal for Courtship {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(mobs), Ok(entities), Some(body), Some(view)) =
            (mobs::require(), entities::require(), mob.body(), mob.view())
        else {
            return false;
        };
        if !ready(mobs, mob) {
            return false;
        }
        let kind = mobs.kind(mob);
        let min = body.min.map(|n| n - 8.);
        let max = body.max.map(|n| n + 8.);
        let mut closest = 8.;
        self.mate = 0;
        self.elapsed = 0;
        for id in entities.entities_in(world, min, max, mob.id()) {
            entities.with_entity(world, id, |other| {
                if mobs.kind(other) == kind
                    && ready(mobs, other)
                    && let Some(mate) = other.view()
                {
                    let d = distance(view.position, mate.position);
                    if d < closest {
                        closest = d;
                        self.mate = id;
                    }
                }
            });
        }
        self.mate != 0
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(mobs), Ok(entities)) = (mobs::require(), entities::require()) else {
            return false;
        };
        self.elapsed < 60
            && ready(mobs, mob)
            && entities.with_entity(world, self.mate, |mate| {
                mobs.kind(mate) == mobs.kind(mob) && ready(mobs, mate)
            }) == Some(true)
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(mobs), Ok(entities), Ok(ai), Some(view), Some(width)) = (
            mobs::require(),
            entities::require(),
            mob_ai::require(),
            mob.view(),
            width(mob),
        ) else {
            return;
        };
        self.elapsed += 1;
        entities.with_entity(world, self.mate, |mate| {
            let Some(target) = mate.view() else { return };
            ai.look_at(mob, target.position);
            ai.walk_to(mob, target.position, 1.);
            // BreedGoal runs every other tick. adjustedTickDelay(60) is 30.
            if self.elapsed >= 30
                && distance(view.position, target.position) < (width * 2. + 0.5).max(3.)
                && let Ok(breeding) = mobs::require_custom_breeding()
                && let Some(roll) = world.random_int(7)
                && breeding.finish_pair(mob, mate, (roll + 1) as u8)
            {
                mobs.set_state(mob, EGG);
            }
        });
    }
}

fn ground(pos: Pos) -> Pos {
    Pos {
        y: pos.y - 1,
        ..pos
    }
}

fn nest(world: World<'_>, pos: Pos) -> Option<(u32, u32)> {
    let air = world.block_state(pos)?;
    let block = CONTENT.get()?.describe_state(air)?;
    if !matches!(
        block.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ) {
        return None;
    }
    Some((air, cave_eggs::habitat(world, ground(pos))?))
}

// MoveToBlockGoal checks concentric square edges, alternating signs at each distance.
fn offsets(radius: i32) -> impl Iterator<Item = i32> {
    (0..=radius)
        .flat_map(|n| [Some(n), (n != 0).then_some(-n)])
        .flatten()
}

fn find_nest(world: World<'_>, [x, y, z]: [f64; 3]) -> Option<Pos> {
    let [x, y, z] = [x, y, z].map(|value| value.floor() as i32);
    for dy in [0, 1, -1] {
        for radius in 0..16 {
            for dx in offsets(radius) {
                for dz in offsets(radius).filter(|dz| dx.abs() == radius || dz.abs() == radius) {
                    let pos = Pos {
                        x: x + dx,
                        y: y + dy,
                        z: z + dz,
                    };
                    if nest(world, pos).is_some() {
                        return Some(pos);
                    }
                }
            }
        }
    }
    None
}

fn lay(world: World<'_>, mob: Entity<'_>, pos: Pos) {
    let (Some(content), Ok(mobs), Some((air, before))) =
        (CONTENT.get(), mobs::require(), nest(world, pos))
    else {
        return;
    };
    let Some(kind) = mobs.kind(mob) else { return };
    let Some(state) = cave_eggs::laid_state(world, kind) else {
        return;
    };
    if !world.compare_transition(
        BlockUpdate {
            position: pos,
            state,
            flags: UPDATE_ALL,
        },
        air,
        Some((
            "minecraft:block_place",
            cave_eggs::center(pos),
            Some(mob.id()),
        )),
    ) {
        return;
    }
    mobs.set_state(mob, &[]);
    let base = ground(pos);
    cave_eggs::sound(world, base, "minecraft:entity.turtle.lay_egg", 0.3);
    let bedding = if kind == "alexscaves:tremorzilla" {
        "alexscaves:unrefined_waste"
    } else {
        "alexscaves:fern_thatch"
    };
    if let Some(description) = content.describe_state(before)
        && let Some(id) = description.split('[').next()
        && tags::require().is_ok_and(|tags| tags.contains("block", "minecraft:dirt", id))
        && let Some(next) = content.state(bedding)
    {
        world.compare_transition(
            BlockUpdate {
                position: base,
                state: next,
                flags: UPDATE_ALL,
            },
            before,
            None,
        );
    }
}

#[derive(Default)]
pub(crate) struct LayEgg {
    target: Option<Pos>,
    next_search: i32,
    travel: i32,
    max_stay: i32,
    counter: u32,
}

impl LayEgg {
    fn approach(&self, mob: Entity<'_>) {
        if let Some(pos) = self.target
            && let Ok(ai) = mob_ai::require()
        {
            let [x, _, z] = cave_eggs::center(pos);
            ai.walk_to(mob, [x, f64::from(pos.y), z], 1.);
        }
    }
}

impl StatefulGoal for LayEgg {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !mobs::require().is_ok_and(|m| carrying(m, mob)) {
            return false;
        }
        if self.next_search > 0 {
            self.next_search -= 1;
            return false;
        }
        self.next_search = (201 + world.random_int(200).unwrap_or(0)) / 2;
        self.target = mob.view().and_then(|view| find_nest(world, view.position));
        self.target.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.travel >= -self.max_stay
            && self.travel <= 1200
            && mobs::require().is_ok_and(|m| carrying(m, mob))
            && self.target.is_some_and(|pos| nest(world, pos).is_some())
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.approach(mob);
        self.counter = 0;
        self.travel = 0;
        let extra = world.random_int(1200).unwrap_or(0);
        self.max_stay = 1200 + world.random_int(1200 + extra).unwrap_or(0);
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(pos), Some(view), Some(width)) = (self.target, mob.view(), width(mob)) else {
            return;
        };
        if distance(view.position, cave_eggs::center(pos)) < width.ceil() + 0.5 {
            self.travel -= 1;
            // The release compares the old value in layEggCounter++ > maxTime.
            self.counter += 1;
            if self.counter > 101 {
                lay(world, mob, pos);
            }
        } else {
            self.counter = 0;
            self.travel += 1;
            if self.travel % 40 == 0 {
                self.approach(mob);
            }
        }
    }
}
