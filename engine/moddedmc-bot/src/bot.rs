//! Join flow copied from Pumpkin `tools/pumpkin-tester/src/bot.rs` (GPL-3.0) at the pinned commit.

use std::{
    collections::BTreeMap,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use bytes::Bytes;
use pumpkin_data::packet::{CURRENT_MC_VERSION, clientbound::play::CUSTOM_PAYLOAD};
use pumpkin_protocol::{
    ClientPacket, ConnectionState, RawPacket, ServerPacket,
    codec::var_int::VarInt,
    java::{
        client::{
            config::{
                CConfigAddResourcePack, CConfigDisconnect, CConfigPing, CFinishConfig, CKnownPacks,
                CPluginMessage,
            },
            login::{CLoginSuccess, CSetCompression},
            play::{CLogin, CPlayerPosition},
        },
        packet_decoder::TCPNetworkDecoder,
        packet_encoder::TCPNetworkEncoder,
        server::{
            config::{
                SAcknowledgeFinishConfig, SClientInformationConfig, SConfigPong,
                SConfigResourcePack, SKnownPacks, SPluginMessage,
            },
            handshake::SHandShake,
            login::{SLoginAcknowledged, SLoginStart},
            play::SPlayerLoaded,
        },
    },
    packet::MultiVersionJavaPacket,
    ser::{NetworkReadExt, NetworkReadSliceExt, NetworkWriteExt},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, BufReader, BufWriter, ReadBuf},
    net::TcpStream,
    time::timeout,
};
use uuid::Uuid;

pub const PACKET_TIMEOUT: Duration = Duration::from_secs(60);
const COMPANION_CHANNEL: &str = "moddedmc:negotiate";
const HASHED_ASSETS: u32 = 1;
const ZIP_ASSETS: u32 = 8;
type JavaReadHalf = Box<dyn AsyncRead + Send + Sync + Unpin>;
pub type JavaWriteHalf = Box<dyn AsyncWrite + Send + Sync + Unpin>;

#[derive(Default)]
pub struct Traffic {
    bytes: AtomicU64,
    resource_pack_bytes: AtomicU64,
    play: Mutex<PlayTraffic>,
}

#[derive(Default)]
struct PlayTraffic {
    packets: BTreeMap<i32, (u64, u64)>,
    custom_payload_channels: BTreeMap<String, (u64, u64)>,
    window: Option<TrafficWindow>,
}

struct TrafficWindow {
    started: Instant,
    second_bytes: Vec<u64>,
}

impl TrafficWindow {
    fn record(&mut self, now: Instant, bytes: u64) {
        let second = now.duration_since(self.started).as_secs() as usize;
        if self.second_bytes.len() <= second {
            self.second_bytes.resize(second + 1, 0);
        }
        self.second_bytes[second] += bytes;
    }

    fn complete_seconds(mut self, now: Instant) -> Vec<u64> {
        let seconds = now.duration_since(self.started).as_secs() as usize;
        self.second_bytes.resize(seconds, 0);
        self.second_bytes
    }
}

pub struct PlaySnapshot {
    pub packets: BTreeMap<i32, (u64, u64)>,
    pub custom_payload_channels: BTreeMap<String, (u64, u64)>,
    pub second_bytes: Vec<u64>,
}

impl Traffic {
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Relaxed)
    }

    pub fn resource_pack_bytes(&self) -> u64 {
        self.resource_pack_bytes.load(Relaxed)
    }

    pub fn record_play_frame(&self, packet: &RawPacket, start: u64) {
        let frame_bytes = self.bytes() - start;
        let mut play = self
            .play
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (count, bytes) = play.packets.entry(packet.id).or_default();
        *count += 1;
        *bytes += frame_bytes;
        if let Some(window) = &mut play.window {
            window.record(Instant::now(), frame_bytes);
        }
        if packet.id == CUSTOM_PAYLOAD.0
            && let Ok(channel) = packet.payload.as_ref().get_str_borrowed()
        {
            let (count, bytes) = if let Some(stats) = play.custom_payload_channels.get_mut(channel)
            {
                stats
            } else {
                play.custom_payload_channels
                    .entry(channel.to_owned())
                    .or_default()
            };
            *count += 1;
            *bytes += frame_bytes;
        }
    }

    pub fn play_snapshot(&self) -> PlaySnapshot {
        let mut play = self
            .play
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        let previous = play.window.replace(TrafficWindow {
            started: now,
            second_bytes: Vec::new(),
        });
        PlaySnapshot {
            packets: play.packets.clone(),
            custom_payload_channels: play.custom_payload_channels.clone(),
            second_bytes: previous.map_or_else(Vec::new, |window| window.complete_seconds(now)),
        }
    }
}

struct CountedRead {
    inner: BufReader<JavaReadHalf>,
    traffic: Arc<Traffic>,
}

impl AsyncRead for CountedRead {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        output: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = output.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, output);
        if matches!(result, Poll::Ready(Ok(()))) {
            self.traffic
                .bytes
                .fetch_add((output.filled().len() - before) as u64, Relaxed);
        }
        result
    }
}

pub struct HeadlessBot {
    pub name: String,
    pub reader: Reader,
    pub writer: TCPNetworkEncoder<BufWriter<JavaWriteHalf>>,
    pub player: crate::movement::Player,
    pub capture: Option<crate::capture::Capture>,
    pub actions: crate::actions::State,
    pub traffic: Option<Arc<Traffic>>,
}

pub type Reader = TCPNetworkDecoder<JavaReadHalf>;

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_protocol::PacketDecodeError;

    #[test]
    fn one_second_samples_keep_idle_buckets_and_exclude_partial_buckets() {
        let started = Instant::now();
        let mut window = TrafficWindow {
            started,
            second_bytes: Vec::new(),
        };
        window.record(started, 100);
        window.record(started + Duration::from_millis(999), 20);
        window.record(started + Duration::from_secs(2), 400);
        window.record(started + Duration::from_secs(3), 5);
        assert_eq!(
            window.complete_seconds(started + Duration::from_millis(3100)),
            vec![120, 0, 400]
        );
    }

    #[tokio::test]
    async fn traffic_counts_compressed_frames_with_read_ahead() -> Result<(), PacketDecodeError> {
        // The first frame is below threshold. The two compressed frames include a custom payload.
        const WIRE: &[u8] = &[
            3, 0, 45, 8, 12, 3, 120, 156, 211, 227, 228, 2, 0, 0, 169, 0, 66, 35, 26, 120, 156,
            147, 16, 207, 205, 79, 73, 73, 77, 201, 77, 182, 202, 201, 79, 207, 76, 78, 204, 137,
            47, 206, 72, 44, 72, 45, 102, 0, 0, 123, 158, 9, 101,
        ];
        let traffic = Arc::new(Traffic::default());
        let reader = CountedRead {
            inner: BufReader::new(Box::new(WIRE)),
            traffic: Arc::clone(&traffic),
        };
        let mut decoder = TCPNetworkDecoder::new(reader);
        decoder.set_compression(3);
        let first = decoder.get_raw_packet().await?;
        traffic.record_play_frame(&first, 0);
        assert_eq!(traffic.bytes(), 4);
        let second = decoder.get_raw_packet().await?;
        traffic.record_play_frame(&second, 4);
        let third = decoder.get_raw_packet().await?;
        traffic.record_play_frame(&third, 17);
        let play = traffic.play_snapshot();
        assert_eq!(
            play.packets,
            BTreeMap::from([(45, (1, 4)), (46, (1, 13)), (CUSTOM_PAYLOAD.0, (1, 36))])
        );
        assert_eq!(
            play.custom_payload_channels,
            BTreeMap::from([("moddedmc:logical_shapes".to_owned(), (1, 36))])
        );
        assert_eq!(traffic.bytes(), WIRE.len() as u64);
        Ok(())
    }
}

impl HeadlessBot {
    pub async fn send_packet<P: ClientPacket + MultiVersionJavaPacket>(
        &mut self,
        packet: &P,
    ) -> Result<(), String> {
        send_framed_packet(&mut self.writer, packet).await
    }

    pub async fn next_packet(&mut self) -> Result<RawPacket, String> {
        match timeout(PACKET_TIMEOUT, self.reader.get_raw_packet()).await {
            Ok(Ok(packet)) => {
                if std::env::var_os("MODDEDMC_BOT_TRACE").is_some() {
                    trace_packet(packet.id, packet.payload.len());
                }
                Ok(packet)
            }
            Ok(Err(err)) => Err(format!("Bot '{}' packet decode error: {err}", self.name)),
            Err(_) => Err(format!(
                "Bot '{}' timed out waiting for packet from server",
                self.name
            )),
        }
    }

    /// `addr` is `host:port`. Like a real client, the handshake carries the host it dialed;
    /// playit's shared Minecraft tunnels route on it.
    pub async fn connect_and_join(addr: &str, name: &str) -> Result<Self, String> {
        let (host, port) = addr
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host, port.parse().ok()?)))
            .ok_or_else(|| format!("bad address {addr}, expected host:port"))?;
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|err| format!("Bot '{name}' failed to connect to {addr}: {err}"))?;
        let _ = stream.set_nodelay(true);
        let (read_half, write_half) = stream.into_split();
        Self::join(Box::new(read_half), Box::new(write_half), host, port, name).await
    }

    pub async fn join(
        read_half: JavaReadHalf,
        write_half: JavaWriteHalf,
        host: &str,
        port: u16,
        name: &str,
    ) -> Result<Self, String> {
        let traffic = std::env::var_os("MODDEDMC_BOT_BENCH").map(|_| Arc::new(Traffic::default()));
        let buffered = BufReader::new(read_half);
        // Count bytes consumed by the frame decoder without including buffered read-ahead.
        let read_half: JavaReadHalf = if let Some(traffic) = &traffic {
            Box::new(CountedRead {
                inner: buffered,
                traffic: Arc::clone(traffic),
            })
        } else {
            Box::new(buffered)
        };
        let mut bot = Self {
            name: name.to_string(),
            reader: TCPNetworkDecoder::new(read_half),
            writer: TCPNetworkEncoder::new(BufWriter::new(write_half)),
            player: crate::movement::Player::default(),
            capture: crate::capture::Capture::start(name),
            actions: crate::actions::State::default(),
            traffic,
        };

        // 1. Handshake -> Login
        bot.send_packet(&SHandShake {
            protocol_version: VarInt(CURRENT_MC_VERSION.protocol_version()),
            server_address: host.into(),
            server_port: port,
            next_state: ConnectionState::Login,
        })
        .await?;

        bot.send_packet(&SLoginStart {
            name: name.into(),
            uuid: Uuid::new_v4(),
        })
        .await?;

        let login_success_id = CLoginSuccess::to_id(CURRENT_MC_VERSION);
        let compression_id = CSetCompression::to_id(CURRENT_MC_VERSION);
        loop {
            let pkt = bot.next_packet().await?;
            if pkt.id == login_success_id {
                break;
            }
            if pkt.id == compression_id {
                let mut payload = &pkt.payload[..];
                let threshold = CSetCompression::read(&mut payload, &CURRENT_MC_VERSION)
                    .map_err(|error| format!("Failed to read login compression: {error}"))?
                    .threshold
                    .0;
                if let Ok(threshold) = usize::try_from(threshold) {
                    bot.reader.set_compression(threshold);
                    bot.writer.set_compression((threshold, 4));
                }
            }
        }

        bot.send_packet(&SLoginAcknowledged).await?;

        bot.configure(host).await?;

        // 3. Play state: wait for CLogin and initial CPlayerPosition synchronize packet
        let play_login_id = CLogin::to_id(CURRENT_MC_VERSION);
        let player_pos_id = CPlayerPosition::to_id(CURRENT_MC_VERSION);
        let mut saw_play_login = false;
        let mut saw_initial_pos = false;

        while !(saw_play_login && saw_initial_pos) {
            let pkt = bot.next_packet().await?;
            if let Some(capture) = &mut bot.capture {
                capture.record(&pkt)?;
            }
            bot.actions.observe(pkt.id, &pkt.payload)?;
            bot.player.observe(&pkt)?;
            if pkt.id == play_login_id {
                saw_play_login = true;
            } else if pkt.id == player_pos_id {
                let mut slice = &pkt.payload[..];
                let pos_pkt = CPlayerPosition::read(&mut slice, &CURRENT_MC_VERSION)
                    .map_err(|err| format!("Failed to read CPlayerPosition: {err}"))?;
                let confirm = bot.player.teleport(&pos_pkt);
                bot.send_packet(&confirm).await?;
                bot.send_packet(&SPlayerLoaded).await?;
                saw_initial_pos = true;
            }
        }

        Ok(bot)
    }

    async fn configure(&mut self, host: &str) -> Result<(), String> {
        let view_distance = match std::env::var("MODDEDMC_BOT_VIEW_DISTANCE") {
            Ok(value) => value
                .parse::<i8>()
                .ok()
                .filter(|distance| (3..=32).contains(distance))
                .ok_or("MODDEDMC_BOT_VIEW_DISTANCE requires a distance from 3 to 32")?,
            Err(std::env::VarError::NotPresent) => 4,
            Err(error) => return Err(error.to_string()),
        };
        self.send_packet(&SClientInformationConfig {
            locale: "en_us",
            view_distance,
            chat_mode: VarInt(0),
            chat_colors: true,
            skin_parts: 0x7F,
            main_hand: VarInt(1),
            text_filtering: false,
            server_listing: true,
            particle_status: VarInt(0),
        })
        .await?;

        let known_packs_id = CKnownPacks::to_id(CURRENT_MC_VERSION);
        let finish_config_id = CFinishConfig::to_id(CURRENT_MC_VERSION);
        let pack_id = CConfigAddResourcePack::to_id(CURRENT_MC_VERSION);
        let config_ping_id = CConfigPing::to_id(CURRENT_MC_VERSION);
        let companion_override = std::env::var("MODDEDMC_BOT_COMPANION")
            .ok()
            .and_then(|value| value.parse::<u16>().ok());
        // Default to the companion, but allow protocol probes and vanilla-client tests.
        let companion_version = companion_override.unwrap_or(1);
        let companion_flags = match std::env::var("MODDEDMC_BOT_COMPANION_FLAGS") {
            Ok(flags) => flags.parse::<u32>().map_err(|error| error.to_string())?,
            Err(std::env::VarError::NotPresent) => HASHED_ASSETS,
            Err(error) => return Err(error.to_string()),
        };
        let mut challenged = false;
        let mut received_answer = false;
        loop {
            let pkt = self.next_packet().await?;
            if pkt.id == CConfigDisconnect::to_id(CURRENT_MC_VERSION) {
                let reason = (&pkt.payload[..])
                    .get_component_borrowed(&CURRENT_MC_VERSION)
                    .map_err(|error| error.to_string())?;
                return Err(format!("Configuration disconnected: {}", reason.get_text()));
            } else if pkt.id == CPluginMessage::to_id(CURRENT_MC_VERSION) && companion_version != 0
            {
                let mut data = &pkt.payload[..];
                if data.get_str_borrowed().map_err(|error| error.to_string())? == COMPANION_CHANNEL
                {
                    challenged = true;
                    received_answer |= self
                        .companion_message(data, companion_version, companion_flags)
                        .await?;
                }
            } else if pkt.id == pack_id {
                let (uuid, bytes) = download_pack(&pkt.payload, host).await?;
                if let Some(traffic) = &self.traffic {
                    traffic.resource_pack_bytes.fetch_add(bytes, Relaxed);
                }
                self.send_packet(&SConfigResourcePack {
                    uuid,
                    result: VarInt(0),
                })
                .await?;
            } else if pkt.id == config_ping_id {
                // Fabric waits for this pong before it finishes configuration.
                let id = pkt
                    .payload
                    .get(..4)
                    .and_then(|b| b.try_into().ok())
                    .map_or(0, i32::from_be_bytes);
                self.send_packet(&SConfigPong { id }).await?;
            } else if pkt.id == known_packs_id {
                self.send_packet(&SKnownPacks {
                    known_packs: Vec::new(),
                })
                .await?;
            } else if pkt.id == finish_config_id {
                if (challenged || companion_override.is_some_and(|version| version != 0))
                    && !received_answer
                {
                    return Err("No companion configuration answer".into());
                }
                return self.send_packet(&SAcknowledgeFinishConfig).await;
            }
        }
    }

    #[expect(
        clippy::print_stdout,
        reason = "the bot reports configuration evidence to stdout"
    )]
    async fn companion_message(
        &mut self,
        data: &[u8],
        version: u16,
        requested: u32,
    ) -> Result<bool, String> {
        if data.is_empty() {
            let mut hello = version.to_be_bytes().to_vec();
            hello.extend_from_slice(&requested.to_be_bytes());
            self.send_packet(&SPluginMessage {
                channel: COMPANION_CHANNEL,
                data: &hello,
            })
            .await?;
            return Ok(false);
        }
        let &[0, 1, a, b, c, d, ref details @ ..] = data else {
            return Err(format!("Unexpected companion answer {data:?}"));
        };
        let flags = u32::from_be_bytes([a, b, c, d]);
        let expected_details = match flags & (HASHED_ASSETS | ZIP_ASSETS) {
            0 => 0,
            HASHED_ASSETS => 52,
            ZIP_ASSETS => 20,
            _ => return Err(format!("Conflicting companion asset capabilities {flags}")),
        };
        if (version != 1 && flags != 0)
            || flags & !requested != 0
            || details.len() != expected_details
        {
            return Err(format!("Unexpected companion answer {data:?}"));
        }
        if flags & HASHED_ASSETS != 0 {
            use std::fmt::Write as _;
            let mut manifest = String::with_capacity(64);
            for byte in &details[..32] {
                let _ = write!(manifest, "{byte:02x}");
            }
            println!(
                "[bot] companion protocol 1, active capabilities {flags}, asset manifest {manifest}"
            );
        } else {
            println!("[bot] companion protocol 1, active capabilities {flags}");
        }
        Ok(true)
    }
}

#[expect(
    clippy::print_stdout,
    reason = "the bot reports to the scenario runner on stdout"
)]
fn trace_packet(id: i32, len: usize) {
    println!("[bot] packet {id:#x} ({len} bytes)");
}

pub async fn send_framed_packet<P: ClientPacket + MultiVersionJavaPacket, W: AsyncWrite + Unpin>(
    writer: &mut TCPNetworkEncoder<BufWriter<W>>,
    packet: &P,
) -> Result<(), String> {
    let packet_id = P::to_id(CURRENT_MC_VERSION);
    let mut buf = Vec::new();
    buf.write_var_int(&VarInt(packet_id))
        .map_err(|err| format!("Failed to write packet id {packet_id}: {err:?}"))?;
    packet
        .write_packet_data(&mut buf, &CURRENT_MC_VERSION)
        .map_err(|err| format!("Failed to serialize packet {packet_id}: {err:?}"))?;
    writer
        .write_packet(Bytes::from(buf))
        .await
        .map_err(|err| format!("Failed to write packet to socket: {err}"))?;
    writer
        .flush()
        .await
        .map_err(|err| format!("Failed to flush socket: {err}"))
}

#[expect(
    clippy::print_stdout,
    reason = "the bot reports to the scenario runner on stdout"
)]
async fn download_pack(mut payload: &[u8], host: &str) -> Result<(Uuid, u64), String> {
    use sha1::{Digest, Sha1};
    // Matches DownloadedPackSource's download limit in the Java client.
    const MAX_PACK_SIZE_BYTES: u64 = 250 * 1024 * 1024;
    let uuid = payload.get_uuid().map_err(|e| e.to_string())?;
    let address = payload
        .get_str_bounded_borrowed(512)
        .map_err(|e| e.to_string())?;
    let hash = payload
        .get_str_bounded_borrowed(40)
        .map_err(|e| e.to_string())?;
    let url = reqwest::Url::parse(address).map_err(|e| e.to_string())?;
    if url.scheme() != "http"
        || url.host_str() != Some(host)
        || url
            .path()
            .strip_prefix("/resource-pack-")
            .and_then(|name| name.strip_suffix(".zip"))
            != Some(hash)
        || hash.len() != 40
        || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err("unexpected content resource-pack offer".into());
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(PACKET_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    if response
        .content_length()
        .is_none_or(|size| size > MAX_PACK_SIZE_BYTES)
    {
        return Err("invalid content resource-pack size".into());
    }
    let mut remaining = MAX_PACK_SIZE_BYTES;
    let mut digest = Sha1::new();
    while let Some(bytes) = response.chunk().await.map_err(|e| e.to_string())? {
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or("invalid content resource-pack size")?;
        digest.update(&bytes);
    }
    if !digest
        .finalize()
        .iter()
        .zip(hash.as_bytes().as_chunks::<2>().0.iter())
        .all(|(&byte, pair)| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                == Some(byte)
        })
    {
        return Err("content resource pack SHA-1 mismatch".into());
    }
    println!("[bot] fetched content resource pack SHA-1 {hash}");
    Ok((uuid, MAX_PACK_SIZE_BYTES - remaining))
}
