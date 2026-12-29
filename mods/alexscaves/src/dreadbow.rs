//! Alex's Caves 2.0.2 Dreadbow: paid held use, released rain and DarkArrow flight.
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{LazyLock, Mutex, PoisonError},
};

use crate::weapon_enchantments::Levels;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_PLAYERS},
    entities::{self, EntitiesExtension, Entity},
    interaction::{self, ItemUse, ItemUseControl, ItemUseStagePhase},
    mobs,
    player_transactions::{self, SlotEdit},
    projectile_world::{self, ArrowAmmunition, NativeArrowPickup, NativeArrowShot, NativeArrows},
    stacks,
};

mod flight;

use flight::{DarkArrow, aim, nearest};
pub(crate) use flight::{Factory, PROJECTILE, actor_event, nearest as nearest_projectile_target};

pub(crate) const ID: &str = "alexscaves:dreadbow";
const USE_TICKS: NonZeroU32 = NonZeroU32::new(72_000).unwrap();
const RELEASE: &str = "alexscaves:dreadbow_release";
const RAIN: &str = "alexscaves:dreadbow_rain";
const ARROW: &str = "minecraft:arrow";
const DARK_NOCK: &str = "alexscaves:dark_nock";
const RELENTLESS: &str = "alexscaves:relentless_darkness";
const SHADED: &str = "alexscaves:shaded_respite";
const PRECISE: &str = "alexscaves:precise_volley";
const TWILIGHT: &str = "alexscaves:twilight_perfection";

type Compound = HashMap<String, Value>;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::ClipColliders,
        WorldExtension::FluidId,
        WorldExtension::Random,
        WorldExtension::SkyLight,
        WorldExtension::Surface,
    ] {
        content.require_extension(extension)?;
    }
    let api = entities::require()?;
    for extension in [
        EntitiesExtension::CollisionBox,
        EntitiesExtension::Movement,
        EntitiesExtension::Pickable,
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::RidingQueries,
    ] {
        api.require_extension(extension)?;
    }
    projectile_world::require_actor_contact()?;
    projectile_world::require_named_commands()?;
    projectile_world::require_native_arrows()?;
    player_transactions::require()?.require_item_use()?;
    effects::require()?.require_entity_sound()?;
    stacks::require()?.require_damage()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .item_use_animation(reg, ID, 1_200)
}

fn compound_mut<'a>(root: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match root
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

#[derive(Clone, Copy, Default)]
struct Charge {
    quick: i32,
    auto: bool,
    precise: bool,
    shaded: bool,
    twilight: i32,
}

impl Charge {
    fn read(before: &[u8]) -> Option<Self> {
        let stack: Compound = fastnbt::from_bytes(before).ok()?;
        if !matches!(stack.get("id"), Some(Value::String(id)) if id == ID) {
            return None;
        }
        let levels = Levels::from_stack(&stack);
        let level = |name| i32::from(levels.level(name, u8::MAX));
        Some(Self {
            quick: level(DARK_NOCK),
            auto: level(RELENTLESS) != 0,
            precise: level(PRECISE) != 0,
            shaded: level(SHADED) != 0,
            twilight: level(TWILIGHT),
        })
    }

    fn draw_ticks(self) -> u32 {
        if self.auto {
            5
        } else {
            (40 - 8 * self.quick.clamp(0, 3)) as u32
        }
    }

    fn power(self, used: u32) -> f32 {
        let draw = used.min(self.draw_ticks()) as f32 / self.draw_ticks() as f32;
        (draw * draw + 2. * draw) / 3.
    }

    fn perfect(self, used: u32) -> bool {
        self.twilight > 0
            && (self.draw_ticks()..self.draw_ticks() + 4 + 3 * (self.twilight - 1) as u32)
                .contains(&used)
    }
}

#[derive(Clone, Copy)]
struct Rain {
    target: [f64; 3],
    roof: [f64; 3],
}

fn air_cell(world: World<'_>, pos: Pos) -> Option<bool> {
    let state = world.block_state(pos)?;
    let name = crate::CONTENT.get()?.describe_state(state)?;
    Some(matches!(
        name.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ))
}

fn clear_launch(world: World<'_>, point: [f64; 3]) -> bool {
    let pos = Pos::from_coords(point);
    air_cell(world, pos) == Some(true)
        || world
            .fluid_id(pos)
            .is_some_and(|id| id != "minecraft:empty")
}

impl Rain {
    fn find(
        world: World<'_>,
        player: Entity<'_>,
        eye: [f64; 3],
        heading: [f64; 3],
        power: f32,
    ) -> Option<Self> {
        let at_distance =
            |range: f32| std::array::from_fn(|i| eye[i] + heading[i] * f64::from(power * range));
        let edge = at_distance(128.);
        let hit = world.clip_colliders(eye, edge)?;
        let until = if hit.hit { hit.location.0 } else { edge };
        let target = nearest(world, player.id(), eye, until, 0.3, |mob| {
            mob.is_pickable() == Some(true)
        })
        .map(|(t, _)| std::array::from_fn(|i| eye[i] + (until[i] - eye[i]) * t))
        .unwrap_or_else(|| if hit.hit { until } else { at_distance(42.) });
        let mut top = Pos::from_coords([target[0], target[1] + 1.5, target[2]]);
        for _ in 0..15 {
            if !air_cell(world, top)? {
                break;
            }
            top.y += 1;
        }
        Some(Self {
            target,
            roof: [
                f64::from(top.x) + 0.5,
                f64::from(top.y) + 0.5,
                f64::from(top.z) + 0.5,
            ],
        })
    }

    fn trajectory(
        self,
        world: World<'_>,
        precise: bool,
        distinct: bool,
    ) -> Option<([f64; 3], [f64; 3])> {
        let sample = || {
            Some([
                self.roof[0] + f64::from(world.random_float()? * 16. - 8.),
                self.roof[1] + f64::from(world.random_float()? * 4. - 2.),
                self.roof[2] + f64::from(world.random_float()? * 16. - 8.),
            ])
        };
        let mut start = sample()?;
        for _ in 0..6 {
            if clear_launch(world, start) {
                break;
            }
            start = sample()?;
        }
        if !clear_launch(world, start) {
            start = self.roof;
        }
        world.block_state(Pos::from_coords(start))?;
        let mut spread = if precise {
            0.
        } else {
            (if distinct { 5. } else { 20. }) + world.random_float()? * 10.
        };
        if !precise && world.random_float()? < 0.25 {
            spread = world.random_float()?;
        }
        let speed = 0.5 + world.random_float()? * 1.5;
        let heading = std::array::from_fn(|i| self.target[i] - start[i]);
        Some((start, aim(world, heading, speed, spread)?))
    }
}

struct Ammo {
    kind: ArrowAmmunition,
    slot: u32,
    before: Vec<u8>,
    stack: Compound,
}

impl Ammo {
    fn read(player: Entity<'_>, slot: u32, arrows: NativeArrows) -> Option<Self> {
        let before = player.player_inventory_stack(slot)?;
        let kind = arrows.ammunition_kind(&before)?;
        let stack: Compound = fastnbt::from_bytes(&before).ok()?;
        Some(Self {
            kind,
            slot,
            before,
            stack,
        })
    }

    fn select(player: Entity<'_>) -> Option<Self> {
        let selected = player.player_selected_slot()?;
        let arrows = projectile_world::require_native_arrows().ok()?;
        [40, selected]
            .into_iter()
            .chain((0..36).filter(|&slot| slot != selected))
            .find_map(|slot| Self::read(player, slot, arrows))
    }

    fn display_entity(&self) -> &'static str {
        if matches!(self.stack.get("id"), Some(Value::String(id)) if id == "minecraft:spectral_arrow")
        {
            "minecraft:spectral_arrow"
        } else {
            ARROW
        }
    }

    fn debit(&self) -> Option<Vec<u8>> {
        let mut stack = self.stack.clone();
        match stack.get_mut("count")? {
            Value::Int(1) => Some(Vec::new()),
            Value::Int(count) if *count > 1 => {
                *count -= 1;
                fastnbt::to_bytes(&stack).ok()
            }
            _ => None,
        }
    }
}

fn shaded(world: World<'_>, player: Entity<'_>, feet: [f64; 3], charge: Charge) -> bool {
    if !charge.shaded {
        return false;
    }
    let root = entities::require().ok().and_then(|api| {
        let mut id = player.vehicle()?;
        let mut position = None;
        for _ in 0..8 {
            let (ride, view) =
                api.with_entity(world, id, |carrier| (carrier.vehicle(), carrier.view()))?;
            position = view.map(|view| view.position);
            match ride {
                Some(parent) if parent != id => id = parent,
                _ => break,
            }
        }
        position
    });
    let feet = Pos::from_coords(root.unwrap_or(feet));
    let sunny = world.day_time().is_some_and(|clock| {
        !(0.259..=0.74).contains(&crate::raygun::solar_angle(clock.ticks))
            && world.can_see_sky(feet)
    });
    !sunny
        && world
            .raw_brightness(feet, 15)
            .is_some_and(|light| light < 11)
}

fn heading(yaw: f32, pitch: f32) -> [f64; 3] {
    let (sy, cy) = f64::from(yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(pitch).to_radians().sin_cos();
    [-sy * cp, -sp, cy * cp]
}

fn archive_projectiles(
    plan: Vec<([f64; 3], [f64; 3])>,
    owner: [u8; 16],
    distinct: bool,
    dark_damage: f32,
    perfect: bool,
) -> Option<Vec<Projectile>> {
    plan.into_iter()
        .enumerate()
        .map(|(i, (at, velocity))| {
            if distinct {
                return Some(Projectile::Native {
                    at,
                    velocity,
                    pickup: if i == 0 {
                        NativeArrowPickup::Allowed
                    } else {
                        NativeArrowPickup::CreativeOnly
                    },
                    damage_multiplier: if perfect { 2. } else { 1. },
                });
            }
            let mut uuid = rand::random::<[u8; 16]>();
            uuid[6] = uuid[6] & 0x0f | 0x40;
            uuid[8] = uuid[8] & 0x3f | 0x80;
            Some(Projectile::Dark {
                uuid,
                at,
                saved: DarkArrow::new(Some(owner), velocity, dark_damage, perfect).save()?,
            })
        })
        .collect()
}

fn prepare(
    ctx: &ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    before: &[u8],
    charge: Charge,
    elapsed: u32,
) -> Option<Volley> {
    let world = ctx.world;
    let view = player.view()?;
    let eye = [
        view.position[0],
        view.position[1] + player.eye_height()?,
        view.position[2],
    ];
    let direction = heading(view.yaw, view.pitch);
    let shaded = shaded(world, player, view.position, charge);
    let ammo = Ammo::select(player);
    if ammo.is_none() && !ctx.creative && !shaded {
        return None;
    }
    let native_ammo = ammo
        .as_ref()
        .filter(|ammo| ammo.kind == ArrowAmmunition::Distinct)
        .map(|ammo| ammo.before.clone());
    let distinct = native_ammo.is_some();
    let launch = if charge.auto {
        let shots = if distinct {
            1
        } else {
            1 + world.random_int(2)?
        };
        let mut plan = Vec::with_capacity(shots as usize);
        for i in 0..shots {
            let origin = [
                eye[0] + f64::from(world.random_float()? - 0.5),
                eye[1] - 0.1 + f64::from(world.random_float()? - 0.5),
                eye[2] + f64::from(world.random_float()? - 0.5),
            ];
            world.block_state(Pos::from_coords(origin))?;
            let speed = 4. + world.random_float()? * 3.;
            plan.push((origin, aim(world, direction, speed, 0.5 + 2. * i as f32)?));
        }
        (plan, None, 2., false)
    } else {
        let power = charge.power(elapsed);
        if f64::from(power) <= 0.1 {
            return None;
        }
        let rain = Rain::find(world, player, eye, direction, power)?;
        let shots = (power * if distinct { 8. } else { 30. }).ceil() as usize;
        let plan = (0..shots)
            .map(|_| rain.trajectory(world, charge.precise, distinct))
            .collect::<Option<Vec<_>>>()?;
        (
            plan,
            (!distinct).then_some(rain.target),
            if charge.precise { 2. } else { 3. },
            charge.perfect(elapsed),
        )
    };

    let bow_after = if ctx.creative || shaded {
        before.to_vec()
    } else {
        stacks::require().ok()?.damage(before, 1)?
    };
    // Shaded Respite waives bow wear, but only plain ammo becomes free.
    let paid = !ctx.creative && (!shaded || distinct);
    let mut payment = vec![OwnedEdit {
        slot: if ctx.main_hand {
            player.player_selected_slot()?
        } else {
            40
        },
        before: before.to_vec(),
        after: bow_after,
    }];
    if paid {
        let ammo = ammo?;
        payment.push(OwnedEdit {
            slot: ammo.slot,
            after: ammo.debit()?,
            before: ammo.before,
        });
    }

    let owner = mobs::require().ok()?.uuid(player)?;
    let projectiles = archive_projectiles(launch.0, owner, distinct, launch.2, launch.3)?;
    Some(Volley {
        owner,
        rain: launch.1,
        projectiles,
        native_ammo,
        payment,
        paid,
    })
}

enum Projectile {
    Dark {
        uuid: [u8; 16],
        at: [f64; 3],
        saved: Vec<u8>,
    },
    Native {
        at: [f64; 3],
        velocity: [f64; 3],
        pickup: NativeArrowPickup,
        damage_multiplier: f64,
    },
}

enum Published {
    Dark([u8; 16]),
    Native(i32),
}

struct OwnedEdit {
    slot: u32,
    before: Vec<u8>,
    after: Vec<u8>,
}

impl OwnedEdit {
    fn borrow(&self) -> SlotEdit<'_> {
        SlotEdit {
            slot: self.slot,
            expected: &self.before,
            replacement: &self.after,
        }
    }

    fn changed(&self) -> bool {
        self.before != self.after
            && fastnbt::from_bytes::<Compound>(&self.before).ok()
                != fastnbt::from_bytes::<Compound>(&self.after).ok()
    }
}

struct Volley {
    owner: [u8; 16],
    rain: Option<[f64; 3]>,
    projectiles: Vec<Projectile>,
    native_ammo: Option<Vec<u8>>,
    payment: Vec<OwnedEdit>,
    paid: bool,
}

type PendingVolleys = HashMap<(&'static str, [u8; 16]), Volley>;

static UNWORN: LazyLock<Mutex<PendingVolleys>> = LazyLock::new(|| Mutex::new(HashMap::new()));

impl Volley {
    fn publish(self, world: World<'_>, player: Entity<'_>, staged: bool) -> Option<()> {
        let api = entities::require().ok()?;
        let spawn = projectile_world::require_named().ok()?;
        let arrows = projectile_world::require_native_arrows().ok()?;
        let payment = player_transactions::require().ok()?;
        let audio = effects::require().ok()?;
        let breaks = self.payment[0].after.is_empty();
        let edits: Vec<_> = self.payment.iter().map(OwnedEdit::borrow).collect();
        // Registered actors are synchronous; the enclosing world tick cannot
        // advance them while this invocation verifies the physical stack slots.
        let accepted = self
            .projectiles
            .iter()
            .map_while(|shot| match shot {
                Projectile::Dark { uuid, at, saved } => spawn
                    .spawn(world, PROJECTILE, *uuid, *at, saved)
                    .then_some(Published::Dark(*uuid)),
                Projectile::Native {
                    at,
                    velocity,
                    pickup,
                    damage_multiplier,
                } => arrows
                    .spawn(
                        world,
                        player,
                        &NativeArrowShot {
                            position: *at,
                            velocity: *velocity,
                            ammunition: self.native_ammo.as_deref()?,
                            weapon: None,
                            damage_multiplier: *damage_multiplier,
                            pickup: *pickup,
                        },
                    )
                    .map(Published::Native),
            })
            .collect::<Vec<_>>();
        let matches = accepted.len() == self.projectiles.len()
            && (!self.paid
                || if staged {
                    payment.compare_item_use(world, player, &edits)
                } else {
                    payment.compare(world, player, &edits, None)
                });
        if !matches {
            for shot in accepted {
                match shot {
                    Published::Dark(uuid) => {
                        api.with_entity_uuid(world, uuid, |_, actor| actor.discard());
                    }
                    Published::Native(id) => {
                        api.with_entity(world, id, |arrow| arrow.discard());
                    }
                }
            }
            return None;
        }
        audio.play_entity_sound(world, player.id(), RELEASE, SOUND_PLAYERS, 1., 1.);
        if let Some(target) = self.rain {
            audio.play_sound(world, target, RAIN, SOUND_PLAYERS, 12., 1.);
        }
        if breaks {
            audio.play_entity_sound(
                world,
                player.id(),
                "minecraft:entity.item.break",
                SOUND_PLAYERS,
                1.,
                1.,
            );
        }
        Some(())
    }
}

fn launch(
    ctx: &ItemUse<'_, ItemUseStagePhase>,
    player: Entity<'_>,
    before: &[u8],
    charge: Charge,
    elapsed: u32,
) -> Option<()> {
    let volley = prepare(ctx, player, before, charge, elapsed)?;
    if volley.paid && !volley.payment[0].changed() {
        // Vanilla Unbreaking can leave the used hand unchanged. The item-use
        // CAS intentionally requires changed borrowed equipment, so finish
        // this ordinary bag debit in the next native tick with BOTH preimages.
        let key = (ctx.world.dimension_id()?, volley.owner);
        let mut pending = UNWORN.lock().unwrap_or_else(PoisonError::into_inner);
        pending.entry(key).or_insert(volley);
        HAS_UNWORN.store(true, std::sync::atomic::Ordering::Release);
        Some(())
    } else {
        volley.publish(ctx.world, player, true)
    }
}

static HAS_UNWORN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn tick(world: World<'_>) {
    if !HAS_UNWORN.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Ok(api), Ok(mobs)) =
        (world.dimension_id(), entities::require(), mobs::require())
    else {
        return;
    };
    let ready = {
        let mut pending = UNWORN.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<_> = pending
            .keys()
            .copied()
            .filter(|key| key.0 == dimension)
            .collect();
        let ready = keys
            .into_iter()
            .filter_map(|key| pending.remove(&key))
            .collect::<Vec<_>>();
        if pending.is_empty() {
            HAS_UNWORN.store(false, std::sync::atomic::Ordering::Release);
        }
        ready
    };
    for volley in ready {
        if let Some(id) = mobs.by_uuid(world, &volley.owner) {
            api.with_entity(world, id, |player| {
                if !matches!(mobs.game_mode(player), Some(0 | 2)) {
                    return;
                }
                let held = volley.payment[0].slot;
                if held == 40 || player.player_selected_slot() == Some(held) {
                    volley.publish(world, player, false);
                }
            });
        }
    }
}

fn remembers_ammunition(
    ctx: &mut ItemUse<'_, ItemUseStagePhase>,
    before: &[u8],
    carrier: &str,
) -> Option<()> {
    let mut stack: Compound = fastnbt::from_bytes(before).ok()?;
    let components = compound_mut(&mut stack, "components")?;
    let data = compound_mut(components, "minecraft:custom_data")?;
    if !matches!(data.get("LastUsedArrowType"), Some(Value::String(id)) if id == carrier) {
        data.insert("LastUsedArrowType".into(), Value::String(carrier.into()));
        let after = fastnbt::to_bytes(&stack).ok()?;
        ctx.stack.write(&after).then_some(())?;
    }
    Some(())
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, elapsed: u32) -> ItemUseControl {
    let (Some(player), Some(before)) = (ctx.player, ctx.stack.read()) else {
        return ItemUseControl::Stop;
    };
    let Some(charge) = Charge::read(&before) else {
        return ItemUseControl::Stop;
    };
    match ctx.phase {
        ItemUseStagePhase::Start => {
            let ammo = Ammo::select(player);
            if ammo.is_some() || ctx.creative {
                if remembers_ammunition(
                    ctx,
                    &before,
                    ammo.as_ref().map_or(ARROW, Ammo::display_entity),
                )
                .is_some()
                {
                    ItemUseControl::Start(USE_TICKS)
                } else {
                    ItemUseControl::Handled
                }
            } else {
                ItemUseControl::Handled
            }
        }
        ItemUseStagePhase::Tick if charge.auto && elapsed.is_multiple_of(3) => {
            launch(ctx, player, &before, charge, elapsed);
            ItemUseControl::Handled
        }
        ItemUseStagePhase::Release if !charge.auto => {
            launch(ctx, player, &before, charge, elapsed);
            ItemUseControl::Handled
        }
        _ => ItemUseControl::Handled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_draw_curve_handles_partial_full_and_dark_nock() {
        let vanilla = Charge::default();
        assert!(vanilla.power(5) < 0.1);
        assert!(vanilla.power(6) > 0.1);
        assert_eq!((vanilla.power(20) * 30.).ceil(), 13.);
        assert_eq!(vanilla.power(40), 1.);
        assert_eq!(vanilla.power(200), 1.);
        assert_eq!(
            Charge {
                quick: 3,
                ..vanilla
            }
            .draw_ticks(),
            16
        );
        assert_eq!(
            Charge {
                auto: true,
                ..vanilla
            }
            .draw_ticks(),
            5
        );
    }

    #[test]
    fn ordinary_and_extended_twilight_windows_close_after_their_actual_frames() {
        let first = Charge {
            twilight: 1,
            ..Charge::default()
        };
        assert!(!first.perfect(39));
        assert!(first.perfect(40) && first.perfect(43));
        assert!(!first.perfect(44));
        let third = Charge {
            twilight: 3,
            ..first
        };
        assert!(third.perfect(49));
        assert!(!third.perfect(50));
    }
}
