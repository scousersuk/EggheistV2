pub struct Piece {
    pub label: &'static str,
    pub file: &'static str,
}

pub struct Collectible {
    pub key: &'static str,
    pub name: &'static str,
    pub points: u16,
    pub season: u8,
    pub pieces: &'static [Piece],
}

// Season 2 icons: ui_item_GrabEgg_Collection_Icon_5000524..540 from the game files, in that id order.
pub const COLLECTIBLES: &[Collectible] = &[
    Collectible {
        key: "resonance",
        name: "Ocean Resonance",
        points: 30,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "resonance.png" },
            Piece { label: "Tide", file: "resonance-tide.png" },
            Piece { label: "Haze", file: "resonance-haze.png" },
            Piece { label: "Shine", file: "resonance-shine.png" },
        ],
    },
    Collectible {
        key: "wings",
        name: "Wings of Fantasea",
        points: 20,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "wings.png" },
            Piece { label: "Seasonal", file: "wings-ce.png" },
        ],
    },
    Collectible {
        key: "silk",
        name: "Frostshadow Silk",
        points: 20,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "silk.png" },
            Piece { label: "Seasonal", file: "silk-ce.png" },
        ],
    },
    Collectible {
        key: "whiskers",
        name: "Tempest Whiskers",
        points: 10,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "whiskers.png" },
            Piece { label: "Seasonal", file: "whiskers-ce.png" },
        ],
    },
    Collectible {
        key: "plumage",
        name: "Floral Plumage",
        points: 10,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "plumage.png" },
            Piece { label: "Seasonal", file: "plumage-ce.png" },
        ],
    },
    Collectible {
        key: "bubbles",
        name: "Bubbles of Reverie",
        points: 10,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "bubbles.png" },
            Piece { label: "Seasonal", file: "bubbles-ce.png" },
            Piece { label: "Joy", file: "bubbles-joy.png" },
        ],
    },
    Collectible {
        key: "sword",
        name: "Sword of Valor",
        points: 10,
        season: 2,
        pieces: &[
            Piece { label: "Standard", file: "sword.png" },
            Piece { label: "Seasonal", file: "sword-ce.png" },
        ],
    },
    Collectible {
        key: "evercrystal",
        name: "Evercrystal Egg",
        points: 30,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "evercrystal.png" },
            Piece { label: "Seasonal", file: "evercrystal-ce.png" },
        ],
    },
    Collectible {
        key: "blade",
        name: "Rose Thorn Blade",
        points: 20,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "blade.png" },
            Piece { label: "Seasonal", file: "blade-ce.png" },
        ],
    },
    Collectible {
        key: "feather",
        name: "Feather Bathed in Light",
        points: 20,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "feather.png" },
            Piece { label: "Seasonal", file: "feather-ce.png" },
        ],
    },
    Collectible {
        key: "soul",
        name: "Soul Tremor",
        points: 20,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "soul.png" },
            Piece { label: "Seasonal", file: "soul-ce.png" },
        ],
    },
    Collectible {
        key: "lantern",
        name: "Wolfspirit Ghost Lantern",
        points: 10,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "lantern.png" },
            Piece { label: "Seasonal", file: "lantern-ce.png" },
        ],
    },
    Collectible {
        key: "slumber",
        name: "Cloudsoft Slumber",
        points: 10,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "slumber.png" },
            Piece { label: "Seasonal", file: "slumber-ce.png" },
        ],
    },
    Collectible {
        key: "horn",
        name: "Dragonflame Horn",
        points: 10,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "horn.png" },
            Piece { label: "Seasonal", file: "horn-ce.png" },
        ],
    },
    Collectible {
        key: "iris",
        name: "Prismatic Iris",
        points: 30,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "iris.png" },
            Piece { label: "Sol", file: "iris-sol.png" },
            Piece { label: "Lun", file: "iris-lun.png" },
            Piece { label: "Dark", file: "iris-dark.png" },
        ],
    },
    Collectible {
        key: "butterfly",
        name: "Butterfly Dream Amber",
        points: 20,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "butterfly-alt.png" },
            Piece { label: "Seasonal", file: "butterfly-ce.png" },
        ],
    },
    Collectible {
        key: "shield",
        name: "Ironhelm Shieldguard",
        points: 20,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "shield.png" },
            Piece { label: "Seasonal", file: "shield-ce.png" },
        ],
    },
    Collectible {
        key: "songbird",
        name: "Songbird Serenade",
        points: 10,
        season: 1,
        pieces: &[
            Piece { label: "Standard", file: "songbird.png" },
            Piece { label: "Seasonal", file: "songbird-ce.png" },
        ],
    },
];

/// Display-case seasons, newest first.
pub const SEASONS: [u8; 2] = [2, 1];

pub fn piece_index(state: u8, count: usize) -> usize {
    if state == 0 || count == 0 {
        0
    } else {
        (state as usize - 1).min(count - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_collectible_picture_ships_and_season_points_add_up() {
        for item in COLLECTIBLES {
            for piece in item.pieces {
                let path = format!("{}/collectibles/{}", env!("CARGO_MANIFEST_DIR"), piece.file);
                assert!(std::path::Path::new(&path).exists(), "missing {path}");
            }
        }
        let total = |season| COLLECTIBLES.iter().filter(|item| item.season == season).map(|item| item.points).sum::<u16>();
        assert_eq!((total(2), total(1)), (110, 200));
    }
}
