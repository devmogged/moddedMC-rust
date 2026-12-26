use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::CellEdit,
    block_physics::BlockPhysics,
    content::{Content, Placement, UNLOADED_STATE},
    entities::Entity,
    interaction::{self, BlockUseResult, UseBlock},
    items, mobs, multi_entity_cas,
    player_transactions::SlotEdit,
    tags,
};

use crate::{
    abyssal_altar::Nbt,
    galena::{Material, facing_away_from_view, register_block, whole_block},
    release_triggers::{CAVE_PAINTING, MYSTERY_CAVE_PAINTING},
};
use fastnbt::Value;

const STONE: &str = "minecraft:stone";
const MATERIAL: Material = Material {
    template: "minecraft:cake",
    hardness: crate::release_block_strengths::PAINTING_HARDNESS,
    blast_resistance: crate::release_block_strengths::PAINTING_RESISTANCE,
    map_color: Some("terracotta_yellow"),
    sound_from: "minecraft:dripstone_block",
    tool_required: true,
};

const PAINTINGS: &[(&str, &str)] = &[
    ("ambersol", "\"Ambersol\""),
    ("dark", "\"Darkness\""),
    ("footprint", "\"Footprint\""),
    ("footprints", "\"Footprints\""),
    ("tree_stars", "\"Tree Stars\""),
    ("pewen", "\"Pewen\""),
    ("trilocaris", "\"Trilocaris\""),
    ("grottoceratops", "\"Grottoceratops\""),
    ("grottoceratops_friend", "\"Befriended Grottoceratops\""),
    ("dino_nuggets", "\"Dino Nuggets\""),
    ("vallumraptor_chest", "\"Vallumraptor and Chest\""),
    ("vallumraptor_friend", "\"Befriended Vallumraptor\""),
    ("relicheirus", "\"Relicheirus\""),
    ("relicheirus_slash", "\"Relicheirus and Tree\""),
    ("enderman", "\"Enderman\""),
    ("portal", "\"Portal\""),
    ("subterranodon", "\"Subterranodon\""),
    ("subterranodon_ride", "\"Subterranodon Ride\""),
    ("tremorsaurus", "\"Tremorsaurus\""),
    ("tremorsaurus_friend", "\"Befriended Tremorsaurus\""),
    ("mystery_1", "\"Mystery I\""),
    ("mystery_2", "\"Mystery II\""),
    ("mystery_3", "\"Mystery III\""),
    ("mystery_4", "\"Mystery IV\""),
    ("mystery_5", "\"Mystery V\""),
    ("mystery_6", "\"Mystery VI\""),
    ("mystery_7", "\"Mystery VII\""),
    ("mystery_8", "\"Mystery VIII\""),
    ("mystery_9", "\"Mystery IX\""),
];

const FACES: [(&str, i16, i16); 6] = [
    ("south", 0, 180),
    ("down", 90, 0),
    ("up", 270, 0),
    ("north", 0, 0),
    ("west", 0, 270),
    ("east", 0, 90),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for &(design, lore) in PAINTINGS {
        let path = format!("cave_painting_{design}");
        let id = format!("alexscaves:{path}");
        let variants = FACES.map(|(face, x, y)| {
            let mut variant = whole_block(&path, STONE).with_properties(format!("facing={face}"));
            variant.x = x;
            variant.y = y;
            variant
        });
        register_block(
            content,
            physics,
            registry,
            (&path, "Cave Painting"),
            &variants,
            Some(crate::place),
            MATERIAL,
        )?;
        content.set_block_entityless(registry, &id)?;
        let lore = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:lore": [{
                    "translate": format!("block.alexscaves.{path}.desc"),
                    "fallback": lore,
                    "color": "gray",
                    "italic": 0i8,
                }],
            },
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        defaults.set(registry, &id, &lore)?;
    }
    Ok(())
}

pub(crate) fn place(placement: &Placement<'_>) -> Option<u32> {
    let content = *crate::CONTENT.get()?;
    let state = content.describe_state(placement.state)?;
    let (id, _) = state.split_once('[')?;
    if !id.starts_with("alexscaves:cave_painting_") {
        return None;
    }
    let face = facing_away_from_view(placement.yaw, placement.pitch);
    content.state(&format!("{id}[facing={face}]"))
}

const SMOOTH_LIMESTONE: &str = "alexscaves:smooth_limestone";
const CARVABLE: &str = "alexscaves:turns_into_cave_paintings";
const CHARCOAL: &str = "minecraft:charcoal";
const ORDINARY_DESIGNS: usize = 20;
const OFF_HAND: u32 = 40;

/// Use the released world roll for the mural and the player's own random
/// source for the ordered pool of ordinary designs. Only a committed change
/// pays charcoal or awards an advancement.
pub(crate) fn carve(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    let content = *crate::CONTENT.get()?;
    if !event.with_item || Some(event.state) != content.state(SMOOTH_LIMESTONE) {
        return None;
    }
    let hand = event.stack.read()?;
    let stack: Nbt = fastnbt::from_bytes(&hand).ok()?;
    if !matches!(stack.get("id"), Some(Value::String(item)) if item == CHARCOAL)
        || !tags::require()
            .ok()?
            .contains("block", CARVABLE, SMOOTH_LIMESTONE)
    {
        return None;
    }
    Some(match apply_carving(content, event, &hand, stack) {
        Some(true) => BlockUseResult::Success,
        _ => BlockUseResult::Fail,
    })
}

fn apply_carving(content: Content, event: &UseBlock<'_>, hand: &[u8], stack: Nbt) -> Option<bool> {
    let player = event.player.filter(|player| player.may_build())?;
    if !event.block_use_allowed(false) {
        return Some(false);
    }
    let face = Face::from_index(event.face)?;
    let mystery = if event.world.random_float()? < 0.3 {
        let positions = face.plane(event.position);
        let mut states = [UNLOADED_STATE; 9];
        if !event.world.read(&positions, &mut states) || states.contains(&UNLOADED_STATE) {
            return Some(false);
        }
        if states.iter().all(|&state| state == event.state) {
            let mut cells = positions.map(|position| (position, 0));
            for (index, cell) in cells.iter_mut().enumerate() {
                let tile = 9 - index;
                cell.1 = content.state(&format!(
                    "alexscaves:cave_painting_mystery_{tile}[facing={}]",
                    face.name
                ))?;
            }
            // Exhaust eligibility before planning; a chosen but refused
            // transaction must not cause a second action on the same click.
            if !interaction::require_held_face_pattern()
                .ok()?
                .replace(event, cells)
            {
                return Some(false);
            }
            true
        } else {
            false
        }
    } else {
        false
    };
    if !mystery && !single(content, event, player, face.name, hand, stack)? {
        return Some(false);
    }
    let criterion = if mystery {
        MYSTERY_CAVE_PAINTING
    } else {
        CAVE_PAINTING
    };
    if let Ok(mobs) = mobs::require() {
        mobs.fire_criterion_trigger(player, criterion, "{}");
    }
    let Pos { x, y, z } = event.position;
    event.world.emit_game_event(
        "minecraft:block_change",
        [f64::from(x) + 0.5, f64::from(y) + 0.5, f64::from(z) + 0.5],
        Some(player.id()),
    );
    Some(true)
}

fn single(
    content: Content,
    event: &UseBlock<'_>,
    player: Entity<'_>,
    facing: &str,
    hand: &[u8],
    stack: Nbt,
) -> Option<bool> {
    let roll = player.combat_random_int(ORDINARY_DESIGNS as i32)?;
    let (design, _) = PAINTINGS[usize::try_from(roll).ok()?];
    let next = content.state(&format!(
        "alexscaves:cave_painting_{design}[facing={facing}]"
    ))?;
    let after = if event.creative {
        hand.to_vec()
    } else {
        debit_charcoal(stack)?
    };
    let slot = if event.main_hand {
        player.player_selected_slot()?
    } else {
        OFF_HAND
    };
    Some(
        multi_entity_cas::require_player_replacement()
            .ok()?
            .replace(
                event.world,
                player,
                &[SlotEdit {
                    slot,
                    expected: hand,
                    replacement: &after,
                }],
                &[CellEdit {
                    position: event.position,
                    state: event.state,
                    incarnation: 0,
                    expected: None,
                    replacement_state: next,
                    replacement: None,
                }],
                None,
            ),
    )
}

fn debit_charcoal(mut stack: Nbt) -> Option<Vec<u8>> {
    match stack.get_mut("count")? {
        Value::Int(1) => Some(Vec::new()),
        Value::Int(count) if *count > 1 => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct Face {
    name: &'static str,
    row: [i32; 3],
    col: [i32; 3],
}

impl Face {
    const fn from_index(face: u8) -> Option<Self> {
        let (name, row, col) = match face {
            0 => ("down", [0, 0, 1], [-1, 0, 0]),
            1 => ("up", [0, 0, -1], [-1, 0, 0]),
            2 => ("north", [0, 1, 0], [1, 0, 0]),
            3 => ("south", [0, 1, 0], [-1, 0, 0]),
            4 => ("west", [0, 1, 0], [0, 0, -1]),
            5 => ("east", [0, 1, 0], [0, 0, 1]),
            _ => return None,
        };
        Some(Self { name, row, col })
    }

    fn plane(self, center: Pos) -> [Pos; 9] {
        std::array::from_fn(|index| {
            let index = index as i32;
            let row = index / 3 - 1;
            let col = index % 3 - 1;
            Pos {
                x: center.x + self.row[0] * row + self.col[0] * col,
                y: center.y + self.row[1] * row + self.col[1] * col,
                z: center.z + self.row[2] * row + self.col[2] * col,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_painting_strength_keeps_the_existing_native_material() {
        assert_eq!(MATERIAL.hardness.to_bits(), 1.2_f32.to_bits());
        assert_eq!(MATERIAL.blast_resistance.to_bits(), 4.5_f32.to_bits());
        assert_eq!(PAINTINGS.len(), 29);
    }

    #[test]
    fn every_released_click_face_lays_out_the_numbered_plane() {
        let center = Pos {
            x: 15,
            y: 20,
            z: -16,
        };
        let corners = [
            ([16, 20, -17], [14, 20, -15]), // down
            ([16, 20, -15], [14, 20, -17]), // up
            ([14, 19, -16], [16, 21, -16]), // north
            ([16, 19, -16], [14, 21, -16]), // south
            ([15, 19, -15], [15, 21, -17]), // west
            ([15, 19, -17], [15, 21, -15]), // east
        ];
        for (face, (nine, one)) in corners.into_iter().enumerate() {
            let plane = Face::from_index(face as u8).unwrap().plane(center);
            let coords = |p: Pos| [p.x, p.y, p.z];
            assert_eq!(coords(plane[0]), nine);
            assert_eq!(coords(plane[4]), coords(center));
            assert_eq!(coords(plane[8]), one);
            assert_eq!(
                plane
                    .into_iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                9
            );
        }
        assert!(Face::from_index(6).is_none());
        assert!(
            PAINTINGS[..ORDINARY_DESIGNS]
                .iter()
                .all(|(path, _)| !path.starts_with("mystery_"))
        );
        assert_eq!(PAINTINGS.len() - ORDINARY_DESIGNS, 9);
    }
}
