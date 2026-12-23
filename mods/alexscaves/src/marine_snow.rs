//! Exact loaded Marine Snow growth actions with journaled physical-hand debit.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::{Content, WorldExtension},
    interaction::{PreUseRay, require_use_ray_growth},
    mobs, tags,
};

use crate::{CONTENT, neodymium::relative};

const CORALS: [&str; 5] = ["tube", "brain", "bubble", "fire", "horn"];
const FORMS: [&str; 4] = ["_coral_block", "_coral", "_coral_fan", "_coral_wall_fan"];

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    tags::require()?;
    content.require_random_tick()?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::FluidId)?;
    content.require_extension(WorldExtension::CompareState)?;
    require_use_ray_growth()
}

fn dead_coral_successor(id: &str) -> Option<String> {
    let name = id.strip_prefix("minecraft:dead_")?;
    let (family, suffix) = name.split_once('_')?;
    (CORALS.contains(&family)
        && FORMS
            .iter()
            .any(|form| form.strip_prefix('_') == Some(suffix)))
    .then(|| format!("minecraft:{name}"))
}

fn split_state(selector: &str) -> Option<(&str, Option<&str>)> {
    if let Some((id, rest)) = selector.split_once('[') {
        Some((id, Some(rest.strip_suffix(']')?)))
    } else {
        Some((selector, None))
    }
}

fn growth_target(selector: &str) -> Option<String> {
    let (id, props) = split_state(selector)?;
    if let Some(target) = dead_coral_successor(id) {
        // Forge carries over common properties. The corresponding stock coral
        // pair has the same selectors where shared (waterlogged, wall facing).
        return Some(match props {
            Some(props) => format!("{target}[{props}]"),
            None => target,
        });
    }
    None
}

fn duplicate_item(id: &str) -> Option<String> {
    match id {
        "minecraft:wet_sponge"
        | "alexscaves:dusk_anemone"
        | "alexscaves:twilight_anemone"
        | "alexscaves:midnight_anemone" => return Some(id.into()),
        _ => {}
    }
    let (family, suffix) = id.strip_prefix("minecraft:")?.split_once('_')?;
    if !CORALS.contains(&family) || !FORMS.iter().any(|form| &form[1..] == suffix) {
        return None;
    }
    // The wall variant has no held form; the released stack is the floor fan.
    Some(if suffix == "coral_wall_fan" {
        format!("minecraft:{family}_coral_fan")
    } else {
        id.into()
    })
}

fn wet(ray: &PreUseRay<'_>, pos: Pos) -> Option<bool> {
    let tags = tags::require().ok()?;
    Some(
        std::iter::once(pos)
            .chain((0..6).map(|face| relative(pos, face)))
            .any(|cell| {
                ray.world
                    .fluid_id(cell)
                    .is_some_and(|fluid| tags.contains("fluid", "minecraft:water", &fluid))
            }),
    )
}

fn apply(ray: &PreUseRay<'_>) -> Option<bool> {
    if !ray.may_build || !matches!(mobs::require().ok()?.game_mode(ray.player)?, 0 | 1) {
        return None;
    }
    let (pos, _) = ray.block?;
    let before = ray.world.block_state(pos)?;
    let content = *CONTENT.get()?;
    let selected = content.describe_state(before)?;
    let id = split_state(&selected)?.0;
    let next = if let Some(selector) = growth_target(&selected) {
        Some(content.state(&selector)?)
    } else {
        crate::cave_clusters::mussel_growth(before)
    };
    let duplicate = duplicate_item(id);
    if (next.is_none() && duplicate.is_none()) || !wet(ray, pos)? {
        return None;
    }
    let drop = match duplicate {
        Some(id) if ray.world.random_int(2)? == 0 => {
            Some(fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1_i32})).ok()?)
        }
        _ => None,
    };
    Some(ray.settle_growth(before, next.unwrap_or(before), drop.as_deref()))
}

pub(crate) fn pre_use(ray: &PreUseRay<'_>) -> bool {
    apply(ray).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{CORALS, FORMS, duplicate_item, growth_target};

    #[test]
    fn released_duplicate_shapes_choose_the_held_item_without_replacing_the_cell() {
        for family in CORALS {
            for form in FORMS {
                let live = format!("minecraft:{family}{form}");
                let held = live.replace("_wall_fan", "_fan");
                assert_eq!(duplicate_item(&live), Some(held));
                assert!(duplicate_item(&format!("minecraft:dead_{family}{form}")).is_none());
            }
        }
        for block in [
            "minecraft:wet_sponge",
            "alexscaves:dusk_anemone",
            "alexscaves:twilight_anemone",
            "alexscaves:midnight_anemone",
        ] {
            assert_eq!(duplicate_item(block).as_deref(), Some(block));
        }
        assert_eq!(duplicate_item("minecraft:sponge"), None);
        assert_eq!(duplicate_item("minecraft:sea_pickle"), None);
    }

    #[test]
    fn dead_stock_forms_keep_target_properties_and_live_forms_are_not_edited() {
        for family in CORALS {
            for form in FORMS {
                let dead = format!("minecraft:dead_{family}{form}");
                let live = format!("minecraft:{family}{form}");
                assert_eq!(growth_target(&dead), Some(live.clone()));
                assert_eq!(growth_target(&live), None);
            }
        }
        assert_eq!(
            growth_target("minecraft:dead_tube_coral_wall_fan[facing=east,waterlogged=false]")
                .as_deref(),
            Some("minecraft:tube_coral_wall_fan[facing=east,waterlogged=false]")
        );
    }
}
