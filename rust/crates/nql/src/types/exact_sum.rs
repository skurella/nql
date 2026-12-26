//! A sum of floats that is exact until it is read.

use super::value::Value;

/// 2 to the 1023rd: what one unit of `carry` stands for.
const HALF_RANGE: f64 = f64::from_bits(0x7FE0_0000_0000_0000);

/// From this many floats on, `extend` adds them by their bits first.
const BINNED: usize = 256;

/// 32 bits of a binned sum each, from 2^-1074 up.
const BINS: usize = 64;

/// The biased exponent from which a float is too large for the bins.
const TOO_LARGE: u64 = 1900;

/// Floats added and taken out again, kept exactly: the finite ones as
/// Shewchuk's non-overlapping partials, the infinities and NaNs as counts.
/// Reading it rounds once, correctly, as Python's `math.fsum` does, so a sum
/// does not depend on the order of its elements.
#[derive(Clone, Debug, Default)]
pub struct ExactSum {
    /// Smallest first, none zero.
    partials: Vec<f64>,
    /// How many times 2^1023 is left out of the partials, so that a sum past
    /// the floats' range does not lose what a later subtraction brings back.
    carry: i64,
    positive_infinities: i64,
    negative_infinities: i64,
    nans: i64,
}

impl ExactSum {
    pub fn new() -> ExactSum {
        ExactSum::default()
    }

    pub fn add(&mut self, x: f64) {
        self.count_or_insert(x, 1);
    }

    /// Takes out a float that was added.
    pub fn sub(&mut self, x: f64) {
        self.count_or_insert(x, -1);
    }

    fn count_or_insert(&mut self, x: f64, sign: i64) {
        if x.is_finite() {
            self.insert(if sign < 0 { -x } else { x });
        } else if x.is_nan() {
            self.nans += sign;
        } else if x > 0.0 {
            self.positive_infinities += sign;
        } else {
            self.negative_infinities += sign;
        }
    }

    /// Adds many floats at once: their mantissas into one integer per 32 bits
    /// of exponent, which is far quicker than one partial at a time, and the
    /// integers into the partials at the end.
    fn add_binned(&mut self, floats: impl Iterator<Item = f64>) {
        let mut bins = [0i64; BINS];
        let mut left = 0u32;
        for x in floats {
            let bits = x.to_bits();
            let exponent = (bits >> 52) & 0x7FF;
            if exponent >= TOO_LARGE {
                self.add(x);
                continue;
            }
            let fraction = bits & ((1 << 52) - 1);
            let mantissa = fraction | u64::from(exponent != 0) << 52;
            let place = exponent.saturating_sub(1);
            let shifted = u128::from(mantissa) << (place % 32);
            let sign = if bits >> 63 == 0 { 1 } else { -1 };
            let first = (place / 32) as usize;
            bins[first] += sign * i64::from(shifted as u32);
            bins[first + 1] += sign * i64::from((shifted >> 32) as u32);
            bins[first + 2] += sign * i64::from((shifted >> 64) as u32);

            // Each bin grows by less than 2^32 at a time.
            left += 1;
            if left == 1 << 30 {
                self.insert_bins(&mut bins);
                left = 0;
            }
        }
        self.insert_bins(&mut bins);
    }

    /// Moves what the bins hold into the partials.
    fn insert_bins(&mut self, bins: &mut [i64; BINS]) {
        for (index, bin) in bins.iter_mut().enumerate() {
            if *bin == 0 {
                continue;
            }
            let exponent = 32 * index as i32 - 1074;
            // Two halves, each exact as a float.
            let low = *bin & 0xFFFF_FFFF;
            let high = *bin - low;
            for part in [low, high] {
                if part != 0 {
                    self.insert(part as f64 * power_of_two(exponent));
                }
            }
            *bin = 0;
        }
    }

    pub fn merge(&mut self, other: &ExactSum) {
        for &partial in &other.partials {
            self.insert(partial);
        }
        self.carry += other.carry;
        self.positive_infinities += other.positive_infinities;
        self.negative_infinities += other.negative_infinities;
        self.nans += other.nans;
    }

    /// Adds a finite float to the partials, without error.
    fn insert(&mut self, mut x: f64) {
        let mut kept = 0;
        for next in 0..self.partials.len() {
            let mut y = self.partials[next];
            let high = loop {
                if x.abs() < y.abs() {
                    std::mem::swap(&mut x, &mut y);
                }
                let high = x + y;
                if high.is_finite() {
                    break high;
                }
                // Exact: the larger is at least 2^1023.
                x -= HALF_RANGE.copysign(x);
                self.carry += if high > 0.0 { 1 } else { -1 };
            };
            let low = y - (high - x);
            if low != 0.0 {
                self.partials[kept] = low;
                kept += 1;
            }
            x = high;
        }
        self.partials.truncate(kept);
        if x != 0.0 {
            self.partials.push(x);
        }
    }

    /// The sum, rounded to the nearest float, ties to even.
    pub fn value(&self) -> f64 {
        let (positive, negative) = (self.positive_infinities, self.negative_infinities);
        if self.nans > 0 || (positive > 0 && negative > 0) {
            return f64::NAN;
        }
        if positive > 0 {
            return f64::INFINITY;
        }
        if negative > 0 {
            return f64::NEG_INFINITY;
        }
        if self.carry == 0 {
            return round(&self.partials);
        }
        // Brings the carry back into the partials, where it fits.
        let mut whole = self.clone();
        while whole.carry != 0 {
            let before = whole.carry;
            let unit = before.signum();
            whole.carry -= unit;
            whole.insert(HALF_RANGE.copysign(unit as f64));
            if whole.carry == before {
                return f64::INFINITY.copysign(unit as f64);
            }
        }
        round(&whole.partials)
    }

    /// The sum, rounded once to the nearest 32-bit float.
    pub fn value_f32(&self) -> f32 {
        let mut near = self.value();
        if near.is_finite() {
            let mut rest = self.clone();
            rest.sub(near);
            let rest = rest.value();
            // Rounding to odd first, so that the second rounding is the only one.
            if rest != 0.0 && near.to_bits() & 1 == 0 {
                near = if rest > 0.0 {
                    near.next_up()
                } else {
                    near.next_down()
                };
            }
        }
        near as f32
    }

    /// `{partials: list(float), carry, positive_infinities,
    /// negative_infinities, nans}`, the last four ints.
    pub fn to_value(&self) -> Value {
        let partials = self.partials.iter().map(|&x| Value::Float(x)).collect();
        Value::Struct(vec![
            Value::List(partials),
            Value::Int(self.carry),
            Value::Int(self.positive_infinities),
            Value::Int(self.negative_infinities),
            Value::Int(self.nans),
        ])
    }

    /// The sum `to_value` wrote; None for another value.
    pub fn from_value(value: &Value) -> Option<ExactSum> {
        let Value::Struct(fields) = value else {
            return None;
        };
        let [Value::List(partials), Value::Int(carry), Value::Int(positive), Value::Int(negative), Value::Int(nans)] =
            fields.as_slice()
        else {
            return None;
        };
        let partials = partials
            .iter()
            .map(|partial| match partial {
                Value::Float(x) if x.is_finite() => Some(*x),
                _ => None,
            })
            .collect::<Option<Vec<f64>>>()?;
        Some(ExactSum {
            partials,
            carry: *carry,
            positive_infinities: *positive,
            negative_infinities: *negative,
            nans: *nans,
        })
    }
}

impl Extend<f64> for ExactSum {
    fn extend<I: IntoIterator<Item = f64>>(&mut self, floats: I) {
        let floats = floats.into_iter();
        if floats.size_hint().0 < BINNED {
            floats.for_each(|x| self.add(x));
        } else {
            self.add_binned(floats);
        }
    }
}

impl FromIterator<f64> for ExactSum {
    fn from_iter<I: IntoIterator<Item = f64>>(floats: I) -> ExactSum {
        let mut sum = ExactSum::new();
        sum.extend(floats);
        sum
    }
}

/// 2 to the `exponent`, from -1074 to 1023.
fn power_of_two(exponent: i32) -> f64 {
    if exponent >= -1022 {
        f64::from_bits(u64::from((exponent + 1023) as u32) << 52)
    } else {
        f64::from_bits(1 << (exponent + 1074))
    }
}

/// The non-overlapping `partials`, smallest first, rounded to one float: the
/// last step of CPython's `math.fsum`.
fn round(partials: &[f64]) -> f64 {
    let mut left = partials.len();
    if left == 0 {
        return 0.0;
    }
    left -= 1;
    let mut high = partials[left];
    let mut low = 0.0;
    while left > 0 {
        let x = high;
        left -= 1;
        let y = partials[left];
        high = x + y;
        low = y - (high - x);
        if low != 0.0 {
            break;
        }
    }
    // Halfway between two floats, what is below decides.
    if left > 0
        && ((low < 0.0 && partials[left - 1] < 0.0) || (low > 0.0 && partials[left - 1] > 0.0))
    {
        let doubled = low * 2.0;
        let up = high + doubled;
        if doubled == up - high {
            high = up;
        }
    }
    high
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(floats: &[f64]) -> f64 {
        floats.iter().copied().collect::<ExactSum>().value()
    }

    #[test]
    fn rounds_once() {
        assert_eq!(sum(&[]), 0.0);
        assert_eq!(sum(&[1e16, 1.0, -1e16]), 1.0);
        assert_eq!(sum(&[0.1; 10]), 1.0);
        // Halfway, and just past halfway.
        let half = 2f64.powi(-53);
        assert_eq!(sum(&[1.0, half]), 1.0);
        assert_eq!(sum(&[1.0, half, 2f64.powi(-105)]), 1.0 + 2.0 * half);
    }

    #[test]
    fn past_the_range_and_back() {
        let max = f64::MAX;
        assert_eq!(sum(&[max, max]), f64::INFINITY);
        assert_eq!(sum(&[-max, -max, -max]), f64::NEG_INFINITY);
        assert_eq!(sum(&[max, max, -max]), max);
        assert_eq!(sum(&[max, max, 1.0, -max, -max]), 1.0);
        let mut total: ExactSum = [max, max, max].into_iter().collect();
        total.sub(max);
        total.sub(max);
        assert_eq!(total.value(), max);
    }

    #[test]
    fn infinities_and_nans_come_out_again() {
        let mut total: ExactSum = [1.5, f64::INFINITY].into_iter().collect();
        assert_eq!(total.value(), f64::INFINITY);
        total.add(f64::NEG_INFINITY);
        assert!(total.value().is_nan());
        total.sub(f64::INFINITY);
        total.sub(f64::NEG_INFINITY);
        total.add(f64::NAN);
        assert!(total.value().is_nan());
        total.sub(f64::NAN);
        assert_eq!(total.value(), 1.5);
    }

    #[test]
    fn many_at_once_as_one_at_a_time() {
        let edges = [
            5e-324,
            -5e-324,
            f64::MIN_POSITIVE,
            1e16,
            1.0,
            -1e16,
            -0.0,
            0.1,
            1e270,
            -1e270,
            1e300,
            f64::MAX,
            -f64::MAX,
        ];
        let mut state = 0x9e37_79b9u64;
        for length in [256, 257, 1000, 4096] {
            let floats: Vec<f64> = (0..length)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    match state % 3 {
                        0 => edges[(state >> 8) as usize % edges.len()],
                        1 => {
                            let x = f64::from_bits(state);
                            if x.is_finite() {
                                x
                            } else {
                                2.5
                            }
                        }
                        _ => (state % 100_000) as f64 / 100.0,
                    }
                })
                .collect();
            let mut one_by_one = ExactSum::new();
            floats.iter().for_each(|&x| one_by_one.add(x));
            let at_once: ExactSum = floats.iter().copied().collect();
            assert_eq!(
                at_once.value().to_bits(),
                one_by_one.value().to_bits(),
                "{floats:?}"
            );
            let mut rest = at_once;
            floats.iter().for_each(|&x| rest.sub(x));
            assert_eq!(rest.value(), 0.0, "{floats:?}");
        }
    }

    /// Against sums done in integers: floats that are multiples of 2^-40.
    #[test]
    fn matches_integer_sums() {
        let unit = 2f64.powi(-40);
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for length in (0..300).chain([1000, 5000]) {
            let mut held: Vec<i64> = Vec::new();
            let mut total = ExactSum::new();
            for _ in 0..length {
                if !held.is_empty() && next() % 4 == 0 {
                    let gone = held.swap_remove(next() as usize % held.len());
                    total.sub(gone as f64 * unit);
                } else {
                    let magnitude = (next() >> (11 + next() % 50)) as i64;
                    let new = if next() % 2 == 0 {
                        magnitude
                    } else {
                        -magnitude
                    };
                    held.push(new);
                    total.add(new as f64 * unit);
                }
            }
            let exact: i128 = held.iter().map(|&n| i128::from(n)).sum();
            assert_eq!(total.value(), exact as f64 * unit, "{held:?}");
            assert_eq!(total.value_f32(), exact as f32 * unit as f32, "{held:?}");

            let written = ExactSum::from_value(&total.to_value()).expect("its own value");
            assert_eq!(written.value(), total.value());
            let mut halves = ExactSum::new();
            for half in held.chunks(held.len() / 2 + 1) {
                halves.merge(&half.iter().map(|&n| n as f64 * unit).collect());
            }
            assert_eq!(halves.value(), total.value());
        }
    }
}
