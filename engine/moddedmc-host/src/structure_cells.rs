use crate::content::{block_pos, world};
use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use pumpkin_data::{Block, BlockStateId, Mirror, Rotation, content};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use std::collections::HashMap;

const MAX_CELLS: usize = 65_536;

pub static TABLE: abi::StructureCellsV1 = abi::StructureCellsV1 {
    size: size_of::<abi::StructureCellsV1>(),
    capture,
    transform_state,
};

#[derive(Clone, Copy)]
struct Bounds {
    min: Pos,
    max: Pos,
    size: [i32; 3],
}

impl Bounds {
    fn new(a: Pos, b: Pos) -> Option<Self> {
        let min = Pos {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            z: a.z.min(b.z),
        };
        let max = Pos {
            x: a.x.max(b.x),
            y: a.y.max(b.y),
            z: a.z.max(b.z),
        };
        let size = [
            max.x.checked_sub(min.x)?.checked_add(1)?,
            max.y.checked_sub(min.y)?.checked_add(1)?,
            max.z.checked_sub(min.z)?.checked_add(1)?,
        ];
        let cells = size
            .into_iter()
            .try_fold(1usize, |n, width| n.checked_mul(width as usize))?;
        (cells <= MAX_CELLS).then_some(Self { min, max, size })
    }
}

fn ints(values: [i32; 3]) -> Vec<NbtTag> {
    values.into_iter().map(NbtTag::Int).collect()
}

fn palette_entry(id: BlockStateId) -> NbtTag {
    let block = Block::from_state_id(id);
    let mut properties = NbtCompound::new();
    if let Some(entry) = content::state(id.as_u32()) {
        for (key, value) in entry.properties {
            properties.put_string(key, value.to_owned());
        }
    } else if let Some(values) = block.properties(id) {
        for value in values.to_props() {
            properties.put_string(value.key_str(), value.value_str().to_owned());
        }
    }
    let mut entry = NbtCompound::new();
    let name = if block.name.contains(':') {
        block.name.to_owned()
    } else {
        format!("minecraft:{}", block.name)
    };
    entry.put_string("id", name);
    if !properties.is_empty() {
        entry.put_compound("properties", properties);
    }
    NbtTag::Compound(entry)
}

fn snapshot(bounds: Bounds, mut state_at: impl FnMut(Pos) -> Option<BlockStateId>) -> Option<Nbt> {
    let Bounds { min, max, size } = bounds;
    let mut indices = HashMap::new();
    let mut palette = Vec::new();
    let mut blocks = Vec::new();
    for y in min.y..=max.y {
        for z in min.z..=max.z {
            for x in min.x..=max.x {
                let state = state_at(Pos { x, y, z })?;
                if state == BlockStateId::AIR {
                    continue;
                }
                let index = *indices.entry(state).or_insert_with(|| {
                    let index = palette.len() as i32;
                    palette.push(palette_entry(state));
                    index
                });
                let mut cell = NbtCompound::new();
                cell.put_list("pos", ints([x - min.x, y - min.y, z - min.z]));
                cell.put_int("state", index);
                blocks.push(NbtTag::Compound(cell));
            }
        }
    }
    let mut template = NbtCompound::new();
    template.put_list("size", ints(size));
    template.put_list("palette", palette);
    template.put_list("blocks", blocks);
    template.put_list("entities", Vec::new());
    template.put_int("DataVersion", pumpkin_world::CURRENT_MC_DATA_VERSION);
    Some(Nbt::from(template))
}

unsafe extern "C" fn capture(raw: WorldRef, a: Pos, b: Pos, out: Sink) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(bounds)) = (unsafe { world(raw) }, Bounds::new(a, b)) else {
        return false;
    };
    if !world.is_in_build_limit(block_pos(bounds.min))
        || !world.is_in_build_limit(block_pos(bounds.max))
    {
        return false;
    }
    let Some(template) = snapshot(bounds, |pos| {
        world.get_block_state_id_if_loaded(&block_pos(pos))
    }) else {
        return false;
    };
    let bytes = template.write_canonical();
    // SAFETY: the bytes and caller-owned sink are live during the synchronous callback.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn transform_state(state: u32, mirror: u8, rotation: u8) -> u32 {
    let (Some(state), Some(&mirror), Some(&rotation)) = (
        BlockStateId::from_runtime_id(state),
        Mirror::values().get(usize::from(mirror)),
        Rotation::values().get(usize::from(rotation)),
    ) else {
        return abi::UNLOADED_STATE;
    };
    state.to_state().mirror(mirror).rotate(rotation).id.as_u32()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_world::generation::structure::template::StructureTemplate;

    #[tokio::test]
    async fn captures_only_loaded_block_states_through_the_published_interface()
    -> std::io::Result<()> {
        use pumpkin_config::world::LevelConfig;
        use pumpkin_core::{block::registry::default_registry, world::World};
        use pumpkin_data::dimension::Dimension;
        use pumpkin_util::{math::vector2::Vector2, world_seed::Seed};
        use pumpkin_world::{
            chunk::ChunkData, level::Level, world::BlockFlags, world_info::LevelData,
        };
        use std::{
            ptr,
            sync::{Arc, Weak},
        };

        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, _key: u64, data: Str) {
            // SAFETY: the capture caller supplies the live Vec used by this fixture.
            unsafe { (*ctx.cast::<Vec<u8>>()).extend_from_slice(data.bytes()) };
        }

        let folder = tempfile::tempdir()?;
        let dimension = Dimension::OVERWORLD;
        let world = World::load(
            Level::from_root_folder(
                &LevelConfig::default(),
                folder.path().to_owned(),
                0,
                dimension.clone(),
            ).expect("open test level"),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        world
            .level
            .loaded_chunks
            .insert(Vector2::new(0, 0), ChunkData::empty_sync(0, 0));
        let first = Pos { x: 7, y: 72, z: 2 };
        let last = Pos { x: 5, ..first };
        for pos in [first, last] {
            world.set_block_state(
                &block_pos(pos),
                Block::STONE.default_state.id,
                BlockFlags::empty(),
            );
        }
        // SAFETY: the interface name and world are live while used by the fixture.
        let table = unsafe {
            crate::interfaces::get_interface(Str::new(abi::STRUCTURE_CELLS.as_bytes()), 1)
                .cast::<abi::StructureCellsV1>()
                .as_ref()
        }
        .ok_or_else(|| std::io::Error::other("missing structure cells table"))?;
        let raw = ptr::from_ref(world.as_ref()).cast();
        let mut bytes = Vec::<u8>::new();
        let capture = |first, second, output: &mut Vec<u8>| {
            let out = Sink {
                ctx: ptr::from_mut(output).cast(),
                put: collect,
            };
            // SAFETY: the world and sink are live through the synchronous call.
            unsafe { (table.capture)(raw, first, second, out) }
        };
        assert!(capture(first, last, &mut bytes));
        let nbt = crate::content::read_nbt(&bytes)
            .ok_or_else(|| std::io::Error::other("invalid named-root Java NBT"))?;
        let structure = StructureTemplate::from_nbt_compound(&nbt)
            .map_err(|_| std::io::Error::other("native reader rejected capture"))?;
        assert_eq!(structure.size.x, 3);
        assert_eq!(structure.palette.len(), 1);
        assert_eq!(structure.palette[0].name, "minecraft:stone");
        let cells: Vec<_> = structure.blocks.iter().map(|cell| cell.pos.x).collect();
        assert_eq!(cells, [0, 2]);

        bytes.clear();
        assert!(!capture(first, Pos { x: 16, ..first }, &mut bytes));
        assert!(!capture(first, Pos { x: 65_543, ..first }, &mut bytes));
        assert!(bytes.is_empty());
        world.level.shutdown().await;
        drop(world);
        Ok(())
    }

    #[test]
    fn mirrors_before_rotating_directional_states() -> std::io::Result<()> {
        let stairs = |facing, shape| -> std::io::Result<BlockStateId> {
            let block = &Block::OAK_STAIRS;
            let property = |key, value| {
                block
                    .parse_property(key, value)
                    .map_err(|_| std::io::Error::other("invalid stair property"))
            };
            let properties = [
                property("facing", facing)?,
                property("half", "bottom")?,
                property("shape", shape)?,
                property("waterlogged", "true")?,
            ];
            block
                .state_from_properties(&properties)
                .map(|state| state.id)
                .ok_or_else(|| std::io::Error::other("missing vanilla test state"))
        };
        let state = stairs("north", "inner_left")?;
        let expected = stairs("west", "inner_right")?;
        // SAFETY: this ABI function takes only numeric values.
        let transformed = unsafe { transform_state(state.as_u32(), 1, 1) };
        assert_eq!(transformed, expected.as_u32());
        // SAFETY: this ABI function validates the numeric arguments.
        let invalid = unsafe { transform_state(state.as_u32(), 3, 1) };
        assert_eq!(invalid, abi::UNLOADED_STATE);
        Ok(())
    }
}
