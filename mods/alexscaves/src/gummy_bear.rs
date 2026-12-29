//! Gummy Bear potion -> sleeping digestion -> Licoroot scratch -> edible effect drops.
pub(super) mod combat;

use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{Value, nbt};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::SOUND_NEUTRAL,
    content::{Content, World},
    effects,
    entities::{self, Entity},
    fluid_world,
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mob_ai::{self, Goal, MobAiExtension, StatefulGoal, goal_control},
    mobs::{self, MobPose, MobsExtension},
    native_entity::PayloadEdit,
    player_transactions::StackEdit,
    stacks::{self, PotionEffect, StacksExtension},
};

pub(crate) const ID: &str = "alexscaves:gummy_bear";
const PAIRED: &str = "minecraft:potion_contents";
const PREFIX: u8 = 1;
static LICOROOT: OnceLock<[u32; 3]> = OnceLock::new();

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct Batch {
    potion: String,
    count: u8,
    emitted: u8,
}

struct State {
    sleep: u32,
    batch: Batch,
}

impl State {
    fn sleep_ticks(raw: &[u8]) -> Option<u32> {
        if *raw.first()? != PREFIX {
            return None;
        }
        let sleep = u32::from_le_bytes(raw.get(1..5)?.try_into().ok()?);
        (sleep <= 72_000).then_some(sleep)
    }

    fn read(raw: &[u8]) -> Option<Self> {
        if raw.is_empty() {
            return Some(Self {
                sleep: 0,
                batch: Batch::default(),
            });
        }
        let sleep = Self::sleep_ticks(raw)?;
        let batch: Batch = serde_json::from_slice(raw.get(5..)?).ok()?;
        (batch.count <= 4 && batch.emitted <= batch.count).then_some(Self { sleep, batch })
    }
    fn bytes(&self) -> Option<Vec<u8>> {
        let mut out = vec![PREFIX];
        out.extend_from_slice(&self.sleep.to_le_bytes());
        out.extend(serde_json::to_vec(&self.batch).ok()?);
        Some(out)
    }
    fn pending(&self) -> bool {
        self.batch.emitted < self.batch.count && !self.batch.potion.is_empty()
    }
}

#[derive(serde::Deserialize)]
struct PotionContents {
    value: SavedPotion,
}
#[derive(serde::Deserialize)]
struct SavedPotion {
    potion: String,
}

fn effects(potion: &str) -> Option<Vec<PotionEffect>> {
    let base = fastnbt::to_bytes(&nbt!({
        "id":"minecraft:potion", "count":1i32,
        "components":{"minecraft:potion_contents":{"potion":potion}}
    }))
    .ok()?;
    let effects = stacks::require_inspection().ok()?.potion_effects(&base)?;
    (!effects.is_empty()
        && effects.iter().all(|effect| {
            !matches!(
                effect.id.as_str(),
                "minecraft:instant_health" | "minecraft:instant_damage" | "minecraft:saturation"
            )
        }))
    .then_some(effects)
}

fn jellybean(potion: &str) -> Option<Vec<u8>> {
    let effects: Vec<Value> = effects(potion)?
        .into_iter()
        .map(|effect| {
            nbt!({
                "id":effect.id, "duration":effect.duration,
                "amplifier": i32::from(effect.amplifier),
                "ambient":0i8, "show_particles":1i8, "show_icon":1i8
            })
        })
        .collect();
    fastnbt::to_bytes(
        &nbt!({"id":"alexscaves:jelly_bean","count":1i32,"components":{
            "minecraft:potion_contents":{"potion":potion},
            "minecraft:food":{"nutrition":0i32,"saturation":0.0f32,"can_always_eat":1i8},
            "minecraft:consumable":{"animation":"eat","sound":"minecraft:entity.generic.eat",
            "consume_seconds":0.8f32,"has_consume_particles":1i8,
            "on_consume_effects":[{"type":"apply_effects","probability":1.0f32,"effects":effects}]}
        }}),
    )
    .ok()
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    combat::require(content)?;
    interaction::require()?.require_extension(InteractionExtension::MobUse)?;
    interaction::require_mob_hand_transaction()?.require_entity_edits()?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require()?.require_extension(MobsExtension::AgeAndBreeding)?;
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require_lifecycle()?;
    mobs::require_physics()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require()?.require_extension(MobAiExtension::NavigationQueries)?;
    mobs::require_loot()?.require_drop_paid_stack()?;
    fluid_world::require()?;
    stacks::require_inspection()?;
    stacks::require()?.require_extension(StacksExtension::Component)
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    combat::register(registry)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    interaction::require().map_err(missing)?.on_use_mob(
        registry,
        ID,
        crate::mob_catalog::interact,
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    // The released ordinary BreedGoal is priority five. Keep the existing
    // sleep/scratch and combat controls ahead of it.
    mobs::require()
        .map_err(missing)?
        .add_breeding_goal(registry, ID, 5, 1.0)?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Sleep>(
        registry,
        &Goal {
            kind: ID,
            key: 0x5ad0_e85b_540d_5921,
            priority: 1,
            controls: goal_control::MOVE | goal_control::JUMP,
        },
    )?;
    goals.add::<Scratch>(
        registry,
        &Goal {
            kind: ID,
            key: 0x8bb1_5cca_ffe3_1537,
            priority: 4,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::JUMP,
        },
    )
}

fn offer_breeding_fish(ctx: &mut UseMob<'_>) -> Option<UseResult> {
    let (Some(bear), Some(player), Ok(native)) = (ctx.mob, ctx.player, mobs::require()) else {
        return None;
    };
    let bytes = ctx.stack.read()?;
    let held: BTreeMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    let Some(Value::String(item)) = held.get("id") else {
        return None;
    };
    let matches = crate::candy_spawns::gummy_food(bear, item)?;
    // Validate the released color before native age, love and real payment.
    // A different color or unavailable native feeding is an ordinary pass,
    // as is the carrier Polar Bear's own non-food interaction.
    if matches && native.feed_breeding(bear, player, &mut ctx.stack) {
        Some(UseResult::Success)
    } else {
        Some(UseResult::Pass)
    }
}

pub(crate) fn feed(ctx: &mut UseMob<'_>) -> UseResult {
    if let Some(result) = offer_breeding_fish(ctx) {
        return result;
    }
    let result = (|| {
        let bear = ctx.mob?;
        let mobs = mobs::require().ok()?;
        let stacks = stacks::require().ok()?;
        let before = ctx.stack.read()?;
        let mut held: BTreeMap<String, Value> = fastnbt::from_bytes(&before).ok()?;
        if !matches!(held.get("id"),Some(Value::String(id)) if id == "minecraft:potion") {
            return None;
        }
        let raw = stacks.component(&before, PAIRED)?;
        let saved: PotionContents = fastnbt::from_bytes(&raw).ok()?;
        let potion = saved.value.potion;
        effects(&potion)?;
        let expected = mobs.state(bear)?;
        let old = State::read(&expected)?;
        if old.pending() {
            return None;
        }
        let sleep = 24000 * (2 + u32::try_from(ctx.world.random_int(2)?).ok()?);
        let count = 3 + u8::try_from(ctx.world.random_int(2)?).ok()?;
        let next = State {
            sleep,
            batch: Batch {
                potion,
                count,
                emitted: 0,
            },
        }
        .bytes()?;
        let remaining = if ctx.creative {
            before.clone()
        } else if ctx.stack.count() > 1 {
            held.insert(
                "count".into(),
                Value::Int(i32::try_from(ctx.stack.count() - 1).ok()?),
            );
            fastnbt::to_bytes(&held).ok()?
        } else {
            Vec::new()
        };
        let bottle = fastnbt::to_bytes(&nbt!({"id":"minecraft:glass_bottle","count":1i32})).ok()?;
        // The comparison admits one exact selected stack and one bear payload.
        Some(interaction::require_mob_hand_transaction().ok()?.compare(
            ctx,
            StackEdit {
                expected: &before,
                replacement: &remaining,
            },
            PayloadEdit {
                expected: &expected,
                replacement: &next,
            },
            (!ctx.creative).then_some(bottle.as_slice()),
            0,
            None,
        ))
    })();
    match result {
        Some(true) => {
            if let (Some(bear), Ok(sound)) = (ctx.mob, effects::require()) {
                sound.play_entity_sound(
                    ctx.world,
                    bear.id(),
                    "alexscaves:gummy_bear_eat",
                    SOUND_NEUTRAL,
                    1.,
                    1.,
                );
            }
            UseResult::Success
        }
        Some(false) => UseResult::Fail,
        None => UseResult::Pass,
    }
}

fn state(mob: Entity<'_>) -> Option<State> {
    State::read(&mobs::require().ok()?.state(mob)?)
}

pub(crate) fn tick(_: World<'_>, mob: Entity<'_>) {
    let Some((mobs, mut raw)) = mobs::require()
        .ok()
        .and_then(|mobs| mobs.state(mob).map(|state| (mobs, state)))
    else {
        return;
    };
    if let Some(sleep) = State::sleep_ticks(&raw).filter(|&ticks| ticks > 0) {
        // The sleep clock is the binary header, not another JSON serialization
        // per mob per tick for 48,000–72,000 genuine loaded ticks.
        raw[1..5].copy_from_slice(&(sleep - 1).to_le_bytes());
        mobs.set_state(mob, &raw);
    }
}

#[derive(Default)]
struct Sleep;
impl StatefulGoal for Sleep {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        mobs::require()
            .ok()
            .and_then(|mobs| mobs.state(mob))
            .and_then(|state| State::sleep_ticks(&state))
            .is_some_and(|sleep| sleep > 0)
    }
    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        if let Ok(physics) = mobs::require_physics() {
            physics.set_pose(mob, MobPose::Sitting);
        }
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(physics) = mobs::require_physics() {
            physics.set_pose(mob, MobPose::Standing);
        }
    }
}

#[derive(Clone, Copy)]
struct Site {
    tree: Pos,
    feet: Pos,
}

type ReadyScratch = BTreeMap<(&'static str, [u8; 16]), Site>;
static READY: Mutex<ReadyScratch> = Mutex::new(BTreeMap::new());
static HAS_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ready(world: World<'_>, mob: Entity<'_>, site: Site) {
    let (Some(dimension), Some(uuid)) = (
        world.dimension_id(),
        mobs::require().ok().and_then(|mobs| mobs.uuid(mob)),
    ) else {
        return;
    };
    READY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert((dimension, uuid), site);
    HAS_READY.store(true, std::sync::atomic::Ordering::Release);
}

// The ordinary mob goal owns a shared entity-tick fence. The serial world
// callback can take the exclusive checkpoint for the same, still-loaded bear.
pub(crate) fn publish_ready(world: World<'_>) {
    if !HAS_READY.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let ready = {
        let mut queued = READY.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ready = Vec::new();
        queued.retain(|(owner, uuid), site| {
            if *owner == dimension {
                ready.push((*uuid, *site));
                false
            } else {
                true
            }
        });
        if queued.is_empty() {
            HAS_READY.store(false, std::sync::atomic::Ordering::Release);
        }
        ready
    };
    if ready.is_empty() {
        return;
    }
    let (Ok(api), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    for (uuid, site) in ready {
        let Some(id) = mobs.by_uuid(world, &uuid) else {
            continue;
        };
        api.with_entity(world, id, |mob| {
            if mobs.kind(mob) == Some(ID) && valid(world, site) && near(mob, site) {
                let _ = emit(world, mob);
            }
        });
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

fn licoroot() -> Option<&'static [u32; 3]> {
    if let Some(states) = LICOROOT.get() {
        return Some(states);
    }
    let content = crate::CONTENT.get()?;
    let [Some(x), Some(y), Some(z)] =
        ["x", "y", "z"].map(|axis| content.state(&format!("alexscaves:licoroot[axis={axis}]")))
    else {
        return None;
    };
    Some(LICOROOT.get_or_init(|| [x, y, z]))
}

fn valid(world: World<'_>, site: Site) -> bool {
    let (Ok(fluid), Some(content)) = (fluid_world::require(), crate::CONTENT.get()) else {
        return false;
    };
    let Some(tree) = fluid.inspect(world, site.tree) else {
        return false;
    };
    if !licoroot().is_some_and(|roots| roots.contains(&tree.state)) {
        return false;
    }
    let Some(feet) = fluid.inspect(world, site.feet) else {
        return false;
    };
    let air = content.describe_state(feet.state).is_some_and(|id| {
        matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    });
    feet.fluid.is_none()
        && (air || feet.replaceable)
        && world.face_sturdy(site.feet.offset(0, -1, 0), 1)
}

fn near(mob: Entity<'_>, site: Site) -> bool {
    mob.view().is_some_and(|view| {
        let [x, y, z] = center(site.feet);
        let [a, b, c] = view.position;
        (x - a).powi(2) + (z - c).powi(2) < 4.0 && (y - b).abs() <= 1.0
    })
}

fn find(world: World<'_>, mob: Entity<'_>) -> Option<Site> {
    let ai = mob_ai::require().ok()?;
    let roots = licoroot()?;
    let around = Pos::from_coords(mob.view()?.position);
    let mut perimeter = Vec::with_capacity(160);
    let mut loaded = [moddedmc_api::abi::UNLOADED_STATE; 160];
    for radius in 0i32..=20 {
        for dy in [0, -1, 1, -2, 2, -3, 3, -4, 4, -5, 5, -6, 6] {
            perimeter.clear();
            for x in -radius..=radius {
                if x.abs() == radius {
                    for z in -radius..=radius {
                        perimeter.push(around.offset(x, dy, z));
                    }
                } else {
                    perimeter.push(around.offset(x, dy, -radius));
                    perimeter.push(around.offset(x, dy, radius));
                }
            }
            // Loaded-world batch query and numeric family comparison; unloaded
            // sentinels never count as a tree and do not load chunks as a side effect.
            if !world.read(&perimeter, &mut loaded[..perimeter.len()]) {
                return None;
            }
            for (&tree, &block) in perimeter.iter().zip(&loaded) {
                if !roots.contains(&block) {
                    continue;
                }
                for [dx, dz] in [[0, -1], [1, 0], [0, 1], [-1, 0]] {
                    let site = Site {
                        tree,
                        feet: tree.offset(dx, 0, dz),
                    };
                    if valid(world, site)
                        && (near(mob, site)
                            || ai.navigation_reaches(mob, center(site.feet), 0.0) == Some(true))
                    {
                        return Some(site);
                    }
                }
            }
        }
    }
    None
}

fn emit(world: World<'_>, mob: Entity<'_>) -> Option<()> {
    let mobs = mobs::require().ok()?;
    let uuid = mobs.uuid(mob)?;
    let before = mobs.state(mob)?;
    let mut state = State::read(&before).filter(State::pending)?;
    let jelly = jellybean(&state.batch.potion)?;
    state.batch.emitted += 1;
    let after = state.bytes()?;
    // Released spawnAtLocation uses 1F + nextFloat; the host owns native item motion.
    let height = 1.0 + world.random_float()?;
    moddedmc_api::mobs::require_loot()
        .ok()?
        .drop_paid_stack(
            world,
            mob,
            &uuid,
            PayloadEdit {
                expected: &before,
                replacement: &after,
            },
            &jelly,
            height,
        )
        .then_some(())
}

#[derive(Default)]
struct Scratch {
    site: Option<Site>,
    next_scan: i64,
    next_walk: i64,
    started: u8,
}
impl StatefulGoal for Scratch {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Some(now) = world.game_time() else {
            return false;
        };
        if now < self.next_scan
            || !state(mob).is_some_and(|state| state.sleep == 0 && state.pending())
            || !mobs::require()
                .ok()
                .and_then(|mobs| mobs.age(mob))
                .is_some_and(|age| age >= 0)
        {
            return false;
        }
        self.next_scan = now + 20 + i64::from(world.random_int(20).unwrap_or_default());
        self.site = find(world, mob);
        self.site.is_some()
    }
    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.site.is_some_and(|site| valid(world, site))
            && state(mob).is_some_and(|state| state.sleep == 0 && state.pending())
    }
    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.next_walk = world.game_time().unwrap_or_default();
        self.started = 0;
        self.tick(world, mob);
    }
    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        self.started = 0;
        self.site = None;
    }
    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(site), Some(now), Ok(ai)) = (self.site, world.game_time(), mob_ai::require())
        else {
            return;
        };
        if !near(mob, site) {
            self.started = 0;
            if now >= self.next_walk {
                self.next_walk = now + 40;
                ai.walk_to(mob, center(site.feet), 1.0);
            }
            return;
        }
        if self.started == 0 {
            ai.stop(mob);
        }
        self.started = self.started.saturating_add(1);
        if self.started < 15 {
            return;
        }
        ready(world, mob, site);
        self.started = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_valid_sleep_header_changes_the_active_count() {
        let state = State {
            sleep: 48000,
            batch: Batch {
                potion: "minecraft:swiftness".into(),
                count: 4,
                emitted: 1,
            },
        };
        let mut bytes = state.bytes().unwrap();
        assert_eq!(State::read(&bytes).unwrap().sleep, 48000);
        bytes[1..5].fill(0);
        let ready = State::read(&bytes).unwrap();
        assert_eq!(ready.sleep, 0);
        assert_eq!(ready.batch.emitted, 1);
        assert!(ready.pending());
    }
}
