//! SoulBeadItem and the persistent spiral pointing to the selected structure.
mod search;

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    effects::{ParticleOption, SOUND_PLAYERS},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase},
    native_entity::{self, ActorKind, Actors, Event, Phase, Spawn},
    player_transactions::SlotEdit,
    projectile_world::{self, NamedActors, ProjectileFactory, Summon},
    worldgen_lookup::{self, Lookup, Structures},
};
use serde::{Deserialize, Serialize};

use super::shared::{HOST, Host};
use crate::{CONTENT, actors, change_count};
use search::Search;

pub(crate) const ID: &str = "quark:soul_bead";
const LIFETIME: i32 = 6000;
// Minimum supported interaction dimensions for an otherwise invisible, nonphysical actor.
const SIZE: f32 = 0.001;
const STARTS_PER_TICK: usize = 8;

struct Runtime {
    actors: Actors,
    kind: ActorKind,
    named: NamedActors,
    structures: Structures,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static PENDING: Mutex<BTreeMap<usize, VecDeque<Request>>> = Mutex::new(BTreeMap::new());
static HAS_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn active() -> bool {
    crate::module_enabled("wraiths.json")
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::ItemUseStages)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    native_entity::require()?.require_player_journaled_spawn()?;
    projectile_world::require_named_actors()?;
    projectile_world::require_named_commands()?;
    worldgen_lookup::require_structures()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let actors = native_entity::require().map_err(|_| invalid)?;
    let runtime = Runtime {
        actors,
        kind: actors::kind(reg, actors)?,
        named: projectile_world::require_named_actors().map_err(|_| invalid)?,
        structures: worldgen_lookup::require_structures().map_err(|_| invalid)?,
    };
    projectile_world::require_named_commands()
        .map_err(|_| invalid)?
        .register::<Trail>(reg, ID, SIZE, SIZE)?;
    RUNTIME
        .set(runtime)
        .map_err(|_| RegistrationError::DuplicateId)
}

struct Request {
    player: i32,
    uuid: [u8; 16],
    slot: u32,
    held: Vec<u8>,
    creative: bool,
    position: [f64; 3],
    search: Search,
}

pub(crate) fn use_item(ctx: &ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    if ctx.phase != ItemUseStagePhase::Start {
        return ItemUseResult::Pass;
    }
    let (Some(host), Some(runtime), Some(player)) = (HOST.get(), RUNTIME.get(), ctx.player) else {
        return ItemUseResult::Pass;
    };
    // The release awards the use statistic even when this dimension has no target.
    host.mobs.award_stat(player, "minecraft:used", ID, 1);
    if let Some(request) = Request::new(host, runtime, ctx, player) {
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        let queue = pending.entry(ctx.world.id()).or_default();
        if !queue.iter().any(|other| other.player == request.player) {
            queue.push_back(request);
            HAS_PENDING.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    ItemUseResult::Handled
}

impl Request {
    fn new(
        host: &Host,
        runtime: &Runtime,
        ctx: &ItemUse<'_, ItemUseStagePhase>,
        player: Entity<'_>,
    ) -> Option<Self> {
        let view = player.view()?;
        let [x, y, z] = view.position;
        let origin = Pos {
            x: x.floor() as i32,
            y: y.floor() as i32,
            z: z.floor() as i32,
        };
        let search = Search::new(runtime.structures, host.tags, ctx.world, origin)?;
        let yaw = f64::from(view.yaw).to_radians();
        let reach = 2. * f64::from(view.pitch).to_radians().cos();
        Some(Self {
            player: player.id(),
            uuid: host.mobs.uuid(player)?,
            slot: if ctx.main_hand {
                player.player_selected_slot()?
            } else {
                40
            },
            held: ctx.stack.read()?,
            creative: ctx.creative,
            position: [x - yaw.sin() * reach, y + 0.25, z + yaw.cos() * reach],
            search,
        })
    }

    fn advance(
        &mut self,
        host: &Host,
        runtime: &Runtime,
        world: World<'_>,
        player: Entity<'_>,
    ) -> bool {
        if player.flags() & ENTITY_ALIVE == 0
            || host.mobs.uuid(player) != Some(self.uuid)
            || !matches!(host.mobs.game_mode(player), Some(0..=2))
            || self.creative != (host.mobs.game_mode(player) == Some(1))
            || (self.slot != 40 && player.player_selected_slot() != Some(self.slot))
            || player.player_inventory_stack(self.slot).as_deref() != Some(self.held.as_slice())
        {
            return false;
        }
        match self.search.advance(runtime.structures, world) {
            Lookup::Pending => true,
            Lookup::Absent | Lookup::Unavailable => false,
            Lookup::Found(target) => {
                self.publish(host, runtime, world, player, target);
                false
            }
        }
    }

    fn publish(
        &self,
        host: &Host,
        runtime: &Runtime,
        world: World<'_>,
        player: Entity<'_>,
        target: Pos,
    ) {
        let trail = Trail {
            life_ticks: 0,
            target_x: target.x,
            target_z: target.z,
        };
        let Ok(data) = fastnbt::to_bytes(&trail) else {
            return;
        };
        let settings = Spawn {
            uuid: actors::fresh_id(),
            position: self.position,
            width: SIZE,
            height: SIZE,
            physics: false,
            data: &data,
        };
        let published = if self.creative {
            runtime.actors.spawn(&world, runtime.kind, &settings)
        } else {
            let Some(after) = change_count(&self.held, -1) else {
                return;
            };
            runtime.actors.spawn_player_journaled(
                &world,
                runtime.kind,
                &settings,
                player,
                &[SlotEdit {
                    slot: self.slot,
                    expected: &self.held,
                    replacement: &after,
                }],
            )
        };
        if published && let Some(view) = player.view() {
            host.effects.play_sound(
                world,
                view.position,
                "quark:item.soul_powder.spawn",
                SOUND_PLAYERS,
                1.,
                1.,
            );
        }
    }
}

// Disk-backed structure starts can be pending. Release the queue lock before
// looking up entities or committing a player inventory and its new actor.
pub(crate) fn tick(world: World<'_>) {
    if !HAS_PENDING.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(host), Some(runtime)) = (HOST.get(), RUNTIME.get()) else {
        return;
    };
    let id = world.id();
    let Some(mut work) = ({
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        let work = pending.remove(&id);
        HAS_PENDING.store(!pending.is_empty(), std::sync::atomic::Ordering::Relaxed);
        work
    }) else {
        return;
    };
    for _ in 0..work.len().min(STARTS_PER_TICK) {
        let Some(mut request) = work.pop_front() else {
            break;
        };
        if host.entities.with_entity(world, request.player, |player| {
            request.advance(host, runtime, world, player)
        }) == Some(true)
        {
            work.push_back(request);
        }
    }
    if !work.is_empty() {
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        pending.entry(id).or_default().append(&mut work);
        HAS_PENDING.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Trail {
    life_ticks: i32,
    target_x: i32,
    target_z: i32,
}

impl ProjectileFactory for Trail {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&Trail::default()).ok()
    }
    fn summon_payload(_: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&Trail {
            life_ticks: (summon.number("lifeTicks").unwrap_or_default() as i32).clamp(0, LIFETIME),
            target_x: summon.number("targetX").unwrap_or_default() as i32,
            target_z: summon.number("targetZ").unwrap_or_default() as i32,
        })
        .ok()
    }
}

impl Trail {
    fn center(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let dx = f64::from(self.target_x) - x;
        let dz = f64::from(self.target_z) - z;
        let t = f64::from(self.life_ticks);
        let length = dx.hypot(dz);
        let step = if length < 1.0e-4 {
            0.
        } else {
            t * 0.08 / length
        };
        let (sin, cos) = (t * 0.32).sin_cos();
        [
            x + dx * step + cos * 1.5,
            y + 0.025 * t,
            z + dz * step + sin * 1.5,
        ]
    }

    fn emit(&self, host: &Host, world: World<'_>, at: [f64; 3]) {
        let center = self.center(at);
        for _ in 0..(LIFETIME - self.life_ticks).min(20) {
            let pos = center.map(|v| v + (rand::random::<f64>() - 0.5) * 0.4);
            host.effects.particles_with_options(
                world,
                "minecraft:dust",
                pos,
                [0.; 3],
                0.,
                1,
                ParticleOption::Dust {
                    rgb: [51, 30, 25],
                    scale: 1.,
                },
                None,
            );
            if rand::random::<f64>() < 0.05
                && let Some(sand) = CONTENT.get().and_then(|c| c.state("minecraft:soul_sand"))
            {
                host.effects.particles_with_options(
                    world,
                    "minecraft:falling_dust",
                    pos,
                    [0.; 3],
                    0.,
                    1,
                    ParticleOption::Block(sand),
                    None,
                );
            }
        }
        if rand::random::<f64>() < 0.1 {
            host.effects.play_sound(
                world,
                center,
                "quark:entity.soul_bead.idle",
                SOUND_PLAYERS,
                0.2,
                1.,
            );
        }
    }
}

pub(crate) fn event(event: Event<'_>, data: &[u8]) -> bool {
    let (Some(host), Some(runtime)) = (HOST.get(), RUNTIME.get()) else {
        return false;
    };
    if !matches!(event.phase, Phase::Loaded | Phase::Tick) {
        return false;
    }
    let actor = event.actor;
    let Ok(mut trail) = fastnbt::from_bytes::<Trail>(data) else {
        return false;
    };
    if event.phase == Phase::Loaded {
        runtime.named.assign(actor.entity, ID);
    } else if !(0..=LIFETIME).contains(&trail.life_ticks) {
        actor.entity.discard();
    } else if let Some(view) = actor.entity.view() {
        trail.emit(host, event.world, view.position);
        trail.life_ticks += 1;
        if trail.life_ticks > LIFETIME {
            actor.entity.discard();
        } else if let Ok(next) = fastnbt::to_bytes(&trail) {
            actor.set_data(&next);
        }
    }
    false
}
