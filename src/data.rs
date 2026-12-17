use serde::Deserialize;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Dungeon {
    pub id: u32,
    pub layout: u32,
    pub difficulties: Vec<String>,
    pub src: String,
    pub w: u32,
    pub h: u32,
    pub ring: f64,
    pub door: Spot,
    pub orange: Spot,
    pub keys: Vec<Spot>,
    pub eggs: Vec<Spot>,
    /// Map family shown after the layout number, e.g. "Caves" for the Season 2 Crystal Cavern.
    #[serde(default)]
    pub zone: String,
    /// Tide Pearl altars (Caves only), from the game's room data; only some hold a pearl each run.
    #[serde(default)]
    pub altars: Vec<Spot>,
    /// Key room exit teleports (Caves only): puppet 710049 in the game's room data.
    #[serde(default)]
    pub tp_exits: Vec<Spot>,
    /// Possible key room entrance teleports (Caves only): the game data holds only a spot, with no object,
    /// and more spots than key rooms, so which ones are live each run is unconfirmed.
    #[serde(default)]
    pub tp_maybe: Vec<Spot>,
}

impl Dungeon {
    pub fn name(&self) -> String {
        if self.zone.is_empty() { format!("Layout {}", self.layout) } else { format!("Layout {} · {}", self.layout, self.zone) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorWay {
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
    Nw,
}

pub const WAYS: [DoorWay; 8] = [
    DoorWay::N,
    DoorWay::Ne,
    DoorWay::E,
    DoorWay::Se,
    DoorWay::S,
    DoorWay::Sw,
    DoorWay::W,
    DoorWay::Nw,
];

impl DoorWay {
    pub fn label(self) -> &'static str {
        match self {
            DoorWay::N => "above",
            DoorWay::Ne => "up and to the right of",
            DoorWay::E => "to the right of",
            DoorWay::Se => "down and to the right of",
            DoorWay::S => "below",
            DoorWay::Sw => "down and to the left of",
            DoorWay::W => "to the left of",
            DoorWay::Nw => "up and to the left of",
        }
    }

    /// Degrees clockwise from pointing right. Matches the website arrows.
    pub fn deg(self) -> f32 {
        match self {
            DoorWay::N => -90.0,
            DoorWay::Ne => -45.0,
            DoorWay::E => 0.0,
            DoorWay::Se => 45.0,
            DoorWay::S => 90.0,
            DoorWay::Sw => 135.0,
            DoorWay::W => 180.0,
            DoorWay::Nw => -135.0,
        }
    }
}

pub fn load_dungeons() -> Vec<Dungeon> {
    serde_json::from_str(include_str!("../assets/dungeons.json")).expect("dungeon data")
}

/// Zone name of the Season 2 Crystal Cavern layouts.
pub const CAVES: &str = "Caves";

/// Keeps only the cave maps; a difficulty with none keeps all its maps, so the filter never empties the grid.
pub fn only_caves(maps: Vec<&Dungeon>) -> Vec<&Dungeon> {
    if !maps.iter().any(|d| d.zone == CAVES) { return maps; }
    maps.into_iter().filter(|d| d.zone == CAVES).collect()
}

pub fn maps_for<'a>(all: &'a [Dungeon], difficulty: &str) -> Vec<&'a Dungeon> {
    all.iter()
        .filter(|dungeon| dungeon.difficulties.iter().any(|item| item == difficulty))
        .collect()
}

pub fn door_way(dungeon: &Dungeon) -> DoorWay {
    let dx = dungeon.door.x - dungeon.orange.x;
    let dy = dungeon.door.y - dungeon.orange.y;
    let ax = dx.abs();
    let ay = dy.abs();
    if ax > ay * 1.5 {
        return if dx > 0.0 { DoorWay::E } else { DoorWay::W };
    }
    if ay > ax * 1.5 {
        return if dy > 0.0 { DoorWay::S } else { DoorWay::N };
    }
    if dx > 0.0 {
        if dy < 0.0 { DoorWay::Ne } else { DoorWay::Se }
    } else if dy < 0.0 {
        DoorWay::Nw
    } else {
        DoorWay::Sw
    }
}

pub fn door_span(dungeon: &Dungeon) -> f64 {
    let dx = (dungeon.door.x - dungeon.orange.x) * dungeon.w as f64;
    let dy = (dungeon.door.y - dungeon.orange.y) * dungeon.h as f64;
    let diag = ((dungeon.w as f64).hypot(dungeon.h as f64)).max(1.0);
    dx.hypot(dy) / diag
}

pub fn door_reach_label(index: usize, count: usize) -> &'static str {
    if count <= 1 {
        return "";
    }
    if count == 2 {
        return if index == 0 { "Near" } else { "Far" };
    }
    if count == 3 {
        return ["Near", "Mid", "Far"][index];
    }
    if index == 0 {
        "Near"
    } else if index + 1 == count {
        "Furthest"
    } else if index == 1 {
        "Mid"
    } else {
        "Far"
    }
}

pub struct DoorGroup<'a> {
    pub way: DoorWay,
    pub maps: Vec<&'a Dungeon>,
}

pub fn door_groups<'a>(list: &[&'a Dungeon]) -> Vec<DoorGroup<'a>> {
    let mut out = Vec::new();
    for way in WAYS {
        let mut maps: Vec<&Dungeon> = list.iter().copied().filter(|dungeon| door_way(dungeon) == way).collect();
        if maps.is_empty() {
            continue;
        }
        maps.sort_by(|a, b| {
            door_span(a)
                .partial_cmp(&door_span(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.layout.cmp(&b.layout))
        });
        out.push(DoorGroup { way, maps });
    }
    out
}

pub fn difficulty_title(difficulty: &str) -> String {
    let label = match difficulty {
        "normal" => "Normal",
        "hard" => "Hard",
        "nightmare" => "Nightmare",
        _ => "Chaos",
    };
    format!("{label} egg heist maps")
}

pub const DIFFICULTIES: [&str; 4] = ["normal", "hard", "nightmare", "chaos"];

pub fn difficulty_label(difficulty: &str) -> &'static str {
    match difficulty {
        "normal" => "Normal",
        "hard" => "Hard",
        "nightmare" => "Nightmare",
        _ => "Chaos",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caves_filter_keeps_only_crystal_cavern() {
        let all = load_dungeons();
        let chaos: Vec<u32> = only_caves(maps_for(&all, "chaos")).iter().map(|d| d.layout).collect();
        assert_eq!(chaos, (71..=80).collect::<Vec<_>>());
        assert_eq!(only_caves(maps_for(&all, "nightmare")).len(), 10);
        assert_eq!(only_caves(maps_for(&all, "normal")).len(), maps_for(&all, "normal").len());
    }

    #[test]
    fn caves_altars_match_game_counts_and_sit_on_the_map() {
        // Counts from the game's room tables (pmdata.bin, client build 4175311).
        let want = [9, 8, 9, 10, 10, 7, 10, 10, 10, 12];
        for dungeon in &load_dungeons() {
            let expect = if dungeon.zone == CAVES { want[(dungeon.layout - 71) as usize] } else { 0 };
            assert_eq!(dungeon.altars.len(), expect, "layout {}", dungeon.layout);
            assert!(dungeon.altars.iter().all(|s| (0.0..=1.0).contains(&s.x) && (0.0..=1.0).contains(&s.y)));
        }
    }

    #[test]
    fn caves_teleports_two_exits_and_some_entrances_on_the_map() {
        for dungeon in &load_dungeons() {
            let caves = dungeon.zone == CAVES;
            assert_eq!(dungeon.tp_exits.len(), if caves { 2 } else { 0 }, "layout {}", dungeon.layout);
            assert_eq!(dungeon.tp_maybe.is_empty(), !caves, "layout {}", dungeon.layout);
            let all = dungeon.tp_exits.iter().chain(&dungeon.tp_maybe);
            assert!(all.into_iter().all(|s| (0.0..=1.0).contains(&s.x) && (0.0..=1.0).contains(&s.y)));
        }
    }

    #[test]
    fn layout_32_blue_door_is_east() {
        let all = load_dungeons();
        let dungeon = all.iter().find(|d| d.layout == 32).unwrap();
        assert_eq!(door_way(dungeon), DoorWay::E);
    }

    #[test]
    fn reach_labels() {
        assert_eq!(door_reach_label(0, 1), "");
        assert_eq!(door_reach_label(0, 2), "Near");
        assert_eq!(door_reach_label(1, 2), "Far");
        assert_eq!(door_reach_label(1, 3), "Mid");
    }

    #[test]
    fn every_map_has_a_key_room() {
        for dungeon in &load_dungeons() {
            assert!(!dungeon.keys.is_empty(), "layout {} has no key room", dungeon.layout);
        }
    }
}
