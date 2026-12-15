//! NetworkScreenSize determines the visible stock. Only the crafting inputs,
//! result and buttons use real positions on the six-row inventory.
use crate::{craft, release_layouts as sizes, stack::Request};
use moddedmc_api::{
    Player,
    catalogue_panel::{self, Page, Panels},
    inventory_menu::MenuKind,
    native_screen::{Layout, Role, Slot, Texture, TextureRegion},
};
use std::sync::OnceLock;

static SERVICE: OnceLock<Panels> = OnceLock::new();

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
