//! Companion cannon controls and transactional broadside ignition.
use crate::{
    API, CANNON_DATA, Interfaces, LIVE, SHIP_ACTION_LOCK,
    ammo::{self, Aim, Ammo, AmmoSource, AmmoStock, CannonData, Charge},
    cargo, current_seats, dockyard, seats, ship, supplies,
};
use moddedmc_api::{abi::SOUND_NEUTRAL, content::World, entities::Entity, native_entity::DataEdit};
use std::collections::BTreeMap;

pub const AIM: &str = "smallships:aim_cannon";
pub const FIRE: &str = "smallships:fire_cannon";
const POWDER: &str = "smallships:fine_grain_powder";
pub(super) static PRESENTATION: std::sync::OnceLock<
    moddedmc_api::client_presentation::Presentation,
> = std::sync::OnceLock::new();

#[derive(Clone, Copy)]
pub struct Pointer {
    pub motion: [f32; 2],
    pub wheel: i8,
}

#[derive(Clone, Copy)]
pub(crate) struct AimSession {
    right: bool,
    station: Option<u8>,
    expires: i64,
    seed: Aim,
    pointer: bool,
}

impl AimSession {
    pub(crate) fn active(self, tick: i64) -> bool {
        self.expires >= tick
    }
}

#[derive(Clone, Copy)]
struct Control {
    station: Option<u8>,
    manned: u16,
    driver: bool,
}

fn control(
    api: &Interfaces,
    world: World<'_>,
    hull: Entity<'_>,
    player: Entity<'_>,
    kind: usize,
    data: &CannonData,
) -> Option<Control> {
    let passengers = api.mobs.passengers(hull);
    let (_, driver) = current_seats(api, world, hull)?;
    if !passengers.contains(&player.id()) || player.vehicle() != Some(hull.id()) {
        return None;
    }
    let guns = seats::gun_mask(data);
    let station = api
        .actors
        .passenger_seat(hull, player.id())
        .and_then(|seat| seats::by_id(kind, seat))?
        .gunner_slot(guns);
    let driver = driver == Some(player.id());
    if !driver && station.is_none() {
        return None;
    }
    let manned = passengers.iter().try_fold(0, |mask, &id| {
        let seat = api
            .actors
            .passenger_seat(hull, id)
            .and_then(|seat| seats::by_id(kind, seat))?;
        Some(
            seat.gunner_slot(guns)
                .map_or(mask, |slot| mask | (1 << slot)),
        )
    })?;
    Some(Control {
        station,
        manned,
        driver,
    })
}

pub(crate) fn offer_aim(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    kind: usize,
    guns: &CannonData,
    driver: Option<i32>,
    passengers: &[i32],
) {
    let mask = seats::gun_mask(guns);
    for &id in passengers {
        if driver == Some(id)
            || api
                .actors
                .passenger_seat(actor, id)
                .and_then(|seat| seats::by_id(kind, seat))
                .and_then(|seat| seat.gunner_slot(mask))
                .is_some()
        {
            api.entities.with_entity(world, id, |rider| {
                if rider.as_player().is_some() && rider.vehicle() == Some(actor.id()) {
                    api.effects.offer_mounted_use(rider, AIM);
                }
            });
        }
    }
}

pub fn act(
    api: &Interfaces,
    world: World<'_>,
    player: Entity<'_>,
    aim: bool,
    held: bool,
    pointer: Option<Pointer>,
) {
    let Some(vehicle) = player.vehicle() else {
        return;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some((kind, uuid)) = LIVE
        .lock()
        .unwrap()
        .get(&vehicle)
        .filter(|live| live.wreck.afloat())
        .map(|live| (live.kind, live.uuid))
    else {
        return;
    };
    let Some(profile) = ship::profile(kind).filter(|profile| profile.cannons > 0) else {
        return;
    };
    api.entities.with_entity(world, vehicle, |actor| {
        if api.mobs.uuid(actor) != Some(uuid) || dockyard::working(world, actor) {
            return None;
        }
        let before = actor.data(CANNON_DATA)?;
        let mut data: CannonData = fastnbt::from_bytes(&before).ok()?;
        if !data.normalize(profile.cannons) || data.guns.is_empty() {
            return None;
        }
        let control = control(api, world, actor, player, kind, &data)?;
        let (view, hull) = (player.view()?, actor.view()?);
        if !view.yaw.is_finite() || !view.pitch.is_finite() || !hull.yaw.is_finite() {
            return None;
        }
        let (look_right, _, _) =
            ammo::broadside(hull.yaw.into(), view.yaw.into(), view.pitch.into());
        let player_uuid = api.mobs.uuid(player)?;
        let now = world.game_time()?;
        let existing = {
            let mut live = LIVE.lock().unwrap();
            let live = live.get_mut(&vehicle)?;
            live.cannon_aims.retain(|_, session| session.active(now));
            live.cannon_aims
                .get(&player_uuid)
                .copied()
                .filter(|session| session.station == control.station)
        };
        if aim {
            let mut session = existing.filter(|_| held).unwrap_or_else(|| {
                let right = control
                    .station
                    .map_or(look_right, |slot| slot.is_multiple_of(2));
                AimSession {
                    right,
                    station: control.station,
                    expires: now,
                    pointer: false,
                    seed: data.stored_aim(right, control.station),
                }
            });
            let right = session.right;
            let slots = ammo::firing_slots(right, control.manned, control.station, control.driver);
            if let (Some(presentation), Some(viewer), Some(tick)) =
                (PRESENTATION.get(), player.as_player(), world.game_time())
            {
                let ready = data.ready_mounts(slots, tick).count();
                let side = if right { "Starboard" } else { "Port" };
                presentation.set_mount_hint(
                    &viewer,
                    vehicle,
                    8,
                    &format!("{side} cannons   {ready} ready"),
                );
            }
            let stored = data.stored_aim(right, control.station);
            let angles = if let Some(pointer) = pointer {
                existing?;
                let old = if session.pointer {
                    stored
                } else {
                    session.seed
                };
                session.pointer = true;
                if pointer.wheel != 0 {
                    let own = (0..36)
                        .filter_map(|index| supplies::Slot::read(player, index))
                        .filter_map(|slot| Ammo::from_item(supplies::id(&slot.stack)?));
                    let pages = cargo::pages(actor, kind)?;
                    let hold = pages
                        .iter()
                        .flat_map(cargo::CargoPage::slots)
                        .filter_map(|stack| Ammo::from_item(supplies::id(stack)?));
                    if let Some(selected) = ammo::cycle_ammo(player, hold.chain(own), pointer.wheel)
                    {
                        api.mobs
                            .message(player, ammo::preference_message(selected), true);
                    }
                }
                old.pointer(right, pointer.motion)?
            } else if session.pointer {
                stored
            } else {
                Aim::from_look(hull.yaw.into(), view.yaw.into(), view.pitch.into(), right)?
            };
            let slots = ammo::firing_slots(right, control.manned, control.station, control.driver);
            if let (Some(presentation), Some(viewer)) = (PRESENTATION.get(), player.as_player()) {
                let ready = data.ready_mounts(slots, now).count();
                let side = if right { "Starboard" } else { "Port" };
                presentation.set_mount_hint(
                    &viewer,
                    vehicle,
                    8,
                    &format!("{side} cannons   {ready} ready"),
                );
            }
            if data.set_aim(right, control.station, angles)?
                && !actor.set_data(CANNON_DATA, &fastnbt::to_bytes(&data).ok()?)
            {
                return None;
            }
            if pointer.is_none() {
                session.expires = now.saturating_add(11);
            }
            LIVE.lock()
                .unwrap()
                .get_mut(&vehicle)?
                .cannon_aims
                .insert(player_uuid, session);
            if let Some(pose) = aim_view(kind, control.station, right, angles) {
                api.effects.mounted_view(player, AIM, pose);
            }
            if pointer.is_none() || pointer.is_some_and(|pointer| pointer.wheel != 0) {
                let _ = preview(world, actor, player, kind, &data, control, right);
            }
        } else if !held || control.driver {
            let right = existing.map_or(look_right, |session| session.right);
            let slots = ammo::firing_slots(right, control.manned, control.station, control.driver);
            ignite(
                api,
                world,
                actor,
                player,
                uuid,
                kind,
                data,
                &before,
                slots,
                control.manned,
                None,
            )?;
        }
        Some(())
    });
}

pub fn release(api: &Interfaces, player: Entity<'_>) {
    let (Some(vehicle), Some(player_uuid)) = (player.vehicle(), api.mobs.uuid(player)) else {
        return;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    if let Some(live) = LIVE.lock().unwrap().get_mut(&vehicle) {
        live.cannon_aims.remove(&player_uuid);
    }
}

fn preferred(player: Entity<'_>, inventory: &[Option<supplies::Slot>]) -> Ammo {
    ammo::preference(player)
        .or_else(|| {
            player
                .player_selected_slot()
                .and_then(|slot| inventory.get(slot as usize)?.as_ref())
                .and_then(|slot| Ammo::from_item(supplies::id(&slot.stack)?))
        })
        .unwrap_or(Ammo::Ball)
}

fn preview(
    world: World<'_>,
    actor: Entity<'_>,
    player: Entity<'_>,
    kind: usize,
    data: &CannonData,
    control: Control,
    right: bool,
) -> Option<()> {
    let hull = actor.view()?;
    let pages = cargo::pages(actor, kind)?;
    let inventory: Vec<_> = (0..36)
        .map(|index| supplies::Slot::read(player, index))
        .collect();
    let preferred = preferred(player, &inventory);
    let hold_slots = pages.iter().flat_map(cargo::CargoPage::slots);
    let shooter_slots = inventory
        .iter()
        .map(|slot| slot.as_ref().map(|slot| &slot.stack));
    let hold = hold_slots
        .clone()
        .map(AmmoStock::from_stack)
        .collect::<Option<Vec<_>>>()?;
    let shooter = shooter_slots
        .clone()
        .map(|stack| stack.map_or(Some(None), AmmoStock::from_stack))
        .collect::<Option<Vec<_>>>()?;
    let slots = ammo::firing_slots(right, control.manned, control.station, control.driver);
    let mounts: Vec<_> = data
        .guns
        .iter()
        .filter_map(|gun| gun.slot)
        .filter(|slot| slots & (1 << slot) != 0)
        .collect();
    let rounds = ammo::plan_rounds(preferred, &hold, &shooter, mounts.len());
    let powder = plan_powder(hold_slots, shooter_slots, rounds.len());
    for (index, slot) in mounts.into_iter().enumerate() {
        let (yaw, pitch) = data.aim(slot, control.manned & (1 << slot) != 0);
        if let Some((muzzle, direction)) = ship::muzzle(
            kind,
            usize::from(slot),
            hull.position,
            hull.yaw.into(),
            yaw,
            pitch,
        ) {
            crate::trajectory::show(
                world,
                player.id(),
                slot,
                muzzle,
                direction,
                rounds.get(index).map_or(Ammo::Ball, |round| round.ammo),
                index < powder.len(),
                6,
            );
        }
    }
    Some(())
}

fn aim_view(
    kind: usize,
    station: Option<u8>,
    right: bool,
    aim: Aim,
) -> Option<moddedmc_api::abi::MountedView> {
    let (traverse, elevation) = aim.angles(right);
    let broadside = if right { 90. } else { -90. };
    // CameraMixin.java: crew use the barrel sightline; the helm looks over the deck.
    let (offset, pitch) = if let Some(slot) = station {
        let [x, y, z] = ship::cannon_anchor(kind, usize::from(slot))?;
        (
            [x as f32, (y - 0.414375) as f32, z as f32],
            elevation as f32,
        )
    } else {
        let height = *[3., 3.5, 3., 3., 0., 3., 4.5].get(kind)?;
        ([0., height, 0.], 15.)
    };
    Some(moddedmc_api::abi::MountedView {
        offset,
        yaw: broadside + traverse as f32,
        pitch,
        forward: 0.75,
    })
}

fn powder_count(stack: &supplies::Stack) -> Option<usize> {
    match stack.get("count")? {
        fastnbt::Value::Int(count) if (1..=99).contains(count) => Some(*count as usize),
        _ => None,
    }
}

fn plan_powder<'a>(
    hold: impl Iterator<Item = &'a supplies::Stack>,
    shooter: impl Iterator<Item = Option<&'a supplies::Stack>>,
    limit: usize,
) -> Vec<AmmoSource> {
    hold.map(Some)
        .enumerate()
        .map(|(index, stack)| (AmmoSource::Hold(index), stack))
        .chain(
            shooter
                .enumerate()
                .map(|(index, stack)| (AmmoSource::Shooter(index), stack)),
        )
        .filter_map(|(source, stack)| {
            let stack = stack?;
            (supplies::id(stack) == Some(POWDER)).then_some((source, powder_count(stack)?))
        })
        .flat_map(|(source, count)| std::iter::repeat_n(source, count))
        .take(limit)
        .collect()
}

/// Service callers can lay a broadside at an explicit target without changing
/// the NPC's head rotation or overwriting the player's saved aim.
pub(crate) fn request_npc_broadside(
    world: World<'_>,
    actor: Entity<'_>,
    rider: Entity<'_>,
    yaw: f32,
    pitch: f32,
) -> bool {
    let Some(api) = API.get() else { return false };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some((kind, uuid)) = LIVE
        .lock()
        .unwrap()
        .get(&actor.id())
        .filter(|live| live.wreck.afloat())
        .map(|live| (live.kind, live.uuid))
    else {
        return false;
    };
    if api.mobs.uuid(actor) != Some(uuid)
        || dockyard::working(world, actor)
        || crate::current_seats(api, world, actor).and_then(|(_, helm)| helm) != Some(rider.id())
    {
        return false;
    }
    npc_fire(api, world, actor, rider, kind, uuid, [yaw, pitch]).is_some()
}

/// A configured NPC at the helm may also use the submitted jump bit. Both
/// control paths pay for rounds and powder from the hold in the ignition CAS.
pub(crate) fn npc_fire(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    rider: Entity<'_>,
    kind: usize,
    uuid: [u8; 16],
    look: [f32; 2],
) -> Option<()> {
    if rider.as_player().is_some() || rider.vehicle() != Some(actor.id()) {
        return None;
    }
    let profile = ship::profile(kind).filter(|profile| profile.cannons != 0)?;
    let before = actor.data(CANNON_DATA)?;
    let mut data: CannonData = fastnbt::from_bytes(&before).ok()?;
    if !data.normalize(profile.cannons) || data.guns.is_empty() {
        return None;
    }
    let control =
        control(api, world, actor, rider, kind, &data).filter(|control| control.driver)?;
    let hull = actor.view()?;
    let [yaw, pitch] = look.map(f64::from);
    let (right, _, _) = ammo::broadside(hull.yaw.into(), yaw, pitch);
    let aim = Aim::from_look(hull.yaw.into(), yaw, pitch, right)?;
    let slots = ammo::firing_slots(right, control.manned, None, true);
    ignite(
        api,
        world,
        actor,
        rider,
        uuid,
        kind,
        data,
        &before,
        slots,
        control.manned,
        Some(aim),
    )
}

#[allow(clippy::too_many_arguments)]
fn ignite(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    player: Entity<'_>,
    uuid: [u8; 16],
    kind: usize,
    mut data: CannonData,
    before: &[u8],
    slots: u16,
    manned: u16,
    npc_aim: Option<Aim>,
) -> Option<()> {
    let now = world
        .game_time()
        .filter(|&now| now >= 0 && now.checked_add(19).is_some())?;
    let mounts = data.ready_mounts(slots, now).collect::<Vec<_>>();
    if mounts.is_empty() {
        return None;
    }
    let owner_uuid = api.mobs.uuid(player).filter(|uuid| *uuid != [0; 16])?;
    let owner = std::array::from_fn(|i| {
        i32::from_be_bytes(owner_uuid[i * 4..i * 4 + 4].try_into().unwrap())
    });
    let hull = actor.view()?;
    let mut pages = cargo::pages(actor, kind)?;
    let page_size = pages.first()?.slots().len();
    let mut inventory: Vec<_> = if player.as_player().is_some() {
        (0..36)
            .map(|slot| supplies::Slot::read(player, slot))
            .collect()
    } else {
        Vec::new()
    };
    let preferred = preferred(player, &inventory);
    let hold_slots = pages.iter().flat_map(cargo::CargoPage::slots);
    let shooter_slots = inventory
        .iter()
        .map(|slot| slot.as_ref().map(|slot| &slot.stack));
    let hold = hold_slots
        .clone()
        .map(AmmoStock::from_stack)
        .collect::<Option<Vec<_>>>()?;
    let shooter = shooter_slots
        .clone()
        .map(|stack| stack.map_or(Some(None), AmmoStock::from_stack))
        .collect::<Option<Vec<_>>>()?;
    let rounds = ammo::plan_rounds(preferred, &hold, &shooter, mounts.len());
    if rounds.is_empty() {
        return None;
    }
    let powder = plan_powder(hold_slots, shooter_slots, rounds.len());
    let mut debits = BTreeMap::new();
    for (number, (slot, round)) in mounts.into_iter().zip(&rounds).enumerate() {
        *debits.entry(round.source).or_insert(0) += 1;
        let fine_grain = if let Some(&source) = powder.get(number) {
            *debits.entry(source).or_insert(0) += 1;
            true
        } else {
            false
        };
        let (yaw_offset, pitch) = npc_aim.map_or_else(
            || data.aim(slot, manned & (1 << slot) != 0),
            |aim| aim.angles(slot.is_multiple_of(2)),
        );
        let gun = data.guns.iter_mut().find(|gun| gun.slot == Some(slot))?;
        gun.charge = Some(Charge {
            ammo: round.ammo.code(),
            owner,
            due: now + rand::random_range(10..20),
            yaw_offset,
            pitch,
            fine_grain,
            use_mount_aim: npc_aim.is_none(),
        });
    }
    let mut player_debits = Vec::new();
    for (source, count) in debits {
        match source {
            AmmoSource::Hold(index) => pages
                .get_mut(index / page_size)?
                .debit(index % page_size, count)?,
            AmmoSource::Shooter(index) => {
                player_debits.push(inventory.get_mut(index)?.take()?.debit(count)?)
            }
        }
    }
    let edited_slots = player_debits
        .iter()
        .map(supplies::Debit::edit)
        .collect::<Vec<_>>();
    let after = fastnbt::to_bytes(&data).ok()?;
    let replacements = pages
        .iter()
        .map(cargo::CargoPage::replacement)
        .collect::<Option<Vec<_>>>()?;
    let mut edits = vec![DataEdit {
        key: CANNON_DATA,
        expected: Some(before),
        replacement: Some(&after),
    }];
    edits.extend(
        pages
            .iter()
            .zip(&replacements)
            .map(|(page, replacement)| DataEdit {
                key: &page.key,
                expected: page.before.as_deref(),
                replacement: replacement.as_deref().or(page.before.as_deref()),
            }),
    );
    if !api.transactions.compare(
        world,
        actor,
        uuid,
        (!edited_slots.is_empty()).then_some(player),
        &edited_slots,
        None,
        &edits,
    ) {
        return None;
    }
    if replacements.iter().any(Option::is_some) {
        let fills = cargo::page_fills(actor, kind);
        if let Some(live) = LIVE.lock().unwrap().get_mut(&actor.id()) {
            live.cargo_fills = fills;
        }
    }
    for _ in &rounds {
        api.effects.play_sound(
            world,
            hull.position,
            "minecraft:entity.tnt.primed",
            SOUND_NEUTRAL,
            1.,
            1.5,
        );
    }
    Some(())
}

pub fn mount_manned(
    api: &Interfaces,
    actor: Entity<'_>,
    kind: usize,
    data: &CannonData,
    slot: u8,
) -> bool {
    let guns = seats::gun_mask(data);
    api.mobs.passengers(actor).iter().any(|&id| {
        api.actors
            .passenger_seat(actor, id)
            .and_then(|seat| seats::by_id(kind, seat))
            .and_then(|seat| seat.gunner_slot(guns))
            == Some(slot)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;
    use rand::SeedableRng;

    #[test]
    fn camera_distinguishes_helm_view_and_gunner_sightline() {
        let aim = Aim::new(12., 3.).unwrap();
        let helm = aim_view(1, None, true, aim).unwrap();
        assert_eq!(
            (helm.offset, helm.yaw, helm.pitch),
            ([0., 3.5, 0.], 93., 15.)
        );
        let gun = aim_view(1, Some(1), false, aim).unwrap();
        assert_eq!((gun.yaw, gun.pitch, gun.forward), (-93., -12., 0.75));
        assert!(gun.offset[0] > 0.);
        assert!(aim_view(4, Some(0), true, aim).is_none());
    }

    #[test]
    fn powder_loads_once_per_round_in_hold_then_shooter_order() {
        let powder = |count| {
            supplies::Stack::from([
                ("id".into(), Value::String(POWDER.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let hold = [supplies::Stack::new(), powder(2)];
        let shooter = [powder(3)];
        assert_eq!(
            plan_powder(hold.iter(), shooter.iter().map(Some), 3),
            [
                AmmoSource::Hold(1),
                AmmoSource::Hold(1),
                AmmoSource::Shooter(0)
            ]
        );
        let mut normal_rng = rand::rngs::StdRng::seed_from_u64(3);
        let mut powder_rng = normal_rng.clone();
        let normal = Ammo::Grape.velocities([0., 0., 1.], false, &mut normal_rng);
        let boosted = Ammo::Grape.velocities([0., 0., 1.], true, &mut powder_rng);
        for (normal, boosted) in normal.into_iter().zip(boosted) {
            for (normal, boosted) in normal.into_iter().zip(boosted) {
                assert!((normal * 1.5 - boosted).abs() < 1e-12);
            }
        }
    }
}
