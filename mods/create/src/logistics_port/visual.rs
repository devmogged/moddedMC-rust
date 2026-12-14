//! Transient Postbox flag projection, following Create 6.0.10's
//! PostboxBlockEntity and PostboxRenderer.
use super::{FROG, PortState, raw_snapshot, state, viewers::Viewers};
use crate::{
    EFFECTS,
    belt_tunnel::read,
    display_model::ModelDisplay,
    steam_engine::{compose, rotate_vector, spin},
};
use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    effects::SOUND_BLOCKS,
    stacks::ItemDisplay,
};
use std::{
    collections::HashMap,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

const FLAG: &str = "create:moddedmc/parts/logistics/postbox_flag";
const PIVOT: [f32; 3] = [0., 2. / 16., -6. / 16.];

#[derive(Default)]
struct Chase {
    ticks: u8,
    raised: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Sound {
    Raise,
    Lower,
}

impl Chase {
    fn settled(&self) -> bool {
        self.ticks == if self.raised { 10 } else { 0 }
    }

    fn tick(&mut self, occupied: bool) -> Option<Sound> {
        let previous_target = self.raised;
        let mut sound = None;
        // A rising flag finishes its wiggle before lowering; a falling flag
        // may reverse immediately. The chaser moves 0.1 per tick.
        if (!self.raised || self.settled()) && occupied != self.raised {
            self.raised = occupied;
            if occupied {
                sound = Some(Sound::Raise);
            }
        }
        let before = self.ticks;
        self.ticks = if self.raised {
            self.ticks.saturating_add(1).min(10)
        } else {
            self.ticks.saturating_sub(1)
        };
        if !previous_target && (before >= 2) != (self.ticks >= 2) && sound.is_none() {
            sound = Some(Sound::Lower);
        }
        sound
    }

    fn progress(&self) -> f32 {
        let value = f32::from(self.ticks) / 10.;
        let mut progress = (value * 5.).min(1.).powi(2);
        if self.raised && !self.settled() && progress == 1. {
            let wiggle = (value - 0.2) / 0.8;
            progress += (wiggle * std::f32::consts::TAU * 4.).sin() / 8. / (8. * wiggle).max(1.);
        }
        progress
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn transform(pos: Pos, base: [f32; 4], progress: f32) -> ItemDisplay {
    let angle = spin(0, -progress * std::f32::consts::FRAC_PI_2);
    let rotated = rotate_vector(angle, PIVOT);
    let offset = rotate_vector(base, std::array::from_fn(|i| PIVOT[i] - rotated[i]));
    let center = center(pos);
    ItemDisplay {
        position: std::array::from_fn(|i| center[i] + f64::from(offset[i])),
        rotation: compose(base, angle),
        scale: 1.,
        context: 0,
        interpolation: 1,
    }
}

#[derive(Default)]
struct Flag {
    display: ModelDisplay,
    chase: Chase,
    occupied: bool,
    facing: Option<u8>,
    viewers: Viewers,
}

impl Flag {
    fn tick(&mut self, world: World<'_>, pos: Pos, mount: PortState, time: u64) {
        let changed_facing = self.facing != Some(mount.facing);
        // Poll the real inventory, including direct NBT updates. This is
        // staggered across positions, not a world-wide per-tick NBT scan.
        if (self.facing.is_none()
            || mount.open
            || self.viewers.active()
            || (time.wrapping_add(pos.x as u64).wrapping_add(pos.z as u64)).is_multiple_of(5))
            && let Some((before, port)) = raw_snapshot(world, pos)
        {
            self.occupied = !port.inventory.items.is_empty();
            self.viewers.bind(before.incarnation);
            let open = self.viewers.tick(moddedmc_api::tick_count());
            if let Some(mut current) =
                state(before.state).filter(|s| s.block != FROG && s.open != open)
            {
                current.open = open;
                if let Some(next) = current.id()
                    && world.compare_state(pos, before.state, next)
                    && let Some(effects) = EFFECTS.get()
                {
                    effects.play_sound(
                        world,
                        center(pos),
                        if open {
                            "minecraft:block.barrel.open"
                        } else {
                            "minecraft:block.barrel.close"
                        },
                        SOUND_BLOCKS,
                        1.,
                        1.,
                    );
                }
            }
        }
        let previous = self.chase.ticks;
        if let Some(sound) = self.chase.tick(self.occupied)
            && let Some(effects) = EFFECTS.get()
        {
            let (id, volume, pitch) = match sound {
                Sound::Raise => ("create:contraption_assemble", 1., 2.),
                Sound::Lower => ("create:contraption_disassemble", 0.75, 1.5),
            };
            effects.play_sound(world, center(pos), id, SOUND_BLOCKS, volume, pitch);
        }
        if changed_facing || previous != self.chase.ticks || time.is_multiple_of(20) {
            self.display.show_exterior(
                world,
                FLAG,
                &transform(pos, mount.orientation(), self.chase.progress()),
            );
            self.facing = Some(mount.facing);
        }
    }
}

type Worlds = HashMap<usize, HashMap<Pos, Flag>>;
static FLAGS: Mutex<Option<Worlds>> = Mutex::new(None);
static HAS_FLAGS: AtomicBool = AtomicBool::new(false);

pub(super) fn manual_opened(world: World<'_>, pos: Pos, incarnation: u64, viewer: &str) {
    let mut flags = FLAGS.lock().unwrap_or_else(PoisonError::into_inner);
    flags
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .entry(pos)
        .or_default()
        .viewers
        .opened(incarnation, viewer, moddedmc_api::tick_count());
    HAS_FLAGS.store(true, Ordering::Release);
}

pub(super) fn manual_view(world: World<'_>, pos: Pos, incarnation: u64, viewer: &str) {
    if !HAS_FLAGS.load(Ordering::Acquire) {
        return;
    }
    if let Some(flag) = FLAGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|worlds| worlds.get_mut(&world.id()))
        .and_then(|flags| flags.get_mut(&pos))
    {
        flag.viewers
            .observe(incarnation, viewer, moddedmc_api::tick_count());
    }
}

pub(super) fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_FLAGS.load(Ordering::Acquire) {
        return;
    }
    let mut flags_guard = FLAGS.lock().unwrap_or_else(PoisonError::into_inner);
    let worlds = flags_guard.get_or_insert_with(HashMap::new);
    let flags = worlds.entry(world.id()).or_default();
    for event in events {
        if state(event.state).is_none() && state(event.previous).is_none() {
            continue;
        }
        let pos = event.position;
        if event.reason != content::UNLOADED
            && state(read(world, pos)).is_some_and(|s| s.block != FROG)
        {
            flags.entry(pos).or_default();
        } else if let Some(mut flag) = flags.remove(&pos) {
            flag.display.clear(world);
        }
    }
    flags.retain(|&pos, flag| {
        if let Some(mount) = state(read(world, pos)).filter(|s| s.block != FROG) {
            flag.tick(world, pos, mount, time);
            true
        } else {
            flag.display.clear(world);
            false
        }
    });
    if flags.is_empty() {
        worlds.remove(&world.id());
    }
    HAS_FLAGS.store(!worlds.is_empty(), Ordering::Release);
}

pub(super) fn mail_particles(world: World<'_>, pos: Pos) {
    if let Some(effects) = EFFECTS.get() {
        effects.particles(
            world,
            "minecraft:happy_villager",
            center(pos),
            [0.35, 0.4, 0.35],
            0.,
            40,
        );
    }
}
