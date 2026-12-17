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

pub(super) fn manifest_route(
    cache: &Path,
    manifest_hex: &str,
    manifest: &[u8],
) -> io::Result<MethodRouter> {
    let path = cache.join(format!("manifest-{manifest_hex}.json"));
    write_manifest(&path, manifest)?;
    Ok(get(move || {
        let path = path.clone();
        async move {
            match serve_manifest(&path).await {
                Ok(response) => Ok(response),
                Err(error) => {
                    tracing::warn!("moddedmc: cannot serve content pack manifest: {error}");
                    Err(StatusCode::INTERNAL_SERVER_ERROR)
                }
            }
        }
    }))
}

fn write_manifest(path: &Path, manifest: &[u8]) -> io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() == manifest.len() as u64) {
        return Ok(());
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut output = NamedTempFile::new_in(parent)?;
    output.write_all(manifest)?;
    output.flush()?;
    match output.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.error),
    }
}

async fn serve_manifest(path: &Path) -> io::Result<Response> {
    let file = tokio::fs::File::open(path).await?;
    let size = file.metadata().await?.len();
    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;

    use super::*;

    #[tokio::test]
    async fn manifest_is_written_and_streamed_from_disk() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("manifest-deadbeef.json");
        let payload = br#"{"assets":[{"hash":"abc"}]}"#;
        write_manifest(&path, payload)?;
        write_manifest(&path, payload)?;

        let response = serve_manifest(&path).await?;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE),
            Some(&HeaderValue::from_static("application/json"))
        );
        assert_eq!(
            response.headers().get(header::CONTENT_LENGTH),
            Some(&HeaderValue::from_str(&payload.len().to_string())?)
        );
        let body = to_bytes(response.into_body(), 1024).await?;
        assert_eq!(body.as_ref(), payload);
        Ok(())
    }
}
