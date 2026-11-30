//! Energiser storage and kinetic consumer. Transport callbacks require Create's processing ABI.
use crate::machines::{FACES, face_axis, look_face, relative};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, Place, Placement, ShapeBox, State, World,
    },
    services::create_kinetics::{self, Drive, Kinetics},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};
type Tag = HashMap<String, Value>;
const IDS: [&str; 3] = [
    "basic_energiser",
    "advanced_energiser",
    "reinforced_energiser",
];
const NAMES: [&str; 3] = [
    "Basic Energiser",
    "Advanced Energiser",
    "Reinforced Energiser",
];
const CAPS: [i64; 3] = [10000, 100000, 1000000];
const IMPACTS: [f32; 3] = [4., 8., 32.];
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
#[derive(Clone, Copy, PartialEq, Eq)]
struct Kind {
    tier: usize,
    face: u8,
}
impl Kind {
    fn selector(self) -> String {
        format!(
            "create_new_age:{}[facing={}]",
            IDS[self.tier], FACES[self.face as usize]
        )
    }
    fn drive(self) -> Drive {
        Drive::consumer(
            face_axis(self.face),
            (1 << self.face) | (1 << (self.face ^ 1)),
            IMPACTS[self.tier],
        )
    }
}
fn kind(content: Content, state: u32) -> Option<Kind> {
    static STATES: OnceLock<HashMap<u32, Kind>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            (0..3)
                .flat_map(|tier| (2..6).map(move |face| Kind { tier, face }))
                .filter_map(|k| content.state(&k.selector()).map(|s| (s, k)))
                .collect()
        })
        .get(&state)
        .copied()
}
pub fn is_block(content: Content, state: u32) -> bool {
    kind(content, state).is_some()
}

/// HorizontalKineticBlock rotates only about the vertical axis.
pub fn wrench(content: Content, world: World<'_>, pos: Pos, face: u8) -> Option<bool> {
    let snapshot = world.entity_snapshot(pos)?;
    let mut k = kind(content, snapshot.state)?;
    if face >= 6 {
        return None;
    }
    if face >= 2 {
        return Some(false);
    }
    k.face = crate::thermal_model::wrench_facing(k.face, face)?;
    let state = content.state(&k.selector())?;
    if world.can_survive(pos, state) != Some(true) {
        return None;
    }
    world
        .compare_replace_entity(pos, &snapshot, state, Some(&snapshot.nbt))
        .then_some(true)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = KINETICS.set(create_kinetics::require()?);
    Ok(())
}
pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    placement: Place,
) -> Result<(), RegistrationError> {
    for tier in 0..3 {
        let id = format!("create_new_age:{}", IDS[tier]);
        let model = format!("create_new_age:block/{}", IDS[tier]);
        let item = format!("create_new_age:item/{}", IDS[tier]);
        let props = [2, 3, 4, 5].map(|f| format!("facing={}", FACES[f]));
        let shape = [ShapeBox {
            min: [0, 2, 0],
            max: [16, 16, 16],
        }];
        let states: Vec<_> = props
            .iter()
            .enumerate()
            .map(|(i, p)| State {
                properties: p,
                physical: "minecraft:iron_block",
                model: &model,
                rotating_model: "",
                x: 0,
                y: [0, 180, 270, 90][i],
                orientation: [0., 0., 0., 1.],
                shape: &shape,
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: NAMES[tier],
                entity: &id,
                item_model: &item,
                states: &states,
            },
            Some(placement),
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: Some(2.5),
                map_color: None,
            },
        )?;
    }
    Ok(())
}
pub fn place(content: Content, context: Placement<'_>) -> Option<u32> {
    let kinetics = *KINETICS.get()?;
    let mut k = kind(content, context.state)?;
    let mut preferred = None;
    for f in 2..6 {
        if kinetics.shaft_faces(context.world, relative(context.position, f)) & (1 << (f ^ 1)) == 0
        {
            continue;
        }
        if preferred.is_some_and(|p| face_axis(p) != face_axis(f)) {
            preferred = None;
            break;
        }
        preferred = Some(f);
    }
    k.face = preferred.unwrap_or_else(|| look_face(context.yaw, 0.) ^ 1);
    content.state(&k.selector())
}
fn long(tag: &Tag, key: &str) -> i64 {
    match tag.get(key) {
        Some(Value::Long(n)) => *n,
        _ => 0,
    }
}
pub fn receive(content: Content, world: World<'_>, pos: Pos, amount: i64) -> i64 {
    let Some(s) = world.entity_snapshot(pos) else {
        return 0;
    };
    let Some(k) = kind(content, s.state) else {
        return 0;
    };
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&s.nbt) else {
        return 0;
    };
    let stored = long(&tag, "Energy").clamp(0, CAPS[k.tier]);
    let n = amount.clamp(0, CAPS[k.tier] - stored);
    if n == 0 {
        return 0;
    }
    tag.insert("Energy".into(), Value::Long(stored + n));
    if fastnbt::to_bytes(&tag).is_ok_and(|b| world.compare_entity(pos, &s, &b)) {
        n
    } else {
        0
    }
}
// Source converts the configured strength to int before multiplying truncated RPM/10.
fn rate(tier: usize, rpm: f32, multiplier: f64) -> i64 {
    let strength = (4_f64.powi(tier as i32 + 1) * multiplier) as i32;
    i64::from(strength).saturating_mul((f64::from(rpm) * 0.1).abs() as i64)
}
#[derive(Default, Clone, Copy)]
struct HeldTimeout(u8);

impl HeldTimeout {
    fn tick(&mut self, needed: i64) -> bool {
        if needed <= 0 {
            return false;
        }
        self.0 = self.0.saturating_sub(1);
        self.0 == 0
    }
}

fn progress(
    stored: i64,
    charged: i64,
    needed: i64,
    budget: i64,
    cap: i64,
    held: bool,
    capacitor_mode: bool,
) -> (i64, i64, i64) {
    if needed <= 0 {
        return (stored, charged, needed);
    }
    if !held {
        // In capacitor mode, charged describes energy already inside the
        // transported item, not a reservation owned by this block.
        let refund = if capacitor_mode { 0 } else { charged };
        return (stored.saturating_add(refund).clamp(0, cap), 0, 0);
    }
    // The release's tick skips extraction in capacitor mode: only the held
    // item callback may move energy into that item's storage.
    if capacitor_mode {
        return (stored, charged, needed);
    }
    let used = stored
        .max(0)
        .min(budget.max(0))
        .min(needed.saturating_sub(charged).max(0));
    (stored - used, charged + used, needed)
}
struct Loaded {
    kind: Kind,
    incarnation: u64,
    registered: bool,
    restore: bool,
    timeout: HeldTimeout,
}
static WORLDS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Loaded>>>> =
    LazyLock::new(Mutex::default);
pub fn tick(content: Content, world: World<'_>, events: &[ContentEvent]) {
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for e in events {
        if !matches!(
            e.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let pos = e.position;
        if !loaded.contains_key(&pos) && !is_block(content, e.state) {
            continue;
        }
        if e.reason == content::UNLOADED {
            if loaded.remove(&pos).is_some() {
                kinetics.unload(world, pos);
            }
            continue;
        }
        let current = world
            .entity_snapshot(pos)
            .and_then(|s| kind(content, s.state).map(|k| (s, k)));
        if let Some((s, k)) = current {
            if loaded
                .get(&pos)
                .is_some_and(|l| l.kind == k && l.incarnation == s.incarnation)
            {
                continue;
            }
            if loaded.remove(&pos).is_some() {
                kinetics.remove(world, pos);
            }
            loaded.insert(
                pos,
                Loaded {
                    kind: k,
                    incarnation: s.incarnation,
                    registered: false,
                    restore: e.reason == content::LOADED,
                    timeout: HeldTimeout::default(),
                },
            );
        } else if loaded.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
    }
    loaded.retain(|&pos, l| {
        let Some((s, k)) = world
            .entity_snapshot(pos)
            .and_then(|s| kind(content, s.state).map(|k| (s, k)))
        else {
            kinetics.remove(world, pos);
            return false;
        };
        if l.incarnation != s.incarnation || l.kind != k {
            kinetics.remove(world, pos);
            *l = Loaded {
                kind: k,
                incarnation: s.incarnation,
                registered: false,
                restore: false,
                timeout: HeldTimeout::default(),
            };
        }
        if !l.registered {
            l.registered = kinetics.register(world, pos, l.kind.drive(), l.restore);
            return true;
        }
        let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&s.nbt) else {
            return true;
        };
        let needed = long(&tag, "needed");
        if needed <= 0 {
            return true;
        }
        // Source resets its non-persistent timeout on load. The transport
        // callback must refresh it to ten ticks while holding a valid stack.
        let mut timeout = l.timeout;
        let expired = timeout.tick(needed);
        let rpm = kinetics.read(world, pos).map_or(0., |r| r.rpm);
        let (stored, charged, needed) = progress(
            long(&tag, "Energy"),
            long(&tag, "charged"),
            needed,
            rate(l.kind.tier, rpm, crate::config::get().energiser_speed),
            CAPS[l.kind.tier],
            !expired,
            matches!(tag.get("capacitorMode"), Some(Value::Byte(v)) if *v != 0),
        );
        for (key, v) in [("Energy", stored), ("charged", charged), ("needed", needed)] {
            tag.insert(key.into(), Value::Long(v));
        }
        if expired {
            tag.insert("capacitorMode".into(), Value::Byte(0));
        }
        if let Ok(b) = fastnbt::to_bytes(&tag)
            && world.compare_entity(pos, &s, &b)
        {
            l.timeout = timeout;
        }
        true
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_held_timeout_and_restart() {
        let mut timeout = HeldTimeout(10);
        for _ in 0..9 {
            assert!(!timeout.tick(1000));
        }
        assert!(timeout.tick(1000));
        assert!(HeldTimeout::default().tick(1000));
        assert!(!HeldTimeout(10).tick(0));
    }
    #[test]
    fn release_rates_and_refund() {
        assert_eq!(rate(0, 19., 1.), 4);
        assert_eq!(rate(2, -64., 1.), 384);
        assert_eq!(rate(1, 9., 1.), 0);
        assert_eq!(rate(0, 20., 0.3), 2);
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, true, false),
            (50, 1000, 1000)
        );
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, false, false),
            (1050, 0, 0)
        );
        assert_eq!(
            progress(9900, 950, 1000, 64, 10000, false, false),
            (10000, 0, 0)
        );
    }

    #[test]
    fn capacitor_progress_belongs_to_the_transported_item() {
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, true, true),
            (100, 950, 1000)
        );
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, false, true),
            (100, 0, 0)
        );
    }
}
