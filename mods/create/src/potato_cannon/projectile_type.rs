//! Create 6.0.10's data-driven Potato Cannon projectile types.

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Items {
    Single(String),
    List(Vec<String>),
}

impl Items {
    pub(super) fn contains(&self, item: &str, tag_contains: impl Fn(&str) -> bool) -> bool {
        let matches = |holder: &str| match holder.strip_prefix('#') {
            Some(tag) => tag_contains(tag),
            None => holder == item,
        };
        match self {
            Self::Single(holder) => matches(holder),
            Self::List(holders) => holders.iter().any(|holder| matches(holder)),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(tag = "type")]
pub(super) enum RenderMode {
    #[default]
    #[serde(rename = "create:billboard")]
    Billboard,
    #[serde(rename = "create:tumble")]
    Tumble,
    #[serde(rename = "create:toward_motion")]
    TowardMotion { sprite_angle_offset: i32, spin: f32 },
    #[serde(rename = "create:stuck_to_entity")]
    StuckToEntity { offset: [f64; 3] },
}

#[derive(Deserialize)]
#[serde(tag = "type")]
pub(super) enum EntityHit {
    #[serde(rename = "create:set_on_fire")]
    SetOnFire { ticks: u32 },
    #[serde(rename = "create:potion_effect")]
    PotionEffect {
        effect: String,
        level: u32,
        ticks: u32,
        recoverable: bool,
    },
    #[serde(rename = "create:food_effects")]
    FoodEffects {
        food_property: FoodProperty,
        recoverable: bool,
    },
    #[serde(rename = "create:chorus_teleport")]
    ChorusTeleport { teleport_diameter: f64 },
    #[serde(rename = "create:cure_zombie_villager")]
    CureZombieVillager,
    #[serde(rename = "create:suspicious_stew")]
    SuspiciousStew,
}

#[derive(Deserialize)]
pub(super) struct FoodProperty {
    #[serde(default)]
    pub effects: Vec<FoodEffect>,
}

#[derive(Deserialize)]
pub(super) struct FoodEffect {
    pub effect: Effect,
    #[serde(default = "one")]
    pub probability: f32,
}

#[derive(Deserialize)]
pub(super) struct Effect {
    pub id: String,
    #[serde(default)]
    pub amplifier: u8,
    #[serde(default)]
    pub duration: i32,
    #[serde(default)]
    pub ambient: bool,
    #[serde(default = "visible")]
    pub show_particles: bool,
    pub show_icon: Option<bool>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
pub(super) enum BlockHit {
    #[serde(rename = "create:plant_crop")]
    PlantCrop { block: String },
    #[serde(rename = "create:place_block_on_ground")]
    PlaceBlockOnGround { block: String },
}

#[derive(Deserialize)]
pub(super) struct ProjectileType {
    pub items: Items,
    #[serde(default = "reload_ticks")]
    pub reload_ticks: i32,
    #[serde(default = "one_int")]
    pub damage: i32,
    #[serde(default = "one_int")]
    pub split: i32,
    #[serde(default = "one")]
    pub knockback: f32,
    #[serde(default = "drag")]
    pub drag: f32,
    #[serde(default = "one")]
    pub velocity_multiplier: f32,
    #[serde(default = "one")]
    pub gravity_multiplier: f32,
    #[serde(default = "one")]
    pub sound_pitch: f32,
    #[serde(default)]
    pub sticky: bool,
    pub drop_stack: Option<DropStack>,
    #[serde(default)]
    pub render_mode: RenderMode,
    pub pre_entity_hit: Option<EntityHit>,
    pub on_entity_hit: Option<EntityHit>,
    pub on_block_hit: Option<BlockHit>,
}

#[derive(Deserialize)]
pub(super) struct DropStack {
    id: String,
    #[serde(default = "one_int")]
    count: i32,
    components: Option<Value>,
}

impl DropStack {
    pub(super) fn item(&self) -> Option<fastnbt::Value> {
        use fastnbt::Value as Tag;

        let mut fields = std::collections::HashMap::from([
            ("id".into(), Tag::String(self.id.clone())),
            ("count".into(), Tag::Int(self.count)),
        ]);
        if let Some(components) = &self.components {
            fields.insert("components".into(), json_to_nbt(components)?);
        }
        Some(Tag::Compound(fields))
    }
}

fn json_to_nbt(value: &Value) -> Option<fastnbt::Value> {
    use fastnbt::Value as Tag;

    match value {
        Value::Null => None,
        Value::Bool(value) => Some(Tag::Byte(i8::from(*value))),
        Value::Number(value) => {
            if let Some(integer) = value.as_i64() {
                Some(i32::try_from(integer).map_or(Tag::Long(integer), Tag::Int))
            } else if value.is_f64() {
                value.as_f64().map(Tag::Double)
            } else {
                None
            }
        }
        Value::String(value) => Some(Tag::String(value.clone())),
        Value::Array(values) => Some(Tag::List(
            values.iter().map(json_to_nbt).collect::<Option<_>>()?,
        )),
        Value::Object(values) => Some(Tag::Compound(
            values
                .iter()
                .map(|(key, val)| Some((key.clone(), json_to_nbt(val)?)))
                .collect::<Option<_>>()?,
        )),
    }
}

const fn reload_ticks() -> i32 {
    10
}

const fn one_int() -> i32 {
    1
}

const fn one() -> f32 {
    1.0
}

const fn drag() -> f32 {
    0.99
}

const fn visible() -> bool {
    true
}
