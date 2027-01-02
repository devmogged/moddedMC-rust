//! Headless player for scenario tests. Joins an offline-mode server, keeps the
//! connection alive, prints chat it receives, and runs steps read from stdin:
//!   cmd <command without slash>
//!   menu-cmd <command>    replace {menu} with the currently open container ID
//!   menu-mark             locally mark the actual open ordinary menu and full contents
//!   menu-mark closed      locally mark the observed generation with no ordinary menu open
//!   expect inventory-within <seconds> menu-after <slots>  await a newer actual complete menu
//!   expect inventory-within <seconds> slot <i> <item> <count> container-wire <i> <item> <count>
//!       Observe a received chest-owned wire component entry, not a persisted slot index.
//!   stonecut <output> <count>  select a visible stonecutter result for the current input
//!   use <x> <y> <z>        right-click the top face of a block with the main hand
//!   break <x> <y> <z>      start digging the block (instant in Creative)
//!   click <action-id>      press a dialog button whose action is a custom click
//!   click-match <prefix> <suffix>  press the unique matching action in the latest dialog
//!   use-display <x> <y> <z> [state | (offset|local) <dx> <dy> <dz>]  use a display by state, translation or rotating local offset
//!   action <id> <pressed|held|released>  send a companion semantic action
//!   rig-bone <name> <x> <y> <z> [count]  report a mounted rig's world-space bone
//!   bytes                 report cumulative TCP payload bytes with `MODDEDMC_BOT_BENCH` set
//!   quit
//! Usage: moddedmc-bot <host:port> <name>

mod actions;
mod attributes;
mod bot;
mod capture;
mod collision;
mod compact_chunk;
mod compact_chunk_v5;
mod controls;
mod entities;
mod fluids;
mod inventory;
mod movement;
mod particles;
mod stonecutting;
mod terrain;
mod vehicles;
mod world_mesh;
mod worn_cargo;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use pumpkin_data::{
    BlockDirection,
    packet::{
        CURRENT_MC_VERSION,
        clientbound::play::{
            BOSS_EVENT, CHUNK_BATCH_FINISHED, CUSTOM_PAYLOAD, RESPAWN, SOUND, SOUND_ENTITY,
            STOP_SOUND,
        },
    },
    sound::Sound,
};
use pumpkin_protocol::{
    ServerPacket,
    codec::var_int::VarInt,
    java::{
        client::play::{
            CAcknowledgeBlockChange, CKeepAlive, CPlayShowDialog, CPlayerPosition,
            CSystemChatMessage,
        },
        packet_encoder::TCPNetworkEncoder,
        server::play::{
            SChatCommand, SChunkBatch, SCustomClickAction, SCustomPayload, SKeepAlive,
            SPlayerAction, SPlayerLoaded, SUseItem, SUseItemOn, Status,
        },
    },
    packet::MultiVersionJavaPacket,
};
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use tokio::{
    io::{AsyncBufReadExt, BufReader, BufWriter},
    sync::Mutex,
};

type Writer = Arc<Mutex<TCPNetworkEncoder<BufWriter<bot::JavaWriteHalf>>>>;
const SCREEN_CHANNEL: &str = "moddedmc:pack_screen";
const NATIVE_SCREEN_CHANNEL: &str = "moddedmc:native_screen";
#[derive(Default)]
struct MenuState {
    dialog: Vec<DialogButton>,
    screen: Option<serde_json::Value>,
}

#[expect(
    clippy::print_stdout,
    reason = "the bot reports to the scenario runner on stdout"
)]
#[tokio::main]
#[expect(clippy::too_many_lines, reason = "top-level scenario command dispatch")]
async fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, addr, name] = args.as_slice() else {
        return Err("usage: moddedmc-bot <host:port> <name>".into());
    };
    let join_started = Instant::now();
    let bot = bot::HeadlessBot::connect_and_join(addr, name).await?;
    let traffic = bot.traffic;
    if let Some(traffic) = &traffic {
        println!(
            "[bot] join {}",
            serde_json::json!({
                "name": name, "seconds": join_started.elapsed().as_secs_f64(),
                "tcp_bytes": traffic.bytes(), "resource_pack_bytes": traffic.resource_pack_bytes()
            })
        );
    }
    println!("[bot] joined as {name} at {:?}", bot.player.position);
    let writer: Writer = Arc::new(Mutex::new(bot.writer));
    let player = Arc::new(Mutex::new(bot.player));
    let actions = Arc::new(Mutex::new(bot.actions));
    let menus = Arc::new(Mutex::new(MenuState::default()));
    let mut last_action: Option<String> = None;

    let harness = std::env::var_os("MODDEDMC_BOT_HARNESS").is_some();
    if !harness {
        tokio::spawn(movement::realtime(
            player.clone(),
            writer.clone(),
            actions.clone(),
        ));
    }

    tokio::spawn(pump(
        bot.reader,
        writer.clone(),
        player.clone(),
        harness,
        bot.capture,
        Arc::clone(&actions),
        Arc::clone(&menus),
        bot.name,
        traffic.clone(),
    ));

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut world_actions = WorldActions::default();
    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim();
        // Any whitespace separates the action, as the harness parser accepts it.
        let (verb, rest) = line
            .split_once(char::is_whitespace)
            .map_or((line, ""), |(verb, rest)| (verb, rest.trim_start()));
        let result = match verb {
            "bytes" => traffic.as_ref().map_or_else(
                || Err("enable MODDEDMC_BOT_BENCH to read the byte count".into()),
                |traffic| {
                    let play = traffic.play_snapshot();
                    println!(
                        "[bot] traffic {}",
                        serde_json::json!({
                            "name": name, "elapsed_seconds": join_started.elapsed().as_secs_f64(),
                            "play_frames": play.packets,
                            "custom_payload_channels": play.custom_payload_channels,
                            "second_wire_bytes": play.second_bytes
                        })
                    );
                    println!("[bot] bytes received: {}", traffic.bytes());
                    Ok(())
                },
            ),
            "cmd" => send(&writer, &SChatCommand { command: rest }).await,
            "menu-cmd" => {
                let command = actions.lock().await.menu_command(rest);
                match command {
                    Ok(command) => send(&writer, &SChatCommand { command: &command }).await,
                    Err(error) => Err(error),
                }
            }
            "menu-mark" if rest.is_empty() => actions
                .lock()
                .await
                .mark_menu()
                .map(|mark| println!("[bot] menu mark ok {mark}")),
            "menu-mark" if rest == "closed" => actions
                .lock()
                .await
                .mark_closed_menu()
                .map(|mark| println!("[bot] menu mark ok {mark}")),
            "action" => companion_action(&writer, rest).await,
            "worn-cargo-open" => worn_cargo_open(&writer, &actions, rest).await,
            "worn-cargo-stale-base-close"
            | "worn-cargo-stale-pickup"
            | "worn-cargo-recipe-book"
            | "recipe-book-arm"
            | "recipe-book-place"
                if harness && actions::harness_inventory_command(verb, rest) =>
            {
                actions::perform(&actions, &player, &writer, verb, rest).await
            }
            "rig-bone" => {
                let mount = player.lock().await.vehicle;
                rig_bone(&writer, mount, rest).await
            }
            "screen-enable" => {
                send(
                    &writer,
                    &SCustomPayload {
                        channel: SCREEN_CHANNEL,
                        data: &[1, 0],
                    },
                )
                .await
            }
            "catalogue-insert-enable" if harness && rest.is_empty() => {
                catalogue_insert_enable(&writer, &actions).await
            }
            "catalogue-insert" if harness => {
                let data = actions.lock().await.catalogue_insert_input(rest);
                match data {
                    Ok(data) => {
                        send(
                            &writer,
                            &SCustomPayload {
                                channel: NATIVE_SCREEN_CHANNEL,
                                data: &data,
                            },
                        )
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            "physical-search-enable" if harness && rest.is_empty() => {
                send(
                    &writer,
                    &SCustomPayload {
                        channel: NATIVE_SCREEN_CHANNEL,
                        data: &[1, 25],
                    },
                )
                .await
            }
            "physical-search" if harness => match serde_json::from_str::<String>(rest) {
                Ok(text) => {
                    let data = actions.lock().await.physical_search_input(&text);
                    match data {
                        Ok(data) => {
                            send(
                                &writer,
                                &SCustomPayload {
                                    channel: NATIVE_SCREEN_CHANNEL,
                                    data: &data,
                                },
                            )
                            .await
                        }
                        Err(error) => Err(error),
                    }
                }
                Err(_) => Err("physical-search requires one JSON string".into()),
            },
            "screen-click" => {
                let screen = menus.lock().await.screen.clone();
                screen_click(&writer, screen.as_ref(), rest).await
            }
            "screen-upload" if harness => {
                let screen = menus.lock().await.screen.clone();
                screen_upload(&writer, screen.as_ref(), rest).await
            }
            "screen-close" => {
                let screen = menus.lock().await.screen.clone();
                screen_close(&writer, screen.as_ref()).await
            }
            "use" | "place" | "use-item" | "release-item" | "break" | "dig" | "swap-hands"
            | "drop-item" => world_actions.perform(&player, &writer, verb, rest).await,
            "click" => {
                send(
                    &writer,
                    &SCustomClickAction {
                        action_id: rest,
                        payload: None,
                    },
                )
                .await
            }
            "click-match" | "click-label" | "click-find" | "click-replay" => {
                let matched = if verb == "click-replay" {
                    last_action
                        .clone()
                        .ok_or_else(|| "no previous dialog action".into())
                } else {
                    let menus = menus.lock().await;
                    let buttons = &menus.dialog;
                    if verb == "click-match" {
                        match_dialog_action(buttons, rest)
                    } else {
                        match_dialog_label(buttons, rest).or_else(|error| {
                            if verb == "click-find" && error == "no matching dialog label" {
                                match_dialog_label(buttons, "Next page")
                            } else {
                                Err(error)
                            }
                        })
                    }
                };
                match matched {
                    Ok(action) => {
                        println!("[bot] matched dialog action: {action}");
                        last_action = Some(action.clone());
                        send(
                            &writer,
                            &SCustomClickAction {
                                action_id: &action,
                                payload: None,
                            },
                        )
                        .await
                    }
                    Err(error) => Err(error),
                }
            }
            "look" | "look-at" | "hotbar" | "attack" | "attack-current" | "attack-dragon-part"
            | "interact" | "use-entity" | "inventory-click" | "inventory-close" | "stonecut"
            | "respawn" | "use-display" => {
                actions::perform(&actions, &player, &writer, verb, rest).await
            }
            "move" if harness => actions::perform(&actions, &player, &writer, verb, rest).await,
            "physics" if harness && rest == "on" => {
                Err("use physics manual in a frozen harness scenario".into())
            }
            "physics" => player.lock().await.set_mode(rest),
            "glide" if rest.is_empty() => movement::control(&player, &writer, verb, rest).await,
            "input" | "fly" => movement::control(&player, &writer, verb, rest).await,
            "physics-tick" => manual_ticks(&player, &writer, &actions, rest).await,
            "particles-clear" if rest.is_empty() => {
                player.lock().await.particles.clear();
                Ok(())
            }
            "expect" if let Some(particle) = rest.strip_prefix("particle ") => player
                .lock()
                .await
                .particles
                .check(particle)
                .map(|count| println!("[bot] expect particle ok {particle} ({count} packets)")),
            "expect" if let Some(assertion) = rest.strip_prefix("inventory-within ") => {
                expect_within(assertion, "inventory", async |check| {
                    actions.lock().await.check_inventory(check)
                })
                .await
                .map(|(_, result)| println!("[bot] expect inventory ok {result}"))
            }
            "expect" if let Some(assertion) = rest.strip_prefix("entity-within ") => {
                expect_within(assertion, "entity", async |check| {
                    player.lock().await.check_entity(check)
                })
                .await
                .map(|(entity, count)| {
                    println!("[bot] expect entity ok {entity} ({count} visible)");
                })
            }
            "expect" if let Some(assertion) = rest.strip_prefix("world-mesh-within ") => {
                expect_within(assertion, "world-mesh", async |check| {
                    player.lock().await.world_meshes.check(check)
                })
                .await
                .map(|(check, ())| println!("[bot] expect world mesh ok {check}"))
            }
            "expect" if let Some(assertion) = rest.strip_prefix("world-mesh ") => player
                .lock()
                .await
                .world_meshes
                .check(assertion)
                .map(|()| println!("[bot] expect world mesh ok {assertion}")),
            "expect"
                if rest.starts_with("slot ")
                    || rest.starts_with("menu ")
                    || rest.starts_with("cursor ")
                    || rest.starts_with("item ")
                    || rest.starts_with("tracker ") =>
            {
                actions
                    .lock()
                    .await
                    .check_inventory(rest)
                    .map(|result| println!("[bot] expect inventory ok {result}"))
            }
            "expect" if let Some(vehicle) = rest.strip_prefix("riding ") => {
                let player = player.lock().await;
                player
                    .check_vehicle(vehicle)
                    .map(|()| println!("[bot] expect riding ok {vehicle}"))
            }
            "expect" if let Some(entity) = rest.strip_prefix("entity ") => player
                .lock()
                .await
                .check_entity(entity)
                .map(|count| println!("[bot] expect entity ok {entity} ({count} visible)")),
            "expect" if let Some(assertion) = rest.strip_prefix("block-within ") => {
                expect_within(assertion, "block", async |check| {
                    player.lock().await.check_block(check)
                })
                .await
                .map(|(_, actual)| println!("[bot] expect block ok {actual}"))
            }
            "expect" if let Some(block) = rest.strip_prefix("block ") => player
                .lock()
                .await
                .check_block(block)
                .map(|actual| println!("[bot] expect block ok {actual}")),
            "expect" => player
                .lock()
                .await
                .check(rest)
                .map(|(kind, actual)| println!("[bot] expect {kind} ok {actual:?}")),
            "quit" => break,
            _ => Err(format!("unknown step: {line}")),
        };
        match result {
            Ok(()) => println!("[bot] did: {line}"),
            Err(error) => println!("[bot] error: {error}"),
        }
    }
    Ok(())
}

async fn expect_within<'a, T>(
    args: &'a str,
    kind: &str,
    mut check: impl AsyncFnMut(&'a str) -> Result<T, String>,
) -> Result<(&'a str, T), String> {
    let (seconds, assertion) = args
        .split_once(' ')
        .ok_or_else(|| format!("{kind}-within requires seconds and an assertion"))?;
    let seconds = seconds
        .parse::<u64>()
        .ok()
        .filter(|seconds| (1..=120).contains(seconds))
        .ok_or_else(|| format!("{kind}-within requires 1 to 120 seconds"))?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        match check(assertion).await {
            Ok(result) => return Ok((assertion, result)),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// Opt into the existing ordinary search and insertion protocol before a
/// paid menu is opened. No virtual panel or synthetic inventory state.
async fn catalogue_insert_enable(
    writer: &Writer,
    actions: &Mutex<actions::State>,
) -> Result<(), String> {
    actions.lock().await.enable_catalogue_insert()?;
    for data in [[1, 0], [1, 7], [1, 14]] {
        send(
            writer,
            &SCustomPayload {
                channel: NATIVE_SCREEN_CHANNEL,
                data: &data,
            },
        )
        .await?;
    }
    Ok(())
}

/// Explicitly negotiate the real worn menu as a test client. No generic
/// `OPEN_SCREEN` or inventory prediction is fabricated.
async fn worn_cargo_open(
    writer: &Writer,
    actions: &Mutex<actions::State>,
    args: &str,
) -> Result<(), String> {
    let parts: Vec<_> = args.split_whitespace().collect();
    let [item, action] = parts.as_slice() else {
        return Err("expected worn-cargo-open logical-item action-id".into());
    };
    actions.lock().await.prepare_worn(item)?;
    let result = async {
        send(
            writer,
            &SCustomPayload {
                channel: worn_cargo::CHANNEL,
                data: &worn_cargo::HELLO,
            },
        )
        .await?;
        companion_action(writer, &format!("{action} pressed")).await
    }
    .await;
    if result.is_err() {
        actions.lock().await.clear_worn_request();
    }
    result
}

/// Exercise the same semantic action packet as the companion, including its play-channel hello.
async fn companion_action(writer: &Writer, args: &str) -> Result<(), String> {
    let (id, phase) = args
        .split_once(char::is_whitespace)
        .map(|(id, phase)| (id, phase.trim()))
        .ok_or("expected action ID and phase")?;
    let phase = match phase {
        "pressed" => 1,
        "held" => 2,
        "released" => 4,
        _ => return Err("invalid action phase".into()),
    };
    if id.is_empty() || id.len() > 128 || id.contains(char::is_whitespace) {
        return Err("invalid action ID".into());
    }
    let id_len = u8::try_from(id.len()).map_err(|_| "invalid action ID length")?;
    let channel = "moddedmc:player_actions";
    send(
        writer,
        &SCustomPayload {
            channel,
            data: &[1, 0],
        },
    )
    .await?;
    let mut data = vec![1, 2, phase, id_len];
    data.extend_from_slice(id.as_bytes());
    send(
        writer,
        &SCustomPayload {
            channel,
            data: &data,
        },
    )
    .await
}

async fn rig_bone(writer: &Writer, mount: Option<i32>, args: &str) -> Result<(), String> {
    let id = mount.ok_or("not riding a vehicle")?;
    let fields: Vec<_> = args.split_whitespace().collect();
    if !(4..=5).contains(&fields.len()) {
        return Err("expected bone name, x y z, optional repeat count".into());
    }
    let name = fields[0];
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
    {
        return Err("invalid bone name".into());
    }
    let count = fields
        .get(4)
        .map_or(Ok(1), |n| n.parse::<u8>())
        .map_err(|_| "invalid repeat count")?;
    if !(1..=60).contains(&count) {
        return Err("repeat count must be 1–60".into());
    }
    let mut data = vec![1, 6];
    data.extend_from_slice(&id.to_be_bytes());
    data.push(u8::try_from(name.len()).map_err(|_| "invalid bone name length")?);
    data.extend_from_slice(name.as_bytes());
    for field in &fields[1..4] {
        let coordinate = field.parse::<f64>().map_err(|_| "invalid coordinate")?;
        data.extend_from_slice(&coordinate.to_be_bytes());
    }
    let channel = "moddedmc:player_actions";
    send(
        writer,
        &SCustomPayload {
            channel,
            data: &[1, 0],
        },
    )
    .await?;
    for i in 0..count {
        if i > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        send(
            writer,
            &SCustomPayload {
                channel,
                data: &data,
            },
        )
        .await?;
    }
    Ok(())
}

async fn screen_click(
    writer: &Writer,
    screen: Option<&serde_json::Value>,
    args: &str,
) -> Result<(), String> {
    let screen = screen.ok_or("no standalone screen")?;
    let (field, text) = args.split_once(' ').unwrap_or((args, ""));
    let action = screen["state"][field]
        .as_str()
        .ok_or("no matching screen action field")?;
    let token = screen["token"].as_str().ok_or("missing screen token")?;
    let mut data = vec![1, 2];
    data.extend_from_slice(
        &serde_json::to_vec(&serde_json::json!({"token": token, "action": action, "text": text}))
            .map_err(|e| e.to_string())?,
    );
    send(
        writer,
        &SCustomPayload {
            channel: SCREEN_CHANNEL,
            data: &data,
        },
    )
    .await
}

// Test-only equivalent of the companion's authenticated schematic-file upload.
const MAX_SCREEN_FIXTURE_BYTES: usize = 64 * 1024;

fn screen_upload_packets(
    screen: Option<&serde_json::Value>,
    args: &str,
) -> Result<Vec<Vec<u8>>, String> {
    let screen = screen.ok_or("no standalone screen")?;
    if screen["id"].as_str() != Some("create:schematic_table_files") {
        return Err("screen upload requires the live Schematic Table".into());
    }
    let token_text = screen["token"].as_str().ok_or("missing screen token")?;
    let token: u64 = token_text.parse().map_err(|_| "invalid screen token")?;
    if token.to_string() != token_text {
        return Err("noncanonical screen token".into());
    }
    let upload = screen["upload"]
        .as_object()
        .ok_or("missing upload declaration")?;
    let action = upload
        .get("action")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing schematic upload action")?;
    let nonce = action
        .strip_prefix("create:schematic_table/")
        .and_then(|value| value.strip_suffix("/load"))
        .ok_or("invalid schematic upload action")?;
    let nonce_value: u64 = nonce
        .parse()
        .map_err(|_| "invalid schematic upload ticket")?;
    if nonce_value.to_string() != nonce {
        return Err("noncanonical schematic upload ticket".into());
    }
    let limit = upload
        .get("max_bytes")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("missing upload limit")?;
    let part = upload
        .get("part_bytes")
        .and_then(serde_json::Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or("missing upload part limit")?;
    if !(1..=256 * 1024).contains(&limit) || !(1..=32_000).contains(&part) {
        return Err("invalid declared upload bounds".into());
    }
    let (filename, hex) = args.split_once(' ').ok_or("expected named fixture bytes")?;
    if filename.len() > 100
        || filename
            .rsplit_once('.')
            .is_none_or(|(_, extension)| extension != "nbt")
        || filename.starts_with('.')
        || !filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        || hex.is_empty()
        || !hex.len().is_multiple_of(2)
        || hex.len() / 2 > limit.min(MAX_SCREEN_FIXTURE_BYTES)
    {
        return Err("invalid bounded named schematic fixture".into());
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().as_chunks::<2>().0 {
        let (Some(high), Some(low)) = (digit(pair[0]), digit(pair[1])) else {
            return Err("invalid exact fixture hex".into());
        };
        bytes.push(high << 4 | low);
    }
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Err("expected compressed schematic fixture".into());
    }
    let size = u32::try_from(bytes.len()).map_err(|_| "fixture exceeds upload range")?;
    let mut start = vec![1, 4];
    start.extend_from_slice(&token.to_be_bytes());
    start.extend_from_slice(&size.to_be_bytes());
    start.extend_from_slice(filename.as_bytes());
    let mut packets = vec![start];
    for chunk in bytes.chunks(part) {
        let mut data = vec![1, 5];
        data.extend_from_slice(&token.to_be_bytes());
        data.extend_from_slice(chunk);
        packets.push(data);
    }
    Ok(packets)
}

async fn screen_upload(
    writer: &Writer,
    screen: Option<&serde_json::Value>,
    args: &str,
) -> Result<(), String> {
    for data in screen_upload_packets(screen, args)? {
        send(
            writer,
            &SCustomPayload {
                channel: SCREEN_CHANNEL,
                data: &data,
            },
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod schematic_upload_tests {
    use super::screen_upload_packets;
    use serde_json::json;

    #[test]
    fn upload_uses_live_token_and_exact_signed_chunk_bounds() -> Result<(), String> {
        let screen = json!({"id":"create:schematic_table_files","token":"42",
            "upload":{"action":"create:schematic_table/1/load","max_bytes":6,"part_bytes":2}});
        let packets = screen_upload_packets(Some(&screen), "paid.nbt 1f8b010203")?;
        assert_eq!(
            packets,
            vec![
                vec![
                    1, 4, 0, 0, 0, 0, 0, 0, 0, 42, 0, 0, 0, 5, b'p', b'a', b'i', b'd', b'.', b'n',
                    b'b', b't'
                ],
                vec![1, 5, 0, 0, 0, 0, 0, 0, 0, 42, 0x1f, 0x8b],
                vec![1, 5, 0, 0, 0, 0, 0, 0, 0, 42, 1, 2],
                vec![1, 5, 0, 0, 0, 0, 0, 0, 0, 42, 3],
            ]
        );
        for args in [
            "../paid.nbt 1f8b",
            ".paid.nbt 1f8b",
            "paid.txt 1f8b",
            "paid.NBT 1f8b",
            "paid.nbt 1f8b0102030405",
            "paid.nbt 1f8",
            "paid.nbt 1fgg",
            "paid.nbt 0000",
        ] {
            assert!(screen_upload_packets(Some(&screen), args).is_err());
        }
        assert!(screen_upload_packets(None, "paid.nbt 1f8b").is_err());
        for (key, value) in [
            ("token", json!("042")),
            ("id", json!("create:another_screen")),
            (
                "upload",
                json!({"action":"create:schematic_table/1/load","max_bytes":6,"part_bytes":0}),
            ),
            (
                "upload",
                json!({"action":"other:schematic_table/1/load","max_bytes":6,"part_bytes":2}),
            ),
        ] {
            let mut invalid = screen.clone();
            invalid[key] = value;
            assert!(screen_upload_packets(Some(&invalid), "paid.nbt 1f8b").is_err());
        }
        Ok(())
    }
}

async fn screen_close(writer: &Writer, screen: Option<&serde_json::Value>) -> Result<(), String> {
    let token = screen
        .and_then(|screen| screen["token"].as_str())
        .ok_or("missing screen token")?;
    let mut data = vec![1, 3];
    data.extend_from_slice(
        &serde_json::to_vec(&serde_json::json!({"token": token})).map_err(|e| e.to_string())?,
    );
    send(
        writer,
        &SCustomPayload {
            channel: SCREEN_CHANNEL,
            data: &data,
        },
    )
    .await
}

/// Answers keep-alives and teleports and prints what scenarios check (chat, dialogs).
#[expect(
    clippy::print_stdout,
    reason = "the bot reports to the scenario runner on stdout"
)]
#[expect(clippy::too_many_lines, reason = "single packet dispatch loop")]
#[expect(clippy::too_many_arguments, reason = "owned connection state")]
async fn pump(
    mut reader: bot::Reader,
    writer: Writer,
    player: Arc<Mutex<movement::Player>>,
    harness: bool,
    mut capture: Option<capture::Capture>,
    actions: Arc<Mutex<actions::State>>,
    menus: Arc<Mutex<MenuState>>,
    name: String,
    traffic: Option<Arc<bot::Traffic>>,
) {
    let keep_alive_id = CKeepAlive::to_id(CURRENT_MC_VERSION);
    let position_id = CPlayerPosition::to_id(CURRENT_MC_VERSION);
    let system_chat = CSystemChatMessage::to_id(CURRENT_MC_VERSION);
    let show_dialog = CPlayShowDialog::to_id(CURRENT_MC_VERSION);
    let ack = CAcknowledgeBlockChange::to_id(CURRENT_MC_VERSION);
    let trace = std::env::var_os("MODDEDMC_BOT_TRACE").is_some();
    let mut awaiting_load = false;
    loop {
        let frame_start = traffic.as_ref().map_or(0, |traffic| traffic.bytes());
        let packet = match reader.get_raw_packet().await {
            Ok(packet) => packet,
            Err(error) => {
                println!("[bot] disconnected: {error}");
                std::process::exit(2);
            }
        };
        if let Some(traffic) = &traffic {
            traffic.record_play_frame(&packet, frame_start);
        }
        if let Some(capture) = &mut capture {
            match capture.receive(&packet).await {
                Ok(Some(marker)) => {
                    println!("[bot] {marker}");
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    println!("[bot] error: {error}");
                    std::process::exit(2);
                }
            }
        }
        let observed_actions = actions.lock().await.observe(packet.id, &packet.payload);
        if let Err(error) = observed_actions {
            println!("[bot] error: {error}");
            std::process::exit(2);
        }
        let observed = player.lock().await.observe(&packet);
        if let Err(error) = observed {
            println!("[bot] error: {error}");
            std::process::exit(2);
        }
        let mut payload = &packet.payload[..];
        if packet.id == keep_alive_id {
            let Some(id) = payload.get(..8).and_then(|b| b.try_into().ok()) else {
                continue;
            };
            let reply = SKeepAlive {
                keep_alive_id: i64::from_be_bytes(id),
            };
            let _ = send(&writer, &reply).await;
        } else if packet.id == CHUNK_BATCH_FINISHED.0 {
            let _ = send(
                &writer,
                &SChunkBatch {
                    chunks_per_tick: 9.0,
                },
            )
            .await;
        } else if packet.id == RESPAWN.0 {
            player.lock().await.world_meshes.clear();
            awaiting_load = true;
        } else if packet.id == position_id {
            match CPlayerPosition::read(&mut payload, &CURRENT_MC_VERSION) {
                Ok(teleport) => {
                    let mut writer = writer.lock().await;
                    let confirm = player.lock().await.teleport(&teleport);
                    let _ = bot::send_framed_packet(&mut *writer, &confirm).await;
                    if awaiting_load {
                        let _ = bot::send_framed_packet(&mut *writer, &SPlayerLoaded).await;
                        awaiting_load = false;
                    }
                    println!("[bot] teleported to {:?}", confirm.position);
                }
                Err(error) => println!("[bot] error: bad teleport packet: {error}"),
            }
        } else if harness && packet.id == ack {
            use pumpkin_protocol::ser::NetworkReadExt as _;
            if let Ok(sequence) = payload.get_var_int() {
                println!("[bot] block ack {}", sequence.0);
            }
        } else if packet.id == system_chat {
            println!("[bot] chat: {}", printable_text(&packet.payload));
        } else if packet.id == show_dialog {
            match dialog_buttons(&packet.payload) {
                Ok(buttons) => {
                    for button in &buttons {
                        println!("[bot] dialog button: {} -> {}", button.label, button.id);
                    }
                    let mut menus = menus.lock().await;
                    menus.dialog = buttons;
                    menus.screen = None;
                }
                Err(error) => {
                    menus.lock().await.dialog.clear();
                    println!("[bot] error: bad dialog packet: {error}");
                }
            }
            println!("[bot] dialog: {}", printable_text(&packet.payload));
        } else if packet.id == CUSTOM_PAYLOAD.0 {
            use pumpkin_protocol::ser::NetworkReadSliceExt as _;
            let channel = payload.get_str_borrowed().ok();
            if channel == Some("moddedmc:entity_teleport") {
                let player = player.lock().await;
                if let Err(error) = log_entity_teleport(payload, &player.entities) {
                    println!("[bot] error: bad entity teleport packet: {error}");
                }
            } else if channel == Some(worn_cargo::CHANNEL) {
                // Drop the connection state lock before sending the ACK: the
                // writer also serves regular inventory clicks and keepalive.
                let result = actions.lock().await.worn_payload(payload);
                match result {
                    Ok(Some(data)) => {
                        if let Err(error) = send(
                            &writer,
                            &SCustomPayload {
                                channel: worn_cargo::CHANNEL,
                                data: &data,
                            },
                        )
                        .await
                        {
                            println!("[bot] error: worn cargo response: {error}");
                        }
                    }
                    Ok(None) => {}
                    Err(error) => println!("[bot] error: bad worn cargo packet: {error}"),
                }
            } else if channel == Some(NATIVE_SCREEN_CHANNEL) {
                if payload.starts_with(&[1, 5]) || payload.starts_with(&[1, 15]) {
                    let observed = actions.lock().await.observe_catalogue_insert(payload);
                    match observed {
                        Ok(true) => println!("[bot] catalogue insertion ready"),
                        Ok(false) => {}
                        Err(error) => println!("[bot] error: catalogue insertion open: {error}"),
                    }
                } else {
                    let observed = actions.lock().await.observe_physical_search(payload);
                    match observed {
                        Ok(true) => println!("[bot] physical search ready"),
                        Ok(false) => {}
                        Err(error) => println!("[bot] error: physical search open: {error}"),
                    }
                }
            } else if channel == Some(SCREEN_CHANNEL)
                && let Some(body) = payload.strip_prefix(&[1, 1])
                && let Ok(screen) = serde_json::from_slice::<serde_json::Value>(body)
            {
                println!("[bot] screen: {screen}");
                let mut menus = menus.lock().await;
                menus.dialog.clear();
                menus.screen = Some(screen);
            } else if channel == Some("moddedmc:custom_particles")
                && let Ok(particle) = serde_json::from_slice::<serde_json::Value>(payload)
            {
                println!("[bot] custom particle: {particle}");
            } else if channel == Some("moddedmc:entity_dimensions")
                && let Err(error) = log_entity_dimensions(payload, &player.lock().await.entities)
            {
                println!("[bot] error: bad entity dimensions packet: {error}");
            } else if channel == Some("moddedmc:entity_audio")
                && let Ok(audio) = serde_json::from_slice::<serde_json::Value>(payload)
            {
                println!("[bot] entity audio: {audio}");
            } else if channel == Some("moddedmc:private_mesh") {
                println!("[bot] private mesh for {name} ({} bytes)", payload.len());
            } else if channel == Some("moddedmc:world_mesh") {
                println!("[bot] world mesh for {name} ({} bytes)", payload.len());
                let observed = player.lock().await.world_meshes.observe(payload);
                match observed {
                    Ok(message) => println!("[bot] world mesh {name}: {message}"),
                    Err(error) => println!("[bot] error: bad world mesh packet: {error}"),
                }
            } else if channel == Some("moddedmc:block_tooltip")
                && let Ok(tooltip) = serde_json::from_slice::<serde_json::Value>(payload)
            {
                println!("[bot] block tooltip for {name}: {tooltip}");
            }
        } else if packet.id == SOUND.0 || packet.id == SOUND_ENTITY.0 {
            if let Err(error) = log_sound(payload, packet.id == SOUND_ENTITY.0) {
                println!("[bot] error: bad sound packet: {error}");
            }
        } else if packet.id == BOSS_EVENT.0 {
            log_boss_bar(payload);
        } else if packet.id == STOP_SOUND.0 {
            log_stop_sound(payload);
        } else if trace {
            println!(
                "[bot] packet {:#x} ({} bytes)",
                packet.id,
                packet.payload.len()
            );
        }
    }
}

#[expect(clippy::print_stdout, reason = "scenario packet observation")]
fn log_entity_dimensions(
    mut payload: &[u8],
    entities: &entities::Entities,
) -> Result<(), pumpkin_protocol::ser::ReadingError> {
    use pumpkin_protocol::ser::{NetworkReadExt as _, ReadingError};
    if payload.len() != 33 || payload.get_u8()? != 1 {
        return Err(ReadingError::Message(
            "unknown entity dimensions format".into(),
        ));
    }
    let id = payload.get_i32_be()?;
    let uuid = payload.get_uuid()?;
    let width = payload.get_f32_be()?;
    let height = payload.get_f32_be()?;
    let eyes = payload.get_f32_be()?;
    if let Some(entity) = entities.get(id).filter(|entity| entity.uuid == uuid) {
        println!(
            "[bot] entity dimensions {} {uuid}: {width:.4} {height:.4} {eyes:.4}",
            entity.kind.resource_name,
        );
    }
    Ok(())
}

#[expect(clippy::print_stdout, reason = "scenario packet observation")]
fn log_entity_teleport(
    mut payload: &[u8],
    tracked: &entities::Entities,
) -> Result<(), pumpkin_protocol::ser::ReadingError> {
    use pumpkin_protocol::ser::NetworkReadExt as _;

    let id = payload.get_var_int()?.0;
    let mut read_position = || -> Result<_, pumpkin_protocol::ser::ReadingError> {
        Ok(Vector3::new(
            payload.get_f64()?,
            payload.get_f64()?,
            payload.get_f64()?,
        ))
    };
    let origin = read_position()?;
    let destination = read_position()?;
    for _ in 0..4 {
        payload.get_f32()?; // yaw, pitch, width and height
    }
    let particles = payload.get_u8()?;
    let synced = tracked
        .get(id)
        .is_some_and(|entity| (entity.position - destination).length_squared() < 1e-8);
    println!(
        "[bot] vehicle snap from {} {} {} to {} {} {}: {particles} portal particles, synced {synced}",
        origin.x, origin.y, origin.z, destination.x, destination.y, destination.z
    );
    Ok(())
}

#[expect(clippy::print_stdout, reason = "scenario packet observation")]
fn log_boss_bar(payload: &[u8]) {
    use pumpkin_protocol::ser::NetworkReadExt as _;
    let Some(mut payload) = payload.get(16..) else {
        return;
    };
    match payload.get_var_int().map(|v| v.0) {
        Ok(0) => {
            println!("[bot] boss bar add: {}", printable_text(payload));
            // The last field of Add is always the one-byte presentation flags.
            if let Some(flags) = payload.last() {
                println!("[bot] boss bar flags: {flags}");
            }
        }
        Ok(1) => println!("[bot] boss bar remove"),
        Ok(2) => {
            if let Ok(progress) = payload.get_f32() {
                println!("[bot] boss bar progress: {progress}");
            }
        }
        Ok(3) => println!("[bot] boss bar title: {}", printable_text(payload)),
        _ => {}
    }
}

#[expect(clippy::print_stdout, reason = "scenario packet observation")]
fn log_stop_sound(mut payload: &[u8]) {
    use pumpkin_protocol::ser::NetworkReadExt as _;
    let Ok(flags) = payload.get_u8() else { return };
    if flags & 1 != 0 && payload.get_var_int().is_err() {
        return;
    }
    if flags & 2 != 0
        && let Ok(key) = payload.get_str()
    {
        println!("[bot] stop sound: {key}");
    }
}

#[expect(
    clippy::print_stdout,
    reason = "the bot reports to the scenario runner on stdout"
)]
fn log_sound(
    mut payload: &[u8],
    entity_bound: bool,
) -> Result<(), pumpkin_protocol::ser::ReadingError> {
    use pumpkin_protocol::ser::NetworkReadExt;

    let id = payload.get_var_int()?.0;
    let custom;
    let name = if id == 0 {
        custom = payload.get_str()?;
        payload.get_option(NetworkReadExt::get_f32)?;
        custom.as_ref()
    } else {
        let Some(name) = usize::try_from(id)
            .ok()
            .and_then(|id| id.checked_sub(1))
            .and_then(|id| Sound::NAMES.get(id))
        else {
            return Ok(());
        };
        name
    };
    if entity_bound {
        payload.get_var_int()?;
        let entity = payload.get_var_int()?.0;
        println!("[bot] entity sound: {name} (entity {entity})");
    } else {
        println!("[bot] sound: {name}");
    }
    Ok(())
}

async fn manual_ticks(
    player: &Mutex<movement::Player>,
    writer: &Writer,
    actions: &Mutex<actions::State>,
    count: &str,
) -> Result<(), String> {
    let count = count
        .parse::<u16>()
        .ok()
        .filter(|count| (1..=movement::MAX_MANUAL_TICKS).contains(count))
        .ok_or("physics-tick requires a count from 1 to 1200")?;
    if player.lock().await.mode != movement::Mode::Manual {
        return Err("physics-tick requires physics manual".into());
    }
    for _ in 0..count {
        let has_carrot = actions.lock().await.steering_item();
        movement::tick(player, writer, movement::Mode::Manual, false, has_carrot).await?;
    }
    Ok(())
}

async fn send<P: pumpkin_protocol::ClientPacket + MultiVersionJavaPacket>(
    writer: &Writer,
    packet: &P,
) -> Result<(), String> {
    bot::send_framed_packet(&mut *writer.lock().await, packet).await
}

#[derive(Default)]
struct WorldActions {
    sequence: i32,
    digging: Option<(BlockPos, BlockDirection)>,
}

impl WorldActions {
    async fn perform(
        &mut self,
        player: &Mutex<movement::Player>,
        writer: &Writer,
        verb: &str,
        args: &str,
    ) -> Result<(), String> {
        let next = self
            .sequence
            .checked_add(1)
            .ok_or("block action sequence exhausted")?;
        match verb {
            "use" | "place" => {
                let packet = use_item_on(args, next)?;
                self.sequence = next;
                send(writer, &packet).await
            }
            "use-item" => {
                let hand = hand(args)?;
                let (yaw, pitch) = player.lock().await.rotation();
                self.sequence = next;
                send(
                    writer,
                    &SUseItem {
                        hand,
                        sequence: VarInt(next),
                        yaw,
                        pitch,
                    },
                )
                .await
            }
            "break" => {
                let coords = args.split_whitespace().collect::<Vec<_>>();
                let position = parse_block(&coords)?;
                self.sequence = next;
                send(
                    writer,
                    &player_action(Status::StartedDigging, position, BlockDirection::Up, next),
                )
                .await
            }
            "dig" => {
                let (status, position, face) = self.dig(args)?;
                self.sequence = next;
                send(writer, &player_action(status, position, face, next)).await
            }
            "swap-hands" | "drop-item" if args.is_empty() => {
                let status = if verb == "swap-hands" {
                    Status::SwapItem
                } else {
                    Status::DropItem
                };
                send(
                    writer,
                    &player_action(status, BlockPos::new(0, 0, 0), BlockDirection::Down, 0),
                )
                .await
            }
            "release-item" if args.is_empty() => {
                send(
                    writer,
                    &player_action(
                        Status::ReleaseItemInUse,
                        BlockPos::new(0, 0, 0),
                        BlockDirection::Down,
                        0,
                    ),
                )
                .await
            }
            _ => Err(format!("unknown block action {verb}")),
        }
    }

    fn dig(&mut self, args: &str) -> Result<(Status, BlockPos, BlockDirection), String> {
        let args = args.split_whitespace().collect::<Vec<_>>();
        match args.as_slice() {
            ["start", x, y, z, face] => {
                if self.digging.is_some() {
                    return Err("finish or abort the previous dig before starting another".into());
                }
                let position = parse_block(&[x, y, z])?;
                let (face, _) = face_hit(face)?;
                self.digging = Some((position, face));
                Ok((Status::StartedDigging, position, face))
            }
            [phase @ ("finish" | "abort")] => {
                let (position, face) = self.digging.take().ok_or("no dig is active")?;
                if *phase == "finish" {
                    Ok((Status::FinishedDigging, position, face))
                } else {
                    Ok((Status::CancelledDigging, position, BlockDirection::Down))
                }
            }
            _ => Err("dig requires start x y z face, finish or abort".into()),
        }
    }
}

const fn player_action(
    status: Status,
    position: BlockPos,
    face: BlockDirection,
    sequence: i32,
) -> SPlayerAction {
    SPlayerAction {
        status: VarInt(status as i32),
        position,
        face: face as u8,
        sequence: VarInt(sequence),
    }
}

fn use_item_on(args: &str, sequence: i32) -> Result<SUseItemOn, String> {
    let args = args.split_whitespace().collect::<Vec<_>>();
    let [x, y, z, options @ ..] = args.as_slice() else {
        return Err("use requires x y z with optional face and hand".into());
    };
    let position = parse_block(&[x, y, z])?;
    let (face, hand, hit) = match options {
        [] => ("up", "main", None),
        [face] => (*face, "main", None),
        [face, hand] => (*face, *hand, None),
        [face, hand, x, y, z] => (*face, *hand, Some([*x, *y, *z])),
        _ => return Err("use requires x y z [face [hand [hit-x hit-y hit-z]]]".into()),
    };
    let (face, mut cursor_pos) = face_hit(face)?;
    if let Some(hit) = hit {
        let [Ok(x), Ok(y), Ok(z)] = hit.map(str::parse::<f32>) else {
            return Err("use hit coordinates must be numbers between 0 and 1".into());
        };
        if ![x, y, z].iter().all(|part| (0.0..=1.0).contains(part)) {
            return Err("use hit coordinates must be numbers between 0 and 1".into());
        }
        cursor_pos = Vector3::new(x, y, z);
    }
    Ok(SUseItemOn {
        hand: self::hand(hand)?,
        position,
        face: VarInt(face as i32),
        cursor_pos,
        inside_block: false,
        is_against_world_border: false,
        sequence: VarInt(sequence),
    })
}

fn face_hit(face: &str) -> Result<(BlockDirection, Vector3<f32>), String> {
    Ok(match face {
        "down" => (BlockDirection::Down, Vector3::new(0.5, 0.0, 0.5)),
        "up" => (BlockDirection::Up, Vector3::new(0.5, 1.0, 0.5)),
        "north" => (BlockDirection::North, Vector3::new(0.5, 0.5, 0.0)),
        "south" => (BlockDirection::South, Vector3::new(0.5, 0.5, 1.0)),
        "west" => (BlockDirection::West, Vector3::new(0.0, 0.5, 0.5)),
        "east" => (BlockDirection::East, Vector3::new(1.0, 0.5, 0.5)),
        _ => return Err(format!("invalid block face {face}")),
    })
}

fn hand(name: &str) -> Result<VarInt, String> {
    match name {
        "main" => Ok(VarInt(0)),
        "off" => Ok(VarInt(1)),
        _ => Err(format!("invalid hand {name}")),
    }
}

fn parse_block(parts: &[&str]) -> Result<BlockPos, String> {
    if let [x, y, z] = parts
        && let [Ok(x), Ok(y), Ok(z)] = [x, y, z].map(|value| value.parse::<i32>())
    {
        return Ok(BlockPos::new(x, y, z));
    }
    Err(format!(
        "expected three integer block coordinates, got {}",
        parts.join(" ")
    ))
}

#[derive(Debug, PartialEq, Eq)]
struct DialogButton {
    label: String,
    id: String,
}

fn dialog_buttons(mut payload: &[u8]) -> Result<Vec<DialogButton>, String> {
    use pumpkin_protocol::ser::{NetworkReadExt, NetworkReadSliceExt};
    if payload.get_var_int().map_err(|e| e.to_string())?.0 != 0 {
        return Ok(Vec::new());
    }
    let tag = payload
        .get_nbt(&CURRENT_MC_VERSION)
        .map_err(|e| e.to_string())?
        .ok_or("missing dialog NBT")?;
    let root = tag.extract_compound().ok_or("dialog is not a compound")?;
    let mut buttons = Vec::new();
    let mut add = |button: &pumpkin_nbt::compound::NbtCompound| {
        let Some(action) = button.get_compound("action") else {
            return;
        };
        if action.get_string("type") != Some("minecraft:custom") {
            return;
        }
        let Some(id) = action.get_string("id") else {
            return;
        };
        let Some(label_tag) = button.get("label") else {
            return;
        };
        let Some(label) = label_tag
            .extract_string()
            .or_else(|| label_tag.extract_compound()?.get_string("text"))
        else {
            return;
        };
        buttons.push(DialogButton {
            label: label.to_owned(),
            id: id.to_owned(),
        });
    };
    if let Some(list) = root.get_list("actions") {
        for button in list.iter().filter_map(|tag| tag.extract_compound()) {
            add(button);
        }
    }
    for key in ["action", "yes", "no"] {
        if let Some(button) = root.get_compound(key) {
            add(button);
        }
    }
    Ok(buttons)
}

fn unique_dialog_action<'a>(
    mut matches: impl Iterator<Item = &'a DialogButton>,
    missing: &str,
) -> Result<String, String> {
    let first = matches.next().ok_or(missing)?;
    if matches.next().is_some() {
        return Err("ambiguous dialog action".into());
    }
    Ok(first.id.clone())
}

fn match_dialog_action(buttons: &[DialogButton], args: &str) -> Result<String, String> {
    let parts: Vec<_> = args.split_whitespace().collect();
    let [prefix, suffix] = parts.as_slice() else {
        return Err("click-match requires prefix suffix".into());
    };
    unique_dialog_action(
        buttons
            .iter()
            .filter(|b| b.id.starts_with(prefix) && b.id.ends_with(suffix)),
        "no matching dialog action",
    )
}

fn match_dialog_label(buttons: &[DialogButton], label: &str) -> Result<String, String> {
    unique_dialog_action(
        buttons.iter().filter(|b| b.label == label),
        "no matching dialog label",
    )
}

/// Chat arrives as network NBT; the readable strings are enough for test assertions.
fn printable_text(payload: &[u8]) -> String {
    payload
        .split(|b| !(b.is_ascii_graphic() || *b == b' '))
        .filter(|run| run.len() >= 3)
        .map(String::from_utf8_lossy)
        .collect::<Vec<_>>()
        .join(" ")
}
