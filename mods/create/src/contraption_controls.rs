//! The filters and controls that enable or disable actors on a moving contraption.

pub(crate) mod floors;
mod view;
pub(crate) use view::{Stationary, View};

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    abi::Pos,
    content::{Block, Content, Placement, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, TAGS,
    filtering::{Compound, same_item},
    nearest_looking_direction,
    processing_recipes::item_id,
};

pub(crate) const ID: &str = "create:contraption_controls";
const FILTER_TAG: &str = "create:contraption_controlled";
const FACES: [(u8, u8); 4] = [(2, 0), (5, 1), (3, 2), (4, 3)];

#[derive(Clone, Debug)]
pub(crate) struct MountedView {
    pub(crate) index: usize,
    pub(crate) control: Control,
    pub(crate) filter: Option<Value>,
    pub(crate) view: View,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Control {
    pub(crate) facing: u8,
    open: bool,
    virtual_: bool,
    wet: bool,
}

impl Control {
    fn all() -> impl Iterator<Item = (Self, u8)> {
        FACES.into_iter().flat_map(|(facing, turns)| {
            [false, true].into_iter().flat_map(move |open| {
                [false, true].into_iter().flat_map(move |virtual_| {
                    [false, true].map(move |wet| {
                        (
                            Self {
                                facing,
                                open,
                                virtual_,
                                wet,
                            },
                            turns,
                        )
                    })
                })
            })
        })
    }

    fn properties(self) -> String {
        format!(
            "facing={},open={},virtual={},waterlogged={}",
            DIRECTIONS[usize::from(self.facing)],
            self.open,
            self.virtual_,
            self.wet,
        )
    }

    fn state(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }

    fn filter_center(self) -> [f32; 3] {
        // ControlsSlot: voxel (8, 14, 5.5) toward the console's front, scale .508.
        let direction = crate::kinetics::FACES[usize::from(self.facing)];
        [
            0.5 + direction[0] as f32 * (2.5 / 16.0),
            14.0 / 16.0,
            0.5 + direction[2] as f32 * (2.5 / 16.0),
        ]
    }

    fn filter_hit(self, hit: [f32; 3]) -> bool {
        hit.into_iter()
            .zip(self.filter_center())
            .map(|(hit, center)| (hit - center).powi(2))
            .sum::<f32>()
            < (0.508_f32 / 2.0).powi(2)
    }
}

fn shape(mut turns: u8) -> [ShapeBox; 4] {
    let mut boxes = [
        ShapeBox {
            min: [0, 0, 6],
            max: [2, 16, 16],
        },
        ShapeBox {
            min: [14, 0, 6],
            max: [16, 16, 16],
        },
        ShapeBox {
            min: [0, 0, 14],
            max: [16, 16, 16],
        },
        ShapeBox {
            min: [0, 0, 7],
            max: [16, 12, 16],
        },
    ];
    while turns != 0 {
        for bounds in &mut boxes {
            let [x0, y0, z0] = bounds.min;
            let [x1, y1, z1] = bounds.max;
            bounds.min = [16 - z1, y0, x0];
            bounds.max = [16 - z0, y1, x1];
        }
        turns -= 1;
    }
    boxes
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows = Control::all()
        .map(|(state, turns)| (state.properties(), state.wet, turns, shape(turns)))
        .collect::<Vec<_>>();
    let states = rows
        .iter()
        .map(|(properties, wet, turns, shape)| State {
            properties,
            physical: if *wet {
                "minecraft:cut_copper_slab[type=bottom,waterlogged=true]"
            } else {
                "minecraft:cut_copper_slab[type=bottom,waterlogged=false]"
            },
            model: "create:block/contraption_controls/block",
            rotating_model: "",
            x: 0,
            y: i16::from(*turns) * 90,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape,
        })
        .collect::<Vec<_>>();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Contraption Controls",
            entity: ID,
            item_model: "create:item/contraption_controls",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut std::collections::HashMap<u32, Control>) {
    for (control, _) in Control::all() {
        if let Some(state) = control.state(content) {
            states.insert(state, control);
        }
    }
}

pub(crate) fn place(args: &Placement<'_>) -> Option<u32> {
    Control {
        facing: nearest_looking_direction(args.yaw, 0.0) ^ u8::from(!args.sneak),
        open: false,
        virtual_: false,
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
    }
    .state(*CONTENT.get()?)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct Data {
    pub(crate) disabled: bool,
    powered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) filter: Option<Value>,
}

impl Data {
    fn load(world: World<'_>, pos: Pos) -> Self {
        world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }

    pub(crate) fn decode(data: &Compound) -> Option<Self> {
        fastnbt::from_value(&Value::Compound(data.clone())).ok()
    }

    fn save(&self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }
}

pub(crate) fn update_power(world: World<'_>, pos: Pos) -> Data {
    let powered = world.has_neighbor_signal(pos);
    let mut data = Data::load(world, pos);
    if data.powered != powered {
        data.powered = powered;
        data.disabled = powered;
        data.save(world, pos);
    }
    data
}

pub(crate) fn use_block(context: &UseBlock<'_>, control: Control) -> BlockUseResult {
    let Some(player) = context.player.filter(|player| player.may_build()) else {
        return BlockUseResult::Pass;
    };
    let item = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
    let id = item.as_ref().and_then(item_id);
    if id == Some("create:wrench") {
        return BlockUseResult::TryEmptyHand;
    }
    let mut data = Data::load(context.world, context.position);
    if control.filter_hit(context.hit) {
        if id.is_some_and(|id| {
            !TAGS
                .get()
                .is_some_and(|tags| tags.contains("item", FILTER_TAG, id))
        }) {
            context.action_bar("Invalid actor filter");
            return BlockUseResult::Success;
        }
        data.filter = item
            .as_ref()
            .map(|stack| crate::belt_inventory::with_count(stack, 1));
        if data.save(context.world, context.position) {
            context.action_bar(&format!("Actor filter: {}", id.unwrap_or("all actors")));
            crate::with_world(context.world, |kinetics| {
                kinetics.contraption_control_views.show_at(
                    context.world,
                    context.position,
                    control,
                    data,
                    false,
                )
            });
        }
        return BlockUseResult::Success;
    }
    if context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    data.disabled = !data.disabled;
    if data.save(context.world, context.position) {
        if let Some(player) = player.as_player() {
            player.action_bar(&status(data.filter.as_ref(), !data.disabled));
        }
        click_sound(
            context.world,
            [context.position.x, context.position.y, context.position.z]
                .map(|n| f64::from(n) + 0.5),
            data.disabled,
        );
        crate::with_world(context.world, |kinetics| {
            kinetics.contraption_control_views.show_at(
                context.world,
                context.position,
                control,
                data,
                true,
            )
        });
    }
    BlockUseResult::Success
}

pub(crate) fn status(filter: Option<&Value>, enabled: bool) -> String {
    let actor = filter.and_then(item_id).unwrap_or("All actors");
    let state = if enabled { "enabled" } else { "disabled" };
    format!("{actor} {state}")
}

pub(crate) fn click_sound(world: World<'_>, pos: [f64; 3], disabled: bool) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            pos,
            "create:controller_click",
            SOUND_BLOCKS,
            1.0,
            if disabled { 0.8 } else { 1.5 },
        );
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct DisabledActors(Vec<Value>);

impl DisabledActors {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn contains(&self, filter: Option<&Value>) -> bool {
        self.0.iter().any(|value| {
            item_id(value).is_none() || filter.is_some_and(|filter| same_item(value, filter, true))
        })
    }

    pub(crate) fn disables(&self, id: &str) -> bool {
        self.0.iter().any(|value| match item_id(value) {
            None => true,
            Some(item) => {
                item == id
                    && crate::filtering::compound(value)
                        .and_then(|stack| stack.get("components"))
                        .and_then(crate::filtering::compound)
                        .is_none_or(Compound::is_empty)
            }
        })
    }

    pub(crate) fn disable(&mut self, filter: Option<Value>) {
        if !self.contains(filter.as_ref()) {
            self.0
                .push(filter.unwrap_or_else(|| Value::Compound(Compound::new())));
        }
    }

    pub(crate) fn toggle<'a>(
        &mut self,
        filter: Option<Value>,
        actors: impl Iterator<Item = &'a str>,
    ) -> bool {
        let disabled = self.contains(filter.as_ref());
        if filter.is_none() {
            self.0.clear();
        } else if disabled {
            let all = self.contains(None);
            self.0.retain(|value| {
                item_id(value).is_some()
                    && filter
                        .as_ref()
                        .is_none_or(|filter| !same_item(value, filter, true))
            });
            if all {
                for actor in actors {
                    let actor = fastnbt::nbt!({"id": actor, "count": 1});
                    if filter
                        .as_ref()
                        .is_none_or(|filter| !same_item(&actor, filter, true))
                    {
                        self.disable(Some(actor));
                    }
                }
            }
        }
        if !disabled {
            self.disable(filter);
        }
        !disabled
    }
}

pub(crate) fn is_filterable(id: &str) -> bool {
    TAGS.get()
        .is_some_and(|tags| tags.contains("item", FILTER_TAG, id))
}

pub(crate) fn is_door_filter(filter: &Value) -> bool {
    item_id(filter).is_some_and(|id| {
        TAGS.get()
            .is_some_and(|tags| tags.contains("item", "minecraft:doors", id))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_specific_control_reenables_only_its_actor_after_a_global_disable() {
        let drill = "create:mechanical_drill";
        let saw = "create:mechanical_saw";
        let filter = fastnbt::nbt!({"id": drill, "count": 1});
        let mut disabled = DisabledActors::default();
        assert!(disabled.toggle(None, [drill, saw].into_iter()));
        assert!(disabled.disables(drill));
        assert!(disabled.disables(saw));
        assert!(!disabled.toggle(Some(filter), [drill, saw].into_iter()));
        assert!(!disabled.disables(drill));
        assert!(disabled.disables(saw));
        let bytes =
            fastnbt::to_bytes(&fastnbt::nbt!({"Actors": fastnbt::to_value(&disabled).unwrap()}))
                .unwrap();
        let saved: Compound = fastnbt::from_bytes(&bytes).unwrap();
        let disabled: DisabledActors = fastnbt::from_value(&saved["Actors"]).unwrap();
        assert!(!disabled.disables(drill));
        assert!(disabled.disables(saw));
    }
}
