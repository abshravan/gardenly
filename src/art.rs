//! ASCII art for plants and sky. Every plant is 4 rows of 9 columns.

use crate::growth::{Health, Stage};
use crate::model::Species;

pub const PLANT_W: usize = 9;
pub const PLANT_H: usize = 4;

pub fn plant(species: Species, stage: Stage) -> [&'static str; PLANT_H] {
    use Species::*;
    use Stage::*;
    match (species, stage) {
        (_, Seed) => ["         ", "         ", "         ", "    .    "],
        (_, Sprout) => ["         ", "         ", "   \\ /   ", "    |    "],

        (Fern, Young) => ["         ", "   \\|/   ", "  \\ | /  ", "    |    "],
        (Fern, Mature) => ["   \\|/   ", "  \\\\|//  ", " \\\\ | // ", "    |    "],
        (Fern, Blooming) => [" \\ \\|/ / ", " \\\\\\|/// ", "\\\\\\ | ///", "  \\\\|//  "],

        (Flower, Young) => ["         ", "    o    ", "   \\|    ", "    |/   "],
        (Flower, Mature) => ["   (@)   ", "    |    ", "   \\|    ", "    |/   "],
        (Flower, Blooming) => [" (@) (@) ", "  \\(@)/  ", "   \\|/   ", "    |    "],

        (Cactus, Young) => ["         ", "    _    ", "   | |   ", "   | |   "],
        (Cactus, Mature) => ["    _    ", " _ | |   ", "| || | _ ", " \\_| |/ |"],
        (Cactus, Blooming) => ["    *    ", " * | | * ", "| || || |", " \\_| |_/ "],

        (Sunflower, Young) => ["         ", "    .    ", "    |    ", "   \\|    "],
        (Sunflower, Mature) => ["   .o.   ", "  ( O )  ", "   '|'   ", "   \\|/   "],
        (Sunflower, Blooming) => [" \\ .o. / ", "--( O )--", " / '|' \\ ", "   \\|/   "],

        (Tree, Young) => ["         ", "   ,^.   ", "  (   )  ", "    |    "],
        (Tree, Mature) => ["   ,^.   ", "  (   )  ", " (     ) ", "    |    "],
        (Tree, Blooming) => ["  ,(*)^. ", " (*  ( *)", "( *  *  )", "   _|_   "],
    }
}

/// Wilting plants droop their flowers; withered ones lose them.
pub fn apply_health(line: &str, health: Health) -> String {
    match health {
        Health::Wilting => line.replace('@', "c").replace('O', "o").replace('*', ","),
        Health::Withered => line
            .replace(['@', 'O', 'o', '*'], ".")
            .replace("\\|/", " | ")
            .replace(['(', ')'], " "),
        _ => line.to_string(),
    }
}

pub const SUN: [&str; 3] = [" \\ | / ", "-- O --", " / | \\ "];
pub const MOON: [&str; 3] = ["  .--. ", " (  (  ", "  '--' "];
pub const CLOUD: [&str; 3] = ["   .--.    ", " .(    ).  ", "(___.__)_) "];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_plant_art_is_fixed_width() {
        let stages = [
            Stage::Seed,
            Stage::Sprout,
            Stage::Young,
            Stage::Mature,
            Stage::Blooming,
        ];
        for sp in Species::ALL {
            for st in stages {
                for row in plant(sp, st) {
                    assert_eq!(row.chars().count(), PLANT_W, "{sp} {st:?}: {row:?}");
                }
            }
        }
    }
}
