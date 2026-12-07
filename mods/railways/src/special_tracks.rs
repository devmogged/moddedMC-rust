use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{CollisionBox, Content},
    items::{Item, Items},
    services::create_tracks::{Gauge, StandardTrack, Tracks},
};

const MONORAIL: &str = "railways:track_monorail";
const PHANTOM: &str = "railways:track_phantom";
const MONORAIL_COLLISION: [CollisionBox; 1] = [CollisionBox {
    min: [0.0; 3],
    max: [1.0, 15.0 / 16.0, 1.0],
}];

pub(super) fn register(
    registry: &mut Registry<'_>,
    content: Content,
    physics: BlockPhysics,
    items: Items,
    tracks: Tracks,
) -> Result<(), RegistrationError> {
    for (
        id,
        material,
        name,
        model_prefix,
        item_model,
        intermediate,
        intermediate_name,
        intermediate_model,
    ) in [
        (
            MONORAIL,
            "railways:monorail",
            "Monorail Train Track",
            "railways:block/monorail/monorail/static_blocks/",
            "railways:item/track_monorail",
            "railways:track_incomplete_monorail",
            "Incomplete Monorail Track",
            "railways:item/track_incomplete_monorail",
        ),
        (
            PHANTOM,
            "railways:phantom",
            "Phantom Train Track",
            "railways:block/track/phantom/",
            "railways:item/track_phantom",
            "railways:track_incomplete_phantom",
            "Incomplete Phantom Track",
            "railways:item/track_incomplete_phantom",
        ),
    ] {
        items.add_item(
            registry,
            &Item {
                id: intermediate,
                display_name: intermediate_name,
                carrier: "minecraft:paper",
                model: intermediate_model,
            },
        )?;
        let track = StandardTrack {
            id,
            name,
            material,
            model_prefix,
            item_model,
        };
        if id == MONORAIL {
            tracks.register_gauged(registry, &track, Gauge::Monorail, true)?;
            register_monorail_shapes(content, registry)?;
        } else {
            tracks.register_without_collision(registry, &track)?;
            if tracks.declare_universal_material(material) == Some(false) {
                return Err(RegistrationError::InvalidDefinition);
            }
            if tracks.declare_curve_parts(
                material,
                "railways:moddedmc/parts/phantom_curve/tie",
                "railways:moddedmc/parts/phantom_curve/left",
                "railways:moddedmc/parts/phantom_curve/right",
            ) != Some(true)
            {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        super::set_track_properties(content, physics, registry, id)?;
    }
    Ok(())
}

fn register_monorail_shapes(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for shape in [
        "none", "xo", "zo", "pd", "nd", "an", "as", "ae", "aw", "tn", "ts", "te", "tw", "cr_o",
        "cr_d", "cr_pdx", "cr_pdz", "cr_ndx", "cr_ndz",
    ] {
        let outline = monorail_outline(shape);
        let collision: &[CollisionBox] = if matches!(shape, "an" | "as" | "ae" | "aw") {
            &[]
        } else {
            &MONORAIL_COLLISION
        };
        for turn in [false, true] {
            for wet in [false, true] {
                content.set_state_shapes(
                    registry,
                    &format!("{MONORAIL}[shape={shape},turn={turn},waterlogged={wet}]"),
                    collision,
                    &outline,
                    None,
                )?;
            }
        }
    }
    Ok(())
}

const ORTHOGONAL: [f64; 6] = [0.0, 0.0, 0.0, 16.0, 16.0, 16.0];

fn rotate([x, y, z, x2, y2, z2]: [f64; 6], turns: u8) -> [f64; 6] {
    match turns {
        1 => [z, y, 16.0 - x2, z2, y2, 16.0 - x],
        2 => [16.0 - x2, y, 16.0 - z2, 16.0 - x, y2, 16.0 - z],
        3 => [16.0 - z2, y, x, 16.0 - z, y2, x2],
        _ => [x, y, z, x2, y2, z2],
    }
}

fn diagonal(turns: u8) -> impl Iterator<Item = [f64; 6]> {
    // Horizontal strips of the offset cubes and trimmed corners in MonorailTrackVoxelShapes.
    [
        [6, -4, 12, -2],
        [6, -2, 14, 0],
        [0, 0, 16, 2],
        [0, 2, 18, 4],
        [0, 4, 20, 6],
        [-4, 6, 20, 10],
        [-4, 10, 16, 12],
        [-2, 12, 16, 14],
        [0, 14, 16, 16],
        [2, 16, 10, 18],
        [4, 18, 10, 20],
    ]
    .into_iter()
    .map(move |strip| {
        let [x, z, x2, z2] = strip.map(f64::from);
        rotate([x, 0.0, z, x2, 16.0, z2], turns)
    })
}

fn monorail_outline(shape: &str) -> Vec<CollisionBox> {
    let turns = match shape {
        "ae" | "te" => 1,
        "an" | "tn" => 2,
        "aw" | "tw" => 3,
        _ => 0,
    };
    let pixels = match shape {
        "an" | "as" | "ae" | "aw" => (0..=12)
            .step_by(2)
            .map(|step| {
                let step = f64::from(step);
                rotate(
                    [0.0, 1.0 + step, -9.0 + step, 16.0, 17.0 + step, 7.0 + step],
                    turns,
                )
            })
            .collect(),
        "tn" | "ts" | "te" | "tw" => {
            vec![rotate([0.0, 0.0, 0.0, 16.0, 16.0, 24.0], turns)]
        }
        "nd" | "pd" => diagonal(u8::from(shape == "pd")).collect(),
        "cr_d" => diagonal(0).chain(diagonal(1)).collect(),
        "cr_ndx" | "cr_ndz" | "cr_pdx" | "cr_pdz" => diagonal(u8::from(shape.starts_with("cr_pd")))
            .chain([ORTHOGONAL])
            .collect(),
        _ => vec![ORTHOGONAL],
    };
    pixels
        .into_iter()
        .map(|[x, y, z, x2, y2, z2]| CollisionBox {
            min: [x, y, z].map(|pixel| pixel / 16.0),
            max: [x2, y2, z2].map(|pixel| pixel / 16.0),
        })
        .collect()
}
