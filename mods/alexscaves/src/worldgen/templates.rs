//! Bounded decoding of explicitly pinned local release templates.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
};

use fastnbt::Value;
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
pub(super) struct RawTemplate {
    pub(super) size: [i32; 3],
    pub(super) palette: Vec<State>,
    pub(super) blocks: Vec<Cell>,
    pub(super) entities: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct State {
    pub(super) name: String,
    #[serde(default)]
    pub(super) properties: BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub(super) struct Cell {
    pub(super) pos: [i32; 3],
    pub(super) state: usize,
    pub(super) nbt: Option<HashMap<String, Value>>,
}

impl RawTemplate {
    /// Treat missing assets, wrong versions and over-limit decode lengths as
    /// unavailable; never carve an approximate replacement structure.
    pub(super) fn decode(bytes: &[u8], digest: &str, max: usize) -> Option<Self> {
        if bytes.len() > max {
            return None;
        }
        let mut plain = Vec::new();
        let decoded = if bytes.starts_with(&[0x1f, 0x8b]) {
            GzDecoder::new(bytes)
                .take((max + 1) as u64)
                .read_to_end(&mut plain)
                .ok()?;
            plain.as_slice()
        } else {
            bytes
        };
        if decoded.len() > max || !matches_digest(decoded, digest) {
            return None;
        }
        fastnbt::from_bytes(decoded).ok()
    }
}

pub(super) fn matches_digest(bytes: &[u8], expected: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let (expected, tail) = expected.as_bytes().as_chunks::<2>();
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    tail.is_empty()
        && expected.len() == digest.len()
        && digest.iter().zip(expected).all(|(&byte, &pair)| {
            pair == [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]
        })
}
