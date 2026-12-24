//! Released ControllerContainerMenu: actual stored energy (even when the
//! controller's redstone mode cuts the network), and its own redstone control.
//! This is not the wireless Grid catalogue and owns no physical item slots.
use crate::{
    MENU_SLOTS, PORT_POWER, Role, Runtime, SESSION_TTL, SESSIONS, Session, Stack, blocks,
    decorated, energy,
    settings::{Compound, Settings},
    storage_policy::Redstone,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    inventory_menu::{Access, Control},
};
use std::sync::atomic::{AtomicBool, Ordering};

const KEY: &str = "rm";
const REDSTONE_SLOT: usize = 49;
pub(super) static HAS_VIEWS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Default)]
pub(crate) struct Mode(Redstone);

impl Settings for Mode {
    fn decode(root: &Compound) -> Option<Self> {
        let mode = match root.get(KEY) {
            None => Redstone::Ignore,
            Some(Value::Int(id)) => i8::try_from(*id)
                .ok()
                .and_then(Redstone::from_id)
                .unwrap_or_default(),
            _ => return None,
        };
        Some(Self(mode))
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        // AbstractBaseNetworkNodeContainerBlockEntity saves rm as an int.
        // Do not touch the actual energy buffer or a physical item payload.
        root.insert(KEY.into(), Value::Int(i32::from(self.0.id())));
        Some(())
    }
}

impl Mode {
    pub(crate) fn from_snapshot(snapshot: &EntitySnapshot) -> Option<Self> {
        Self::decode(&fastnbt::from_bytes(&snapshot.nbt).ok()?)
    }

    pub(crate) fn active(self, powered: bool) -> bool {
        self.0.active(powered)
    }
}

pub(super) fn is_panel(session: &Session) -> bool {
    session.role == Role::Controller && !session.opened.wireless()
}

pub(super) fn render(
    api: Runtime,
    before: &EntitySnapshot,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<()> {
    let (stored, capacity) = energy::status_from_snapshot(api, before)?;
    let mode = Mode::from_snapshot(before)?;
    let (definition, _) = blocks::kind(api.content, before.state)?;
    let (icon, label) = if definition.base() == "refinedstorage:creative_controller" {
        ("minecraft:netherite_block", "Unlimited FE".to_owned())
    } else {
        ("minecraft:redstone", format!("{stored} / {capacity} FE"))
    };
    slots[22] = Some(decorated(&Stack::of(icon)?, Some(&label), &[], false)?);
    slots[REDSTONE_SLOT] = Some(decorated(
        &Stack::of(mode.0.icon())?,
        Some(mode.0.name()),
        &[],
        false,
    )?);
    controls.push(Control {
        slot: REDSTONE_SLOT as u8,
        tag: PORT_POWER,
    });
    Some(())
}

pub(super) fn cycle(world: World<'_>, site: Pos, before: &EntitySnapshot) -> Option<()> {
    let mut root = fastnbt::from_bytes(&before.nbt).ok()?;
    let mut mode = Mode::decode(&root)?;
    mode.0 = mode.0.next();
    mode.encode(&mut root)?;
    world
        .compare_entity(site, before, &fastnbt::to_bytes(&root).ok()?)
        .then_some(())
}

/// EnergyInfo.detectChanges is a four-per-second observer of the actual
/// Controller, not a new opening or a write to its charge. All top cells stay
/// read-only; the redstone control remains the original authorized menu action.
pub(super) fn tick(api: Runtime, world: World<'_>, dimension: &str, now: u64) {
    if !now.is_multiple_of(5) || !HAS_VIEWS.load(Ordering::Acquire) {
        return;
    }
    let current_tick = moddedmc_api::tick_count();
    let Ok(views) = SESSIONS.lock() else { return };
    let visible = views
        .values()
        .any(|s| is_panel(s) && current_tick.saturating_sub(s.created) <= SESSION_TTL);
    let sessions = views
        .iter()
        .filter(|(_, s)| {
            is_panel(s)
                && s.dimension == dimension
                && current_tick.saturating_sub(s.created) <= SESSION_TTL
        })
        .map(|(id, s)| (*id, s.clone()))
        .collect::<Vec<_>>();
    HAS_VIEWS.store(visible, Ordering::Release);
    drop(views);
    let access = [Access {
        take: false,
        insert: false,
    }; MENU_SLOTS];
    for (id, session) in sessions {
        let Some(before) = world.entity_snapshot(session.site) else {
            continue;
        };
        if before.incarnation != session.incarnation
            || !blocks::same_view_state(api.content, session.state, before.state)
            || session.snapshot == before.nbt
        {
            continue;
        }
        let mut slots = vec![None; MENU_SLOTS];
        if render(api, &before, &mut slots, &mut Vec::new()).is_none() {
            continue;
        }
        if api
            .managed
            .mutate(world, api.matrix_kind, id, &access, &slots, || {
                world.entity_snapshot(session.site).is_some_and(|current| {
                    current.incarnation == before.incarnation
                        && current.nbt == before.nbt
                        && current.state == before.state
                })
            })
            && let Ok(mut views) = SESSIONS.lock()
            && let Some(view) = views.get_mut(&id)
            && is_panel(view)
            && view.incarnation == session.incarnation
        {
            view.snapshot.clone_from(&before.nbt);
            view.state = before.state;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_redstone_mode_only_changes_its_own_saved_field() -> Result<(), &'static str> {
        let root = Compound::from([
            ("stored".into(), Value::Long(417)),
            ("CustomName".into(), Value::String("Actual".into())),
        ]);
        let mode = Mode::decode(&root).ok_or("default mode")?;
        assert!(mode.active(false));
        assert!(mode.active(true));

        let mut image = root.clone();
        Mode(Redstone::High).encode(&mut image).ok_or("high mode")?;
        assert_eq!(image.get(KEY), Some(&Value::Int(1)));
        let mode = Mode::decode(&image).ok_or("saved mode")?;
        assert!(!mode.active(false));
        assert!(mode.active(true));
        Mode(Redstone::Low).encode(&mut image).ok_or("low mode")?;
        let mode = Mode::decode(&image).ok_or("saved mode")?;
        assert!(mode.active(false));
        assert!(!mode.active(true));
        image.remove(KEY);
        assert_eq!(image, root);
        Ok(())
    }
}
