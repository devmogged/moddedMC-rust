use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::{Pos, Vec3},
    content::{self, WorldExtension},
    entities::{self, EntitiesExtension},
};

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        let content = content::require()?;
        content.require_extension(WorldExtension::FilteredOutline)?;
        content.require_extension(WorldExtension::Outline)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("abi_outline_check", "Check filtered outline", 0)
    }

    fn command(&self, _: u64, command: Command<'_>) -> i32 {
        let passed = command.player.and_then(|player| player.with_entity_context(|world, _| {
            let ray = |from, to, tag| world.filtered_outline(from, to, tag);
            let from = [3200.5, 300.5, 3200.5];
            let end = [3205.5, 300.5, 3200.5];
            let log = ray(from, end, "#minecraft:logs");
            let custom = ray(from, end, "abi_outline:shield");
            let endpoint = ray(from, [3203., 300.5, 3200.5], "minecraft:logs");
            let inside = ray([3203.5, 300.5, 3200.5], end, "minecraft:logs");
            let miss = ray([3200.5, 300.75, 3202.5], [3205.5, 300.75, 3202.5], "minecraft:slabs");
            let slab = ray([3200.5, 300.25, 3202.5], [3205.5, 300.25, 3202.5], "minecraft:slabs");
            let cauldron = ray([3203.5, 302., 3204.5], [3204., 300.4, 3204.5], "minecraft:cauldrons");
            let first = world.outline(from, end);
            let torch = world.outline([3200.5, 300.3, 3206.5], [3205.5, 300.3, 3206.5]);
            let unfiltered_miss = world.outline([3200.5, 300.75, 3202.5], [3205.5, 300.75, 3202.5]);
            moddedmc_api::info(&format!("unfiltered outline first={first:?} torch={torch:?} miss={unfiltered_miss:?}"));
            moddedmc_api::info(&format!("outline fixture log={log:?} custom={custom:?} endpoint={endpoint:?} inside={inside:?} miss={miss:?} slab={slab:?} cauldron={cauldron:?}"));
            let at = |x, z| Pos { x, y: 300, z };
            log.is_some_and(|h| h.hit && h.tagged && !h.inside && h.face == 4 && h.block == at(3203, 3200) && h.location == Vec3([3203., 300.5, 3200.5]))
                && custom.is_some_and(|h| h.hit && h.tagged && h.block == at(3201, 3200) && h.location == Vec3([3201., 300.5, 3200.5]))
                && endpoint.is_some_and(|h| !h.hit && h.tagged && h.block == at(3203, 3200) && h.location == Vec3([3203., 300.5, 3200.5]))
                && inside.is_some_and(|h| h.hit && h.inside && h.tagged && (h.location.0[0] - 3203.502).abs() < 1e-8)
                && miss.is_some_and(|h| !h.hit && !h.tagged && h.block == at(3205, 3202))
                && slab.is_some_and(|h| h.hit && h.tagged && h.block == at(3203, 3202))
                && cauldron.is_some_and(|h| h.hit && h.tagged && h.face == 1 && (h.location.0[0] - 3203.875).abs() < 1e-8)
                && ray(from, end, "abi_outline:missing").is_none()
                && ray(from, [f64::NAN, 300., 3200.], "minecraft:logs").is_none()
                && ray([1000000., 300., 1000000.], [1000001., 300., 1000000.], "minecraft:logs").is_none()
                && ray(from, [4200., 300., 3200.], "minecraft:logs").is_none()
                && first.is_some_and(|h| h.hit && !h.tagged && !h.inside && h.face == 4 && h.block == at(3201, 3200) && h.location == Vec3([3201., 300.5, 3200.5]))
                && torch.is_some_and(|h| h.hit && !h.tagged && h.block == at(3202, 3206) && h.location.0[0] > 3202. && h.location.0[0] < 3203.)
                && unfiltered_miss.is_some_and(|h| !h.hit && !h.tagged && h.location == Vec3([3205.5, 300.75, 3202.5]))
                && world.outline(from, [f64::NAN, 300., 3200.]).is_none()
                && world.outline([1000000., 300., 1000000.], [1000001., 300., 1000000.]).is_none()
                && world.outline(from, [4200., 300., 3200.]).is_none()
        })).unwrap_or(false);
        moddedmc_api::info(&format!("abi outline passed={passed}"));
        i32::from(passed)
    }
}
moddedmc_api::export_mod!(Fixture, id = "abi_outline");
