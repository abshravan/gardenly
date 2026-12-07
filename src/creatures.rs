//! Creatures that visit the garden: rewards for keeping habits (butterflies,
//! bees, birds) and pests as a gentle warning for neglect. Like growth, these
//! are pure functions of the garden and today's date.

use chrono::NaiveDate;

use crate::growth::{self, Health, Stage, Status};
use crate::model::Garden;

/// Day streak after which a bird nests in the plant.
pub const BIRD_DAYS: u32 = 30;
/// The same for N-per-week habits, whose streaks count weeks.
pub const BIRD_WEEKS: u32 = 5;
/// Healthy blooming plants needed before bees arrive.
pub const BEE_BLOOMS: usize = 3;

pub const BUTTERFLY: [&str; 2] = ["ʚiɞ", "}i{"];
pub const BEE: &str = "ɛ8";
pub const BIRD: &str = "('>";
pub const BUG: char = 'ж';

/// Garden-wide visitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Visitors {
    /// Everything due today is done (and something was done).
    pub butterfly: bool,
    /// Enough plants are blooming and healthy.
    pub bees: bool,
}

pub fn visitors(garden: &Garden, today: NaiveDate) -> Visitors {
    let done = garden.habits.iter().filter(|h| h.done_on(today)).count();
    let due = garden
        .habits
        .iter()
        .filter(|h| growth::due_today(h, today))
        .count();
    let blooming = garden
        .habits
        .iter()
        .filter(|h| attracts_bees(&growth::status(h, today)))
        .count();
    Visitors {
        butterfly: done > 0 && due == 0,
        bees: blooming >= BEE_BLOOMS,
    }
}

/// Bees only visit flowers that are blooming and not wilting.
pub fn attracts_bees(st: &Status) -> bool {
    st.stage == Stage::Blooming && !matches!(st.health, Health::Wilting | Health::Withered)
}

/// A long streak earns a resident bird.
pub fn has_bird(st: &Status) -> bool {
    let needed = if st.streak_unit == "wk" {
        BIRD_WEEKS
    } else {
        BIRD_DAYS
    };
    st.streak >= needed
}

/// Bugs on a neglected plant: one when it wilts, two once it has withered.
/// Watering it restores health, which clears them.
pub fn pests(st: &Status) -> usize {
    match st.health {
        Health::Wilting => 1,
        Health::Withered => 2,
        _ => 0,
    }
}

/// Where bugs sit on a plant: `count` distinct non-blank cells of its art,
/// picked deterministically from `seed` so they don't jump between frames.
/// Falls back to the bottom row for an almost empty plant (a seed).
pub fn pest_spots(rows: &[String], count: usize, seed: u64) -> Vec<(usize, usize)> {
    let mut cells: Vec<(usize, usize)> = rows
        .iter()
        .enumerate()
        .flat_map(|(r, row)| {
            row.chars()
                .enumerate()
                .filter(|(_, c)| *c != ' ')
                .map(move |(c, _)| (r, c))
        })
        .collect();
    if cells.len() < count && !rows.is_empty() {
        // Not enough plant to sit on: use the bottom row, nearest the centre.
        let last = rows.len() - 1;
        let width = rows[last].chars().count();
        let mut extra: Vec<usize> = (0..width)
            .filter(|c| !cells.contains(&(last, *c)))
            .collect();
        extra.sort_by_key(|c| c.abs_diff(width / 2));
        let need = count - cells.len();
        cells.extend(extra.into_iter().take(need).map(|c| (last, c)));
    }
    let mut spots = Vec::new();
    let mut h = seed | 1;
    while spots.len() < count.min(cells.len()) {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
        let pick = cells[(h % cells.len() as u64) as usize];
        if !spots.contains(&pick) {
            spots.push(pick);
        }
    }
    spots
}

/// A stable seed for a habit's name.
pub fn name_seed(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Column of a creature `len` cells wide flying back and forth across a row
/// `width` cells wide. `tick` advances one cell per frame; `offset` staggers
/// several creatures.
pub fn flight_x(tick: u64, width: usize, len: usize, offset: u64) -> usize {
    let span = width.saturating_sub(len) as u64;
    if span == 0 {
        return 0;
    }
    let t = (tick + offset) % (2 * span);
    (if t < span { t } else { 2 * span - t }) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Habit, Species};
    use crate::schedule::Schedule;
    use chrono::Duration;

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    /// A daily habit created long ago and done on the last `days` days up to
    /// and including `last`.
    fn habit(name: &str, last: NaiveDate, days: i64) -> Habit {
        let mut h = Habit::new(name, Species::Flower, Schedule::Daily, d(1, 1));
        h.completions
            .extend((0..days).map(|i| last - Duration::days(i)));
        h
    }

    #[test]
    fn butterfly_needs_everything_due_done() {
        let today = d(12, 7); // Monday
        let mut g = Garden {
            habits: vec![habit("a", today, 1), habit("b", today, 0)],
        };
        assert!(!visitors(&g, today).butterfly);
        g.habits[1].toggle(today);
        assert!(visitors(&g, today).butterfly);

        // A weekend-only habit resting today doesn't block the butterfly.
        let mut rest = Habit::new("w", Species::Tree, "weekends".parse().unwrap(), d(1, 1));
        rest.completions.insert(d(12, 6));
        g.habits.push(rest);
        assert!(visitors(&g, today).butterfly);

        // Nothing done at all: no butterfly, even with nothing due.
        assert!(!visitors(&Garden::default(), today).butterfly);
    }

    #[test]
    fn bees_need_three_healthy_blooms() {
        let today = d(12, 7);
        let mut g = Garden {
            habits: (0..2).map(|i| habit(&i.to_string(), today, 30)).collect(),
        };
        assert!(!visitors(&g, today).bees);
        // A blooming plant that has started wilting doesn't count...
        g.habits
            .push(habit("wilted", today - Duration::days(3), 30));
        assert!(!visitors(&g, today).bees);
        // ...a healthy one does.
        g.habits.push(habit("third", today, 30));
        assert!(visitors(&g, today).bees);
    }

    #[test]
    fn bird_after_thirty_day_or_five_week_streak() {
        let today = d(12, 7);
        let st = |days| growth::status(&habit("h", today, days), today);
        assert!(!has_bird(&st(29)));
        assert!(has_bird(&st(30)));

        let mut weekly = Habit::new("w", Species::Tree, "1/week".parse().unwrap(), d(1, 1));
        weekly
            .completions
            .extend((0..5).map(|w| today - Duration::days(7 * w)));
        assert!(has_bird(&growth::status(&weekly, today)));
        weekly.completions.remove(&(today - Duration::days(28)));
        assert!(!has_bird(&growth::status(&weekly, today)));
    }

    #[test]
    fn pests_follow_neglect_and_leave_when_watered() {
        let today = d(12, 7);
        // Last watered yesterday; each later day adds a miss.
        let mut h = habit("h", today - Duration::days(1), 5);
        let bugs_on = |h: &Habit, days| pests(&growth::status(h, today + Duration::days(days)));
        assert_eq!(bugs_on(&h, 0), 0); // healthy
        assert_eq!(bugs_on(&h, 1), 0); // 1 miss: thirsty
        assert_eq!(bugs_on(&h, 2), 1); // 2 misses: wilting
        assert_eq!(bugs_on(&h, 3), 1); // 3 misses: wilting
        assert_eq!(bugs_on(&h, 4), 2); // 4 misses: withered
        h.toggle(today + Duration::days(4));
        assert_eq!(bugs_on(&h, 4), 0);
    }

    #[test]
    fn pest_spots_are_distinct_stable_and_on_the_plant() {
        let rows: Vec<String> = ["         ", "   \\|/   ", "  \\ | /  ", "    |    "]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let a = pest_spots(&rows, 2, name_seed("Reading"));
        assert_eq!(a, pest_spots(&rows, 2, name_seed("Reading")));
        assert_eq!(a.len(), 2);
        assert_ne!(a[0], a[1]);
        for (r, c) in a {
            assert_ne!(rows[r].chars().nth(c), Some(' '));
        }
        // A seed has one glyph; the second bug goes on the bottom row.
        let seed: Vec<String> = ["   ", "   ", " . "]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let spots = pest_spots(&seed, 2, 7);
        assert_eq!(spots.len(), 2);
        assert!(spots.iter().all(|(r, _)| *r == 2));
    }

    #[test]
    fn flight_bounces_within_bounds() {
        let xs: Vec<usize> = (0..20).map(|t| flight_x(t, 8, 3, 0)).collect();
        assert_eq!(&xs[..11], &[0, 1, 2, 3, 4, 5, 4, 3, 2, 1, 0]);
        assert!(xs.iter().all(|&x| x + 3 <= 8));
        assert_eq!(flight_x(5, 2, 3, 0), 0);
    }
}
