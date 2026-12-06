//! Two-material crossings with the saved piece order from Railways' TrackShapeLookup.
use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, CollisionBox, Content, State, World},
    services::create_tracks::Gauge,
};
use serde::{Deserialize, Serialize};

use super::{runtime, track::TrackShape, track_outline};

struct Registration {
    id: String,
    graph_material: String,
    model_root: String,
}

static CROSSING: OnceLock<Registration> = OnceLock::new();
static STATE_SHAPES: OnceLock<HashMap<u32, TrackShape>> = OnceLock::new();

const FLAT_COLLISION: [CollisionBox; 1] = [CollisionBox {
    min: [0.0; 3],
    max: [1.0, 0.125, 1.0],
}];

fn properties(shape: TrackShape, wet: bool) -> String {
    format!("shape={},waterlogged={wet}", shape.serialized())
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
    id: &str,
    name: &str,
    graph_material: &str,
    model_root: &str,
) -> Result<(), RegistrationError> {
    if CROSSING.get().is_some() {
        return Err(RegistrationError::DuplicateId);
    }
    let rows: Vec<_> = runtime::ALL_SHAPES
        .into_iter()
        .flat_map(|shape| [false, true].map(|wet| (shape, properties(shape, wet))))
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(_, properties)| State {
            properties,
            physical: "minecraft:rail",
            model: "minecraft:block/air",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id,
            display_name: name,
            entity: id,
            item_model: "minecraft:item/air",
            states: &states,
        },
        None,
    )?;
    content.set_block_itemless(registry, id, None)?;
    for (shape, properties) in &rows {
        let collision: &[CollisionBox] = if shape.axes().first().is_some_and(|axis| axis.y != 0.0) {
            &[]
        } else {
            &FLAT_COLLISION
        };
        content.set_state_shapes(
            registry,
            &format!("{id}[{properties}]"),
            collision,
            &track_outline::outline(*shape, Gauge::Standard),
            None,
        )?;
    }
    CROSSING
        .set(Registration {
            id: id.to_owned(),
            graph_material: graph_material.to_owned(),
            model_root: model_root.to_owned(),
        })
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn available() -> bool {
    CROSSING.get().is_some()
}

pub(super) fn shape(content: Content, state: u32) -> Option<TrackShape> {
    let registration = CROSSING.get()?;
    STATE_SHAPES
        .get_or_init(|| {
            runtime::ALL_SHAPES
                .into_iter()
                .flat_map(|shape| [false, true].map(|wet| (shape, properties(shape, wet))))
                .filter_map(|(shape, properties)| {
                    let state = content.state(&format!("{}[{properties}]", registration.id))?;
                    Some((state, shape))
                })
                .collect()
        })
        .get(&state)
        .copied()
}

pub(super) fn state(content: Content, shape: TrackShape, wet: bool) -> Option<u32> {
    let registration = CROSSING.get()?;
    content.state(&format!("{}[{}]", registration.id, properties(shape, wet)))
}

pub(super) fn graph_material() -> Option<&'static str> {
    Some(&CROSSING.get()?.graph_material)
}

pub(super) fn pieces(shape: TrackShape) -> Option<[TrackShape; 2]> {
    use TrackShape as T;
    // The primary piece has the smaller Java TrackShape ordinal.
    Some(match shape {
        T::CrossOrtho => [T::ZOrtho, T::XOrtho],
        T::CrossDiagonal => [T::PositiveDiagonal, T::NegativeDiagonal],
        T::CrossPositiveX => [T::XOrtho, T::PositiveDiagonal],
        T::CrossPositiveZ => [T::ZOrtho, T::PositiveDiagonal],
        T::CrossNegativeX => [T::XOrtho, T::NegativeDiagonal],
        T::CrossNegativeZ => [T::ZOrtho, T::NegativeDiagonal],
        _ => return None,
    })
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Materials {
    #[serde(default = "andesite")]
    pub primary_material: String,
    #[serde(default = "andesite")]
    pub secondary_material: String,
}

fn andesite() -> String {
    runtime::ANDESITE.to_owned()
}

impl Materials {
    pub(super) fn overlay(
        merged: TrackShape,
        existing: TrackShape,
        existing_material: &str,
        overlay_material: &str,
    ) -> Option<Self> {
        let [primary, secondary] = pieces(merged)?;
        let (primary_material, secondary_material) = if existing == primary {
            (existing_material, overlay_material)
        } else if existing == secondary {
            (overlay_material, existing_material)
        } else {
            return None;
        };
        Some(Self {
            primary_material: primary_material.to_owned(),
            secondary_material: secondary_material.to_owned(),
        })
    }
}

pub(super) fn models(
    world: World<'_>,
    content: Content,
    pos: Pos,
    shape: TrackShape,
) -> Option<[String; 2]> {
    let registration = CROSSING.get()?;
    let saved: Materials = fastnbt::from_bytes(&world.entity(pos)?).ok()?;
    let [primary, secondary] = pieces(shape)?;
    Some(
        [
            (saved.primary_material, primary),
            (saved.secondary_material, secondary),
        ]
        .map(|(material, piece)| {
            let track = runtime::material_track(content, &material).unwrap_or(runtime::BASE);
            let id = runtime::material(content, track);
            let path = id.split_once(':').map_or(id, |(_, path)| path);
            format!(
                "{}/{}/{}",
                registration.model_root,
                path,
                piece.serialized()
            )
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::{Materials, TrackShape as T};

    #[test]
    fn orthogonal_crossing_uses_release_order_from_either_direction() {
        let expected = Materials {
            primary_material: "railways:oak".to_owned(),
            secondary_material: "create:andesite".to_owned(),
        };
        assert_eq!(
            Materials::overlay(T::CrossOrtho, T::XOrtho, "create:andesite", "railways:oak"),
            Some(expected)
        );
        let overlay =
            Materials::overlay(T::CrossOrtho, T::ZOrtho, "railways:oak", "create:andesite")
                .expect("orthogonal overlay");
        let saved: fastnbt::Value =
            fastnbt::from_bytes(&fastnbt::to_bytes(&overlay).unwrap()).unwrap();
        assert_eq!(
            saved,
            fastnbt::nbt!({
                "PrimaryMaterial": "railways:oak",
                "SecondaryMaterial": "create:andesite",
            })
        );
    }
}
