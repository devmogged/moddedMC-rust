//! Standard bogeys placed from Train Casing in a station's assembly area.
use super::{runtime, targeting::state_at, track::TrackShape};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ShapeBox, State, World},
};
use std::{
    collections::BTreeMap,
    sync::{OnceLock, RwLock},
};

const IDS: [&str; 2] = ["create:small_bogey", "create:large_bogey"];
const PROPERTIES: [&str; 4] = [
    "axis=x,waterlogged=false",
    "axis=x,waterlogged=true",
    "axis=z,waterlogged=false",
    "axis=z,waterlogged=true",
];
const MAX_ASSEMBLY_LENGTH: i32 = 128;
const MAX_BOGEY_COUNT: usize = 20;
static STATES: OnceLock<[[Option<u32>; 4]; 2]> = OnceLock::new();

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let frames = [
        "create:block/track/bogey/bogey_frame",
        "create:block/track/bogey/bogey_drive",
    ];
    for ((id, display_name), frame) in IDS
        .into_iter()
        .zip(["Small Bogey", "Large Bogey"])
        .zip(frames)
    {
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: id,
                item_model: "create:item/railway_casing",
                states: &std::array::from_fn::<_, 4, _>(|i| State {
                    properties: PROPERTIES[i],
                    physical: if i % 2 == 0 {
                        "minecraft:cut_copper_slab[type=bottom,waterlogged=false]"
                    } else {
                        "minecraft:cut_copper_slab[type=bottom,waterlogged=true]"
                    },
                    model: "create:block/track/bogey/top",
                    rotating_model: frame,
                    x: 0,
                    y: if i < 2 { 90 } else { 0 },
                    orientation: if i < 2 {
                        [
                            0.0,
                            std::f32::consts::FRAC_1_SQRT_2,
                            0.0,
                            std::f32::consts::FRAC_1_SQRT_2,
                        ]
                    } else {
                        [0.0, 0.0, 0.0, 1.0]
                    },
                    shape: &[ShapeBox {
                        min: [0; 3],
                        max: [16; 3],
                    }],
                }),
            },
            None,
        )?;
    }
    Ok(())
}

fn states(content: Content) -> &'static [[Option<u32>; 4]; 2] {
    STATES.get_or_init(|| {
        IDS.map(|id| PROPERTIES.map(|props| content.state(&format!("{id}[{props}]"))))
    })
}

pub(super) struct AssemblyTrack {
    pub anchor: Pos,
    pub step: [i32; 3],
    pub shape: TrackShape,
    pub waterlogged: bool,
}

pub(super) enum Placement {
    None,
    Place,
    Resized,
    Rejected,
}

use moddedmc_api::services::create_tracks::Gauge;

#[derive(Clone, Copy)]
struct AddonBogey {
    gauge: Gauge,
    spacing: f64,
    allowed: u8,
}

struct AddonBogeys {
    blocks: BTreeMap<String, AddonBogey>,
    sizes: [Option<BogeySizes>; 4],
}

struct BogeySizes {
    small: String,
    large: Option<String>,
}

static ADDONS: RwLock<AddonBogeys> = RwLock::new(AddonBogeys {
    blocks: BTreeMap::new(),
    sizes: [None, None, None, None],
});

pub(super) fn add(id: &str, gauge: Gauge, spacing: f64) -> bool {
    let Ok(mut addons) = ADDONS.write() else {
        return false;
    };
    if IDS.contains(&id) || addons.blocks.contains_key(id) {
        return false;
    }
    addons.blocks.insert(
        id.into(),
        AddonBogey {
            gauge,
            spacing,
            allowed: 1 << gauge as u8,
        },
    );
    true
}

pub(super) const ALL_GAUGES: u8 = (1 << (Gauge::Monorail as u8 + 1)) - 1;

pub(super) fn set_pathfinding_gauges(id: &str, allowed: u8) -> bool {
    let Ok(mut addons) = ADDONS.write() else {
        return false;
    };
    let Some(bogey) = addons.blocks.get_mut(id) else {
        return false;
    };
    if allowed & !ALL_GAUGES != 0 || allowed & (1 << bogey.gauge as u8) == 0 {
        return false;
    }
    bogey.allowed = allowed;
    true
}

pub(super) fn pathfinding_gauges(id: &str) -> Option<u8> {
    if IDS.contains(&id) {
        return Some(1 << Gauge::Standard as u8);
    }
    ADDONS
        .read()
        .ok()?
        .blocks
        .get(id)
        .map(|bogey| bogey.allowed)
}

pub(super) fn add_sizes(gauge: Gauge, small: &str, large: Option<&str>) -> bool {
    let Ok(mut addons) = ADDONS.write() else {
        return false;
    };
    let index = gauge as usize;
    if large == Some(small)
        || addons.sizes[index].is_some()
        || std::iter::once(small).chain(large).any(|id| {
            addons
                .blocks
                .get(id)
                .is_none_or(|bogey| bogey.gauge != gauge)
        })
    {
        return false;
    }
    addons.sizes[index] = Some(BogeySizes {
        small: small.into(),
        large: large.map(str::to_owned),
    });
    true
}

pub(crate) fn is_bogey(id: &str) -> bool {
    IDS.contains(&id)
        || ADDONS
            .read()
            .is_ok_and(|addons| addons.blocks.contains_key(id))
}

pub(super) fn wheel_spacing(content: Content, state: u32) -> Option<f64> {
    let name = content.describe_state(state)?;
    let id = name.split('[').next()?;
    if IDS.contains(&id) {
        return Some(2.0);
    }
    Some(ADDONS.read().ok()?.blocks.get(id)?.spacing)
}

fn resize_addon(content: Content, gauge: Gauge, state: u32) -> Option<u32> {
    let name = content.describe_state(state)?;
    let (id, properties) = name.split_once('[')?;
    let addons = ADDONS.read().ok()?;
    let sizes = addons.sizes[gauge as usize].as_ref()?;
    let large = sizes.large.as_deref()?;
    let next = if id == sizes.small {
        large
    } else if id == large {
        &sizes.small
    } else {
        return None;
    };
    content.state(&format!("{next}[{properties}"))
}

fn matches_bogey(
    content: Content,
    state: u32,
    gauge: Gauge,
    axis: &str,
    upside_down: bool,
) -> Option<bool> {
    let name = content.describe_state(state)?;
    let (id, properties) = name.strip_suffix(']')?.split_once('[')?;
    let allowed = if IDS.contains(&id) {
        gauge == Gauge::Standard
    } else {
        ADDONS.read().ok()?.blocks.get(id)?.gauge == gauge
    };
    Some(
        allowed
            && properties
                .split(',')
                .any(|pair| pair.strip_prefix("axis=") == Some(axis))
            && properties.split(',').any(|pair| pair == "upside_down=true") == upside_down,
    )
}

pub(super) fn rail_for(content: Content, state: u32, bogey: Pos) -> Option<Pos> {
    let name = content.describe_state(state)?;
    let upside_down = name
        .split(['[', ',', ']'])
        .any(|pair| pair == "upside_down=true");
    Some(crate::offset(
        bogey,
        [0, if upside_down { 1 } else { -1 }, 0],
    ))
}

impl AssemblyTrack {
    fn rail(&self, offset: i32) -> Pos {
        let [x, y, z] = self.step.map(|step| step * (offset + 1));
        crate::offset(self.anchor, [x, y, z])
    }

    fn aligned(&self, world: World<'_>, content: Content, position: Pos) -> Option<bool> {
        let state = state_at(world, position)?;
        Some(
            runtime::track_state(content, state).is_some_and(|(shape, _)| shape == self.shape)
                && runtime::track_waterlogged(content, state) == self.waterlogged,
        )
    }

    pub(super) fn bogeys(&self, world: World<'_>, content: Content) -> Vec<(i32, Pos)> {
        let axis = if self.step[0] == 0 { "z" } else { "x" };
        (0..MAX_ASSEMBLY_LENGTH - 1)
            .map(|i| (i, self.rail(i)))
            .take_while(|&(_, rail)| self.aligned(world, content, rail) == Some(true))
            .filter_map(|(i, rail)| {
                let track = runtime::state_track(content, state_at(world, rail)?)?;
                let gauge = runtime::gauge(content, track);
                [false, true]
                    .into_iter()
                    .take(if gauge == Gauge::Monorail { 2 } else { 1 })
                    .find_map(|upside_down| {
                        let bogey = crate::offset(rail, [0, if upside_down { -1 } else { 1 }, 0]);
                        let state = state_at(world, bogey)?;
                        matches_bogey(content, state, gauge, axis, upside_down)?
                            .then_some((i, bogey))
                    })
            })
            .take(MAX_BOGEY_COUNT)
            .collect()
    }

    pub(super) fn place(
        &self,
        world: World<'_>,
        content: Content,
        clicked: Pos,
        has_casing: bool,
        addon_style: bool,
        looking_up: bool,
    ) -> Placement {
        if clicked.y != self.anchor.y {
            return Placement::None;
        }
        let offset = (clicked.x - self.anchor.x) * self.step[0]
            + (clicked.z - self.anchor.z) * self.step[2]
            - 1;
        if !(0..MAX_ASSEMBLY_LENGTH - 1).contains(&offset) || self.rail(offset) != clicked {
            return Placement::None;
        }
        let states = states(content);
        let Some(track) =
            state_at(world, clicked).and_then(|state| runtime::state_track(content, state))
        else {
            return Placement::None;
        };
        let gauge = runtime::gauge(content, track);
        let nearby = self.bogeys(world, content);
        for i in 0..=offset + 1 {
            let rail = self.rail(i);
            let Some(aligned) = self.aligned(world, content, rail) else {
                if i <= offset + 1 {
                    return Placement::Rejected;
                }
                break;
            };
            if !aligned {
                if i <= offset + 1 {
                    return Placement::None;
                }
                break;
            }
        }

        let update = |position, state| {
            world.write(&[BlockUpdate {
                position,
                state,
                flags: content::UPDATE_ALL,
            }]) == 1
        };
        if let Some((_, bogey)) = nearby
            .iter()
            .copied()
            .find(|(i, _)| (i - offset).abs() <= 1)
        {
            let current = state_at(world, bogey);
            if let Some((size, row)) = states.iter().enumerate().find_map(|(size, rows)| {
                rows.iter()
                    .position(|&id| id.is_some() && id == current)
                    .map(|row| (size, row))
            }) {
                return if states[1 - size][row].is_some_and(|state| update(bogey, state)) {
                    Placement::Resized
                } else {
                    Placement::Rejected
                };
            }
            if let Some(current) = current
                && let Some(state) = resize_addon(content, gauge, current)
                && world.compare_transition(
                    BlockUpdate {
                        position: bogey,
                        state,
                        flags: content::UPDATE_ALL,
                    },
                    current,
                    None,
                )
            {
                return Placement::Resized;
            }
            return Placement::Rejected;
        }
        if !has_casing
            || nearby.len() >= MAX_BOGEY_COUNT
            || (offset != 0 && (offset < 3 || nearby.is_empty()))
            || nearby.iter().any(|(i, _)| (i - offset).abs() <= 2)
        {
            return Placement::Rejected;
        }
        let upside_down = gauge == Gauge::Monorail && looking_up;
        let position = crate::offset(clicked, [0, if upside_down { -1 } else { 1 }, 0]);
        let Some(existing) = state_at(world, position) else {
            return Placement::Rejected;
        };
        if !world
            .destroy_speed(position)
            .is_some_and(|speed| speed >= 0.0)
        {
            return Placement::Rejected;
        }
        let wet = world.fluid_id(clicked).as_deref() == Some("minecraft:water");
        let row = if self.step[0] == 0 { 2 } else { 0 } + usize::from(wet);
        let state = if gauge == Gauge::Standard && !addon_style {
            states[0][row]
        } else {
            ADDONS.read().ok().and_then(|addons| {
                let id = if let Some(sizes) = &addons.sizes[gauge as usize] {
                    &sizes.small
                } else {
                    addons
                        .blocks
                        .iter()
                        .find(|(_, bogey)| bogey.gauge == gauge)?
                        .0
                };
                let properties = PROPERTIES[row];
                if gauge == Gauge::Monorail {
                    let (axis, waterlogged) = properties.split_once(',')?;
                    content.state(&format!(
                        "{id}[{axis},upside_down={upside_down},{waterlogged}]"
                    ))
                } else {
                    content.state(&format!("{id}[{properties}]"))
                }
            })
        };
        let Some(state) = state.or_else(|| {
            (gauge == Gauge::Standard)
                .then_some(states[0][row])
                .flatten()
        }) else {
            return Placement::Rejected;
        };
        if Some(existing) != content.state("minecraft:air") && !world.destroy(position, true) {
            return Placement::Rejected;
        }
        if update(position, state) {
            Placement::Place
        } else {
            Placement::Rejected
        }
    }
}
