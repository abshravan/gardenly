//! Procedural plants. Each habit's plant is a stochastic L-system seeded from
//! its name, so every plant is unique but stable from frame to frame. Growth
//! stages add rewrite iterations; because the random choices are drawn in
//! expansion order, a plant's next stage extends the same shape rather than
//! starting over. Health bends the result: wilting branches droop, withered
//! plants lose their leaves and flowers.
//!
//! Everything here is pure geometry. The UI draws it in braille on a Canvas.

use crate::growth::{Health, Stage};
use crate::model::Species;

/// A straight piece of stem or leaf.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seg {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

/// A flower head, drawn as a ring of dots.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bloom {
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// A plant ready to draw, in a box `w` wide and `h` tall with the base at the
/// bottom centre (y grows upward).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    pub stems: Vec<Seg>,
    pub leaves: Vec<Seg>,
    pub blooms: Vec<Bloom>,
    /// Branch tips: where pests sit and seeds show.
    pub tips: Vec<(f64, f64)>,
}

/// Small deterministic generator (xorshift64*).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in [-1, 1).
    fn signed(&mut self) -> f64 {
        self.unit() * 2.0 - 1.0
    }

    fn pick<'a>(&mut self, options: &[&'a str]) -> &'a str {
        options[(self.next_u64() % options.len() as u64) as usize]
    }
}

/// Symbols: F draws stem, L a leaf, B a bloom, + and - turn, [ and ] save
/// and restore the turtle. A is a growing apex that becomes a leaf or bloom.
struct Grammar {
    axiom: &'static str,
    rules: &'static [(char, &'static [&'static str])],
    /// Turn angle in degrees.
    angle: f64,
    /// Random wobble added to each turn, in degrees.
    jitter: f64,
    /// What a growing apex becomes once growth stops: before and after the
    /// plant reaches `blooms_from`.
    apex_young: &'static str,
    apex_bloom: &'static str,
    blooms_from: Stage,
    bloom_r: f64,
    /// Thick stems (cactus) are drawn as two parallel lines.
    thick: bool,
}

fn grammar(species: Species) -> Grammar {
    match species {
        Species::Fern => Grammar {
            axiom: "A",
            rules: &[
                ('A', &["F[+A]F[-A]+A", "F[-A]F[+A]-A", "F[+A][-A]FA"]),
                ('F', &["FF"]),
            ],
            angle: 25.0,
            jitter: 6.0,
            apex_young: "L",
            apex_bloom: "L",
            blooms_from: Stage::Blooming,
            bloom_r: 0.0,
            thick: false,
        },
        Species::Tree => Grammar {
            axiom: "FA",
            rules: &[
                (
                    'A',
                    &[
                        "F[+A][-A]A",
                        "F[+A]F[-A]A",
                        "F[-A]F[+A]A",
                        "F[++A][-A]A",
                        "F[+A][--A]A",
                        "F[+A]A",
                        "F[-A]A",
                    ],
                ),
                // The trunk lengthens slowly so the crown stays wide.
                ('F', &["F", "F", "FF"]),
            ],
            angle: 30.0,
            jitter: 10.0,
            apex_young: "L",
            apex_bloom: "B",
            blooms_from: Stage::Blooming,
            bloom_r: 0.9,
            thick: false,
        },
        Species::Flower => Grammar {
            axiom: "A",
            rules: &[(
                'A',
                &[
                    "F[+L]FA",
                    "F[-L]FA",
                    "F[+L][-L]FA",
                    "F[+F[-L]A]FA",
                    "F[-F[+L]A]FA",
                ],
            )],
            angle: 32.0,
            jitter: 8.0,
            apex_young: "L",
            apex_bloom: "B",
            blooms_from: Stage::Mature,
            bloom_r: 1.6,
            thick: false,
        },
        Species::Sunflower => Grammar {
            axiom: "A",
            rules: &[('A', &["F[+L]F[-L]A", "F[-L]F[+L]A", "FF[+L][-L]A"])],
            angle: 48.0,
            jitter: 4.0,
            apex_young: "",
            apex_bloom: "B",
            blooms_from: Stage::Mature,
            bloom_r: 2.6,
            thick: false,
        },
        Species::Cactus => Grammar {
            axiom: "A",
            rules: &[('A', &["FA", "F[+F-FA]A", "F[-F+FA]A", "FFA"])],
            angle: 90.0,
            jitter: 0.0,
            apex_young: "",
            apex_bloom: "B",
            blooms_from: Stage::Blooming,
            bloom_r: 1.0,
            thick: true,
        },
    }
}

fn iterations(stage: Stage) -> usize {
    match stage {
        Stage::Seed => 0,
        Stage::Sprout => 1,
        Stage::Young => 2,
        Stage::Mature => 3,
        Stage::Blooming => 4,
    }
}

/// How much of the box's height each stage fills.
fn height_share(stage: Stage) -> f64 {
    match stage {
        Stage::Seed => 0.1,
        Stage::Sprout => 0.35,
        Stage::Young => 0.6,
        Stage::Mature => 0.82,
        Stage::Blooming => 1.0,
    }
}

/// Keeps strings bounded however the rules are tuned.
const MAX_LEN: usize = 20_000;

/// Rewrite the axiom `n` times, drawing random choices in expansion order.
fn expand(g: &Grammar, n: usize, rng: &mut Rng) -> String {
    let mut s = g.axiom.to_string();
    for _ in 0..n {
        let mut next = String::with_capacity(s.len() * 3);
        for c in s.chars() {
            match g.rules.iter().find(|(k, _)| *k == c) {
                Some((_, options)) => next.push_str(rng.pick(options)),
                None => next.push(c),
            }
        }
        if next.len() > MAX_LEN {
            break;
        }
        s = next;
    }
    s
}

/// The L-system string for a plant (exposed for tests).
pub fn word(species: Species, stage: Stage, seed: u64) -> String {
    let g = grammar(species);
    let mut rng = Rng::new(seed);
    let raw = expand(&g, iterations(stage), &mut rng);
    let apex = if stage >= g.blooms_from {
        g.apex_bloom
    } else {
        g.apex_young
    };
    raw.replace('A', apex)
}

/// Grow a plant into a `w` × `h` box (in canvas dots).
pub fn grow(species: Species, stage: Stage, health: Health, seed: u64, w: f64, h: f64) -> Shape {
    let g = grammar(species);
    if stage == Stage::Seed {
        // A seed: a small mound at the base.
        let cx = w / 2.0;
        return Shape {
            stems: vec![Seg {
                x1: cx - 1.0,
                y1: 0.0,
                x2: cx + 1.0,
                y2: 0.0,
            }],
            tips: vec![(cx, 0.5)],
            ..Shape::default()
        };
    }
    let word = word(species, stage, seed);
    let mut shape = turtle(&word, &g, health, seed);
    if health == Health::Withered {
        shape.leaves.clear();
        shape.blooms.clear();
    }
    fit(&mut shape, stage, g.bloom_r, w, h);
    if g.thick {
        thicken(&mut shape);
    }
    shape
}

/// How much branches bend toward the ground per step.
fn droop(health: Health) -> f64 {
    match health {
        Health::Thriving | Health::Healthy => 0.0,
        Health::Thirsty => 0.04,
        Health::Wilting => 0.12,
        Health::Withered => 0.22,
    }
}

fn turtle(word: &str, g: &Grammar, health: Health, seed: u64) -> Shape {
    let mut rng = Rng::new(seed ^ 0xA5A5_5A5A);
    let turn = g.angle.to_radians();
    let jitter = g.jitter.to_radians();
    let bend = droop(health);
    let (mut x, mut y, mut a) = (0.0_f64, 0.0_f64, std::f64::consts::FRAC_PI_2);
    let mut stack = Vec::new();
    let mut shape = Shape::default();
    let mut drew_since_push = false;
    for c in word.chars() {
        match c {
            'F' => {
                // Geometric plants (no jitter) keep exact lengths too.
                let wobble = if jitter > 0.0 { 0.15 } else { 0.0 };
                let len = 1.0 + wobble * rng.signed();
                let (nx, ny) = (x + len * a.cos(), y + len * a.sin());
                shape.stems.push(Seg {
                    x1: x,
                    y1: y,
                    x2: nx,
                    y2: ny,
                });
                (x, y) = (nx, ny);
                // Tropism: lean away from vertical, more when unhealthy.
                a -= bend * a.cos();
                drew_since_push = true;
            }
            'L' => {
                let len = 1.3;
                shape.leaves.push(Seg {
                    x1: x,
                    y1: y,
                    x2: x + len * a.cos(),
                    y2: y + len * a.sin(),
                });
            }
            'B' => shape.blooms.push(Bloom { x, y, r: g.bloom_r }),
            '+' => a += turn + jitter * rng.signed(),
            '-' => a -= turn + jitter * rng.signed(),
            '[' => {
                stack.push((x, y, a, drew_since_push));
                drew_since_push = false;
            }
            ']' => {
                // A branch that grew any stem ends in a tip, even if its
                // last symbol was a leaf or a sub-branch.
                if drew_since_push {
                    shape.tips.push((x, y));
                }
                if let Some(saved) = stack.pop() {
                    (x, y, a, drew_since_push) = saved;
                }
            }
            _ => {}
        }
    }
    shape.tips.push((x, y));
    shape
}

/// Scale and centre the plant: its height follows the growth stage, and it
/// never overflows the box (flowers keep a fixed size so they stay visible).
fn fit(shape: &mut Shape, stage: Stage, bloom_r: f64, w: f64, h: f64) {
    let pts = shape
        .stems
        .iter()
        .chain(&shape.leaves)
        .flat_map(|s| [(s.x1, s.y1), (s.x2, s.y2)]);
    let (mut minx, mut maxx, mut miny, mut maxy) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (x, y) in pts {
        minx = minx.min(x);
        maxx = maxx.max(x);
        miny = miny.min(y);
        maxy = maxy.max(y);
    }
    let r = if shape.blooms.is_empty() {
        0.0
    } else {
        bloom_r
    };
    let bw = (maxx - minx).max(1e-6);
    let bh = (maxy - miny).max(1e-6);
    let target_h = (height_share(stage) * h - r).max(1.0);
    let s = (target_h / bh).min((w - 1.0 - 2.0 * r) / bw).max(0.01);
    let cx = (minx + maxx) / 2.0;
    let map = |x: f64, y: f64| ((x - cx) * s + w / 2.0, (y - miny) * s);
    for seg in shape.stems.iter_mut().chain(shape.leaves.iter_mut()) {
        (seg.x1, seg.y1) = map(seg.x1, seg.y1);
        (seg.x2, seg.y2) = map(seg.x2, seg.y2);
    }
    for b in &mut shape.blooms {
        (b.x, b.y) = map(b.x, b.y);
    }
    for t in &mut shape.tips {
        *t = map(t.0, t.1);
    }
}

/// Double each stem one dot to the right, for chunky cactus pads.
fn thicken(shape: &mut Shape) {
    let extra: Vec<Seg> = shape
        .stems
        .iter()
        .map(|s| Seg {
            x1: s.x1 + 1.0,
            x2: s.x2 + 1.0,
            ..*s
        })
        .collect();
    shape.stems.extend(extra);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creatures::name_seed;

    const STAGES: [Stage; 5] = [
        Stage::Seed,
        Stage::Sprout,
        Stage::Young,
        Stage::Mature,
        Stage::Blooming,
    ];

    #[test]
    fn same_seed_same_plant_different_seed_different_plant() {
        for sp in Species::ALL {
            let a = grow(
                sp,
                Stage::Mature,
                Health::Healthy,
                name_seed("Reading"),
                26.0,
                20.0,
            );
            let b = grow(
                sp,
                Stage::Mature,
                Health::Healthy,
                name_seed("Reading"),
                26.0,
                20.0,
            );
            assert_eq!(a, b, "{sp}");
        }
        // Across many names, a species produces many different plants.
        for sp in [Species::Fern, Species::Tree, Species::Flower] {
            let words: std::collections::HashSet<String> = (0..20)
                .map(|i| word(sp, Stage::Mature, name_seed(&format!("habit {i}"))))
                .collect();
            assert!(words.len() >= 5, "{sp}: only {} shapes", words.len());
        }
    }

    #[test]
    fn later_stages_grow_from_earlier_ones() {
        // The random choices for early rewrites are the same at every
        // stage, so one more rewrite of stage n's word (before apexes turn
        // into leaves) gives stage n+1's.
        for sp in Species::ALL {
            let g = grammar(sp);
            let seed = name_seed("Meditate");
            let young = expand(&g, 2, &mut Rng::new(seed));
            let mature = expand(&g, 3, &mut Rng::new(seed));
            let mut rng = Rng::new(seed);
            expand(&g, 2, &mut rng); // consume the same draws
            let mut regrown = String::new();
            for c in young.chars() {
                match g.rules.iter().find(|(k, _)| *k == c) {
                    Some((_, options)) => regrown.push_str(rng.pick(options)),
                    None => regrown.push(c),
                }
            }
            assert_eq!(regrown, mature, "{sp}");
        }
    }

    #[test]
    fn plants_grow_bigger_and_stay_in_the_box() {
        let (w, h) = (26.0, 20.0);
        for sp in Species::ALL {
            let mut last_height = 0.0;
            for st in STAGES {
                let shape = grow(sp, st, Health::Healthy, name_seed("Walk"), w, h);
                let ys = shape.stems.iter().flat_map(|s| [s.y1, s.y2]);
                let height = ys.fold(0.0_f64, f64::max);
                assert!(height >= last_height - 1e-9, "{sp} {st:?} shrank");
                last_height = height;
                for s in shape.stems.iter().chain(&shape.leaves) {
                    for (x, y) in [(s.x1, s.y1), (s.x2, s.y2)] {
                        // +1 for the cactus's doubled stems.
                        assert!((-1e-6..=w + 1.0).contains(&x), "{sp} {st:?} x={x}");
                        assert!((-1e-6..=h + 1e-6).contains(&y), "{sp} {st:?} y={y}");
                    }
                }
                for b in &shape.blooms {
                    assert!(b.x - b.r >= -1e-6 && b.x + b.r <= w + 1e-6, "{sp} {st:?}");
                    assert!(b.y + b.r <= h + 1e-6, "{sp} {st:?}");
                }
            }
        }
    }

    #[test]
    fn flowers_bloom_at_their_stage() {
        let seed = name_seed("Run");
        let blooms = |sp, st| grow(sp, st, Health::Healthy, seed, 26.0, 20.0).blooms.len();
        assert_eq!(blooms(Species::Flower, Stage::Young), 0);
        assert!(blooms(Species::Flower, Stage::Mature) >= 1);
        assert!(blooms(Species::Sunflower, Stage::Mature) >= 1);
        assert_eq!(blooms(Species::Tree, Stage::Mature), 0);
        assert!(blooms(Species::Tree, Stage::Blooming) >= 1);
        assert_eq!(blooms(Species::Fern, Stage::Blooming), 0);
    }

    #[test]
    fn withered_plants_lose_leaves_and_flowers() {
        let seed = name_seed("Floss");
        let healthy = grow(
            Species::Flower,
            Stage::Blooming,
            Health::Healthy,
            seed,
            26.0,
            20.0,
        );
        let dead = grow(
            Species::Flower,
            Stage::Blooming,
            Health::Withered,
            seed,
            26.0,
            20.0,
        );
        assert!(!healthy.leaves.is_empty() && !healthy.blooms.is_empty());
        assert!(dead.leaves.is_empty() && dead.blooms.is_empty());
        assert_eq!(healthy.stems.len(), dead.stems.len());
    }

    #[test]
    fn wilting_branches_droop() {
        // Before fitting, compare how high the branch tips reach.
        let g = grammar(Species::Tree);
        let w = word(Species::Tree, Stage::Mature, name_seed("Code"));
        let mean_tip = |health| {
            let s = turtle(&w, &g, health, 1);
            s.tips.iter().map(|t| t.1).sum::<f64>() / s.tips.len() as f64
        };
        assert!(mean_tip(Health::Wilting) < mean_tip(Health::Healthy));
    }

    #[test]
    fn every_branch_has_a_tip() {
        // Branches here end in leaves and sub-branches, not stems.
        let g = grammar(Species::Tree);
        let s = turtle("F[+F[-L]L][-F[+L]L]F", &g, Health::Healthy, 1);
        assert_eq!(s.tips.len(), 3); // two branches and the top
    }

    #[test]
    fn seed_is_a_small_mound() {
        let s = grow(Species::Tree, Stage::Seed, Health::Healthy, 1, 26.0, 20.0);
        assert_eq!(s.stems.len(), 1);
        assert_eq!(s.tips.len(), 1);
        assert!(s.blooms.is_empty());
    }
}
