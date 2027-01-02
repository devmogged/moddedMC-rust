//! Completion notices from background workers are delivered on the next
//! progress tick. Never move borrowed players or world handles to workers.
use std::sync::Mutex;

use moddedmc_api::{Command, commands::Commands, content, entities::Entities};

use crate::{BOSS_BARS, lock};

pub(super) type Recipient = [u8; 16];

pub(super) fn recipient(commands: Commands, command: &Command<'_>) -> Option<Recipient> {
    let player = command.player.as_ref()?;
    BOSS_BARS.get()?;
    commands.cached_player_uuid(command, player.name())
}

pub(super) fn queue(recipient: Option<Recipient>, message: String) {
    if let Some(recipient) = recipient {
        lock(&NOTICES).push(Notice { recipient, message });
    }
}

struct Notice {
    recipient: Recipient,
    message: String,
}
static NOTICES: Mutex<Vec<Notice>> = Mutex::new(Vec::new());

pub(super) fn deliver(world: content::World<'_>, entities: Entities) {
    let notices = std::mem::take(&mut *lock(&NOTICES));
    for notice in notices {
        entities.with_entity_uuid(world, notice.recipient, |_, entity| {
            if let Some(player) = entity.as_player()
                && player.permission_level().is_some_and(|level| level >= 4)
            {
                player.send_message(&notice.message);
            }
        });
    }
}
