//! Create 6.0.10's ordinary SchematicPrinter traversal and default requirements.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{Content, World},
    fluid_world,
    tags::Tags,
};
use serde::{Deserialize, Serialize};

use super::super::{
    KEY, SCHEMATIC,
    template::{Cell, PaletteBlock, Template},
    transform::{Placement, Transform},
};

use super::placement;

const MAX_ANCHOR_DISTANCE: u64 = 256;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub(super) enum Replace {
    NoSolids,
    NoSolidsExceptForSolids,
    #[default]
    AnyBlock,
    IncludeAir,
}

impl Replace {
    pub(super) fn allows(self, air: bool, solid: bool, solid_before: bool) -> bool {
        match self {
            Self::NoSolids => !air && !solid_before,
            Self::NoSolidsExceptForSolids => !air && (solid || !solid_before),
            Self::AnyBlock => !air,
            Self::IncludeAir => true,
        }
    }
}

pub(super) struct Shot {
    pub at: Pos,
    pub state: u32,
    pub air: bool,
    pub items: Vec<(String, u32)>,
    pub assembler_mode: Option<i32>,
    pub other: Option<(Pos, u32)>,
}

pub(super) struct Plan {
    pub name: String,
    placement: Placement,
    pub template: Template,
}

impl Plan {
    pub(super) fn read(item: &Value) -> Option<Self> {
        if crate::processing_recipes::item_id(item) != Some(SCHEMATIC)
            || crate::belt_inventory::count(item) != 1
        {
            return None;
        }
        let data =
            compound(compound(compound(item)?.get("components")?)?.get("minecraft:custom_data")?)?;
        let schematic = compound(data.get(KEY)?)?;
        if schematic.get("Deployed") != Some(&Value::Byte(1)) {
            return None;
        }
        let Value::List(anchor) = schematic.get("Anchor")? else {
            return None;
        };
        let [Value::Int(x), Value::Int(y), Value::Int(z)] = anchor.as_slice() else {
            return None;
        };
        let Value::String(name) = schematic.get("Name")? else {
            return None;
        };
        let Value::ByteArray(raw) = schematic.get("Template")? else {
            return None;
        };
        let bytes: Vec<u8> = raw.iter().copied().map(i8::cast_unsigned).collect();
        let template = Template::read(&bytes)?;
        let anchor = Pos {
            x: *x,
            y: *y,
            z: *z,
        };
        let transform = Transform::read(schematic)?;
        if !transform.supported() {
            return None;
        }
        let placement = Placement::new(anchor, transform, template.size)?;
        Some(Self {
            name: name.clone(),
            placement,
            template,
        })
    }

    /// A truly empty export has no stored cells. Explicit authored air is
    /// still a real cell and remains subject to the ordinary placement mode.
    pub(super) fn world_empty(&self) -> bool {
        self.template.cells.is_empty()
    }

    pub(super) fn near(&self, cannon: Pos) -> bool {
        within(cannon, self.placement.anchor, MAX_ANCHOR_DISTANCE)
    }

    pub(super) fn size(&self) -> usize {
        self.placement.len()
    }

    // Cells absent from the captured palette are real air inside the footprint,
    // not a missing or unloaded world cell.
    pub(super) fn cell(&self, index: usize) -> Option<(Pos, Option<&PaletteBlock>)> {
        let (position, at) = self.placement.cell(index)?;
        let block = self
            .captured_cell(at)
            .and_then(|cell| self.template.palette.get(cell.state));
        Some((position, block))
    }

    fn captured_cell(&self, at: [i32; 3]) -> Option<&Cell> {
        let index = self
            .template
            .cells
            .binary_search_by_key(&[at[1], at[2], at[0]], |c| [c.at[1], c.at[2], c.at[0]])
            .ok()?;
        self.template.cells.get(index)
    }

    pub(super) fn index(&self, at: [i32; 3]) -> Option<usize> {
        self.placement.index(at)
    }

    pub(super) fn wake_boundary_water(&self, world: World<'_>) {
        let (Some(shell), Ok(fluids)) = (self.placement.outer_shell(), fluid_world::require())
        else {
            return;
        };
        // SchematicPrinter.sendBlockUpdates only schedules the native Water
        // source fluid around the outline. Do not wake lava, flowing water,
        // unloaded cells, or the interior of the placed plan.
        for position in shell {
            if fluids
                .inspect(world, position)
                .is_some_and(|cell| cell.source && cell.fluid.as_deref() == Some("minecraft:water"))
            {
                fluids.schedule_default_tick(world, position, "minecraft:water");
            }
        }
    }

    pub(super) fn has_finishing_blocks(&self, tags: Tags) -> bool {
        self.template
            .palette
            .iter()
            .any(|block| is_deferred(block, tags))
    }

    pub(super) fn shot_in_phase(
        &self,
        content: Content,
        index: usize,
        tags: Tags,
        finishing: bool,
    ) -> Option<Shot> {
        let (at, block) = self.cell(index)?;
        if block.is_some_and(|cell| is_deferred(cell, tags)) != finishing {
            return None;
        }
        self.shot_at(content, index, at, block)
    }

    pub(super) fn shot(&self, content: Content, index: usize) -> Option<Shot> {
        let (at, block) = self.cell(index)?;
        self.shot_at(content, index, at, block)
    }

    fn state_for(&self, content: Content, block: &PaletteBlock) -> Option<u32> {
        let placed = placement::normalize(block);
        let state = if placed.properties.is_empty() {
            content.state(&placed.id)?
        } else {
            let properties = placed
                .properties
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(",");
            content.state(&format!("{}[{properties}]", placed.id))?
        };
        self.placement.transform.state(state)
    }

    fn other_half(
        &self,
        content: Content,
        index: usize,
        block: &PaletteBlock,
    ) -> Option<(Pos, u32)> {
        let (_, mut local) = self.placement.cell(index)?;
        local[1] = local[1].checked_add(1)?;
        let (position, other) = self.cell(self.index(local)?)?;
        let other = other?;
        let upper = placement::normalize(other);
        let mut expected = placement::normalize(block);
        expected.properties.insert("half".into(), "upper".into());
        if upper.id != expected.id || upper.properties != expected.properties {
            return None;
        }
        Some((position, self.state_for(content, other)?))
    }

    fn bed_head(
        &self,
        content: Content,
        at: Pos,
        foot: &PaletteBlock,
        local_step: [i32; 3],
    ) -> Option<(Pos, u32)> {
        // BedBlock.setPlacedBy derives the head from the placed foot, even
        // when the selected schematic bounds did not include that head.
        let [dx, dy, dz] = self.placement.transform.forward(local_step);
        let position = Pos {
            x: at.x.checked_add(dx)?,
            y: at.y.checked_add(dy)?,
            z: at.z.checked_add(dz)?,
        };
        let mut head = foot.clone();
        head.properties.insert("part".into(), "head".into());
        Some((position, self.state_for(content, &head)?))
    }

    fn shot_at(
        &self,
        content: Content,
        index: usize,
        at: Pos,
        block: Option<&PaletteBlock>,
    ) -> Option<Shot> {
        let air = block.is_none_or(|b| b.id == "minecraft:air");
        let (state, items, other, assembler_mode) = if air {
            (content.state("minecraft:air")?, Vec::new(), None, None)
        } else {
            let block = block?;
            let state = self.state_for(content, block)?;
            let other = if let Some(step) = block.bed_foot_offset() {
                Some(self.bed_head(content, at, block, step)?)
            } else if placement::plain_lower_half(block) {
                Some(self.other_half(content, index, block)?)
            } else {
                None
            };
            let mapped;
            let actual_item = if let Some(item) = placement::item_alias(&block.id) {
                item
            } else {
                mapped = content.block_item(state)?;
                &mapped
            };
            let (id, count) = material(block, actual_item)?;
            let mut items = vec![(id.to_owned(), count)];
            let assembler_mode = if block.id == crate::cart_assembler_rail::ID {
                // The original SpecialBlockItemRequirement orders the installed
                // rail first and the actual assembler shell second.
                let rail = crate::cart_assembler_rail::schematic_ingredient(state)?;
                items.insert(0, (rail.to_owned(), 1));
                let (_, local) = self.placement.cell(index)?;
                Some(
                    self.captured_cell(local)?
                        .assembler_mode
                        .unwrap_or_default(),
                )
            } else {
                None
            };
            (state, items, other, assembler_mode)
        };
        Some(Shot {
            at,
            state,
            air,
            items,
            assembler_mode,
            other,
        })
    }
}

fn is_deferred(block: &PaletteBlock, tags: Tags) -> bool {
    placement::deferred(block, |id| tags.contains("block", "create:brittle", id))
}

pub(super) fn within(a: Pos, b: Pos, range: u64) -> bool {
    let distance = [a.x.abs_diff(b.x), a.y.abs_diff(b.y), a.z.abs_diff(b.z)].map(u64::from);
    distance.iter().all(|&d| d < range)
        && distance.iter().map(|d| d * d).sum::<u64>() < range * range
}

fn compound(value: &Value) -> Option<&std::collections::HashMap<String, Value>> {
    if let Value::Compound(values) = value {
        Some(values)
    } else {
        None
    }
}

// The default matcher compares item types, not their ledger/stack data. Explicit
// source exceptions with secondary blocks or retained payload are separate.
fn material<'a>(block: &PaletteBlock, actual_item: &'a str) -> Option<(&'a str, u32)> {
    let property = |key| block.properties.get(key).map(String::as_str);
    let id = block.id.as_str();
    if matches!(
        id,
        "minecraft:structure_void"
            | "minecraft:water"
            | "minecraft:lava"
            | "minecraft:bedrock"
            | "minecraft:command_block"
            | "minecraft:chain_command_block"
            | "minecraft:repeating_command_block"
            | "minecraft:barrier"
            | "minecraft:structure_block"
            | "minecraft:jigsaw"
            | "minecraft:end_portal"
            | "minecraft:nether_portal"
            | "minecraft:piston_head"
            | "minecraft:moving_piston"
            | "create:belt"
    ) || property("half") == Some("upper")
        || (property("half") == Some("lower") && !placement::plain_lower_half(block))
        || (property("part").is_some() && block.bed_foot_offset().is_none())
    {
        return None;
    }
    let count = match id {
        "minecraft:tall_grass" | "minecraft:large_fern" => {
            placement::plain_lower_half(block).then_some(2)?
        }
        "minecraft:turtle_egg" => property("eggs")?
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=4).contains(n))?,
        "minecraft:sea_pickle" => property("pickles")?
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=4).contains(n))?,
        "minecraft:snow" => property("layers")?
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=8).contains(n))?,
        _ if id.ends_with("_slab") && property("type") == Some("double") => 2,
        _ => 1,
    };
    let item = match id {
        "minecraft:dirt_path" | "minecraft:farmland" => "minecraft:dirt",
        "farmersdelight:rich_soil_farmland" => "farmersdelight:rich_soil",
        _ => actual_item,
    };
    (item != "minecraft:air").then_some((item, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn block(id: &str, fields: &[(&str, &str)]) -> PaletteBlock {
        PaletteBlock {
            id: id.into(),
            properties: fields
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn a_bed_pays_for_the_foot_and_transforms_its_head_direction() {
        let foot = block(
            "minecraft:red_bed",
            &[("facing", "east"), ("part", "foot"), ("occupied", "false")],
        );
        let mut head = foot.clone();
        head.properties.insert("part".into(), "head".into());
        assert_eq!(
            material(&foot, "minecraft:red_bed"),
            Some(("minecraft:red_bed", 1))
        );
        assert_eq!(material(&head, "minecraft:red_bed"), None);
        let transform = Transform::new(2, 1).unwrap();
        assert_eq!(
            transform.forward(foot.bed_foot_offset().unwrap()),
            [0, 0, -1]
        );
        assert_eq!(
            material(
                &block("create:bed", &[("facing", "east"), ("part", "foot")]),
                "create:bed",
            ),
            None,
        );
    }

    #[test]
    fn requirement_counts_match_placed_material_not_palette_cells() {
        assert_eq!(
            material(&block("minecraft:oak_planks", &[]), "minecraft:oak_planks"),
            Some(("minecraft:oak_planks", 1))
        );
        assert_eq!(
            material(
                &block("minecraft:oak_slab", &[("type", "double")]),
                "minecraft:oak_slab"
            ),
            Some(("minecraft:oak_slab", 2))
        );
        assert_eq!(
            material(
                &block("minecraft:snow", &[("layers", "5")]),
                "minecraft:snow"
            ),
            Some(("minecraft:snow", 5))
        );
        assert_eq!(
            material(&block("minecraft:dirt_path", &[]), "minecraft:air"),
            Some(("minecraft:dirt", 1))
        );
        assert_eq!(
            material(
                &block("create:cart_assembler", &[("rail_type", "powered_rail")]),
                "create:cart_assembler"
            ),
            Some(("create:cart_assembler", 1))
        );
        assert_eq!(
            material(
                &block("minecraft:oak_door", &[("half", "lower")]),
                "minecraft:oak_door"
            ),
            Some(("minecraft:oak_door", 1))
        );
        assert_eq!(
            material(
                &block("minecraft:oak_door", &[("half", "upper")]),
                "minecraft:oak_door"
            ),
            None
        );
    }

    #[test]
    fn foliage_requires_an_explicit_lower_half_before_pair_payment() {
        for (plant, item) in [
            ("minecraft:tall_grass", "minecraft:short_grass"),
            ("minecraft:large_fern", "minecraft:fern"),
        ] {
            assert_eq!(material(&block(plant, &[]), item), None);
            assert_eq!(material(&block(plant, &[("half", "upper")]), item), None);
            assert_eq!(
                material(&block(plant, &[("half", "lower")]), item),
                Some((item, 2))
            );
        }
    }

    #[test]
    fn traversal_distinguishes_template_air_from_read_refusal_and_uses_x_then_z_then_y() {
        let plan = Plan {
            name: "Workshop".into(),
            placement: Placement::new(
                Pos {
                    x: 10,
                    y: 20,
                    z: 32,
                },
                Transform::IDENTITY,
                [2, 2, 2],
            )
            .unwrap(),
            template: Template {
                size: [2, 2, 2],
                palette: vec![block("minecraft:oak_planks", &[])],
                cells: vec![Cell {
                    at: [0, 0, 1],
                    state: 0,
                    assembler_mode: None,
                }],
            },
        };
        assert_eq!(
            plan.cell(1).map(|(p, b)| ([p.x, p.y, p.z], b.is_some())),
            Some(([11, 20, 32], false))
        );
        assert_eq!(
            plan.cell(2).map(|(p, b)| ([p.x, p.y, p.z], b.is_some())),
            Some(([10, 20, 33], true))
        );
        assert_eq!(
            plan.cell(4).map(|(p, b)| ([p.x, p.y, p.z], b.is_some())),
            Some(([10, 21, 32], false))
        );
        assert!(plan.cell(8).is_none());
        assert!(plan.near(Pos {
            x: 265,
            ..plan.placement.anchor
        }));
        assert!(!plan.near(Pos {
            x: 266,
            ..plan.placement.anchor
        }));
    }

    #[test]
    fn ordinary_replacement_uses_released_solid_and_air_modes() {
        assert!(!Replace::NoSolids.allows(false, true, true));
        assert!(Replace::NoSolidsExceptForSolids.allows(false, true, true));
        assert!(!Replace::NoSolidsExceptForSolids.allows(false, false, true));
        assert!(Replace::AnyBlock.allows(false, false, true));
        assert!(!Replace::AnyBlock.allows(true, false, true));
        assert!(Replace::IncludeAir.allows(true, false, true));
    }
}
