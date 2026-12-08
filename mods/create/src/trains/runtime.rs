//! Create 6.0.10 TrackBlock content registration and first-click placement.
//! Blockstate/model variants are copied from the original jar's
//! assets/create/blockstates/track.json; the jar assets are *not* included here.
use super::math::Vec3;
use super::track::{TrackShape, select_placement_shape};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, CollisionBox, Content, Placement, ShapeBox, State, World},
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::services::create_tracks::{Gauge, StandardTrack};

const ID: &str = "create:track";
pub(super) const ANDESITE: &str = "create:andesite";
pub(super) const BASE: usize = 0;

struct TrackDefinition {
    id: String,
    material: String,
    gauge: Gauge,
    universal: bool,
    curve_parts: Option<[String; 3]>,
}

impl TrackDefinition {
    fn permits_pathfinding(&self, gauges: u8) -> bool {
        // Create rejects an empty intersection of bogey gauges before searching;
        // Railways' universal material only bypasses the per-edge gauge check.
        gauges != 0 && (self.universal || gauges & (1 << self.gauge as u8) != 0)
    }
}

static ADDONS: Mutex<Vec<TrackDefinition>> = Mutex::new(Vec::new());

pub(super) fn declare_curve_parts(material: &str, models: [&str; 3]) -> bool {
    if STATE_IDS.get().is_some()
        || moddedmc_api::stacks::require_item_transforms().is_err()
        || models
            .iter()
            .any(|id| !crate::display_link::valid_resource_id(id))
    {
        return false;
    }
    let mut addons = ADDONS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(track) = addons.iter_mut().find(|track| track.material == material) else {
        return false;
    };
    if track.curve_parts.is_some() {
        return false;
    }
    track.curve_parts = Some(models.map(str::to_owned));
    true
}

pub(super) fn curve_parts(content: Content, track: usize) -> Option<&'static [String; 3]> {
    states(content).definitions[track].curve_parts.as_ref()
}

pub(super) fn declare_universal_material(material: &str) -> bool {
    let mut addons = ADDONS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(track) = addons.iter_mut().find(|track| track.material == material) else {
        return false;
    };
    track.universal = true;
    true
}

pub(super) fn permits_pathfinding(content: Content, material: &str, gauges: u8) -> bool {
    let tracks = states(content);
    let track = tracks.by_material.get(material).copied().unwrap_or(BASE);
    tracks.definitions[track].permits_pathfinding(gauges)
}
const SHAPE_FLAT: [ShapeBox; 1] = [ShapeBox {
    min: [0, 0, 0],
    max: [16, 2, 16],
}];
// TrackBlock.getCollisionShape returns Shapes.empty() for ascending tracks.
const SHAPE_EMPTY: [ShapeBox; 0] = [];
const SHAPE_CASED: [ShapeBox; 1] = [ShapeBox {
    min: [0, 0, 0],
    max: [16, 8, 16],
}];
pub(super) const ALL_SHAPES: [TrackShape; 19] = [
    TrackShape::ZOrtho, // Java TrackBlock's defaultState is ZO.
    TrackShape::XOrtho,
    TrackShape::PositiveDiagonal,
    TrackShape::NegativeDiagonal,
    TrackShape::AscendingNorth,
    TrackShape::AscendingSouth,
    TrackShape::AscendingEast,
    TrackShape::AscendingWest,
    TrackShape::TeleportNorth,
    TrackShape::TeleportSouth,
    TrackShape::TeleportEast,
    TrackShape::TeleportWest,
    TrackShape::CrossOrtho,
    TrackShape::CrossDiagonal,
    TrackShape::CrossPositiveX,
    TrackShape::CrossPositiveZ,
    TrackShape::CrossNegativeX,
    TrackShape::CrossNegativeZ,
    TrackShape::None,
];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct TrackState {
    shape: TrackShape,
    has_be: bool,
    wet: bool,
    cased: bool,
}

#[derive(Default)]
struct TrackStates {
    by_id: HashMap<u32, (usize, TrackState)>,
    by_properties: HashMap<(usize, TrackState), u32>,
    by_item: HashMap<String, usize>,
    by_material: HashMap<String, usize>,
    definitions: Vec<TrackDefinition>,
}
static STATE_IDS: OnceLock<TrackStates> = OnceLock::new();

fn model(shape: TrackShape) -> (&'static str, i16) {
    use TrackShape as T;
    match shape {
        T::None => ("minecraft:block/air", 0),
        T::ZOrtho => ("create:block/track/z_ortho", 0),
        T::XOrtho => ("create:block/track/x_ortho", 0),
        T::PositiveDiagonal => ("create:block/track/diag", 0),
        T::NegativeDiagonal => ("create:block/track/diag_2", 0),
        T::AscendingNorth => ("create:block/track/ascending", 180),
        T::AscendingSouth => ("create:block/track/ascending", 0),
        T::AscendingEast => ("create:block/track/ascending", 270),
        T::AscendingWest => ("create:block/track/ascending", 90),
        T::TeleportNorth => ("create:block/track/teleport", 180),
        T::TeleportSouth => ("create:block/track/teleport", 0),
        T::TeleportEast => ("create:block/track/teleport", 270),
        T::TeleportWest => ("create:block/track/teleport", 90),
        T::CrossOrtho => ("create:block/track/cross_ortho", 0),
        T::CrossDiagonal => ("create:block/track/cross_diag", 0),
        T::CrossPositiveX => ("create:block/track/cross_d1_xo", 0),
        T::CrossPositiveZ => ("create:block/track/cross_d1_zo", 0),
        T::CrossNegativeX => ("create:block/track/cross_d2_xo", 0),
        T::CrossNegativeZ => ("create:block/track/cross_d2_zo", 0),
    }
}

fn properties(row: TrackState) -> String {
    format!(
        "shape={},turn={},waterlogged={}{}",
        row.shape.serialized(),
        row.has_be,
        row.wet,
        if row.cased { ",cased=true" } else { "" }
    )
}

fn variants() -> Vec<TrackState> {
    let mut result = Vec::with_capacity(19 * 4);
    for shape in ALL_SHAPES {
        for has_be in [false, true] {
            for wet in [false, true] {
                result.push(TrackState {
                    shape,
                    has_be,
                    wet,
                    cased: false,
                });
            }
        }
    }
    result
}

fn variants_with_casing() -> Vec<TrackState> {
    let mut rows = variants();
    rows.extend(variants().into_iter().filter_map(|row| {
        use TrackShape as T;
        matches!(
            row.shape,
            T::ZOrtho
                | T::XOrtho
                | T::PositiveDiagonal
                | T::NegativeDiagonal
                | T::AscendingNorth
                | T::AscendingSouth
                | T::AscendingEast
                | T::AscendingWest
                | T::TeleportNorth
                | T::TeleportSouth
                | T::TeleportEast
                | T::TeleportWest
                | T::CrossOrtho
        )
        .then_some(TrackState { cased: true, ..row })
    }));
    rows
}

pub(crate) fn register(
    content: &Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_block(
        *content,
        registry,
        &StandardTrack {
            id: ID,
            name: "Train Track",
            material: ANDESITE,
            model_prefix: "create:block/track/",
            item_model: "create:item/track",
        },
        Gauge::Standard,
        true,
    )
}

pub(super) fn register_addon(
    content: Content,
    registry: &mut Registry<'_>,
    track: &StandardTrack<'_>,
    gauge: Gauge,
    has_collision: bool,
) -> Result<(), RegistrationError> {
    if track.id.is_empty()
        || track.material.is_empty()
        || track.name.is_empty()
        || track.model_prefix.is_empty()
        || track.item_model.is_empty()
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    let mut addons = ADDONS.lock().unwrap_or_else(PoisonError::into_inner);
    if STATE_IDS.get().is_some()
        || track.id == ID
        || track.material == ANDESITE
        || addons
            .iter()
            .any(|entry| entry.id == track.id || entry.material == track.material)
    {
        return Err(RegistrationError::DuplicateId);
    }
    register_block(content, registry, track, gauge, has_collision)?;
    addons.push(TrackDefinition {
        id: track.id.to_owned(),
        material: track.material.to_owned(),
        gauge,
        universal: false,
        curve_parts: None,
    });
    Ok(())
}

fn register_block(
    content: Content,
    registry: &mut Registry<'_>,
    track: &StandardTrack<'_>,
    gauge: Gauge,
    has_collision: bool,
) -> Result<(), RegistrationError> {
    let rows = variants_with_casing();
    let props: Vec<_> = rows.iter().copied().map(properties).collect();
    let models: Vec<_> = rows
        .iter()
        .map(|row| {
            let (path, y) = model(row.shape);
            let path = path.strip_prefix("create:block/track/").map_or_else(
                || path.to_owned(),
                |suffix| format!("{}{suffix}", track.model_prefix),
            );
            (path, y)
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .zip(&props)
        .zip(&models)
        .map(|((row, properties), (model, y))| State {
            properties,
            physical: "minecraft:rail",
            model,
            rotating_model: "",
            x: 0,
            y: *y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: if row.cased {
                &SHAPE_CASED
            } else if !has_collision
                || matches!(
                    row.shape,
                    TrackShape::AscendingNorth
                        | TrackShape::AscendingSouth
                        | TrackShape::AscendingEast
                        | TrackShape::AscendingWest
                )
            {
                &SHAPE_EMPTY
            } else {
                &SHAPE_FLAT
            },
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: track.id,
            display_name: track.name,
            entity: track.id,
            item_model: track.item_model,
            states: &states,
        },
        Some(super::super::placed_state),
    )?;
    for ((row, properties), state) in rows.iter().zip(&props).zip(&states) {
        if row.cased || !has_collision || gauge == Gauge::Narrow {
            let outline = super::track_outline::outline(row.shape, gauge);
            let collision: Vec<_> = state
                .shape
                .iter()
                .map(|shape| CollisionBox {
                    min: shape.min.map(|pixel| f64::from(pixel) / 16.0),
                    max: shape.max.map(|pixel| f64::from(pixel) / 16.0),
                })
                .collect();
            content.set_state_shapes(
                registry,
                &format!("{}[{properties}]", track.id),
                &collision,
                &outline,
                None,
            )?;
        }
    }
    Ok(())
}

/// The original track state shape and HAS_BE (turn) property.
pub(super) fn track_state(content: Content, state: u32) -> Option<(TrackShape, bool)> {
    states(content)
        .by_id
        .get(&state)
        .map(|(_, row)| (row.shape, row.has_be))
}

pub(super) fn state_track(content: Content, state: u32) -> Option<usize> {
    states(content).by_id.get(&state).map(|(track, _)| *track)
}

pub(super) fn item_track(content: Content, item: &str) -> Option<usize> {
    states(content).by_item.get(item).copied()
}

pub(super) fn material_track(content: Content, material: &str) -> Option<usize> {
    states(content).by_material.get(material).copied()
}

pub(super) fn material(content: Content, track: usize) -> &'static str {
    &states(content).definitions[track].material
}

pub(super) fn gauge(content: Content, track: usize) -> Gauge {
    states(content).definitions[track].gauge
}

/// A track state whose blockstate properties have already been registered.
pub(super) fn rail_state(
    content: Content,
    track: usize,
    shape: TrackShape,
    wet: bool,
    has_be: bool,
) -> Option<u32> {
    states(content)
        .by_properties
        .get(&(
            track,
            TrackState {
                shape,
                has_be,
                wet,
                cased: false,
            },
        ))
        .copied()
}

pub(super) fn track_waterlogged(content: Content, state: u32) -> bool {
    states(content)
        .by_id
        .get(&state)
        .is_some_and(|(_, row)| row.wet)
}

/// TrackBlockItem.getPlacementState for an item used on non-track terrain.
/// Reuse the real placement callback so click-to-extend and ordinary placement
/// choose the same orientation, slope and waterlogged state.
pub(super) fn placed_item_target(
    content: Content,
    track: usize,
    world: World<'_>,
    pos: Pos,
    face: u8,
    yaw: f32,
    pitch: f32,
) -> Option<u32> {
    let default = rail_state(content, track, TrackShape::ZOrtho, false, false)?;
    placed_state(
        &Placement {
            world,
            state: default,
            position: pos,
            face,
            sneak: false,
            yaw,
            pitch,
        },
        content,
    )
}

/// Read-only diagnostic for a track state; used by the WS-3 bot scenario.
pub(crate) fn describe_state(content: Content, state: u32) -> Option<String> {
    let states = states(content);
    states
        .by_id
        .get(&state)
        .map(|(track, row)| format!("{}[{}]", states.definitions[*track].id, properties(*row)))
}

fn states(content: Content) -> &'static TrackStates {
    STATE_IDS.get_or_init(|| {
        let mut result = TrackStates::default();
        result.definitions.push(TrackDefinition {
            id: ID.into(),
            material: ANDESITE.into(),
            gauge: Gauge::Standard,
            universal: false,
            curve_parts: None,
        });
        result
            .definitions
            .append(&mut ADDONS.lock().unwrap_or_else(PoisonError::into_inner));
        let rows = variants_with_casing();
        for (track, definition) in result.definitions.iter().enumerate() {
            for &row in &rows {
                let selector = format!("{}[{}]", definition.id, properties(row));
                if let Some(state) = content.state(&selector) {
                    result.by_id.insert(state, (track, row));
                    result.by_properties.insert((track, row), state);
                }
            }
            if result.by_properties.contains_key(&(track, rows[0])) {
                result.by_item.insert(definition.id.clone(), track);
                result
                    .by_material
                    .insert(definition.material.clone(), track);
            }
        }
        result
    })
}

/// Called by Create's shared placement callback only for track states.
/// All other blocks return None to let the existing kinetic callback run.
pub(crate) fn placed_state(args: &Placement<'_>, content: Content) -> Option<u32> {
    let track = state_track(content, args.state)?;
    let (sin_yaw, cos_yaw) = args.yaw.to_radians().sin_cos();
    let cos_pitch = args.pitch.to_radians().cos();
    let look = Vec3 {
        x: -f64::from(sin_yaw * cos_pitch),
        y: -f64::from(args.pitch.to_radians().sin()),
        z: f64::from(cos_yaw * cos_pitch),
    };
    let start = select_placement_shape(look, args.yaw, false, false);

    let (negative, positive) = match start {
        TrackShape::XOrtho => ([-1, 0, 0], [1, 0, 0]),
        TrackShape::ZOrtho => ([0, 0, -1], [0, 0, 1]),
        _ => ([0, 0, 0], [0, 0, 0]),
    };
    let check_sturdy = |direction: [i32; 3]| {
        if direction == [0, 0, 0] {
            return false;
        }
        let neighbor = Pos {
            x: args.position.x + direction[0],
            y: args.position.y + direction[1],
            z: args.position.z + direction[2],
        };
        let above = Pos {
            y: neighbor.y + 1,
            ..neighbor
        };
        args.world.face_sturdy(neighbor, 1) && !args.world.face_sturdy(above, 0)
    };
    let shape = select_placement_shape(
        look,
        args.yaw,
        check_sturdy(negative),
        check_sturdy(positive),
    );

    let mut placed = [0u32];
    if !args.world.read(&[args.position], &mut placed) {
        return None;
    }
    let wet = content.state("minecraft:water") == Some(placed[0]);

    rail_state(content, track, shape, wet, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn universal_track_accepts_any_nonempty_common_bogey_gauge() {
        let mut track = TrackDefinition {
            id: "test:track".into(),
            material: "test:material".into(),
            gauge: Gauge::Standard,
            universal: false,
            curve_parts: None,
        };
        assert!(track.permits_pathfinding(1 << Gauge::Standard as u8));
        assert!(!track.permits_pathfinding(1 << Gauge::Narrow as u8));
        assert!(!track.permits_pathfinding(0));
        track.universal = true;
        for gauge in [Gauge::Standard, Gauge::Narrow, Gauge::Wide, Gauge::Monorail] {
            assert!(track.permits_pathfinding(1 << gauge as u8));
        }
        let incompatible = (1 << Gauge::Standard as u8) & (1 << Gauge::Narrow as u8);
        assert!(!track.permits_pathfinding(incompatible));
    }

    #[test]
    fn all_76_create_blockstate_variants_are_unique_and_default_to_zo() {
        let rows = variants();
        assert_eq!(rows.len(), 76);
        assert_eq!(rows[0].shape, TrackShape::ZOrtho);
        assert_eq!(properties(rows[0]), "shape=zo,turn=false,waterlogged=false");
        assert_eq!(
            rows.iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            76
        );
        assert!(
            rows.iter()
                .any(|row| properties(*row) == "shape=tn,turn=true,waterlogged=true")
        );
        assert!(
            rows.iter()
                .any(|row| properties(*row) == "shape=none,turn=false,waterlogged=false")
        );
    }

    #[test]
    fn model_paths_and_y_rotations_match_create_6010_assets() {
        assert_eq!(
            model(TrackShape::AscendingNorth),
            ("create:block/track/ascending", 180)
        );
        assert_eq!(
            model(TrackShape::AscendingEast),
            ("create:block/track/ascending", 270)
        );
        assert_eq!(
            model(TrackShape::CrossNegativeZ),
            ("create:block/track/cross_d2_zo", 0)
        );
        assert_eq!(model(TrackShape::XOrtho), ("create:block/track/x_ortho", 0));
        assert_eq!(model(TrackShape::ZOrtho), ("create:block/track/z_ortho", 0));
        assert_eq!(model(TrackShape::None), ("minecraft:block/air", 0));
        assert_eq!(SHAPE_FLAT[0].max, [16, 2, 16]);
        assert!(SHAPE_EMPTY.is_empty());
    }
}
