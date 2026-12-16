//! NetworkScreenSize determines the visible stock. Only the crafting inputs,
//! result and buttons use real positions on the six-row inventory.
use crate::{
    Listing, craft, release_layouts as sizes,
    stack::{Request, Sort},
};
use moddedmc_api::{
    Player,
    catalogue_panel::{self, Page, Panels},
    inventory_menu::MenuKind,
    native_screen::{Layout, Role, Slot, Texture, TextureRegion},
};
use std::sync::OnceLock;

static SERVICE: OnceLock<Panels> = OnceLock::new();

pub(super) enum Button {
    Action,
    Focus(bool),
    Viewer(bool),
}

/// ButtonRequest draws a background and then an icon from the same atlas.
/// The item remains usable in the ordinary chest if no panel is available.
pub(super) fn button(id: &str, label: &str, icon: [u16; 4], button: Button) -> Option<Vec<u8>> {
    let (kind, selected, offset) = match button {
        Button::Action => ("action", false, 0),
        Button::Focus(on) => ("focus", on, 8),
        Button::Viewer(on) => ("viewer", on, 0),
    };
    let [u, v, w, h] = icon.map(i32::from);
    let [aw, ah] = sizes::ICON_ATLAS.map(i32::from);
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": id,
        "count": 1i32,
        "components": {
            "minecraft:custom_name": label,
            "minecraft:custom_data": {
                "moddedmc:catalogue_button": {
                    "kind": kind, "selected": (i8::from(selected)), "offset_x": offset,
                    "texture": "storagenetwork:textures/gui/cable.png",
                    "atlas_width": aw, "atlas_height": ah,
                    "u": u, "v": v, "width": w, "height": h,
                    "background_u": 176, "background_v": 52, "hover_u": 192
                }
            }
        }
    }))
    .ok()
}

impl Listing {
    pub fn controls(self, slots: &mut [Option<Vec<u8>>], search_controls: bool) {
        let sort = match self.mode {
            Sort::Amount => sizes::ICON_SORT_AMT,
            Sort::Mod => sizes::ICON_SORT_MOD,
            Sort::Name => sizes::ICON_SORT_NAME,
        };
        slots[craft::SORT_SLOT] = button(
            "minecraft:clock",
            &format!("Sort by {}", self.mode.label()),
            sort,
            Button::Action,
        );
        let (label, icon) = if self.descending {
            ("Descending", sizes::ICON_SORT_DOWN)
        } else {
            ("Ascending", sizes::ICON_SORT_UP)
        };
        slots[craft::DIRECTION_SLOT] = button("minecraft:comparator", label, icon, Button::Action);
        if search_controls {
            let (label, icon) = if self.focus {
                ("Auto-focus search on", sizes::ICON_RED)
            } else {
                ("Auto-focus search off", sizes::ICON_GREY)
            };
            slots[craft::FOCUS_SLOT] =
                button("minecraft:spyglass", label, icon, Button::Focus(self.focus));
            let (label, icon) = if self.sync {
                ("Sync JEI search on", sizes::ICON_JEI_GREEN)
            } else {
                ("Sync JEI search off", sizes::ICON_JEI_RED)
            };
            slots[craft::SYNC_SLOT] =
                button("minecraft:book", label, icon, Button::Viewer(self.sync));
        }
    }
}

pub fn start() {
    if let Ok(panels) = catalogue_panel::require() {
        let _ = SERVICE.set(panels);
    }
}

#[derive(Clone, Copy)]
pub enum Shape {
    Normal,
    Large,
    Expanded,
}

impl Shape {
    pub fn enabled(self, player: &Player<'_>) -> Option<Self> {
        SERVICE.get()?.available(player).then_some(self)
    }

    fn grid(self) -> [u16; 2] {
        match self {
            Self::Normal => sizes::NORMAL,
            Self::Large => sizes::LARGE,
            Self::Expanded => sizes::EXPANDED,
        }
    }

    pub fn window(self) -> (usize, usize) {
        let [columns, rows] = self.grid().map(usize::from);
        (columns * rows, columns)
    }

    pub fn show(self, player: &Player<'_>, kind: MenuKind, id: u64, visible: &[Request]) -> bool {
        let Some(service) = SERVICE.get() else {
            return false;
        };
        let [columns, rows] = self.grid();
        let expanded = matches!(self, Self::Expanded);
        let ([width, height], inventory, search, resource) = match self {
            Self::Normal => (
                sizes::STANDARD_SIZE,
                [8, 174, 232],
                [81, 96, 85],
                "storagenetwork:textures/gui/request.png",
            ),
            Self::Large => (
                sizes::STANDARD_SIZE,
                [8, 174, 232],
                [81, 160, 85],
                "storagenetwork:textures/gui/inventory.png",
            ),
            Self::Expanded => (
                [472, 84 + 66 + rows * 18 + 10],
                [8, 452, 510],
                [161, 396, 85],
                "storagenetwork:textures/gui/expanded.png",
            ),
        };
        let mut slots = Vec::new();
        let mut place = |index: usize, role, x, y| {
            slots.push(Slot {
                index: index as u8,
                role,
                x,
                y,
            })
        };
        let (x, y) = if expanded {
            (161, 408)
        } else {
            (6, search[1] - 4)
        };
        place(craft::DIRECTION_SLOT, Role::Control, x, y);
        place(craft::SORT_SLOT, Role::Control, x + 16, y);
        place(craft::SYNC_SLOT, Role::Control, x + 32, y);
        // Keep the 16-pixel fallback slot inside the frame. The six-pixel
        // sprite starts eight pixels into the slot, just past the edit box.
        place(
            craft::FOCUS_SLOT,
            Role::Control,
            search[0] + search[2] - 6,
            search[1] - 2,
        );
        if !matches!(self, Self::Large) {
            let top = if expanded { 395 } else { 110 };
            for (i, index) in craft::MATRIX.into_iter().enumerate() {
                let i = i as u16;
                place(index, Role::Input, 8 + 18 * (i % 3), top + 18 * (i / 3));
            }
            place(craft::RESULT_SLOT, Role::Result, 101, top + 18);
            place(craft::CLEAR_SLOT, Role::Control, 62, top - 1);
            if !expanded {
                place(craft::FULL_STACK_SLOT, Role::Control, 124, top + 18);
            }
        }
        let regions = [TextureRegion {
            x: 0,
            y: 0,
            u: 0,
            v: 0,
            width,
            height,
        }];
        let texture = Texture {
            resource,
            width: if expanded { width } else { 256 },
            height,
            status_y: 0,
            regions: &regions,
        };
        service.show(
            player,
            kind,
            id,
            Page {
                layout: Layout {
                    width,
                    height,
                    inventory,
                    slots: &slots,
                },
                texture: Some(texture),
                grid: [if expanded { 10 } else { 8 }, 10, columns, rows],
                search,
                scroll: [craft::PREVIOUS_SLOT as u8, craft::NEXT_SLOT as u8],
            },
            visible
                .iter()
                .map(|row| (row.sample.raw.as_slice(), row.total)),
        )
    }
}
