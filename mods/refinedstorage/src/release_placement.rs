// Generated from the released placement methods by scripts/port_blocks.py.
use moddedmc_api::content::placement::LookRule;

pub(crate) const ORIENTED_MACHINE: LookRule = LookRule::Oriented {
    down: -65.0,
    up: 65.0,
};

pub(crate) fn oriented_machine_next(state: &str) -> Option<&'static str> {
    Some(match state {
        "north" => "east",
        "east" => "south",
        "south" => "west",
        "west" => "up_north",
        "up_north" => "up_east",
        "up_east" => "up_south",
        "up_south" => "up_west",
        "up_west" => "down_north",
        "down_north" => "down_east",
        "down_east" => "down_south",
        "down_south" => "down_west",
        "down_west" => "north",
        _ => return None,
    })
}
