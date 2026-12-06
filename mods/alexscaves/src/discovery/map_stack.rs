use std::collections::HashMap;

use fastnbt::{ByteArray, IntArray, Value};
use moddedmc_api::Pos;

use super::{
    map_art::{art, texture},
    map_raster::{MAP_SCALE, Raster},
};

pub(super) const CAVE_MAP: &str = "alexscaves:cave_map";
pub(super) const DEFAULT_BIOME: &str = "alexscaves:magnetic_caves";

type Compound = HashMap<String, Value>;

pub(super) struct MapStack {
    stack: Compound,
    components: Compound,
    data: Compound,
}

impl MapStack {
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut stack: Compound = fastnbt::from_bytes(bytes).ok()?;
        if stack.get("id") != Some(&Value::String(CAVE_MAP.to_owned())) {
            return None;
        }
        let mut components = match stack.remove("components") {
            Some(Value::Compound(value)) => value,
            None => Compound::new(),
            _ => return None,
        };
        let data = match components.remove("minecraft:custom_data") {
            Some(Value::Compound(value)) => value,
            None => Compound::new(),
            _ => return None,
        };
        Some(Self {
            stack,
            components,
            data,
        })
    }

    pub(super) fn target(&self) -> &str {
        match self.data.get("BiomeTargetResourceKey") {
            Some(Value::String(biome)) => biome,
            _ => DEFAULT_BIOME,
        }
    }

    pub(super) fn retarget(mut self, target: &str) -> Option<Vec<u8>> {
        self.data.insert(
            "BiomeTargetResourceKey".to_owned(),
            Value::String(target.to_owned()),
        );
        self.encode()
    }

    pub(super) fn filled(&self) -> bool {
        self.data.get("Filled") == Some(&Value::Byte(1))
    }

    pub(super) fn job(&self) -> Option<[i32; 4]> {
        match self.data.get("MapUUID") {
            Some(Value::IntArray(id)) if self.data.get("Loading") == Some(&Value::Byte(1)) => {
                <[i32; 4]>::try_from(&id[..]).ok()
            }
            _ => None,
        }
    }

    pub(super) fn begin(mut self, job: [i32; 4]) -> Option<Vec<u8>> {
        self.data.insert("Loading".to_owned(), Value::Byte(1));
        self.data.insert(
            "MapUUID".to_owned(),
            Value::IntArray(IntArray::new(job.to_vec())),
        );
        self.encode()
    }

    pub(super) fn clear_job(mut self) -> Option<Vec<u8>> {
        self.data.insert("Loading".to_owned(), Value::Byte(0));
        self.data.remove("MapUUID");
        self.encode()
    }

    pub(super) fn fill(
        mut self,
        center: Pos,
        dimension: &str,
        raster: Raster,
        seed: i64,
    ) -> Option<Vec<u8>> {
        let Pos { x, y, z } = center;
        self.data.insert("Filled".to_owned(), Value::Byte(1));
        self.data.insert("BiomeX".to_owned(), Value::Int(x));
        self.data.insert("BiomeY".to_owned(), Value::Int(y));
        self.data.insert("BiomeZ".to_owned(), Value::Int(z));
        self.data.insert("RandomSeed".to_owned(), Value::Long(seed));
        self.data.insert(
            "moddedmc:map_canvas".to_owned(),
            canvas(center, dimension, raster),
        );
        self.components
            .insert("minecraft:map_id".to_owned(), Value::Int(-1));
        self.clear_job()
    }

    fn encode(mut self) -> Option<Vec<u8>> {
        self.components.insert(
            "minecraft:custom_data".to_owned(),
            Value::Compound(self.data),
        );
        self.stack
            .insert("components".to_owned(), Value::Compound(self.components));
        fastnbt::to_bytes(&self.stack).ok()
    }
}

fn canvas(center: Pos, dimension: &str, raster: Raster) -> Value {
    let art = art(raster);
    let marker = Compound::from([
        ("dimension".to_owned(), Value::String(dimension.to_owned())),
        (
            "texture".to_owned(),
            Value::String(texture("cave_map_player")),
        ),
        ("yaw_offset".to_owned(), Value::Float(180.0)),
        ("center_x".to_owned(), Value::Int(center.x)),
        ("center_z".to_owned(), Value::Int(center.z)),
        (
            "blocks_per_pixel".to_owned(),
            Value::Float(MAP_SCALE as f32),
        ),
    ]);
    Value::Compound(Compound::from([
        ("version".to_owned(), Value::Int(1)),
        (
            "palette".to_owned(),
            Value::IntArray(IntArray::new(art.colors)),
        ),
        (
            "indices".to_owned(),
            Value::ByteArray(ByteArray::new(
                art.pixels.into_iter().map(u8::cast_signed).collect(),
            )),
        ),
        ("textures".to_owned(), Value::List(art.textures)),
        ("hand_fade".to_owned(), Value::Byte(1)),
        (
            "label_color".to_owned(),
            Value::Int(0xff87_695b_u32.cast_signed()),
        ),
        (
            "label_outline".to_owned(),
            Value::Int(0xffeb_dcc2_u32.cast_signed()),
        ),
        ("labels".to_owned(), Value::List(art.labels)),
        ("marker".to_owned(), Value::Compound(marker)),
    ]))
}
