//! Random numbers that depend only on a seed and on how many were taken before.

use std::cell::Cell;

use engine_core::World;

/// Starts the random numbers of all scripts in `world` again. Those that follow
/// depend only on `seed`, which is 0 in a new world. For another game every time,
/// use the clock.
pub fn set_random_seed(world: &mut World, seed: u64) {
    world.insert_resource(Random(Cell::new(seed)));
}

/// The generator SplitMix64 by Sebastiano Vigna.
#[derive(Default)]
pub(crate) struct Random(Cell<u64>);

impl Random {
    fn next(&self) -> u64 {
        let state = self.0.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
        self.0.set(state);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// From `low` to `high`, or from `high` to `low`. Both are possible results.
    pub(crate) fn int(&self, low: i64, high: i64) -> i64 {
        let (low, high) = (low.min(high), low.max(high));
        let count = u128::from(high.abs_diff(low)) + 1;
        let above_low = (u128::from(self.next()) * count) >> 64;
        (i128::from(low) + above_low as i128) as i64
    }

    /// From the lower to below the higher one. If a bound is infinite or not a
    /// number, so may be the result.
    pub(crate) fn float(&self, a: f64, b: f64) -> f64 {
        // 53 bits, as many as a `Float` can hold: from 0 to below 1.
        let part = (self.next() >> 11) as f64 / (1_u64 << 53) as f64;
        let (low, high) = if a > b { (b, a) } else { (a, b) };
        if low == high {
            return low;
        }
        // Halves, because the whole range can be too large for a `Float`.
        let v = if (high - low).is_finite() {
            low + (high - low) * part
        } else {
            (low / 2.0 + (high / 2.0 - low / 2.0) * part) * 2.0
        };
        // Rounding can reach the end.
        if v >= high {
            high.next_down()
        } else {
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_the_published_sequence() {
        let random = Random::default();
        let found = [random.next(), random.next(), random.next()];
        let want = [
            0xE220_A839_7B1D_CDAF,
            0x6E78_9E6A_A1B9_65F4,
            0x06C4_5D18_8009_454F,
        ];
        assert_eq!(found, want);
    }

    #[test]
    fn integers_are_equally_likely() {
        let random = Random::default();
        for (low, high) in [(1, 6), (6, 1)] {
            let mut counts = [0; 6];
            for _ in 0..6000 {
                counts[random.int(low, high) as usize - 1] += 1;
            }
            let fair = counts.iter().all(|n| (800..1200).contains(n));
            assert!(fair, "{counts:?}");
        }
    }

    #[test]
    fn integers_can_have_any_range() {
        let random = Random::default();
        let mut signs = [false; 2];
        for _ in 0..100 {
            assert_eq!(random.int(5, 5), 5);
            assert!(random.int(i64::MAX - 1, i64::MAX) >= i64::MAX - 1);
            signs[usize::from(random.int(i64::MIN, i64::MAX) < 0)] = true;
        }
        assert_eq!(signs, [true; 2]);
    }

    #[test]
    fn floats_stay_below_the_end() {
        let random = Random::default();
        let max = f64::MAX;
        for (low, high) in [
            (1.0, 1.0_f64.next_up()),
            (-1.0, 2.0),
            (-max, max),
            (0.0, max),
        ] {
            for _ in 0..1000 {
                for v in [random.float(low, high), random.float(high, low)] {
                    assert!((low..high).contains(&v), "{low} {high} {v}");
                }
            }
        }
        assert_eq!(random.float(3.0, 3.0), 3.0);
        for odd in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            random.float(odd, 1.0);
            random.float(1.0, odd);
            random.float(odd, odd);
        }
    }
}
