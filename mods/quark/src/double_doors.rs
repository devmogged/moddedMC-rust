use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{BlockUpdate, UNLOADED_STATE, UPDATE_CLIENTS},
    content::{Content, World, WorldExtension},
    effects::{self, Effects, SOUND_BLOCKS},
    entities::{self, Entity},
    interaction::PreUseRay,
    resources,
    tags::{self, Tags},
};

use rand::Rng;

use crate::CONTENT;

// Clockwise order matches vanilla yaw, starting at south.
const FACINGS: [(&str, [i32; 2]); 4] = [
    ("south", [0, 1]),
    ("west", [-1, 0]),
    ("north", [0, -1]),
    ("east", [1, 0]),
];

static TAGS: OnceLock<Tags> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static CONFIG: OnceLock<Config> = OnceLock::new();

struct Config {
    doors: bool,
    gates: bool,
    ignore_overlap: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            doors: true,
            gates: true,
            ignore_overlap: false,
        }
    }
}

impl Config {
    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut enabled = true;
        let mut config = Self::default();
        for (key, value) in value.as_object()? {
            match key.as_str() {
                "enabled" => enabled = value.as_bool()?,
                "ignoreAntiOverlap" => config.ignore_overlap = value.as_bool()?,
                "enableDoors" => config.doors = value.as_bool()?,
                "enableFenceGates" => config.gates = value.as_bool()?,
                _ => return None,
            }
        }
        config.doors &= enabled;
        config.gates &= enabled;
        Some(config)
    }

    fn apply_overlap(
        &mut self,
        present: impl FnOnce() -> Result<bool, InterfaceUnavailable>,
    ) -> Result<(), InterfaceUnavailable> {
        if (self.doors || self.gates) && !self.ignore_overlap && present()? {
            self.doors = false;
            self.gates = false;
        }
        Ok(())
    }

    fn load() -> Self {
        let path = moddedmc_api::data_dir().join("double-door-opening.json");
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error(
                    "quark: invalid double-door-opening.json; using release defaults",
                );
                Self::default()
            }),
            Err(err) if err.kind() == ErrorKind::NotFound => Self::default(),
            Err(err) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read double-door-opening.json: {err}"
                ));
                Self::default()
            }
        }
    }
}

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let mut config = Config::load();
    // Match the native packaged-mod discovery policy used by Map Washing.
    // This is a startup manifest check, not an assertion that the mod loaded.
    config.apply_overlap(|| {
        let resources = resources::require()?;
        resources.require_packaged_mod_presence()?;
        resources
            .packaged_mod_present("utilitix")
            .ok_or(InterfaceUnavailable {
                name: moddedmc_api::abi::RESOURCES,
                version: 1,
            })
    })?;
    if config.doors || config.gates {
        content.require_extension(WorldExtension::DescribeState)?;
        entities::require()?;
        let _ = TAGS.set(tags::require()?);
    }
    if config.doors {
        content.require_extension(WorldExtension::DoorOpen)?;
    }
    if config.gates {
        content.require_extension(WorldExtension::CompareTransition)?;
        let effects = effects::require()?;
        effects.require_game_events()?;
        let _ = EFFECTS.set(effects);
    }
    let _ = CONFIG.set(config);
    Ok(())
}

enum Kind {
    Door { right_hinge: bool, upper: bool },
    Gate { in_wall: bool, powered: bool },
}

struct Openable<'a> {
    block: &'a str,
    facing: usize,
    open: bool,
    kind: Kind,
}

impl<'a> Openable<'a> {
    fn parse(state: &'a str) -> Option<Self> {
        let (block, properties) = state.strip_suffix(']')?.split_once('[')?;
        let property = |key| {
            properties
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .find_map(|(name, value)| (name == key).then_some(value))
        };
        let facing = FACINGS
            .iter()
            .position(|(name, _)| Some(*name) == property("facing"))?;
        let open = property("open")? == "true";
        let kind = if let Some(hinge) = property("hinge") {
            Kind::Door {
                right_hinge: hinge == "right",
                upper: property("half")? == "upper",
            }
        } else {
            Kind::Gate {
                in_wall: property("in_wall")? == "true",
                powered: property("powered")? == "true",
            }
        };
        Some(Self {
            block,
            facing,
            open,
            kind,
        })
    }

    fn matches(&self, other: &Self) -> bool {
        if self.block != other.block || self.facing != other.facing || self.open != other.open {
            return false;
        }
        match (&self.kind, &other.kind) {
            (
                Kind::Door { right_hinge, .. },
                Kind::Door {
                    right_hinge: other_hinge,
                    upper: false,
                },
            ) => right_hinge != other_hinge,
            (Kind::Gate { .. }, Kind::Gate { .. }) => true,
            _ => false,
        }
    }
}

fn block_at(world: World<'_>, pos: Pos) -> Option<(u32, String)> {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state).then_some(())?;
    Some((state[0], CONTENT.get()?.describe_state(state[0])?))
}

fn open_gate(
    world: World<'_>,
    pos: Pos,
    state: u32,
    gate: &Openable<'_>,
    player: Entity<'_>,
) -> bool {
    let Kind::Gate { in_wall, powered } = gate.kind else {
        return false;
    };
    let Some(view) = player.view() else {
        return false;
    };
    let yaw = (view.yaw + 45.0).rem_euclid(360.0);
    let facing = if yaw < 90.0 {
        0
    } else if yaw < 180.0 {
        1
    } else if yaw < 270.0 {
        2
    } else {
        3
    };
    let open = !gate.open;
    let facing = if open && (gate.facing + 2) % 4 == facing {
        facing
    } else {
        gate.facing
    };
    let (Some(content), Some(effects)) = (CONTENT.get(), EFFECTS.get()) else {
        return false;
    };
    let Some(next) = content.state(&format!(
        "{}[facing={},in_wall={in_wall},open={open},powered={powered}]",
        gate.block, FACINGS[facing].0,
    )) else {
        return false;
    };
    let point = [pos.x, pos.y, pos.z].map(|p| f64::from(p) + 0.5);
    let (state_name, event) = if open {
        ("open", "minecraft:block_open")
    } else {
        ("close", "minecraft:block_close")
    };
    if !world.compare_transition(
        BlockUpdate {
            position: pos,
            state: next,
            flags: UPDATE_CLIENTS,
        },
        state,
        None,
    ) {
        return false;
    }
    let sound = match gate.block {
        "minecraft:bamboo_fence_gate" => "bamboo_wood_fence_gate",
        "minecraft:cherry_fence_gate" => "cherry_wood_fence_gate",
        "minecraft:crimson_fence_gate"
        | "minecraft:warped_fence_gate"
        | "quark:nether_brick_fence_gate" => "nether_wood_fence_gate",
        _ => "fence_gate",
    };
    effects.play_sound(
        world,
        point,
        &format!("minecraft:block.{sound}.{state_name}"),
        SOUND_BLOCKS,
        1.0,
        rand::rng().random::<f32>() * 0.1 + 0.9,
    );
    effects.emit_game_event(world, event, point, Some(player.id()));
    true
}

fn try_open(world: World<'_>, source: &Openable<'_>, other_pos: Pos, player: Entity<'_>) -> bool {
    let Some((state, selector)) = block_at(world, other_pos) else {
        return false;
    };
    let Some(other) = Openable::parse(&selector).filter(|other| source.matches(other)) else {
        return false;
    };
    match other.kind {
        Kind::Door { .. } => world.set_door_open(other_pos, !other.open),
        Kind::Gate { .. } => open_gate(world, other_pos, state, &other, player),
    }
}

fn open_adjacent(args: &PreUseRay<'_>, pos: Pos) -> Option<()> {
    let (_, selector) = block_at(args.world, pos)?;
    let (config, tags) = (CONFIG.get()?, TAGS.get()?);
    let source = Openable::parse(&selector)?;
    if tags.contains("block", "quark:non_double_door", source.block) {
        return None;
    }
    match source.kind {
        Kind::Door { right_hinge, upper }
            if config.doors
                && source.block != "minecraft:iron_door"
                && tags.contains("block", "minecraft:doors", source.block) =>
        {
            let [dx, dz] = FACINGS[(source.facing + if right_hinge { 3 } else { 1 }) % 4].1;
            let other_pos = Pos {
                x: pos.x + dx,
                y: pos.y - i32::from(upper),
                z: pos.z + dz,
            };
            try_open(args.world, &source, other_pos, args.player);
        }
        Kind::Gate { .. }
            if config.gates && tags.contains("block", "minecraft:fence_gates", source.block) =>
        {
            let _ = [-1, 1].into_iter().any(|dy| {
                try_open(
                    args.world,
                    &source,
                    Pos {
                        y: pos.y + dy,
                        ..pos
                    },
                    args.player,
                )
            });
        }
        _ => {}
    }
    Some(())
}

pub fn click(args: &PreUseRay<'_>) -> bool {
    if !args.sneaking
        && args.main_hand
        && let Some((pos, _)) = args.block
    {
        let _ = open_adjacent(args, pos);
    }
    // Vanilla still handles the player's actual target and any hand effects.
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_opt_out_disables_both_individual_options() {
        for text in [
            r#"{"enabled":false}"#,
            r#"{"enabled":false,"enableDoors":true,"enableFenceGates":true}"#,
            r#"{"enableDoors":true,"enableFenceGates":true,"enabled":false}"#,
        ] {
            let config = Config::parse(text).unwrap();
            assert!(!config.doors);
            assert!(!config.gates);
        }
    }

    #[test]
    fn enabled_or_absent_preserves_independent_options_and_defaults() {
        for (text, doors, gates) in [
            (r#"{}"#, true, true),
            (r#"{"enableDoors":false}"#, false, true),
            (r#"{"enabled":true,"enableFenceGates":false}"#, true, false),
            (
                r#"{"enableDoors":false,"enableFenceGates":false}"#,
                false,
                false,
            ),
        ] {
            let config = Config::parse(text).unwrap();
            assert_eq!((config.doors, config.gates), (doors, gates));
        }
    }

    #[test]
    fn invalid_or_unrelated_options_remain_rejected() {
        for text in [
            r#"{"enabled":"false"}"#,
            r#"{"enabled":null}"#,
            r#"{"enabled":false,"unknown":true}"#,
            r#"{"enabled":false,"enableDoors":1}"#,
        ] {
            assert!(Config::parse(text).is_none());
        }
    }

    #[test]
    fn discovered_utilitix_suppresses_only_enabled_nonoverridden_flags() {
        let mut absent = Config::parse(r#"{"enableFenceGates":false}"#).unwrap();
        absent.apply_overlap(|| Ok(false)).unwrap();
        assert!(absent.doors);
        assert!(!absent.gates);

        for raw in [r#"{}"#, r#"{"ignoreAntiOverlap":false}"#] {
            let mut present = Config::parse(raw).unwrap();
            present.apply_overlap(|| Ok(true)).unwrap();
            assert!(!present.doors);
            assert!(!present.gates);
        }

        let raw = r#"{"ignoreAntiOverlap":true,"enableDoors":false}"#;
        let mut overridden = Config::parse(raw).unwrap();
        overridden
            .apply_overlap(|| panic!("override skips discovery"))
            .unwrap();
        assert!(!overridden.doors);
        assert!(overridden.gates);
    }

    #[test]
    fn disabled_double_doors_and_overlap_override_never_reenable_flags() {
        let raw = r#"{"enabled":false,"ignoreAntiOverlap":true}"#;
        let mut disabled = Config::parse(raw).unwrap();
        disabled
            .apply_overlap(|| panic!("explicit opt-out skips discovery"))
            .unwrap();
        assert!(!disabled.doors);
        assert!(!disabled.gates);
        assert!(Config::parse(r#"{"ignoreAntiOverlap":"true"}"#).is_none());
        assert!(Config::parse(r#"{"ignoreAntiOverlap":true,"unknown":false}"#).is_none());
    }
}
