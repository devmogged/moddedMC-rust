//! Persistent jukebox state; behavior is based on the pinned Sophisticated Backpacks and Core release.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Playback {
    #[default]
    Stopped,
    Playing,
}
