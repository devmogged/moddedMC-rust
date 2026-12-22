//! Optional configuration transport for the same immutable files served over HTTP.
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use bytes::Bytes;
use pumpkin_core::net::java::pending::ConfigurationPackFrame;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};

use super::{
    AssetArchive, BlobIndex, CatalogFiles, MAX_ASSET, MAX_CATALOG_MANIFEST, open_asset_archive,
};
use crate::content_pack::pack_frames::{CHUNK_SIZE, Kind, Request, frame};
use std::{
    fs::File,
    io,
    io::Read,
    path::{Path, PathBuf},
};

type Frames = Box<dyn Iterator<Item = ConfigurationPackFrame> + Send>;
type Response = Pin<Box<dyn Future<Output = Option<Frames>> + Send>>;
static SOURCE: OnceLock<Arc<Source>> = OnceLock::new();
const MAX_COLD_OBJECTS: usize = 4;

struct Source {
    manifest: PathBuf,
    manifest_hash: [u8; 32],
    index: PathBuf,
    zip: PathBuf,
    reads: Arc<Semaphore>,
    state: Arc<Mutex<Reader>>,
}

#[derive(Default)]
struct Reader {
    index: Option<BlobIndex>,
    zip: Option<AssetArchive>,
}

impl Source {
    fn read(&self, r: Request, reader: &mut Reader) -> io::Result<Bytes> {
        match r.kind {
            Kind::Manifest if r.digest == self.manifest_hash => {
                read_bounded(File::open(&self.manifest)?, MAX_CATALOG_MANIFEST as u64)
            }
            Kind::Manifest => Err(io::ErrorKind::NotFound.into()),
            Kind::Asset => {
                if reader.index.is_none() {
                    reader.index = Some(BlobIndex::load(&self.index)?);
                }
                let entry = reader
                    .index
                    .as_ref()
                    .and_then(|index| index.get_digest(&r.digest))
                    .ok_or(io::ErrorKind::NotFound)?;
                if reader.zip.is_none() {
                    reader.zip = Some(open_asset_archive(&self.zip)?);
                }
                let file = reader
                    .zip
                    .as_mut()
                    .ok_or(io::ErrorKind::NotFound)?
                    .by_name(entry)
                    .map_err(io::Error::other)?;
                if file.size() > MAX_ASSET {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                read_bounded(file, MAX_ASSET)
            }
        }
    }
}

fn read_bounded(reader: impl Read, max: u64) -> io::Result<Bytes> {
    let mut bytes = Vec::new();
    reader.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes.into())
}

// If the operator supplies a public pack URL, preserve their existing HTTP/CDN path.
// Otherwise capable companions can join through a game-only tunnel without setup.
fn use_game_transport(mode: Option<&str>, custom_url: bool) -> bool {
    match mode {
        Some("game") => true,
        None | Some("auto") => !custom_url,
        // In particular, an explicit "http" preserves the old behavior.
        _ => false,
    }
}

pub(super) fn configure(catalog: &CatalogFiles, zip: &Path) {
    let configured_mode = std::env::var("MODDEDMC_PACK_TRANSPORT").ok();
    if !use_game_transport(
        configured_mode.as_deref(),
        std::env::var_os("MODDEDMC_PACK_URL").is_some(),
    ) {
        return;
    }
    let _ = SOURCE.set(Arc::new(Source {
        manifest: catalog.manifest_path.clone(),
        manifest_hash: catalog.manifest_hash,
        index: catalog.blob_index_path.clone(),
        zip: zip.to_owned(),
        reads: Arc::new(Semaphore::new(MAX_COLD_OBJECTS)),
        state: Arc::new(Mutex::new(Reader::default())),
    }));
}

pub(crate) fn available() -> bool {
    SOURCE.get().is_some()
}

struct ObjectFrames {
    request: u32,
    total: i32,
    offset: usize,
    sent_empty: bool,
    bytes: Bytes,
    _slot: OwnedSemaphorePermit,
}

impl Iterator for ObjectFrames {
    type Item = ConfigurationPackFrame;

    fn next(&mut self) -> Option<Self::Item> {
        if self.bytes.is_empty() && !self.sent_empty {
            self.sent_empty = true;
            return Some(ConfigurationPackFrame {
                data: frame(self.request, self.total, 0, &[]),
                content_bytes: 0,
            });
        }
        if self.offset >= self.bytes.len() {
            return None;
        }
        let end = (self.offset + CHUNK_SIZE).min(self.bytes.len());
        let result = frame(
            self.request,
            self.total,
            self.offset as u32,
            &self.bytes[self.offset..end],
        );
        let content_bytes = end - self.offset;
        self.offset = end;
        Some(ConfigurationPackFrame {
            data: result,
            content_bytes,
        })
    }
}

pub(crate) fn respond(bytes: Vec<u8>) -> Response {
    Box::pin(async move {
        let request = Request::decode(&bytes)?;
        let source = Arc::clone(SOURCE.get()?);
        let refused = || -> Frames {
            Box::new(std::iter::once(ConfigurationPackFrame {
                data: frame(request.id, -1, 0, &[]),
                content_bytes: 0,
            }))
        };
        // A burst of cold joins waits its turn instead of marking valid assets missing.
        // The engine limits the total wait and cancels when the connection closes.
        let Ok(permit) = Arc::clone(&source.reads).acquire_owned().await else {
            return Some(refused());
        };
        let mut state = Arc::clone(&source.state).lock_owned().await;
        let Ok(Ok((bytes, permit))) = tokio::task::spawn_blocking(move || {
            // Keep the slot held even if a disconnect cancels the wait for this
            // blocking read. It transfers to the response only on success.
            source
                .read(request, &mut state)
                .map(|bytes| (bytes, permit))
        })
        .await
        else {
            return Some(refused());
        };
        let Ok(total) = i32::try_from(bytes.len()) else {
            return Some(refused());
        };
        Some(Box::new(ObjectFrames {
            request: request.id,
            total,
            offset: 0,
            sent_empty: false,
            bytes,
            _slot: permit,
        }) as Frames)
    })
}

#[cfg(test)]
mod tests {
    use super::use_game_transport;

    #[test]
    fn default_single_tunnel_and_configured_http_both_remain_usable() {
        assert!(use_game_transport(None, false));
        assert!(!use_game_transport(None, true));
        assert!(use_game_transport(Some("auto"), false));
        assert!(!use_game_transport(Some("auto"), true));
        assert!(use_game_transport(Some("game"), true));
        assert!(!use_game_transport(Some("http"), false));
        assert!(!use_game_transport(Some("invalid"), false));
    }
}
