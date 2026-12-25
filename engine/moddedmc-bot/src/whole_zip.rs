//! Explicit loopback-only archive transport probe. Not enabled by normal bot joins.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_protocol::{
    codec::var_int::VarInt,
    java::{
        client::config::{CConfigDisconnect, CConfigPing, CPluginMessage},
        server::config::{SConfigPong, SConfigResourcePack, SPluginMessage},
    },
    packet::MultiVersionJavaPacket,
    ser::{NetworkReadExt, NetworkReadSliceExt},
};
use sha1::{Digest, Sha1};
use sha2::Sha256;
use uuid::Uuid;

use crate::bot::HeadlessBot;

pub(crate) const GAME_PACK: u32 = 0x0002_0000;
pub(crate) const WHOLE_ZIP: u32 = 0x0020_0000;
const CHANNEL: &str = "moddedmc:game_pack";
const SLICE: usize = 4 * 1024 * 1024;
const MAX_SIZE: usize = 128 * 1024 * 1024;
const FRAME: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct Offer {
    sha1: [u8; 20],
    sha256: [u8; 32],
    size: usize,
}

impl Offer {
    pub(crate) fn parse(details: &[u8]) -> Result<Self, String> {
        let [digests @ .., a, b, c, d] = details else {
            return Err("truncated whole ZIP offer".into());
        };
        if digests.len() != 52 {
            return Err("unexpected whole ZIP offer length".into());
        }
        let size = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
        if size == 0 || size > MAX_SIZE {
            return Err("whole ZIP offer exceeds its bound".into());
        }
        Ok(Self {
            sha1: digests[..20].try_into().map_err(|_| "ZIP SHA-1")?,
            sha256: digests[20..].try_into().map_err(|_| "ZIP SHA-256")?,
            size,
        })
    }

    fn digest_name(self) -> String {
        use std::fmt::Write as _;
        let mut name = String::with_capacity(68);
        for byte in self.sha256 {
            let _ = write!(name, "{byte:02x}");
        }
        name.push_str(".zip");
        name
    }
}

fn verify_cached(path: &Path, offer: Offer) -> io::Result<bool> {
    let info = fs::symlink_metadata(path)?;
    if !info.is_file() || info.len() != offer.size as u64 {
        return Ok(false);
    }
    let mut file = File::open(path)?;
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut buffer = vec![0; FRAME];
    let mut remaining = offer.size;
    while remaining > 0 {
        let take = remaining.min(buffer.len());
        let n = file.read(&mut buffer[..take])?;
        if n == 0 {
            return Ok(false);
        }
        sha1.update(&buffer[..n]);
        sha256.update(&buffer[..n]);
        remaining -= n;
    }
    if file.read(&mut [0])? != 0 {
        return Ok(false);
    }
    let actual_sha1: [u8; 20] = sha1.finalize().into();
    let actual_sha256: [u8; 32] = sha256.finalize().into();
    Ok(actual_sha1 == offer.sha1 && actual_sha256 == offer.sha256)
}

async fn refuse_http(address: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(address).map_err(|error| error.to_string())?;
    if url.scheme() != "http" || url.host_str() != Some("127.0.0.1") {
        return Err("whole ZIP probe requires an isolated loopback HTTP offer".into());
    }
    let port = url.port_or_known_default().ok_or("invalid HTTP port")?;
    match tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    {
        Ok(Err(error)) if error.kind() == io::ErrorKind::ConnectionRefused => Ok(()),
        _ => Err("whole ZIP probe HTTP endpoint was not explicitly refused".into()),
    }
}

async fn read_slice(
    bot: &mut HeadlessBot,
    id: u32,
    index: usize,
    offer: Offer,
    expected: usize,
) -> Result<Vec<u8>, String> {
    let mut request = Vec::with_capacity(41);
    request.extend_from_slice(&id.to_be_bytes());
    request.push(3);
    request.extend_from_slice(&offer.sha256);
    request.extend_from_slice(
        &u32::try_from(index)
            .map_err(|e| e.to_string())?
            .to_be_bytes(),
    );
    bot.send_packet(&SPluginMessage {
        channel: CHANNEL,
        data: &request,
    })
    .await?;
    let mut slice = Vec::with_capacity(expected);
    while slice.len() < expected {
        let packet = bot.next_packet().await?;
        if packet.id == CConfigPing::to_id(CURRENT_MC_VERSION) {
            let id = packet
                .payload
                .get(..4)
                .and_then(|b| b.try_into().ok())
                .map_or(0, i32::from_be_bytes);
            bot.send_packet(&SConfigPong { id }).await?;
            continue;
        }
        if packet.id == CConfigDisconnect::to_id(CURRENT_MC_VERSION) {
            return Err("whole ZIP probe disconnected during transfer".into());
        }
        if packet.id != CPluginMessage::to_id(CURRENT_MC_VERSION) {
            return Err("unexpected configuration packet during whole ZIP probe".into());
        }
        let mut frame = &packet.payload[..];
        if frame
            .get_str_borrowed()
            .map_err(|error| error.to_string())?
            != CHANNEL
            || frame.len() <= 12
            || frame.len() > 12 + FRAME
        {
            return Err("invalid whole ZIP reply frame".into());
        }
        let wire_id = u32::from_be_bytes(frame[..4].try_into().map_err(|_| "missing frame ID")?);
        let total = u32::from_be_bytes(frame[4..8].try_into().map_err(|_| "missing frame length")?)
            as usize;
        let offset = u32::from_be_bytes(
            frame[8..12]
                .try_into()
                .map_err(|_| "missing frame offset")?,
        ) as usize;
        let body = &frame[12..];
        if wire_id != id
            || total != expected
            || offset != slice.len()
            || body.len() > expected - offset
        {
            return Err("whole ZIP frame does not match the offered range".into());
        }
        slice.extend_from_slice(body);
    }
    Ok(slice)
}

async fn fetch_cold(
    bot: &mut HeadlessBot,
    offer: Offer,
    path: &Path,
) -> Result<(usize, u64), String> {
    let temp = path.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let result = async {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|error| error.to_string())?;
        let mut requests = 0usize;
        let mut remaining = offer.size;
        while remaining > 0 {
            let expected = remaining.min(SLICE);
            let id = u32::try_from(requests + 1).map_err(|error| error.to_string())?;
            let bytes = read_slice(bot, id, requests, offer, expected).await?;
            file.write_all(&bytes).map_err(|error| error.to_string())?;
            remaining -= expected;
            requests += 1;
        }
        drop(file);
        if !verify_cached(&temp, offer).map_err(|error| error.to_string())? {
            return Err("whole ZIP probe failed both-digest verification".into());
        }
        fs::rename(&temp, path).map_err(|error| error.to_string())?;
        Ok((requests, offer.size as u64))
    }
    .await;
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

// This is not visual acceptance. It verifies the actual bytes crossing the
// game TCP transport and a hash-verified local replay without HTTP.
#[expect(
    clippy::print_stdout,
    reason = "explicit bot probe evidence for its owned test run"
)]
pub(crate) async fn receive(
    bot: &mut HeadlessBot,
    mut payload: &[u8],
    offer: Offer,
    cache: PathBuf,
    host: &str,
) -> Result<(Uuid, u64), String> {
    if host != "127.0.0.1"
        || !cache.is_absolute()
        || !fs::symlink_metadata(&cache).is_ok_and(|meta| meta.is_dir())
    {
        return Err(
            "whole ZIP probe needs a supplied existing isolated absolute cache directory".into(),
        );
    }
    let uuid = payload.get_uuid().map_err(|error| error.to_string())?;
    let address = payload
        .get_str_bounded_borrowed(512)
        .map_err(|error| error.to_string())?;
    let hash = payload
        .get_str_bounded_borrowed(40)
        .map_err(|error| error.to_string())?;
    if hash.len() != 40
        || !offer
            .sha1
            .iter()
            .zip(hash.as_bytes().as_chunks::<2>().0)
            .all(|(&byte, pair)| {
                std::str::from_utf8(pair)
                    .ok()
                    .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    == Some(byte)
            })
    {
        return Err("whole ZIP SHA-1 offer mismatch".into());
    }
    refuse_http(address).await?;
    bot.send_packet(&SConfigResourcePack {
        uuid,
        result: VarInt(3),
    })
    .await?;
    let path = cache.join(offer.digest_name());
    let (requests, bytes) = match verify_cached(&path, offer) {
        Ok(true) => (0, 0),
        Ok(false) => return Err("whole ZIP probe cache is not the offered immutable file".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fetch_cold(bot, offer, &path).await?
        }
        Err(error) => return Err(error.to_string()),
    };
    bot.send_packet(&SConfigResourcePack {
        uuid,
        result: VarInt(4),
    })
    .await?;
    println!(
        "[bot] whole ZIP game transfer verified requests={requests} bytes={bytes} HTTP refused"
    );
    Ok((uuid, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_is_bounded_and_cache_requires_both_hashes() -> Result<(), String> {
        let payload = b"fixture bytes";
        let mut details = Vec::new();
        details.extend(Sha1::digest(payload));
        details.extend(Sha256::digest(payload));
        details.extend(
            u32::try_from(payload.len())
                .map_err(|e| e.to_string())?
                .to_be_bytes(),
        );
        let valid = Offer::parse(&details)?;
        assert!(Offer::parse(&details[..55]).is_err());
        let path = std::env::temp_dir().join(format!("moddedmc-zip-probe-{}.bin", Uuid::new_v4()));
        fs::write(&path, payload).map_err(|error| error.to_string())?;
        let matched = verify_cached(&path, valid).map_err(|error| error.to_string());
        let invalid = Offer {
            sha256: [0; 32],
            ..valid
        };
        let mismatch = verify_cached(&path, invalid).map_err(|error| error.to_string());
        fs::remove_file(path).map_err(|error| error.to_string())?;
        assert!(matched?);
        assert!(!mismatch?);
        details[52..].copy_from_slice(
            &(u32::try_from(MAX_SIZE).map_err(|e| e.to_string())? + 1).to_be_bytes(),
        );
        assert!(Offer::parse(&details).is_err());
        Ok(())
    }
}
