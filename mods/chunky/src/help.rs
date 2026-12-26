// HelpCommand pages the registered commands eight at a time for players.
// "border" belongs to the optional add-on, not to this command tree.
const PAGE_SIZE: usize = 8;
const COMMANDS: &[&str] = &[
    "start [world|*] [shape] [x z] [radiusX] [radiusZ]",
    "pause [world]",
    "continue [world]",
    "cancel [world] then /chunky confirm within 60s",
    "world [world]",
    "worldborder [world]",
    "center [x z]",
    "spawn",
    "radius <x> [z]",
    "corners <x1> <z1> <x2> <z2>",
    "shape <name>",
    "pattern <name> [csv file name]",
    "silent",
    "quiet <seconds>",
    "limit <chunks per second> (0 disables)",
    "trim [inside|outside] [filters] (back up first)",
    "selection",
    "progress [world]",
    "reload [config|tasks]",
];

pub(super) fn menu(player: bool, input: Option<&str>) -> String {
    let pages = COMMANDS.len().div_ceil(PAGE_SIZE);
    let page = input
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(1)
        .max(1);
    let index = (page as usize - 1) % pages;
    let (entries, mut result) = if player {
        let first = index * PAGE_SIZE;
        let last = (first + PAGE_SIZE).min(COMMANDS.len());
        (
            &COMMANDS[first..last],
            format!("[Chunky] Help {}/{pages}", index + 1),
        )
    } else {
        (COMMANDS, String::from("[Chunky] Commands"))
    };
    for usage in entries {
        result.push_str("\n/chunky ");
        result.push_str(usage);
    }
    if player && index + 1 < pages {
        result.push_str(&format!("\nMore: /chunky help {}", index + 2));
    } else {
        result.push_str("\nDiagnostics: /chunky debug map or /chunky debug errors");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_pages_partition_the_console_menu_in_release_order() {
        let console = menu(false, None);
        let commands = |s: &str| {
            s.lines()
                .filter(|line| line.starts_with("/chunky "))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let mut all = Vec::new();
        for (page, count) in [("1", 8), ("2", 8), ("3", 3)] {
            let entries = commands(&menu(true, Some(page)));
            assert_eq!(entries.len(), count);
            all.extend(entries);
        }
        assert_eq!(all, commands(&console));
        assert_eq!(menu(false, Some("2")), console);
        for input in ["0", "-1", "4", "not-a-page", "2147483648"] {
            assert_eq!(menu(true, Some(input)), menu(true, None));
        }
    }
}
