//! Read-only block-owner inspection and viewer-local leased HUD updates.
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    ptr,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::{
    abi::{self, Str, WorldRef},
    block_tooltips::{self as api, Context, HitContext},
};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_data::data_component_impl::EquipmentSlot;
use pumpkin_nbt::Nbt;
use pumpkin_protocol::java::client::play::CCustomPayload;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

const INTERVAL: u64 = 2;
const REFRESH: u64 = 8;
const TTL: u8 = 16;
const CHANNEL: &str = "moddedmc:block_tooltip";
/// Bounds the wearer list a mod can pass to `update_worn`.
const MAX_WEARERS: usize = 1024;

pub static TABLE: api::Table = api::Table {
    size: size_of::<api::Table>(),
    register: crate::content::register_tooltip,
    update,
    update_worn,
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Part {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    args: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    italic: bool,
}

fn valid_text(text: &str) -> bool {
    text.len() <= 512 && !text.chars().any(char::is_control)
}

fn valid_number(number: f64) -> bool {
    number.is_finite() && number.abs() <= 1e15
}

fn valid_id(id: &str) -> bool {
    id.len() <= 256 && id.contains(':') && crate::content_pack::valid_model(id)
}

impl Part {
    fn valid(&self) -> bool {
        let variants = u8::from(self.text.is_some())
            + u8::from(self.key.is_some())
            + u8::from(self.number.is_some());
        variants == 1
            && self.text.as_deref().is_none_or(valid_text)
            && self
                .key
                .as_deref()
                .is_none_or(|key| !key.is_empty() && valid_text(key))
            && self.fallback.as_deref().is_none_or(valid_text)
            && self.number.is_none_or(valid_number)
            && self.color.is_none_or(|color| color <= 0xffffff)
            && (self.key.is_some() || (self.args.is_empty() && self.fallback.is_none()))
            && self.args.len() <= 8
            && self.args.iter().all(|arg| {
                arg.as_str().is_some_and(valid_text) || arg.as_f64().is_some_and(valid_number)
            })
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes fields by reference"
)]
const fn is_zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(default, skip_serializing_if = "is_zero")]
    indent: u8,
    parts: Vec<Part>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tooltip {
    /// Optional resource-pack item model, otherwise the equipped item is drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    lines: Vec<Row>,
}

impl Tooltip {
    fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > api::MAX_JSON_BYTES {
            return None;
        }
        let tooltip: Self = serde_json::from_slice(bytes).ok()?;
        (tooltip.icon.as_deref().is_none_or(valid_id)
            && (1..=32).contains(&tooltip.lines.len())
            && tooltip.lines.iter().any(|row| !row.parts.is_empty())
            && tooltip.lines.iter().all(|row| {
                row.indent <= 4 && row.parts.len() <= 8 && row.parts.iter().all(Part::valid)
            }))
        .then_some(tooltip)
    }
}

#[derive(Default)]
struct Output {
    bytes: Option<Vec<u8>>,
    invalid: bool,
}

unsafe extern "C" fn collect(ctx: *mut c_void, key: u64, data: Str) {
    // SAFETY: the caller lends a live sink context and bytes synchronously.
    let Some(output) = (unsafe { ctx.cast::<Output>().as_mut() }) else {
        return;
    };
    if key != 0 || data.len == 0 || data.len > api::MAX_JSON_BYTES || output.bytes.is_some() {
        output.invalid = true;
        return;
    }
    // SAFETY: the provider lends the payload until this synchronous callback returns.
    output.bytes = Some(unsafe { data.bytes() }.to_vec());
}

#[derive(Serialize)]
struct ClearFrame<'a> {
    version: u8,
    dimension: &'a str,
    head_item: &'a str,
    ttl: u8,
}

#[derive(Serialize)]
struct Frame<'a> {
    version: u8,
    dimension: &'a str,
    head_item: &'a str,
    /// Worn outside the head slot, so the client skips its own head-slot check.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    worn: bool,
    ttl: u8,
    target: [i32; 3],
    state: u32,
    incarnation: u64,
    sneaking: bool,
    tooltip: Tooltip,
}

fn inspect(world: &World, player: &Player, head_item: &str, worn: bool) -> Option<Vec<u8>> {
    if player.is_spectator() || !player.has_client_loaded() || !player.living_entity.is_alive() {
        return None;
    }
    if !worn {
        let armor = crate::lock(&player.living_entity.entity_equipment);
        let head = armor.get(&EquipmentSlot::HEAD);
        if head.is_empty() || head.item.registry_key != head_item {
            return None;
        }
    }
    let from = player.get_entity().get_eye_pos();
    let to = from + player.get_looking_vector() * player.block_interaction_range();
    let raw = ptr::from_ref(world).cast();
    let mut hit = abi::OutlineHit::default();
    // SAFETY: world and the output are live; the loaded-only outline trace cannot load chunks.
    if !unsafe {
        crate::content::outline(
            raw,
            abi::Vec3([from.x, from.y, from.z]),
            abi::Vec3([to.x, to.y, to.z]),
            &raw mut hit,
        )
    } || !hit.hit
    {
        return None;
    }
    let pos = crate::content::block_pos(hit.block);
    let state = world.get_block_state_id_if_loaded(&pos)?;
    let read = crate::content::tooltip_provider(state)?;
    // An entity between the eye and block is not a block hover.
    let [x, y, z] = hit.location.0;
    let end = pumpkin_util::math::vector3::Vector3::new(x, y, z);
    if world
        .ray_trace_entities(from, end)
        .into_iter()
        .any(|(target, _, _)| {
            target.get_entity().entity_id != player.entity_id() && target.can_be_hit_by_projectile()
        })
    {
        return None;
    }
    let (current, incarnation, nbt) = world.content_entity_snapshot(&pos)?;
    if current != state {
        return None;
    }
    let bytes = Nbt::from(nbt).write_canonical();
    if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
        return None;
    }
    let context = HitContext {
        base: Context {
            size: size_of::<HitContext>(),
            world: raw,
            position: hit.block,
            state: current.as_u32(),
            incarnation,
            sneaking: player.get_entity().is_sneaking(),
            nbt: Str::new(&bytes),
        },
        location: hit.location,
    };
    let mut output = Output::default();
    let sink = abi::Sink {
        ctx: (&raw mut output).cast(),
        put: collect,
    };
    // SAFETY: provider is the committed callback of the block owner. Context, NBT and sink are
    // borrowed only for this call. No world, cache, or equipment lock is held across dispatch.
    if !unsafe { read((&raw const context).cast(), sink) } || output.invalid {
        return None;
    }
    let tooltip = Tooltip::decode(&output.bytes?)?;
    if world.get_block_state_id_if_loaded(&pos) != Some(current)
        || !world
            .content_entity_snapshot(&pos)
            .is_some_and(|(state, identity, _)| state == current && identity == incarnation)
    {
        return None;
    }
    serde_json::to_vec(&Frame {
        version: 1,
        dimension: world.dimension.minecraft_name,
        head_item,
        worn,
        ttl: TTL,
        target: [hit.block.x, hit.block.y, hit.block.z],
        state: current.as_u32(),
        incarnation,
        sneaking: context.base.sneaking,
        tooltip,
    })
    .ok()
    .filter(|bytes| bytes.len() <= 16384)
}

struct Sent {
    hash: u64,
    len: usize,
    tick: u64,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

type Viewers = HashMap<i32, Sent>;
static SENT: LazyLock<Mutex<HashMap<(Uuid, String), Viewers>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn next_packet(
    previous: &mut Viewers,
    id: i32,
    tick: u64,
    frame: Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    if let Some(frame) = frame {
        let len = frame.len();
        let hash = fnv1a_64(&frame);
        if previous.get(&id).is_some_and(|old| {
            old.hash == hash && old.len == len && tick.saturating_sub(old.tick) < REFRESH
        }) {
            return None;
        }
        previous.insert(id, Sent { hash, len, tick });
        Some(frame)
    } else {
        previous.remove(&id).map(|_| Vec::new())
    }
}

unsafe extern "C" fn update(raw: WorldRef, tick: u64, item: Str) -> bool {
    // SAFETY: forwarded from the mod's borrowed arguments.
    unsafe { refresh(raw, tick, item, &[]) }
}

unsafe extern "C" fn update_worn(raw: WorldRef, tick: u64, item: Str, wearers: Str) -> bool {
    // SAFETY: the mod lends the wearer list for this call.
    let bytes = unsafe { wearers.bytes() };
    if bytes.len() % 16 != 0 || bytes.len() > MAX_WEARERS * 16 {
        return false;
    }
    let worn: Vec<Uuid> = bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|id| Uuid::from_bytes(*id))
        .collect();
    // SAFETY: forwarded from the mod's borrowed arguments.
    unsafe { refresh(raw, tick, item, &worn) }
}

/// # Safety
/// `raw` and `item` are the live world and item id lent by the calling mod.
unsafe fn refresh(raw: WorldRef, tick: u64, item: Str, worn: &[Uuid]) -> bool {
    if item.len == 0 || item.len > 256 {
        return false;
    }
    // SAFETY: the mod lends the live world and item identifier for this call.
    let (Some(world), item) = (unsafe { crate::content::world(raw) }, unsafe { item.str() }) else {
        return false;
    };
    if !valid_id(item) || !crate::content::in_world_tick(raw) {
        return false;
    }
    if !tick.is_multiple_of(INTERVAL) {
        return true;
    }
    let players = world.players.load();
    if players.is_empty() {
        let mut cache = crate::lock(&SENT);
        if !cache.is_empty() {
            cache.retain(|(world_id, key_item), _| *world_id != world.uuid || key_item != item);
        }
        return true;
    }
    let mut any_frame = false;
    let frames: Vec<_> = players
        .iter()
        .map(|player| {
            let elsewhere = worn.contains(&player.gameprofile.id);
            let frame = inspect(world, player, item, elsewhere);
            any_frame |= frame.is_some();
            (player, frame)
        })
        .collect();
    let mut cache = crate::lock(&SENT);
    if !any_frame
        && !cache
            .iter()
            .any(|((w, k), _)| *w == world.uuid && k == item)
    {
        return true;
    }
    let active: HashSet<_> = players.iter().map(|player| player.entity_id()).collect();
    let key = (world.uuid, item.to_owned());
    let empty = {
        let previous = cache.entry(key.clone()).or_default();
        previous.retain(|id, _| active.contains(id));
        let mut clear_payload: Option<Vec<u8>> = None;
        for (player, frame) in frames {
            if let Some(bytes) = next_packet(previous, player.entity_id(), tick, frame) {
                if bytes.is_empty() {
                    let payload = clear_payload.get_or_insert_with(|| {
                        serde_json::to_vec(&ClearFrame {
                            version: 1,
                            dimension: world.dimension.minecraft_name,
                            head_item: item,
                            ttl: 0,
                        })
                        .unwrap_or_default()
                    });
                    // This packet goes to the inspecting viewer only, never tracking players.
                    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, payload));
                } else {
                    player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
                }
            }
        }
        previous.is_empty()
    };
    if empty {
        cache.remove(&key);
        if cache.capacity() > 64 && cache.len().saturating_mul(4) < cache.capacity() {
            cache.shrink_to_fit();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_admits_styled_translations_and_numbers_but_rejects_invalid_data() {
        let good = br#"{"icon":"create:goggles","lines":[{"indent":1,"parts":[{"key":"create.gui.goggles.kinetic_stats","fallback":"Kinetic Stats","color":16777215},{"number":12.5,"color":5636095}]}]}"#;
        assert!(Tooltip::decode(good).is_some());
        for bad in [
            br#"{"lines":[]}"#.as_slice(),
            br#"{"lines":[{"parts":[{"text":"bad","number":1}]}]}"#,
            br#"{"lines":[{"parts":[{"number":1e20}]}]}"#,
            br#"{"lines":[{"parts":[{"text":"bad\nrow"}]}]}"#,
            br#"{"lines":[{"parts":[{"text":"bad","color":16777216}]}]}"#,
            br#"{"lines":[{"indent":5,"parts":[{"text":"bad"}]}]}"#,
            br#"{"lines":[{"parts":[{"key":"test","args":[{}]}]}]}"#,
        ] {
            assert!(Tooltip::decode(bad).is_none());
        }
    }

    #[test]
    fn identical_updates_coalesce_and_expire_independently_per_viewer() {
        let mut viewers = Viewers::new();
        assert_eq!(
            next_packet(&mut viewers, 1, 2, Some(vec![1])),
            Some(vec![1])
        );
        assert_eq!(
            next_packet(&mut viewers, 2, 2, Some(vec![2])),
            Some(vec![2])
        );
        assert_eq!(next_packet(&mut viewers, 1, 4, Some(vec![1])), None);
        assert_eq!(
            next_packet(&mut viewers, 1, 6, Some(vec![3])),
            Some(vec![3])
        );
        assert_eq!(next_packet(&mut viewers, 2, 8, None), Some(vec![]));
        assert_eq!(next_packet(&mut viewers, 2, 10, None), None);
        assert_eq!(
            next_packet(&mut viewers, 1, 14, Some(vec![3])),
            Some(vec![3])
        );
        assert_eq!(viewers.len(), 1);
    }

    #[test]
    fn duplicate_sink_output_is_invalid() {
        let mut output = Output::default();
        let ctx = (&raw mut output).cast();
        for _ in 0..2 {
            // SAFETY: output and payload are borrowed for this synchronous call.
            unsafe { collect(ctx, 0, Str::from("{}")) };
        }
        assert!(output.invalid);
    }
}
