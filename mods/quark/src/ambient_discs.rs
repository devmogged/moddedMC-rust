//! AmbientDiscsModule's eight jukebox records.
use moddedmc_api::{RegistrationError, Registry};

use crate::{endermosh, module_enabled};

const SONGS: [&str; 8] = [
    "drips", "ocean", "rain", "wind", "fire", "clock", "crickets", "chatter",
];

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if module_enabled("ambient-discs.json") {
        for song in SONGS {
            endermosh::register_disc(
                registry,
                &format!("quark:music_disc_{song}"),
                "Ambience Disc",
                &format!("quark:item/music_disc_{song}"),
                &format!("quark:ambient/{song}"),
            )?;
        }
    }
    Ok(())
}
