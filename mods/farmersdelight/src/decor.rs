use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_fire, block_physics,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, State, World},
};

pub(super) const RICE: &str = "farmersdelight:rice_bale";
pub(super) const STRAW: &str = "farmersdelight:straw_bale";
const RUG: &str = "farmersdelight:canvas_rug";

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    block_fire::require()?;
    block_physics::require()?.require_landing_damage_multiplier()
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let straw = [
        ("axis=y", "farmersdelight:block/straw_bale", 0, 0),
        (
            "axis=x",
            "farmersdelight:block/straw_bale_horizontal",
            90,
            90,
        ),
        (
            "axis=z",
            "farmersdelight:block/straw_bale_horizontal",
            90,
            0,
        ),
    ];
    let rice = [
        ("facing=up", 0, 0),
        ("facing=down", 180, 0),
        ("facing=north", 90, 0),
        ("facing=south", 90, 180),
        ("facing=west", 90, 270),
        ("facing=east", 90, 90),
    ]
    .map(|(properties, x, y)| (properties, "farmersdelight:block/rice_bale", x, y));
    let fire = block_fire::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, name, variants) in [
        (STRAW, "Straw Bale", straw.as_slice()),
        (RICE, "Rice Bale", rice.as_slice()),
    ] {
        let states: Vec<_> = variants
            .iter()
            .map(|&(properties, model, x, y)| State {
                properties,
                model,
                physical: "minecraft:hay_block",
                rotating_model: "",
                x,
                y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &format!(
                    "farmersdelight:item/{}",
                    id.trim_start_matches("farmersdelight:")
                ),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        fire.set(registry, id, 60, 20, true, false)?;
        physics.set_landing_damage_multiplier(registry, id, 0.2)?;
    }

    content.add_block(
        registry,
        &Block {
            id: RUG,
            display_name: "Canvas Rug",
            entity: "",
            item_model: "farmersdelight:item/canvas_rug",
            states: &[State {
                properties: "",
                model: "farmersdelight:block/canvas_rug",
                physical: "minecraft:white_carpet",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }],
        },
        None,
    )?;
    physics.set(registry, RUG, 0.2, 0.2, false, "minecraft:grass_block")
}

fn bale_states(content: Content) -> &'static [u32] {
    static STATES: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    STATES.get_or_init(|| {
        const SELECTORS: [&str; 9] = [
            "farmersdelight:straw_bale[axis=y]",
            "farmersdelight:straw_bale[axis=x]",
            "farmersdelight:straw_bale[axis=z]",
            "farmersdelight:rice_bale[facing=up]",
            "farmersdelight:rice_bale[facing=down]",
            "farmersdelight:rice_bale[facing=north]",
            "farmersdelight:rice_bale[facing=south]",
            "farmersdelight:rice_bale[facing=west]",
            "farmersdelight:rice_bale[facing=east]",
        ];
        SELECTORS.iter().filter_map(|s| content.state(s)).collect()
    })
}

fn signal_smoke_plan(
    read: bool,
    states: [u32; 2],
    bale: u32,
    describe: impl FnOnce(u32) -> Option<String>,
    resolve: impl FnOnce(&str) -> Option<u32>,
) -> Option<(u32, u32)> {
    let [observed_bale, expected] = states;
    if !read
        || observed_bale != bale
        || bale == content::UNLOADED_STATE
        || expected == content::UNLOADED_STATE
    {
        return None;
    }
    let campfire = describe(expected)?;
    let (kind, _) = campfire.split_once('[')?;
    if !matches!(kind, "minecraft:campfire" | "minecraft:soul_campfire")
        || !campfire.contains("signal_fire=false")
    {
        return None;
    }
    let selector = campfire.replace("signal_fire=false", "signal_fire=true");
    let next = resolve(&selector)?;
    (next != content::UNLOADED_STATE).then_some((expected, next))
}

pub(super) fn update_signal_smoke(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let bales = bale_states(*content);
    for event in events {
        if event.reason == content::UNLOADED || !bales.contains(&event.state) {
            continue;
        }
        let above = Pos {
            y: event.position.y + 1,
            ..event.position
        };
        let mut states = [content::UNLOADED_STATE; 2];
        let read = world.read(&[event.position, above], &mut states);
        if let Some((expected, state)) = signal_smoke_plan(
            read,
            states,
            event.state,
            |id| content.describe_state(id),
            |selector| content.state(selector),
        ) {
            // The target can change after the read. Do not replace a different
            // block or overwrite newer campfire properties.
            world.compare_transition(
                BlockUpdate {
                    position: above,
                    state,
                    flags: content::UPDATE_CLIENTS,
                },
                expected,
                None,
            );
        }
    }
}

pub(super) fn place_straw(context: Placement<'_>) -> Option<u32> {
    let axis = ["y", "y", "z", "z", "x", "x"].get(usize::from(context.face))?;
    crate::CONTENT
        .get()?
        .state(&format!("{STRAW}[axis={axis}]"))
}

pub(super) fn place_rice(context: Placement<'_>) -> Option<u32> {
    // The content callback gives the face of the placed cell, opposite the clicked face.
    let facing = ["up", "down", "south", "north", "east", "west"].get(usize::from(context.face))?;
    crate::CONTENT
        .get()?
        .state(&format!("{RICE}[facing={facing}]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_smoke_requires_a_loaded_matching_read() {
        let unloaded = content::UNLOADED_STATE;
        for (read, states, bale) in [
            (false, [1, 2], 1),
            (true, [3, 2], 1),
            (true, [unloaded, 2], unloaded),
            (true, [1, unloaded], 1),
        ] {
            assert_eq!(
                signal_smoke_plan(
                    read,
                    states,
                    bale,
                    |_| panic!("invalid read must not describe a target"),
                    |_| panic!("invalid read must not resolve a target"),
                ),
                None
            );
        }
    }

    #[test]
    fn signal_smoke_carries_exact_target_and_preserves_other_properties() {
        for kind in ["minecraft:campfire", "minecraft:soul_campfire"] {
            let before = format!(
                "{kind}[facing=west,lit=false,signal_fire=false,waterlogged=true]"
            );
            let after = format!("{kind}[facing=west,lit=false,signal_fire=true,waterlogged=true]");
            assert_eq!(
                signal_smoke_plan(
                    true,
                    [1, 27],
                    1,
                    |id| {
                        assert_eq!(id, 27);
                        Some(before)
                    },
                    |selector| {
                        assert_eq!(selector, after);
                        Some(39)
                    },
                ),
                Some((27, 39))
            );
        }
    }

    #[test]
    fn signal_smoke_rejects_unknown_or_ineligible_target() {
        for selector in [
            None,
            Some("minecraft:stone"),
            Some("minecraft:hay_block[axis=y]"),
            Some("minecraft:campfire[signal_fire=true]"),
        ] {
            assert_eq!(
                signal_smoke_plan(
                    true,
                    [1, 2],
                    1,
                    |_| selector.map(str::to_owned),
                    |_| panic!("ineligible target must not be resolved"),
                ),
                None
            );
        }
        for unresolved in [None, Some(content::UNLOADED_STATE)] {
            assert_eq!(
                signal_smoke_plan(
                    true,
                    [1, 2],
                    1,
                    |_| Some("minecraft:campfire[signal_fire=false]".into()),
                    |_| unresolved,
                ),
                None
            );
        }
    }
}
