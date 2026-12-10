use fastnbt::Value;
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::Pos,
    connectionless_player::{self, Action, Outcome, Pose},
    content,
    entities::{self, EntitiesExtension},
    stacks,
};

struct Probe;

const ID: [u8; 16] = *b"native-actor-001";
const NAME: &str = "ActorProbe";
const POS: Pos = Pos {
    x: 128,
    y: 151,
    z: 128,
};
const POSE: Pose = Pose {
    position: [128.5, 152.5, 128.5],
    yaw: 0.0,
    pitch: 90.0,
};

fn decode(raw: &[u8]) -> Option<Value> {
    fastnbt::from_bytes(raw).ok()
}

fn damage(raw: &[u8]) -> Option<i32> {
    let Value::Compound(stack) = decode(raw)? else {
        return None;
    };
    let Some(Value::Compound(components)) = stack.get("components") else {
        return Some(0);
    };
    match components.get("minecraft:damage") {
        Some(Value::Int(amount)) => Some(*amount),
        None => Some(0),
        _ => None,
    }
}

fn count(raw: &[u8]) -> Option<u32> {
    if raw.is_empty() {
        Some(0)
    } else {
        stacks::require().ok()?.info(raw).map(|info| info.count)
    }
}

fn item(raw: &[u8]) -> Option<String> {
    let Value::Compound(stack) = decode(raw)? else {
        return None;
    };
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    Some(id.clone())
}

fn run(tag: u64, command: &Command<'_>) -> Option<()> {
    let player = command.player.as_ref()?;
    player.with_entity_context(|world, real| {
        let entities = entities::require().ok()?;
        let hand = real.player_inventory_stack(0).unwrap_or_default();
        let before_players = entities.players(world);
        let actors = connectionless_player::require().ok()?;
        let mut actor = actors.create(world, ID, NAME)?;
        if actors.create(world, ID, NAME).is_some() || actors.create(world, [0; 16], NAME).is_some()
        {
            return None;
        }
        let players = entities.players(world);
        if players != before_players || players.contains(&0) {
            return None;
        }
        let nearby = || {
            entities.entities_in(
                world,
                [127.0, 149.0, 127.0],
                [130.0, 155.0, 130.0],
                real.id(),
            )
        };
        if nearby().into_iter().any(|id| {
            entities
                .with_entity(world, id, |entity| {
                    entity.registry_id() == "minecraft:player"
                })
                .unwrap_or(false)
        }) {
            return None;
        }
        let action = match tag {
            0 | 1 | 7 => Action::UseBlock {
                position: POS,
                face: 1,
                cursor: [0.5, 1.0, 0.5],
            },
            2 => Action::UseBlock {
                position: Pos { y: 152, ..POS },
                face: 1,
                cursor: [0.5, 0.5, 0.5],
            },
            3 | 5 => {
                let kind = if tag == 3 {
                    "minecraft:sheep"
                } else {
                    "minecraft:zombie"
                };
                let target = nearby().into_iter().find(|&id| {
                    entities
                        .with_entity(world, id, |entity| entity.registry_id() == kind)
                        .unwrap_or(false)
                })?;
                if tag == 3 {
                    Action::Interact(target)
                } else {
                    Action::Attack(target)
                }
            }
            4 => Action::PunchBlock {
                position: POS,
                face: 1,
                ticks: 1,
            },
            6 => Action::UseItem,
            _ => return None,
        };
        let mut result = actor.perform(world, POSE, &hand, action)?;
        if tag == 4 {
            // A real survival pickaxe needs more than one tick on stone.
            if result.outcome != Outcome::Pass
                || damage(&result.hand) != damage(&hand)
                || !result.overflow.is_empty()
            {
                return None;
            }
            result = actor.perform(
                world,
                POSE,
                &result.hand,
                Action::PunchBlock {
                    position: POS,
                    face: 1,
                    ticks: 100,
                },
            )?;
        }
        if result.outcome != Outcome::Applied {
            return None;
        }
        match tag {
            0..=2 => {
                if count(&result.hand)? + 1 != count(&hand)? {
                    return None;
                }
            }
            3 => {
                if damage(&result.hand)? != damage(&hand)? + 1
                    || !result
                        .overflow
                        .iter()
                        .any(|stack| item(stack).is_some_and(|id| id.ends_with("_wool")))
                {
                    return None;
                }
            }
            4 => {
                if damage(&result.hand)? != damage(&hand)? + 1
                    || !result
                        .overflow
                        .iter()
                        .any(|stack| item(stack).as_deref() == Some("minecraft:cobblestone"))
                {
                    return None;
                }
            }
            5 => {
                if damage(&result.hand)? != damage(&hand)? + 1
                    || !result
                        .overflow
                        .iter()
                        .any(|stack| item(stack).as_deref() == Some("minecraft:diamond"))
                {
                    return None;
                }
                // The scenario gives a one-health adult zombie. Native kill
                // credit grants XP; no simulated/online player may be added.
                if result.experience == 0 {
                    return None;
                }
            }
            6 => {
                if item(&result.hand).as_deref() != Some("minecraft:water_bucket") {
                    return None;
                }
            }
            7 => {
                if !result.hand.is_empty() || !result.overflow.is_empty() {
                    return None;
                }
            }
            _ => return None,
        }
        if entities.players(world) != before_players {
            return None;
        }
        drop(actor);
        let _recreated = actors.create(world, ID, NAME)?;
        moddedmc_api::info(&format!(
            "connectionless fixture action {tag} passed, xp {}, overflow {}",
            result.experience,
            result.overflow.len()
        ));
        Some(())
    })?
}

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        connectionless_player::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Players)?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        stacks::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        for (tag, name) in [
            "place", "plant", "bonemeal", "shear", "mine", "attack", "bucket", "lever",
        ]
        .into_iter()
        .enumerate()
        {
            reg.add_command(
                &format!("actor_probe_{name}"),
                "Exercise a native detached survival actor",
                tag as u64,
            )?;
        }
        moddedmc_api::info("abi_connectionless_player ready");
        Ok(())
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if run(tag, &command).is_some() {
            1
        } else {
            moddedmc_api::error(&format!("connectionless fixture action {tag} failed"));
            0
        }
    }
}

moddedmc_api::export_mod!(Probe, id = "abi_connectionless_player");
