//! Discs and transport settings belong to the physical upgrade. Audible
//! playback belongs to its current placed cell, never to an item or a save.
mod playback;
mod song;

use fastnbt::Value;
use moddedmc_api::{InterfaceUnavailable, content::World, effects, inventory_menu::Access, stacks};
use std::sync::OnceLock;

use crate::{
    STORAGE_ACCESS, View, filters,
    inventory::{Compound, decode_stack, normalize},
    links,
    pages::control_stack,
    release_settings::ADVANCED_JUKEBOX_UPGRADE,
    upgrade_menu::Panel,
};
pub(crate) use playback::tick;
use song::song;

const DATA: &str = "sophisticatedstorage:jukebox";
const MAX: usize = 16;
const PLAY: usize = 1;
const STOP: usize = 2;
const PREV: usize = 3;
const NEXT: usize = 4;
const SHUFFLE: usize = 5;
const REPEAT: usize = 6;
const BUTTONS: [usize; 6] = [PLAY, STOP, PREV, NEXT, SHUFFLE, REPEAT];

static CONFIG: OnceLock<(usize, usize)> = OnceLock::new();

fn parse_config(bytes: &[u8]) -> Option<(usize, usize)> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let root = value.as_object()?;
    let read = |key: &str, default: usize, max: usize| {
        let n = match root.get(key) {
            Some(n) => usize::try_from(n.as_u64()?).ok()?,
            None => default,
        };
        (1..=max).contains(&n).then_some(n)
    };
    let (size, width) = ADVANCED_JUKEBOX_UPGRADE;
    Some((read("size", size, MAX)?, read("slotsInRow", width, 6)?))
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_entity_audio()?;
    stacks::require_displays()?;
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("jukebox.json")) {
            Ok(bytes) => parse_config(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid jukebox.json; using release defaults");
                ADVANCED_JUKEBOX_UPGRADE
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ADVANCED_JUKEBOX_UPGRADE,
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read jukebox.json; using release defaults");
                ADVANCED_JUKEBOX_UPGRADE
            }
        },
    );
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    Basic,
    Advanced,
}

impl Tier {
    pub(crate) fn of(id: &str) -> Option<Self> {
        match id {
            "sophisticatedstorage:jukebox_upgrade" => Some(Self::Basic),
            "sophisticatedstorage:advanced_jukebox_upgrade" => Some(Self::Advanced),
            _ => None,
        }
    }

    fn layout(self) -> &'static Layout {
        static BASIC: OnceLock<Layout> = OnceLock::new();
        static ADVANCED: OnceLock<Layout> = OnceLock::new();
        match self {
            Self::Basic => BASIC.get_or_init(|| Layout::new(1, 1, 1)),
            Self::Advanced => ADVANCED.get_or_init(|| {
                let &(size, width) = CONFIG.get_or_init(|| ADVANCED_JUKEBOX_UPGRADE);
                Layout::new(size, width, MAX)
            }),
        }
    }

    pub(crate) fn accepts(self, slot: usize, bytes: &[u8]) -> bool {
        let layout = self.layout();
        layout.slots[..layout.capacity].contains(&slot) && playable(bytes)
    }

    pub(crate) fn route(self, bytes: &[u8]) -> u64 {
        if !playable(bytes) {
            return 0;
        }
        let layout = self.layout();
        layout.slots[..layout.capacity]
            .iter()
            .fold(0, |mask, slot| mask | (1_u64 << slot))
    }
}

fn playable(bytes: &[u8]) -> bool {
    decode_stack(bytes).as_ref().and_then(song).is_some()
}

// A stock chest has nine columns and at most five rows below the toolbar.
// Respect the provider width unless the requested capacity needs more columns.
// Older records outside a reduced capacity remain visible and extractable.
struct Layout {
    capacity: usize,
    slots: Vec<usize>,
    size: usize,
}

impl Layout {
    fn new(capacity: usize, width: usize, maximum: usize) -> Self {
        let width = width.max(capacity.div_ceil(5));
        let size = 9 * (1 + capacity.div_ceil(width).max(maximum.div_ceil(9)));
        let mut slots: Vec<_> = (0..capacity)
            .map(|i| 9 + 9 * (i / width) + i % width)
            .collect();
        for slot in 9..size {
            if slots.len() == maximum {
                break;
            }
            if !slots.contains(&slot) {
                slots.push(slot);
            }
        }
        Self {
            capacity,
            slots,
            size,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, PartialEq)]
pub(crate) struct State {
    discs: Vec<Option<Compound>>,
    shuffle: bool,
    repeat: Repeat,
}

impl State {
    pub(crate) fn read(upgrade: &Compound, tier: Tier) -> Option<Self> {
        let max = if tier == Tier::Basic { 1 } else { MAX };
        let mut state = Self {
            discs: vec![None; max],
            shuffle: false,
            repeat: Repeat::Off,
        };
        let mut data = upgrade;
        for key in ["components", "minecraft:custom_data", DATA] {
            match data.get(key) {
                None => return Some(state),
                Some(Value::Compound(child)) => data = child,
                _ => return None,
            }
        }
        state.shuffle = match data.get("shuffle") {
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return None,
        };
        state.repeat = match data.get("repeat") {
            None => Repeat::Off,
            Some(Value::String(v)) => match v.as_str() {
                "no" => Repeat::Off,
                "all" => Repeat::All,
                "one" => Repeat::One,
                _ => return None,
            },
            _ => return None,
        };
        if let Some(items) = data.get("Items") {
            let Value::List(items) = items else {
                return None;
            };
            for item in items {
                let Value::Compound(mut stack) = item.clone() else {
                    return None;
                };
                let Value::Byte(index) = stack.remove("Slot")? else {
                    return None;
                };
                normalize(&mut stack);
                if filters::item_id(&stack).is_none()
                    || !matches!(stack.get("count"), Some(Value::Int(1)))
                    || state
                        .discs
                        .get_mut(usize::try_from(index).ok()?)?
                        .replace(stack)
                        .is_some()
                {
                    return None;
                }
            }
        }
        Some(state)
    }

    pub(crate) fn write(&self, upgrade: &mut Compound) -> Option<()> {
        let data = filters::make_compound(links::tool_data(upgrade)?, DATA)?;
        let items = self
            .discs
            .iter()
            .enumerate()
            .filter_map(|(index, stack)| {
                let mut stack = stack.clone()?;
                stack.insert("Slot".into(), Value::Byte(index as i8));
                Some(Value::Compound(stack))
            })
            .collect();
        data.insert("Items".into(), Value::List(items));
        data.insert("shuffle".into(), Value::Byte(i8::from(self.shuffle)));
        data.insert(
            "repeat".into(),
            Value::String(
                match self.repeat {
                    Repeat::Off => "no",
                    Repeat::All => "all",
                    Repeat::One => "one",
                }
                .into(),
            ),
        );
        (fastnbt::to_bytes(upgrade).ok()?.len() <= stacks::MAX_STACK_BYTES).then_some(())
    }

    fn replace(
        &mut self,
        layout: &Layout,
        before: &[Option<&[u8]>],
        after: &[Option<&[u8]>],
    ) -> Option<()> {
        if before.len() != layout.size || after.len() != layout.size {
            return None;
        }
        let decode = |bytes: Option<&[u8]>| match bytes {
            None => Some(None),
            Some(raw) => decode_stack(raw).map(Some),
        };
        for (index, &slot) in layout.slots.iter().enumerate() {
            let current = self.discs.get_mut(index)?;
            let old = decode(before[slot])?;
            let new = decode(after[slot])?;
            // A second viewer may still see an old take-only disc where a
            // locked pane now belongs. A stale extraction must not commit.
            if index >= layout.capacity && current.is_none() {
                if old != new
                    || old.as_ref().is_some_and(|item| {
                        filters::item_id(item) != Some("minecraft:gray_stained_glass_pane")
                    })
                {
                    return None;
                }
                continue;
            }
            if *current != old {
                return None;
            }
            if old != new
                && let Some(item) = &new
                && (index >= layout.capacity || song(item).is_none())
            {
                return None;
            }
            *current = new;
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Anchor {
    pub(crate) view: View,
    pub(crate) index: u8,
    pub(crate) tier: Tier,
}

impl Anchor {
    pub(crate) fn panel(self, world: World<'_>, upgrade: &Compound) -> Option<Panel> {
        let state = State::read(upgrade, self.tier)?;
        let advanced = self.tier == Tier::Advanced;
        let layout = self.tier.layout();
        let filler = control_stack("minecraft:gray_stained_glass_pane", " ")?;
        let mut slots = vec![Some(filler); layout.size];
        let mut access = vec![
            Access {
                take: false,
                insert: false
            };
            layout.size
        ];
        for (index, &slot) in layout.slots.iter().enumerate() {
            if index >= layout.capacity && state.discs[index].is_none() {
                continue;
            }
            slots[slot] = match &state.discs[index] {
                None => None,
                Some(item) => Some(fastnbt::to_bytes(item).ok()?),
            };
            access[slot] = Access {
                insert: index < layout.capacity,
                ..STORAGE_ACCESS
            };
        }
        slots[PLAY] = Some(if let Some(active) = playback::current(world, self) {
            control_stack(
                "minecraft:lime_dye",
                &format!("Playing disc {}", active + 1),
            )?
        } else {
            control_stack("minecraft:jukebox", "Play")?
        });
        slots[STOP] = Some(control_stack("minecraft:barrier", "Stop")?);
        if advanced {
            slots[PREV] = Some(control_stack("minecraft:spectral_arrow", "Previous Track")?);
            slots[NEXT] = Some(control_stack("minecraft:arrow", "Next Track")?);
            slots[SHUFFLE] = Some(if state.shuffle {
                control_stack("minecraft:lime_dye", "Shuffle: On")?
            } else {
                control_stack("minecraft:gray_dye", "Shuffle: Off")?
            });
            slots[REPEAT] = Some(match state.repeat {
                Repeat::Off => control_stack("minecraft:gunpowder", "Repeat: Off")?,
                Repeat::All => control_stack("minecraft:redstone", "Repeat: All")?,
                Repeat::One => control_stack("minecraft:repeater", "Repeat: One")?,
            });
        }
        Some(Panel {
            title: if advanced {
                "Advanced Jukebox Upgrade"
            } else {
                "Jukebox Upgrade"
            },
            slots,
            access,
            buttons: if advanced { &BUTTONS } else { &BUTTONS[..2] },
        })
    }

    pub(crate) fn replace(
        self,
        upgrade: &mut Compound,
        before: &[Option<&[u8]>],
        after: &[Option<&[u8]>],
    ) -> Option<()> {
        let mut state = State::read(upgrade, self.tier)?;
        state.replace(self.tier.layout(), before, after)?;
        state.write(upgrade)
    }

    // Return true only when the stack changed and must be committed by the caller.
    pub(crate) fn action(
        self,
        world: World<'_>,
        upgrade: &mut Compound,
        slot: usize,
    ) -> Option<bool> {
        let mut state = State::read(upgrade, self.tier)?;
        if self.tier == Tier::Basic && !matches!(slot, PLAY | STOP) {
            return None;
        }
        match slot {
            PLAY | STOP | PREV | NEXT => {
                playback::press(world, self, state, slot)?;
                return Some(false);
            }
            SHUFFLE => state.shuffle = !state.shuffle,
            REPEAT => {
                state.repeat = match state.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                }
            }
            _ => return None,
        }
        state.write(upgrade)?;
        Some(true)
    }
}

#[cfg(test)]
mod tests;
