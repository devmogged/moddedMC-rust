//! The relay's input graph uses all faces except its controlled output.
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    inventory_menu::{Action, Control},
};

use crate::{
    Runtime, Stack, decorated, graph, release_catalog,
    settings::{self, Compound, Settings},
    storage_policy::Redstone,
};

const REDSTONE: u64 = 9600;
const MODE: &str = "rm";

pub(crate) struct Config {
    redstone: Redstone,
}

impl Settings for Config {
    fn decode(root: &Compound) -> Option<Self> {
        let redstone = match root.get(MODE) {
            None => Redstone::Low,
            Some(Value::Int(mode)) => Redstone::from_id(i8::try_from(*mode).ok()?)?,
            _ => return None,
        };
        Some(Self { redstone })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        root.insert(MODE.into(), Value::Int(i32::from(self.redstone.id())));
        Some(())
    }
}

pub(crate) fn open(world: World<'_>, site: Pos) -> bool {
    settings::load::<Config>(world, site)
        .is_some_and(|config| config.redstone.active(world.has_neighbor_signal(site)))
}

pub(crate) fn render(
    world: World<'_>,
    site: Pos,
    label: &str,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let config = settings::load::<Config>(world, site)?;
    slots[45] = Stack::of(config.redstone.icon())
        .and_then(|icon| decorated(&icon, Some(config.redstone.name()), &[], false));
    controls.push(Control {
        slot: 45,
        tag: REDSTONE,
    });
    Some(label.to_owned())
}

pub(crate) fn action(ctx: &Action<'_>, site: Pos) -> bool {
    ctx.tag == REDSTONE
        && settings::update::<Config>(ctx.world, site, |config| {
            config.redstone = config.redstone.next();
            true
        })
}

pub(crate) fn refresh_active_cached(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    state: u32,
    id: &str,
    networks: &mut Vec<crate::network::Network>,
) {
    if world.entity_snapshot(site).is_none()
        && let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": id, "x": site.x, "y": site.y, "z": site.z
        }))
    {
        world.restore_block_entity(site, &bytes);
    }
    let active = open(world, site)
        && (networks.iter().any(|net| net.nodes.contains_key(&site))
            || match graph(api, world, site) {
                Ok(net) => {
                    networks.push(net);
                    true
                }
                Err(_) => false,
            });
    if let Some(next) = release_catalog::active_state(api.content, state, active)
        && state != next
    {
        world.compare_state(site, state, next);
    }
}
