//! One bounded boot snapshot for the mod's section-specific server settings.
use std::{fs::File, io::Read, sync::LazyLock};

const MAX_BYTES: u64 = 64 * 1024;

pub(crate) fn source() -> &'static str {
    static SOURCE: LazyLock<String> = LazyLock::new(|| {
        let path = moddedmc_api::data_dir().join("server.toml");
        let read = || -> Result<String, String> {
            let file = match File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(String::new());
                }
                Err(error) => return Err(error.to_string()),
            };
            let mut source = String::new();
            file.take(MAX_BYTES + 1)
                .read_to_string(&mut source)
                .map_err(|error| error.to_string())?;
            if source.len() as u64 > MAX_BYTES {
                return Err("server.toml exceeds the configuration size limit".into());
            }
            Ok(source)
        };
        read().unwrap_or_else(|error| {
            moddedmc_api::warn(&format!("Create: cannot read {}: {error}", path.display()));
            String::new()
        })
    });
    &SOURCE
}
