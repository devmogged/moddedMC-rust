//! Released instant-use Quill path: mark two corners, then name and convert the actual hand.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::{ByteArray, Value, nbt};
use moddedmc_api::{
    Menu, MenuButton, Player, Pos, RegistrationError, Registry,
    content::{World, WorldExtension},
    entities::{ENTITY_IS_PLAYER, EntitiesExtension, Entity},
    interaction::PreUseRay,
    player_actions::{self, ACTION_PRESSED},
    player_transactions::{self, SlotEdit},
};

use super::{KEY, QUILL, SCHEMATIC, quill_preview, template::Template};
const SCREEN: &str = "create:schematic_quill";
const ACTION: &str = "create:schematic_quill/";
const DEFAULT_NAME: &str = "My Schematic";
const MAX_NAME: usize = 64;
const SELECTION_TICKS: u64 = 20 * 60 * 10;
const DEFAULT_RANGE: i32 = 10;
const BLOCK_RANGE: f64 = 75.0;
const FACE_RANGE: f64 = 70.0;
const FACE_MARGIN: f64 = 0.45_f32 as f64;
const AIR_USE: &str = "create:quill_air_use";
const FARTHER: &str = "create:quill_farther";
const NEARER: &str = "create:quill_nearer";
const FRACTION: &str = "create:quill_face_fraction";
const QUILL_MODEL: &str = "create:schematic_and_quill";

type PlayerId = [u8; 16];
static NEXT_PROMPT: AtomicU64 = AtomicU64::new(1);
static SELECTIONS: LazyLock<Mutex<HashMap<PlayerId, Selection>>> = LazyLock::new(Mutex::default);

struct Prompt {
    nonce: u64,
    slot: u32,
    expected: Vec<u8>,
}

struct Selection {
    actor: i32,
    world: usize,
    expires: u64,
    first: Option<Pos>,
    second: Option<Pos>,
    range: i32,
    prompt: Option<Prompt>,
}

fn uuid(entity: Entity<'_>) -> Option<PlayerId> {
    moddedmc_api::mobs::require().ok()?.uuid(entity)
}

fn message(entity: Entity<'_>, text: &str) {
    if let Ok(mobs) = moddedmc_api::mobs::require() {
        mobs.message(entity, text, true);
    }
}

fn quill(entity: Entity<'_>, slot: u32) -> Option<Vec<u8>> {
    let saved = entity.player_inventory_stack(slot)?;
    let stack = fastnbt::from_bytes::<Value>(&saved).ok()?;
    (crate::processing_recipes::item_id(&stack) == Some(QUILL)
        && crate::belt_inventory::count(&stack) == 1)
        .then_some(saved)
}

fn bounds(a: Pos, b: Pos) -> (Pos, Pos) {
    (
        Pos {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            z: a.z.min(b.z),
        },
        Pos {
            x: a.x.max(b.x),
            y: a.y.max(b.y),
            z: a.z.max(b.z),
        },
    )
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    quill_preview::init();
    let actions = player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, label, gesture) in [
        (
            AIR_USE,
            "Quill Air Corner",
            format!("moddedmc:ctrl_use/{QUILL_MODEL}"),
        ),
        (
            FARTHER,
            "Quill Farther",
            format!("moddedmc:ctrl_scroll/{QUILL_MODEL}/+"),
        ),
        (
            NEARER,
            "Quill Nearer",
            format!("moddedmc:ctrl_scroll/{QUILL_MODEL}/-"),
        ),
        (
            FRACTION,
            "Quill Face Fraction",
            format!("moddedmc:ctrl_scroll/{QUILL_MODEL}/~"),
        ),
    ] {
        actions.add(registry, id, label, &gesture, ACTION_PRESSED, gesture_input)?;
    }
    Ok(())
}

enum Target {
    Block(Option<Pos>),
    Air,
}

fn active(world: World<'_>, player: Entity<'_>, now: u64) -> Selection {
    Selection {
        actor: player.id(),
        world: world.id(),
        expires: now.saturating_add(SELECTION_TICKS),
        first: None,
        second: None,
        range: DEFAULT_RANGE,
        prompt: None,
    }
}

fn tracked<'state>(
    all: &'state mut HashMap<PlayerId, Selection>,
    owner: PlayerId,
    world: World<'_>,
    player: Entity<'_>,
    now: u64,
) -> &'state mut Selection {
    all.retain(|_, selection| selection.expires > now);
    let current = all
        .entry(owner)
        .or_insert_with(|| active(world, player, now));
    if current.world != world.id() || current.actor != player.id() {
        *current = active(world, player, now);
    }
    current.expires = now.saturating_add(SELECTION_TICKS);
    current
}

pub(super) fn select(ctx: &PreUseRay<'_>, slot: u32) -> bool {
    choose(
        ctx.world,
        ctx.player,
        slot,
        ctx.sneaking,
        Target::Block(corner(ctx)),
    );
    true
}

fn choose(world: World<'_>, player: Entity<'_>, slot: u32, sneaking: bool, target: Target) {
    let Some(owner) = uuid(player) else { return };
    let now = moddedmc_api::tick_count();
    let mut all = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if sneaking {
        // The released handler clears the corners without resetting the tool range.
        if let Some(selection) = all.get_mut(&owner) {
            selection.first = None;
            selection.second = None;
            selection.prompt = None;
        }
        drop(all);
        sync_preview(world, player, owner);
        message(player, "Removed selection.");
        return;
    }
    let selection = tracked(&mut all, owner, world, player, now);
    if let (Some(first), Some(second)) = (selection.first, selection.second) {
        let Some(expected) = quill(player, slot) else {
            return;
        };
        let nonce = NEXT_PROMPT.fetch_add(1, Ordering::Relaxed);
        selection.prompt = Some(Prompt {
            nonce,
            slot,
            expected,
        });
        drop(all);
        if let Some(player) = player.as_player() {
            let (a, b) = bounds(first, second);
            show(&player, nonce, a, b);
        }
        return;
    }
    let pos = match target {
        Target::Block(pos) => pos,
        Target::Air => eye_ray(player)
            .map(|(eye, direction)| {
                Pos::from_coords(ray_point(eye, direction, f64::from(selection.range)))
            })
            .filter(|&pos| world.block_state(pos).is_some()),
    };
    let status = match pos {
        Some(pos) if selection.first.is_none() => {
            selection.first = Some(pos);
            "First position set."
        }
        Some(pos) => {
            selection.second = Some(pos);
            "Second position set."
        }
        None => "Select a loaded block.",
    };
    drop(all);
    sync_preview(world, player, owner);
    message(player, status);
}

fn gesture_input(world: World<'_>, player: Entity<'_>, id: &str, phase: u8) {
    if phase != ACTION_PRESSED || !player.may_build() {
        return;
    }
    let Some(slot) = player
        .player_selected_slot()
        .filter(|&slot| quill(player, slot).is_some())
    else {
        return;
    };
    if id == AIR_USE {
        let sneaking = player.flags() & moddedmc_api::abi::ENTITY_SNEAKING != 0;
        choose(world, player, slot, sneaking, Target::Air);
        return;
    }
    let step = match id {
        FARTHER | FRACTION => 1,
        NEARER => -1,
        _ => return,
    };
    let Some(owner) = uuid(player) else { return };
    let now = moddedmc_api::tick_count();
    let mut all = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let selection = tracked(&mut all, owner, world, player, now);
    let (Some(first), Some(second)) = (selection.first, selection.second) else {
        // For an integer range, the original truncates positive fractional
        // motion to zero, but a negative fraction reduces range by one.
        if id != FRACTION {
            selection.range = (selection.range + step).clamp(1, 100);
        }
        drop(all);
        sync_preview(world, player, owner);
        return;
    };
    let Some((eye, direction)) = eye_ray(player) else {
        return;
    };
    let Some((a, b)) = resize(first, second, eye, direction, step) else {
        return;
    };
    selection.first = Some(a);
    selection.second = Some(b);
    selection.prompt = None;
    drop(all);
    sync_preview(world, player, owner);
    message(
        player,
        &format!(
            "Schematic Size: {}x{}x{}",
            i64::from(b.x) - i64::from(a.x) + 1,
            i64::from(b.y) - i64::from(a.y) + 1,
            i64::from(b.z) - i64::from(a.z) + 1,
        ),
    );
}

fn holding_quill(player: Entity<'_>) -> bool {
    player
        .player_selected_slot()
        .and_then(|slot| player.player_inventory_item(slot))
        .as_deref()
        == Some(QUILL)
}

/// A preview neither creates nor extends the life of an authoritative
/// selection. Send the default hover capability for a real held Quill,
/// or the accepted same-world player corners if a session already exists.
fn sync_preview(world: World<'_>, player: Entity<'_>, owner: PlayerId) {
    if !quill_preview::available() {
        return;
    }
    let all = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if !holding_quill(player) {
        quill_preview::publish(world, player.id(), None);
        return;
    }
    let (first, second, range) = all
        .get(&owner)
        .filter(|selection| {
            selection.world == world.id()
                && selection.actor == player.id()
                && selection.expires > moddedmc_api::tick_count()
        })
        .map_or((None, None, DEFAULT_RANGE), |selection| {
            (selection.first, selection.second, selection.range)
        });
    let air = if first.is_none() {
        eye_ray(player).map(|(eye, look)| Pos::from_coords(ray_point(eye, look, f64::from(range))))
    } else {
        None
    };
    // The Host sends only a private packet synchronously; publish under the
    // same selection guard so an older frame cannot follow a newer clear.
    quill_preview::publish(
        world,
        player.id(),
        quill_preview::frame(first, second, range, air),
    );
}

/// Refresh only real held Quills, including the prospective cursor
/// before the first click. No saved selection, custody or world mutation.
pub(super) fn preview_tick(world: World<'_>, time: u64) {
    if !quill_preview::available() || !time.is_multiple_of(10) {
        return;
    }
    let Some(entities) = crate::ENTITIES.get() else {
        return;
    };
    for actor in entities.players(world) {
        let _ = entities.with_entity(world, actor, |player| {
            if holding_quill(player)
                && let Some(owner) = uuid(player)
            {
                sync_preview(world, player, owner);
            }
        });
    }
}

/// This is the released Quill's own collider trace, not the ordinary
/// use-item packet's short block hit (and not a ray through fluids or entities).
fn corner(ctx: &PreUseRay<'_>) -> Option<Pos> {
    let (from, direction) = eye_ray(ctx.player)?;
    let to = ray_point(from, direction, BLOCK_RANGE);
    let (mut pos, face) = match ctx.world.clip_colliders(from, to) {
        Some(hit) if hit.hit => (hit.block, hit.face),
        Some(_) => return None,
        None => ctx.block?,
    };
    let state = ctx.world.block_state(pos)?;
    if face <= 1
        && !moddedmc_api::content::state_properties::require()
            .ok()?
            .get(state)?
            .replaceable
    {
        pos.y = pos.y.checked_add(if face == 0 { -1 } else { 1 })?;
        ctx.world.block_state(pos)?;
    }
    Some(pos)
}

fn eye_ray(player: Entity<'_>) -> Option<([f64; 3], [f64; 3])> {
    let view = player.view()?;
    let mut eye = view.position;
    eye[1] += player.eye_height()?;
    let (sin_yaw, cos_yaw) = f64::from(view.yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch).to_radians().sin_cos();
    let direction = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
    eye.iter()
        .chain(&direction)
        .all(|coordinate| coordinate.is_finite())
        .then_some((eye, direction))
}

fn ray_point(from: [f64; 3], direction: [f64; 3], distance: f64) -> [f64; 3] {
    std::array::from_fn(|axis| from[axis] + direction[axis] * distance)
}

fn coords(pos: Pos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

fn position([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}

fn inside(point: [f64; 3], min: [f64; 3], max: [f64; 3]) -> bool {
    (0..3).all(|axis| point[axis] >= min[axis] && point[axis] < max[axis])
}

/// Find the first voxel-center membership transition in the released inflated box.
/// Selection from inside chooses the exit face; outside chooses the entry face.
fn face(min: [i32; 3], max: [i32; 3], eye: [f64; 3], direction: [f64; 3]) -> Option<u8> {
    let low = min.map(|coordinate| f64::from(coordinate) - FACE_MARGIN);
    let high = max.map(|coordinate| f64::from(coordinate) + 1.0 + FACE_MARGIN);
    let from_inside = inside(eye, low, high);
    let end = coords(Pos::from_coords(ray_point(eye, direction, FACE_RANGE)));
    let mut cell = coords(Pos::from_coords(eye));
    let changed =
        |cell: [i32; 3]| from_inside != inside(cell.map(|n| f64::from(n) + 0.5), low, high);
    let orient = |face| face ^ u8::from(from_inside);
    if changed(cell) {
        // This is possible only near an inflated edge, when the starting
        // voxel's center already lies on the other side of the predicate.
        let aim = std::array::from_fn::<_, 3, _>(|axis| f64::from(end[axis] - cell[axis]));
        return crate::kinetics::FACES
            .iter()
            .enumerate()
            .rev()
            .max_by(|(_, a), (_, b)| {
                let score = |normal: &[i32; 3]| -> f64 {
                    (0..3).map(|axis| aim[axis] * f64::from(normal[axis])).sum()
                };
                score(a).total_cmp(&score(b))
            })
            .map(|(face, _)| orient(face as u8));
    }
    let step = std::array::from_fn::<_, 3, _>(|axis| (end[axis] - cell[axis]).signum());
    // The release breaks simultaneous plane ties Z, then Y, then X.
    for _ in 0..200 {
        if cell == end {
            return None;
        }
        let crossing = std::array::from_fn::<_, 3, _>(|axis| {
            if cell[axis] == end[axis] || !direction[axis].is_finite() || direction[axis] == 0.0 {
                return f64::INFINITY;
            }
            let boundary = f64::from(cell[axis]) + f64::from(u8::from(step[axis] > 0));
            (boundary - eye[axis]) / direction[axis]
        });
        let [x, y, z] = crossing;
        let axis = if x < y && x < z {
            0
        } else if y < z {
            1
        } else {
            2
        };
        if !crossing[axis].is_finite() || crossing[axis] > FACE_RANGE {
            return None;
        }
        cell[axis] += step[axis];
        if changed(cell) {
            return Some(orient([4, 0, 2][axis] ^ u8::from(step[axis] < 0)));
        }
    }
    None
}

fn resize(
    first: Pos,
    second: Pos,
    eye: [f64; 3],
    direction: [f64; 3],
    step: i32,
) -> Option<(Pos, Pos)> {
    let (a, b) = bounds(first, second);
    let (mut min, mut max) = (coords(a), coords(b));
    let side = face(min, max, eye, direction)?;
    let axis = [1, 1, 2, 2, 0, 0][usize::from(side)];
    // The release reverses scroll from inside the *raw* corner box, not
    // inside the inflated face-selection box.
    let step = if inside(eye, min.map(f64::from), max.map(f64::from)) {
        -step
    } else {
        step
    };
    if side & 1 == 0 {
        min[axis] = min[axis].checked_sub(step)?.min(max[axis]);
    } else {
        max[axis] = max[axis].checked_add(step)?.max(min[axis]);
    }
    Some((position(min), position(max)))
}

fn show(player: &Player<'_>, nonce: u64, a: Pos, b: Pos) {
    let save = format!("{ACTION}{nonce}/save");
    let edit = format!("{ACTION}{nonce}/name");
    let local = format!("{ACTION}{nonce}/local");
    let title = "Schematic Name:";
    let (min, max) = bounds(a, b);
    let local_bounds = [coords(min), coords(max)].concat();
    let size = format!(
        "Schematic Size: {}x{}x{}",
        i64::from(b.x) - i64::from(a.x) + 1,
        i64::from(b.y) - i64::from(a.y) + 1,
        i64::from(b.z) - i64::from(a.z) + 1
    );
    player.show_menu(&Menu {
        title: title.into(),
        body: size.clone(),
        buttons: vec![
            MenuButton {
                label: "Save and Upload Immediately".into(),
                action: save.clone(),
                tooltip: size.clone(),
            },
            MenuButton {
                label: String::new(),
                action: "moddedmc:pack_screen".into(),
                tooltip: serde_json::json!({
                    "id": SCREEN,
                    "state": {
                        "title": title,
                        "current": size,
                        "initial": DEFAULT_NAME,
                        "hint": "Enter: Save and Upload Immediately",
                        "keyboard_rows": true,
                        "local_bounds": local_bounds,
                        "rows": [
                            {
                                "label": "Save and Upload Immediately", "action": save,
                                "typed": edit, "free_text": true, "close": true,
                                "local_file": true, "local_upload": true, "local_done": local,
                                "local_max": super::table::max_upload_bytes()
                            },{
                                "label": "Save Locally", "action": local, "local_file": true
                            }
                        ]
                    },
                    "actions": {(save): false, (edit.clone()): true, (local): false},
                    "free_text_actions": [edit]
                })
                .to_string(),
            },
        ],
    });
}

pub(crate) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op)) = action
        .strip_prefix(ACTION)
        .and_then(|text| text.split_once('/'))
    else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let local = op == "local";
    let name = if op == "save" || local {
        DEFAULT_NAME
    } else if let Some(name) = op.strip_prefix("name/") {
        let name = name.trim();
        if name.is_empty() { DEFAULT_NAME } else { name }
    } else {
        return;
    };
    if name.encode_utf16().count() > MAX_NAME || name.chars().any(char::is_control) {
        return;
    }
    let _ = player.with_entity_context(|world, entity| {
        let Some(owner) = uuid(entity) else { return };
        let (first, second, prompt) = {
            let mut all = SELECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(s) = all.get_mut(&owner).filter(|s| {
                s.world == world.id()
                    && s.actor == entity.id()
                    && s.expires > moddedmc_api::tick_count()
                    && s.prompt.as_ref().is_some_and(|p| p.nonce == nonce)
            }) else {
                return;
            };
            let (Some(first), Some(second), Some(prompt)) = (s.first, s.second, s.prompt.take())
            else {
                return;
            };
            (first, second, prompt)
        };
        if !entity.may_build()
            || entity.player_selected_slot() != Some(prompt.slot)
            || quill(entity, prompt.slot).as_deref() != Some(prompt.expected.as_slice())
        {
            return;
        }
        if local || print(world, entity, &prompt, first, second, name).is_some() {
            if let Some(saved) = SELECTIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_mut(&owner)
            {
                saved.first = None;
                saved.second = None;
            }
            sync_preview(world, entity, owner);
            if !local {
                message(entity, &format!("Saved as {name}"));
            }
        } else {
            message(
                entity,
                "This selection cannot be saved as an ordinary-block Schematic.",
            );
        }
    });
}

fn print(
    world: World<'_>,
    entity: Entity<'_>,
    prompt: &Prompt,
    first: Pos,
    second: Pos,
    name: &str,
) -> Option<()> {
    let content = crate::CONTENT.get()?;
    content
        .require_extension(WorldExtension::BlockEntities)
        .ok()?;
    let host = moddedmc_api::structure_cells::require().ok()?;
    let data = host.capture(world, first, second)?;
    let (min, max) = bounds(first, second);
    let (template, data) = Template::from_world(data, world, min)?;
    let entities = crate::ENTITIES.get()?;
    entities
        .require_extension(EntitiesExtension::Carriers)
        .ok()?;
    if !entities
        .entities_matching(
            world,
            [min.x, min.y, min.z].map(f64::from),
            [max.x, max.y, max.z].map(|n| f64::from(n) + 1.0),
            entity.id(),
            ENTITY_IS_PLAYER,
        )
        .is_empty()
    {
        return None;
    }
    // The player UI checks its own file before dispatching, but the server
    // must independently bound the authoritative template it actually issues.
    let mut compressed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut compressed, &data).ok()?;
    if compressed.finish().ok()?.len() > super::table::max_upload_bytes() {
        return None;
    }
    let payload = ByteArray::new(data.into_iter().map(u8::cast_signed).collect());
    let replacement = fastnbt::to_bytes(&nbt!({
        "id": SCHEMATIC, "count": 1_i32,
        "components": {"minecraft:custom_data": {KEY: {
            "Name": name, "Bounds": template.size, "Deployed": 0_i8, "Template": payload
        }}}
    }))
    .ok()?;
    player_transactions::require()
        .ok()?
        .compare(
            world,
            entity,
            &[SlotEdit {
                slot: prompt.slot,
                expected: &prompt.expected,
                replacement: &replacement,
            }],
            None,
        )
        .then_some(())
}

#[cfg(test)]
mod geometry_tests {
    use super::*;

    #[test]
    fn targets_the_entered_face_and_reverses_from_the_uninflated_inside() {
        let a = position([3, 0, 0]);
        let b = position([5, 2, 2]);
        let direction = [1.0, 0.0, 0.0];
        assert_eq!(
            resize(a, b, [-2.0, 1.0, 1.0], direction, 1),
            Some((position([2, 0, 0]), b))
        );
        assert_eq!(
            resize(a, b, [4.0, 1.0, 1.0], direction, 1),
            Some((a, position([4, 2, 2])))
        );
        assert_eq!(
            resize(a, b, [4.0, 1.0, 1.0], direction, 8),
            Some((a, position([3, 2, 2])))
        );
        assert_eq!(resize(a, b, [-2.0, 1.0, 1.0], [-1.0, 0.0, 0.0], 1), None);
    }
}
