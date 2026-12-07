use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get},
};
use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};
use tempfile::NamedTempFile;
use tokio::sync::OnceCell;
use tokio_util::io::ReaderStream;

use super::archive::Archive;

fn gzip_zip(path: &Path, size: u64, sha256: [u8; 32]) -> io::Result<PathBuf> {
    let cached = path.with_added_extension("gz");
    if let Ok(file) = File::open(&cached)
        && Archive::hashes(MultiGzDecoder::new(file).take(size.saturating_add(1)))
            .is_ok_and(|(_, actual)| actual == sha256)
    {
        return Ok(cached);
    }
    let mut source = File::open(path)?;
    let mut output = NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let mut gzip = GzEncoder::new(BufWriter::new(output.as_file_mut()), Compression::default());
    io::copy(&mut source, &mut gzip)?;
    gzip.finish()?.flush()?;
    output.persist(&cached).map_err(|error| error.error)?;
    Ok(cached)
}

pub(super) fn route(path: PathBuf, zip_size: u64, sha256: [u8; 32]) -> MethodRouter {
    let compressed = Arc::new(OnceCell::new());
    get(move |headers: HeaderMap| {
        let path = path.clone();
        let compressed = Arc::clone(&compressed);
        async move {
            // The companion explicitly requests gzip. Other clients use the original ZIP.
            let accepts_gzip = headers
                .get(header::ACCEPT_ENCODING)
                .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"gzip"));
            let mut selected = path.as_path();
            if accepts_gzip {
                let source = path.clone();
                let result = compressed
                    .get_or_try_init(|| async move {
                        tokio::task::spawn_blocking(move || gzip_zip(&source, zip_size, sha256))
                            .await?
                    })
                    .await;
                match result {
                    Ok(file) => selected = file,
                    Err(error) => {
                        tracing::warn!("moddedmc: cannot compress resource pack: {error}");
                    }
                }
            }
            let encoded = selected != path;
            match serve(selected, encoded, zip_size).await {
                Ok(response) => Ok(response),
                Err(error) => {
                    tracing::warn!("moddedmc: cannot serve resource pack: {error}");
                    Err(StatusCode::INTERNAL_SERVER_ERROR)
                }
            }
        }
    })
}

async fn serve(path: &Path, gzip: bool, zip_size: u64) -> io::Result<Response> {
    let file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    let mut response = (
        [
            (header::CONTENT_TYPE, "application/zip".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::VARY, "Accept-Encoding".to_owned()),
        ],
        Body::from_stream(stream),
    )
        .into_response();
    if gzip {
        response
            .headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        response
            .headers_mut()
            .insert("x-uncompressed-content-length", zip_size.into());
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn cached_gzip_must_decode_to_the_offered_pack() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("pack.zip");
        let bytes = b"original archive";
        std::fs::write(&path, bytes)?;
        let prepare = || gzip_zip(&path, bytes.len() as u64, Sha256::digest(bytes).into());
        let cached = prepare()?;
        let expected = std::fs::read(&cached)?;
        // A valid gzip stream of the same decoded length can still contain other assets.
        let mut wrong = GzEncoder::new(File::create(&cached)?, Compression::fast());
        wrong.write_all(b"replaced archive")?;
        drop(wrong.finish()?);
        assert_eq!(std::fs::read(prepare()?)?, expected);
        // Reusing a verified encoding does not need the original file again.
        std::fs::remove_file(path.as_path())?;
        assert_eq!(std::fs::read(prepare()?)?, expected);
        Ok(())
    }
}
