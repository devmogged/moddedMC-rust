//! Quark 4.1-489 ReplaceScaffoldingModule: route, select, then one paid exchange.

use std::{collections::HashMap, fs, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::state_properties,
    effects::{self, SOUND_BLOCKS},
    hotbar_placement,
    interaction::{self, PreUseRay},
    mobs, tags,
};

use crate::{CONTENT, exchange, item_id, release_scaffold_settings::MAX_BOUNCES};

const SCAFFOLDING: &str = "minecraft:scaffolding";
const EXCLUDED: &str = "quark:cannot_replace_scaffolding";
const MAX_SEARCH: usize = 8192;

struct Settings {
    enabled: bool,
    bounces: u8,
}

fn config_bounces(value: Option<&serde_json::Value>) -> u8 {
    value
        .and_then(serde_json::Value::as_i64)
        .and_then(|number| i32::try_from(number).ok())
        .and_then(|number| u8::try_from(number.max(0)).ok())
        .unwrap_or(MAX_BOUNCES)
}

fn settings() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("replace-scaffolding.json");
        let data = match fs::read_to_string(path) {
            Ok(data) => serde_json::from_str(&data).unwrap_or_else(|_| {
                moddedmc_api::error(
                    "quark: invalid replace-scaffolding.json; using release defaults",
                );
                serde_json::Value::Null
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::Value::Null,
            Err(err) => {
                moddedmc_api::error(&format!("quark: replace-scaffolding configuration: {err}"));
                serde_json::Value::Null
            }
        };
        Settings {
            enabled: data
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            bounces: config_bounces(data.get("maxBounces")),
        }
    })
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    if settings().enabled {
        interaction::require_block_replacement_destination()?;
        state_properties::require()?;
        tags::require()?;
        hotbar_placement::require()?;
        effects::require()?;
        exchange::require_placement()?;
    }
    Ok(())
}

// Released Minecraft Direction.values order. Zeta HORIZONTALS is the last
// four in this order (north, south, west, east).
const STEPS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

fn step(at: Pos, direction: u8) -> Option<Pos> {
    let [x, y, z] = STEPS[usize::from(direction)];
    Some(Pos {
        x: at.x.checked_add(x)?,
        y: at.y.checked_add(y)?,
        z: at.z.checked_add(z)?,
    })
}

fn distance(a: Pos, b: Pos) -> u64 {
    u64::from(a.x.abs_diff(b.x)) + u64::from(a.y.abs_diff(b.y)) + u64::from(a.z.abs_diff(b.z))
}

struct Routes<F> {
    contains: F,
    budget: usize,
    known: HashMap<(Pos, u8, u8), Pos>,
}

impl<F: FnMut(Pos) -> bool> Routes<F> {
    fn matches(&mut self, pos: Pos) -> Option<bool> {
        self.budget = self.budget.checked_sub(1)?;
        Some((self.contains)(pos))
    }

    fn line(&mut self, origin: Pos, face: u8, bounces: u8) -> Option<Pos> {
        if let Some(&end) = self.known.get(&(origin, face, bounces)) {
            return Some(end);
        }
        let mut end = origin;
        while let Some(candidate) = step(end, face) {
            if !self.matches(candidate)? {
                break;
            }
            end = candidate;
        }
        let mut result = end;
        if end != origin && bounces != 0 {
            let mut furthest = None;
            for next_face in (0..6).filter(|next| next / 2 != face / 2) {
                let Some(turn) = step(end, next_face) else {
                    continue;
                };
                if !self.matches(turn)? {
                    continue;
                }
                let tail = self.line(turn, next_face, bounces - 1)?;
                let length = distance(end, tail);
                if furthest.is_none_or(|current| length > current) {
                    furthest = Some(length);
                    result = tail;
                }
            }
        }
        self.known.insert((origin, face, bounces), result);
        Some(result)
    }
}

fn endpoint(origin: Pos, face: u8, bounces: u8, contains: impl FnMut(Pos) -> bool) -> Option<Pos> {
    if face >= 6 {
        return None;
    }
    let mut route = Routes {
        contains,
        budget: MAX_SEARCH,
        known: HashMap::new(),
    };
    for direction in [face, 1, 2, 3, 4, 5, 0]
        .into_iter()
        .enumerate()
        .filter_map(|(i, dir)| (i == 0 || dir != face).then_some(dir))
    {
        let target = route.line(origin, direction, bounces)?;
        if target != origin {
            return Some(target);
        }
    }
    Some(origin)
}

fn id(state: u32) -> Option<String> {
    let state = CONTENT.get()?.describe_state(state)?;
    Some(state.split('[').next()?.to_owned())
}

fn replacement(ray: &PreUseRay<'_>) -> Option<bool> {
    let (origin, face) = ray.block?;
    if !settings().enabled || ray.sneaking || !ray.may_build || ray.stack_nbt.is_empty() {
        return None;
    }
    let clicked = ray.world.block_state(origin)?;
    if !is_scaffold(clicked) {
        return None;
    }
    let input = item_id(ray.stack_nbt)?;
    if input == SCAFFOLDING || !hotbar_placement::require().ok()?.is_block_item(&input) {
        return None;
    }
    let dest = endpoint(origin, face, settings().bounces, |pos| {
        ray.world.block_state(pos).is_some_and(is_scaffold)
    })?;
    let before = ray.world.block_state(dest)?;
    if !is_scaffold(before) {
        return None;
    }
    // Released UseOnContext uses this fixed synthetic absolute hit while
    // preserving the originally clicked face and hand.
    let selected = interaction::require_block_replacement_destination()
        .ok()?
        .select_plain_at(ray, clicked, dest, before, [0.5, 1., 0.5])?;
    let block = id(selected.state)?;
    if tags::require().ok()?.contains("block", EXCLUDED, &block) {
        return None;
    }
    if let Some(above) = step(dest, 1)
        && ray.world.block_state(above).is_some_and(is_scaffold)
        && !state_properties::require()
            .ok()?
            .get(selected.state)?
            .face_sturdy(1)
    {
        return None;
    }
    let survival = mobs::require().ok()?.game_mode(ray.player)? != 1;
    let committed = exchange::settle_ray(
        ray,
        &[exchange::cell(dest, before, selected.state)],
        survival,
        survival.then_some(SCAFFOLDING),
    )?;
    if committed && let Ok(effects) = effects::require() {
        effects.play_sound(
            ray.world,
            dest.center(),
            &format!("minecraft:{}", selected.place_sound),
            SOUND_BLOCKS,
            1.,
            1.,
        );
    }
    Some(committed)
}

fn is_scaffold(state: u32) -> bool {
    static STATES: OnceLock<Vec<u32>> = OnceLock::new();
    let Some(content) = CONTENT.get() else {
        return false;
    };
    STATES
        .get_or_init(|| {
            // Resolve once, so an ordinary right-click doesn't allocate a
            // block description just to discard the scaffold handler.
            let mut states: Vec<_> = (0..=7)
                .flat_map(|distance| {
                    [false, true].into_iter().flat_map(move |bottom| {
                        [false, true].into_iter().filter_map(move |waterlogged| {
                            content.state(&format!(
                                "{SCAFFOLDING}[bottom={bottom},distance={distance},waterlogged={waterlogged}]"
                            ))
                        })
                    })
                })
                .collect();
            states.sort_unstable();
            states
        })
        .binary_search(&state)
        .is_ok()
}

pub(crate) fn click(ray: &PreUseRay<'_>) -> bool {
    replacement(ray) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i32, y: i32, z: i32) -> Pos {
        Pos { x, y, z }
    }

    #[test]
    fn falls_back_to_released_directions_in_order_and_only_turns_at_the_end() {
        let origin = p(0, 0, 0);
        let scaffold = |at| [origin, p(0, 0, 1), p(0, 0, 2), p(1, 0, 2), p(2, 0, 2)].contains(&at);
        assert_eq!(endpoint(origin, 2, 0, scaffold), Some(p(0, 0, 2)));
        assert_eq!(endpoint(origin, 2, 1, scaffold), Some(p(2, 0, 2)));
        assert_eq!(endpoint(origin, 8, 1, scaffold), None);
    }

    #[test]
    fn signed_nonpositive_config_keeps_the_existing_straight_only_route() {
        let origin = p(0, 0, 0);
        let scaffold = |at| [origin, p(0, 0, 1), p(0, 0, 2), p(1, 0, 2), p(2, 0, 2)].contains(&at);
        for value in [i32::MIN, -7, -1, 0] {
            let bounces = config_bounces(Some(&serde_json::json!(value)));
            assert_eq!(bounces, 0);
            assert_eq!(endpoint(origin, 2, bounces, scaffold), Some(p(0, 0, 2)));
        }
        let bounces = config_bounces(Some(&serde_json::json!(1)));
        assert_eq!(endpoint(origin, 2, bounces, scaffold), Some(p(2, 0, 2)));
    }

    #[test]
    fn supported_positive_and_invalid_bounce_settings_keep_their_policy() {
        assert_eq!(config_bounces(None), MAX_BOUNCES);
        for value in [1_u8, 3, u8::MAX] {
            assert_eq!(config_bounces(Some(&serde_json::json!(value))), value);
        }
        for value in [
            serde_json::json!(256),
            serde_json::json!(-2147483649_i64),
            serde_json::json!(1.5),
            serde_json::json!("0"),
            serde_json::json!(null),
        ] {
            assert_eq!(config_bounces(Some(&value)), MAX_BOUNCES);
        }
    }

    #[test]
    fn equally_distant_turns_keep_the_first_original_direction() {
        let origin = p(0, 0, 0);
        let scaffold = |at| [origin, p(0, 0, 1), p(1, 0, 1), p(-1, 0, 1), p(0, 1, 1)].contains(&at);
        assert_eq!(endpoint(origin, 3, 1, scaffold), Some(p(0, 1, 1)));
    }

    #[test]
    fn enormous_connectivity_fails_closed_without_probative_mutation() {
        let origin = p(0, 0, 0);
        assert_eq!(endpoint(origin, 3, 1, |_| true), None);
    }
}
