//! Stationary 1.7.2 Tesla coil FE and redstone discharge.
//! Released belt/depot charging and redstone discharge.
use crate::{energy_storage::EnergyStore, release_saved_fields::SavedFields as Charge};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, ENTITY_LIVING, ENTITY_PLAYER, Entities, EntitiesExtension},
    equipment::{self, Equipment},
    services::create_transport::{self, Offer, Proposal, Transport},
};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Mutex, OnceLock, PoisonError},
};

pub(crate) const ID: &str = crate::release_machine_owners::TESLA_COIL[0];
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const OFFSETS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
static CONTENT: OnceLock<Content> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static EQUIPMENT: OnceLock<Equipment> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static TRANSPORT: OnceLock<Transport> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, Spec>> = OnceLock::new();
type WorldCoils = HashMap<Pos, Option<Live>>;
static WORLDS: Mutex<Option<HashMap<usize, WorldCoils>>> = Mutex::new(None);
static HAS_COILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
type Tag = HashMap<String, Value>;

#[derive(Clone, Copy)]
struct Spec {
    face: u8,
    powered: bool,
}
impl Spec {
    fn props(self) -> String {
        format!(
            "facing={},powered={}",
            FACES[self.face as usize], self.powered
        )
    }
    fn state(self) -> Option<u32> {
        CONTENT.get()?.state(&format!("{ID}[{}]", self.props()))
    }
}
fn released_default_spec() -> Option<Spec> {
    static DEFAULT: OnceLock<Option<Spec>> = OnceLock::new();
    *DEFAULT.get_or_init(|| {
        let selector = crate::release_block_defaults::properties("tesla_coil")?;
        let mut matching = (0..6)
            .flat_map(|face| [false, true].map(move |powered| Spec { face, powered }))
            .filter(|spec| spec.props() == selector);
        let initial = matching.next()?;
        matching.next().is_none().then_some(initial)
    })
}

fn registration_specs() -> Option<Vec<Spec>> {
    let initial = released_default_spec()?;
    let mut rows = Vec::with_capacity(12);
    for face in std::iter::once(initial.face).chain((0..6).filter(|&face| face != initial.face)) {
        for powered in [initial.powered, !initial.powered] {
            rows.push(Spec { face, powered });
        }
    }
    Some(rows)
}

fn states() -> &'static HashMap<u32, Spec> {
    STATES.get_or_init(|| {
        let mut map = HashMap::new();
        for face in 0..6 {
            for powered in [false, true] {
                let spec = Spec { face, powered };
                if let Some(state) = spec.state() {
                    map.insert(state, spec);
                }
            }
        }
        map
    })
}
pub(crate) fn handles_state(state: u32) -> bool {
    states().contains_key(&state)
}
pub(crate) fn place(p: Placement<'_>) -> Option<u32> {
    Spec {
        face: if p.sneak { p.face ^ 1 } else { p.face },
        powered: released_default_spec()?.powered,
    }
    .state()
}
fn shape(min: [i16; 3], max: [i16; 3], face: u8) -> ShapeBox {
    let axis = match face {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 0,
    };
    let mut lo = min;
    let mut hi = max;
    lo.swap(1, axis);
    hi.swap(1, axis);
    if face % 2 == 1 {
        (lo[axis], hi[axis]) = (16 - hi[axis], 16 - lo[axis]);
    }
    ShapeBox { min: lo, max: hi }
}
pub fn require(api: Content) -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Damage)?;
    let equipment = equipment::require()?;
    equipment.require_living_armor()?;
    let _ = CONTENT.set(api);
    let _ = ENTITIES.set(entities);
    let _ = EQUIPMENT.set(equipment);
    let _ = EFFECTS.set(effects::require()?);
    let _ = TRANSPORT.set(create_transport::require()?);
    crate::charging::require()?;
    Ok(())
}
pub fn register(
    registry: &mut Registry<'_>,
    place: content::Place,
) -> Result<(), RegistrationError> {
    crate::charging::register()?;
    let c = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let rows = registration_specs().ok_or(RegistrationError::InvalidDefinition)?;
    let props: Vec<_> = rows.iter().map(|s| s.props()).collect();
    let shapes: Vec<_> = rows
        .iter()
        .map(|s| {
            [
                shape([0, 0, 0], [16, 10, 16], s.face),
                shape([1, 0, 1], [15, 12, 15], s.face),
            ]
        })
        .collect();
    let variants: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, s)| State {
            properties: &props[i],
            physical: if s.powered {
                "minecraft:redstone_lamp[lit=true]"
            } else {
                "minecraft:gold_block"
            },
            model: if s.powered {
                "createaddition:block/tesla_coil/powered"
            } else {
                "createaddition:block/tesla_coil/block"
            },
            rotating_model: "",
            x: match s.face {
                0 => 0,
                1 => 180,
                _ => 90,
            },
            y: match s.face {
                0..=2 => 180,
                3 => 0,
                4 => 90,
                _ => 270,
            },
            orientation: [0., 0., 0., 1.],
            shape: &shapes[i],
        })
        .collect();
    c.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Tesla Coil",
            entity: ID,
            item_model: "createaddition:item/tesla_coil",
            states: &variants,
        },
        Some(place),
    )?;
    let transport = TRANSPORT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    // Only an upward facing coil has its active head over the transport.
    for powered in [false, true] {
        let spec = Spec { face: 1, powered };
        if !transport.declare_state(&format!("{ID}[{}]", spec.props()), process_transport) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    // CABlocks uses SharedProperties::softMetal for all states, including
    // the emitting state whose physical template supplies light.
    c.set_block_material(
        registry,
        ID,
        &content::BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: None,
        },
    )
}

fn process_transport(offer: Offer<'_>) -> Proposal {
    // The released onItemReceived callback holds first; whileItemHeld charges.
    if !offer.held {
        return Proposal::Hold { entity: None };
    }
    let (Ok(mut tag), Ok(stack)) = (
        fastnbt::from_bytes::<Tag>(offer.entity),
        fastnbt::from_bytes::<Tag>(offer.stack),
    ) else {
        return Proposal::Pass;
    };
    let stored = Charge::read(&tag)
        .charge
        .clamp(0, crate::config::get().tesla_capacity);
    let count = match stack.get("count") {
        Some(Value::Int(n)) => *n,
        Some(Value::Byte(n)) => i32::from(*n),
        Some(Value::Short(n)) => i32::from(*n),
        None => 1,
        _ => 0,
    };
    if count <= 0 {
        return Proposal::Pass;
    }
    // NeoForge's energy capability charges the entire stack as one FE store.
    let charge = if stored >= count {
        crate::item_charge::charge(offer.stack, stored.min(crate::config::get().tesla_charge))
    } else {
        None
    };
    let Some((accepted, stack)) = charge else {
        return crate::charging::process(offer, tag, stack, stored);
    };
    Charge {
        charge: stored - accepted,
    }
    .write_to(&mut tag);
    // Create commits machine and item together in its synchronous callback.
    // The owner tick consumes this pending visual pulse.
    tag.insert("ChargePulse".into(), Value::Byte(1));
    let Ok(entity) = fastnbt::to_bytes(&tag) else {
        return Proposal::Pass;
    };
    Proposal::Replace { entity, stack }
}
fn snapshot(world: World<'_>, p: Pos) -> Option<(EntitySnapshot, Spec, Tag, EnergyStore)> {
    let s = world.entity_snapshot(p)?;
    let spec = *states().get(&s.state)?;
    let tag = fastnbt::from_bytes::<Tag>(&s.nbt).ok()?;
    let mut store = EnergyStore::new(
        crate::config::get().tesla_capacity,
        crate::config::get().tesla_input,
        0,
    );
    store.energy = Charge::read(&tag).charge;
    Some((s, spec, tag, store))
}
pub fn is_coil(world: World<'_>, p: Pos) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[p], &mut state) && states().contains_key(&state[0])
}
pub(crate) fn display_remaining(world: World<'_>, p: Pos) -> Option<i32> {
    let (s, _, tag, _) = snapshot(world, p)?;
    crate::charging::display_remaining(&tag, s.incarnation)
}
pub(crate) fn energy_quote(world: World<'_>, p: Pos) -> Option<i64> {
    let (_, _, _, store) = snapshot(world, p)?;
    Some(i64::from(
        store.capacity.saturating_sub(store.energy).max(0),
    ))
}
fn save(world: World<'_>, p: Pos, s: &EntitySnapshot, mut tag: Tag, store: EnergyStore) -> bool {
    Charge {
        charge: store.energy,
    }
    .write_to(&mut tag);
    fastnbt::to_bytes(&tag).is_ok_and(|new| world.compare_entity(p, s, &new))
}
pub(crate) fn settle(
    world: World<'_>,
    p: Pos,
    amount: i32,
    decision: moddedmc_api::services::stationary_energy::settlement::Decision<'_>,
) -> Option<()> {
    let (before, _, mut tag, mut store) = snapshot(world, p)?;
    if store.receive(amount, false) != amount {
        return None;
    }
    Charge {
        charge: store.energy,
    }
    .write_to(&mut tag);
    decision
        .commit_port(&before, &fastnbt::to_bytes(&tag).ok()?)
        .then_some(())
}
pub fn receive(world: World<'_>, p: Pos, amount: i32, simulate: bool) -> i32 {
    let Some((s, _, tag, mut store)) = snapshot(world, p) else {
        return 0;
    };
    let n = store.receive(amount, simulate);
    if n == 0 || simulate || save(world, p, &s, tag, store) {
        n
    } else {
        0
    }
}

#[derive(Clone, Copy, Default)]
struct DischargeClock {
    tick: i32,
    powered_timer: u8,
}
impl DischargeClock {
    /// Source refreshes poweredTimer before testing the periodic discharge.
    fn step(&mut self, signal: bool, energy: i32, cfg: &crate::config::Settings) -> (bool, bool) {
        let ready = signal && energy >= cfg.tesla_discharge;
        if ready {
            self.powered_timer = 10;
        }
        // The Java release permits zero in its spec but divides by the
        // interval. Treat zero as every tick rather than panic the server.
        self.tick = (self.tick + 1) % cfg.tesla_cooldown.max(1);
        let fire = ready && self.tick == 0;
        let powered = self.powered_timer != 0;
        self.powered_timer = self.powered_timer.saturating_sub(1);
        (fire, powered)
    }
}
struct Live {
    incarnation: u64,
    clock: DischargeClock,
    zap: ZapClock,
    ambient: Option<crate::ambient::Source>,
}
#[derive(Clone, Copy)]
struct ZapClock(u16);

impl Default for ZapClock {
    fn default() -> Self {
        Self(200)
    }
}

impl ZapClock {
    // The release counts only powered ticks and draws a fresh 100..300 delay.
    fn step(&mut self, powered: bool, next_delay: impl FnOnce() -> u16) -> bool {
        if !powered {
            return false;
        }
        let play = self.0 == 0;
        if play {
            self.0 = next_delay();
        }
        self.0 -= 1;
        play
    }
}

fn play_zap(world: World<'_>, p: Pos, sound: &str, volume: f32) {
    if crate::config::get().audio_enabled
        && let Some(effects) = EFFECTS.get()
    {
        effects.play_sound(
            world,
            [p.x, p.y, p.z].map(|v| f64::from(v) + 0.5),
            sound,
            SOUND_BLOCKS,
            volume,
            1.0,
        );
    }
}

fn discharge(world: World<'_>, p: Pos, face: u8) {
    let (Some(api), Some(equipment)) = (ENTITIES.get(), EQUIPMENT.get()) else {
        return;
    };
    let [x, y, z] = OFFSETS[(face ^ 1) as usize];
    let origin = [f64::from(p.x + x), f64::from(p.y + y), f64::from(p.z + z)];
    let cfg = crate::config::get();
    let range = f64::from(cfg.tesla_range);
    let min = origin.map(|n| n - range);
    let max = origin.map(|n| n + 1.0 + range);
    let mut zapped = false;
    for id in api.entities_in(world, min, max, -1) {
        api.with_entity(world, id, |e| {
            let Some(v) = e.view() else { return };
            let player = v.kind & ENTITY_PLAYER != 0;
            if v.kind & ENTITY_LIVING == 0 && !player {
                return;
            }
            // The release checks every living entity's four armor slots.
            let Some(armor) = equipment.living_armor(e) else {
                return;
            };
            if chainmail_protected(armor.each_ref().map(String::as_str)) {
                return;
            }
            e.hurt(
                crate::release_damage_keys::TESLA_COIL,
                if player {
                    cfg.tesla_player_damage
                } else {
                    cfg.tesla_mob_damage
                } as f32,
            );
            e.add_effect(
                crate::shocking::ID,
                if player {
                    cfg.tesla_player_effect
                } else {
                    cfg.tesla_mob_effect
                },
                0,
                false,
                true,
            );
            zapped = true;
        });
    }
    if zapped {
        play_zap(world, p, "createaddition:loud_zap", 0.6);
    }
}

fn chainmail_protected(armor: [&str; 4]) -> bool {
    armor.into_iter().all(|item| {
        matches!(
            item,
            "minecraft:chainmail_boots"
                | "minecraft:chainmail_leggings"
                | "minecraft:chainmail_chestplate"
                | "minecraft:chainmail_helmet"
        )
    })
}
pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_COILS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // Store only transient source clocks. Actual energy remains authoritative
    // in the entity snapshot and is debited before the damage callback.
    let positions = {
        let mut all = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
        let worlds = all.get_or_insert_with(HashMap::new);
        let live = if events.is_empty() {
            let Some(live) = worlds.get_mut(&world.id()) else {
                return;
            };
            if live.is_empty() {
                return;
            }
            live
        } else {
            worlds.entry(world.id()).or_default()
        };
        for event in events {
            let p = event.position;
            if event.reason == content::UNLOADED {
                live.remove(&p);
                continue;
            }
            if !matches!(
                event.reason,
                content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED
            ) {
                continue;
            }
            if handles_state(event.state) {
                // A placement event can precede availability of its entity
                // snapshot. Keep the position and initialize on a later tick.
                live.entry(p).or_insert(None);
            } else {
                live.remove(&p);
            }
        }
        let positions = live.keys().copied().collect::<Vec<_>>();
        HAS_COILS.store(
            worlds.values().any(|w| !w.is_empty()),
            std::sync::atomic::Ordering::Relaxed,
        );
        positions
    };
    for p in positions {
        let Some((s, mut spec, mut tag, mut store)) = snapshot(world, p) else {
            continue;
        };
        let charge_pulse = matches!(tag.remove("ChargePulse"), Some(Value::Byte(1)));
        let recipe_zap = matches!(tag.remove("ChargeRecipeZap"), Some(Value::Byte(1)));
        let signal = world.has_neighbor_signal(p);
        let result = {
            let mut all = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
            all.as_mut()
                .and_then(|w| w.get_mut(&world.id()))
                .and_then(|l| l.get_mut(&p))
                .map(|entry| {
                    if entry
                        .as_ref()
                        .is_none_or(|l| l.incarnation != s.incarnation)
                    {
                        *entry = Some(Live {
                            incarnation: s.incarnation,
                            clock: DischargeClock::default(),
                            zap: ZapClock::default(),
                            ambient: None,
                        });
                    }
                    let l = entry.as_mut().expect("initialized live coil");
                    let mut clock = l.clock;
                    let mut zap = l.zap;
                    if charge_pulse {
                        clock.powered_timer = 10;
                    }
                    let (fire, powered) = clock.step(signal, store.energy, crate::config::get());
                    let play_zap = zap.step(powered, || {
                        100 + (RandomState::new().hash_one(p) % 200) as u16
                    });
                    (clock, zap, fire, powered, play_zap)
                })
        };
        let Some((clock, zap, fire, powered, play_little_zap)) = result else {
            continue;
        };
        if fire || charge_pulse || recipe_zap {
            if fire {
                store.consume_internal(crate::config::get().tesla_discharge);
            }
            // Charge markers and discharge debit belong to the observed coil.
            // Refusal commits neither its clock nor any effects for this attempt.
            if !save(world, p, &s, tag, store) {
                continue;
            }
            if fire {
                discharge(world, p, spec.face);
            }
        }

        // Commit time once the debit/marker step has been accepted (or
        // there was no persistent write). A later projection refusal must
        // not repeat a discharge that already spent FE.
        {
            let mut all = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(live) = live_coil(&mut all, world.id(), p, s.incarnation) else {
                continue;
            };
            live.clock = clock;
            live.zap = zap;
        }
        // Discharge invokes callbacks that can change this cell. POWERED is
        // only a projection of the original coil, never a new placement.
        if !is_current_coil(world.entity_snapshot(p).as_ref(), &s, s.state) {
            continue;
        }
        if spec.powered != powered {
            spec.powered = powered;
            let Some(state) = spec.state() else { continue };
            if !world.compare_transition(
                BlockUpdate {
                    position: p,
                    state,
                    flags: content::UPDATE_ALL,
                },
                s.state,
                None,
            ) || !is_current_coil(world.entity_snapshot(p).as_ref(), &s, state)
            {
                continue;
            }
        }
        let mut all = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(live) = live_coil(&mut all, world.id(), p, s.incarnation) else {
            continue;
        };
        crate::ambient::update(
            world,
            p,
            &mut live.ambient,
            powered.then_some(crate::ambient::Source::Tesla),
        );
        drop(all);
        for _ in 0..(u8::from(recipe_zap) + u8::from(play_little_zap)) {
            play_zap(world, p, "createaddition:little_zap", 0.1);
        }
    }
}

fn is_current_coil(
    current: Option<&EntitySnapshot>,
    observed: &EntitySnapshot,
    state: u32,
) -> bool {
    current.is_some_and(|current| {
        current.incarnation == observed.incarnation && current.state == state
    })
}

fn live_coil(
    all: &mut Option<HashMap<usize, WorldCoils>>,
    world_id: usize,
    pos: Pos,
    incarnation: u64,
) -> Option<&mut Live> {
    all.as_mut()?
        .get_mut(&world_id)?
        .get_mut(&pos)?
        .as_mut()
        .filter(|live| live.incarnation == incarnation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_tesla_default_preserves_existing_state_order() -> Result<(), &'static str> {
        let rows = registration_specs().ok_or("unresolved released Tesla state")?;
        let expected: Vec<_> = [2, 0, 1, 3, 4, 5]
            .into_iter()
            .flat_map(|face| [false, true].map(move |powered| Spec { face, powered }))
            .map(Spec::props)
            .collect();
        assert_eq!(
            rows.into_iter().map(Spec::props).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            released_default_spec().map(Spec::props).as_deref(),
            Some("facing=north,powered=false")
        );
        Ok(())
    }

    #[test]
    fn projection_refuses_empty_changed_state_and_reincarnated_coil() {
        let snapshot = |state, incarnation| EntitySnapshot {
            state,
            incarnation,
            nbt: Vec::new(),
        };
        let observed = snapshot(12, 80);
        assert!(!is_current_coil(None, &observed, 12));
        assert!(!is_current_coil(Some(&snapshot(99, 80)), &observed, 12));
        assert!(!is_current_coil(Some(&snapshot(12, 81)), &observed, 12));
        assert!(!is_current_coil(Some(&snapshot(13, 81)), &observed, 13));
        assert!(is_current_coil(Some(&observed), &observed, 12));
        assert!(is_current_coil(Some(&snapshot(13, 80)), &observed, 13));
    }

    #[test]
    fn proposed_pulse_does_not_advance_authoritative_clock_until_accepted() {
        let cfg = crate::config::get();
        let mut saved = DischargeClock {
            tick: cfg.tesla_cooldown.max(1) - 1,
            powered_timer: 0,
        };
        let mut proposal = saved;
        assert_eq!(proposal.step(true, cfg.tesla_discharge, cfg), (true, true));
        assert_eq!(saved.powered_timer, 0);
        assert_eq!(saved.tick, cfg.tesla_cooldown.max(1) - 1);
        saved = proposal;
        for _ in 0..9 {
            assert_eq!(saved.step(false, 0, cfg), (false, true));
        }
        assert_eq!(saved.step(false, 0, cfg), (false, false));
    }
}
