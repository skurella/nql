//! A sum of decimals and integers that values can be taken out of.

use super::decimal::Decimal;
use super::value::Value;

const LIMBS: usize = 6;

/// A signed integer of 384 bits in two's complement, least limb first: wide
/// enough for 2^63 decimals at any scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Wide([u64; LIMBS]);

impl Wide {
    fn from_i128(n: i128) -> Wide {
        let extension = if n < 0 { u64::MAX } else { 0 };
        let mut limbs = [extension; LIMBS];
        limbs[0] = n as u64;
        limbs[1] = (n >> 64) as u64;
        Wide(limbs)
    }

    fn add(&mut self, other: Wide) {
        let mut carry = false;
        for (limb, other) in self.0.iter_mut().zip(other.0) {
            let (sum, first) = limb.overflowing_add(other);
            let (sum, second) = sum.overflowing_add(u64::from(carry));
            *limb = sum;
            carry = first || second;
        }
    }

    fn negated(mut self) -> Wide {
        self.0.iter_mut().for_each(|limb| *limb = !*limb);
        self.add(Wide::from_i128(1));
        self
    }

    fn is_negative(&self) -> bool {
        self.0[LIMBS - 1] >> 63 == 1
    }

    /// `self * factor`, both non-negative.
    fn times(mut self, factor: u64) -> Wide {
        let mut carry = 0u128;
        for limb in &mut self.0 {
            let product = u128::from(*limb) * u128::from(factor) + carry;
            *limb = product as u64;
            carry = product >> 64;
        }
        self
    }

    /// The quotient and remainder by ten, of a non-negative number.
    fn tenth(mut self) -> (Wide, u64) {
        let mut remainder = 0u128;
        for limb in self.0.iter_mut().rev() {
            let dividend = remainder << 64 | u128::from(*limb);
            *limb = (dividend / 10) as u64;
            remainder = dividend % 10;
        }
        (self, remainder as u64)
    }

    fn to_u128(self) -> Option<u128> {
        let high = self.0[2..].iter().any(|&limb| limb != 0);
        (!high).then(|| u128::from(self.0[1]) << 64 | u128::from(self.0[0]))
    }
}

/// The count and the sum of the coefficients of one scale.
#[derive(Clone, Copy, Debug)]
struct Scale {
    scale: u32,
    count: i64,
    sum: Wide,
}

/// An exact sum, kept by scale: it never gets stuck past a decimal's range,
/// and it has the scale of the finest number still in it.
#[derive(Clone, Debug, Default)]
pub struct DecimalSum {
    scales: Vec<Scale>,
}

impl DecimalSum {
    pub fn add(&mut self, d: Decimal) {
        self.change(d.scale(), 1, Wide::from_i128(d.coefficient()));
    }

    /// Takes out a number that was added.
    pub fn sub(&mut self, d: Decimal) {
        self.change(d.scale(), -1, Wide::from_i128(d.coefficient()).negated());
    }

    pub fn merge(&mut self, other: &DecimalSum) {
        for scale in &other.scales {
            self.change(scale.scale, scale.count, scale.sum);
        }
    }

    fn change(&mut self, scale: u32, count: i64, sum: Wide) {
        match self.scales.iter_mut().find(|s| s.scale == scale) {
            Some(found) => {
                found.count += count;
                found.sum.add(sum);
            }
            None => self.scales.push(Scale { scale, count, sum }),
        }
    }

    /// The sum, `0` for none, rounded once, half to even, to the digits after
    /// the point there is room for; None where the integer part is out of
    /// range.
    pub fn value(&self) -> Option<Decimal> {
        let zero = Wide::default();
        let held = || self.scales.iter().filter(|s| s.count != 0 || s.sum != zero);
        let mut scale = held().map(|s| s.scale).max().unwrap_or(0);
        let mut total = Wide::default();
        for part in held() {
            let negative = part.sum.is_negative();
            let mut magnitude = if negative {
                part.sum.negated()
            } else {
                part.sum
            };
            for _ in part.scale..scale {
                magnitude = magnitude.times(10);
            }
            total.add(if negative {
                magnitude.negated()
            } else {
                magnitude
            });
        }
        let negative = total.is_negative();
        let mut magnitude = if negative { total.negated() } else { total };
        // Drops as few digits after the point as it takes to fit: trailing
        // zeros as they are, others by rounding.
        let (mut last, mut sticky) = (0, false);
        loop {
            let up = last > 5 || (last == 5 && (sticky || magnitude.0[0] % 2 == 1));
            let mut candidate = magnitude;
            if up {
                candidate.add(Wide::from_i128(1));
            }
            let signed = candidate.to_u128().and_then(|m| match negative {
                true => 0i128.checked_sub_unsigned(m),
                false => i128::try_from(m).ok(),
            });
            if let Some(found) = signed.and_then(|n| Decimal::from_parts(n, scale)) {
                return Some(found);
            }
            if scale == 0 {
                return None;
            }
            sticky |= last != 0;
            (magnitude, last) = magnitude.tenth();
            scale -= 1;
        }
    }

    /// A list of `{scale, count, limbs}`, the sum's limbs as ints.
    pub fn to_value(&self) -> Value {
        let scales = self.scales.iter().map(|s| {
            let limbs = s
                .sum
                .0
                .iter()
                .map(|&limb| Value::Int(limb as i64))
                .collect();
            Value::Struct(vec![
                Value::Int(s.scale.into()),
                Value::Int(s.count),
                Value::List(limbs),
            ])
        });
        Value::List(scales.collect())
    }

    /// The sum `to_value` wrote; None for another value.
    pub fn from_value(value: &Value) -> Option<DecimalSum> {
        let Value::List(scales) = value else {
            return None;
        };
        let scale = |value: &Value| {
            let Value::Struct(fields) = value else {
                return None;
            };
            let [Value::Int(scale), Value::Int(count), Value::List(limbs)] = fields.as_slice()
            else {
                return None;
            };
            let limbs: [Value; LIMBS] = limbs.clone().try_into().ok()?;
            let mut sum = Wide::default();
            for (limb, value) in sum.0.iter_mut().zip(limbs) {
                let Value::Int(n) = value else {
                    return None;
                };
                *limb = n as u64;
            }
            Some(Scale {
                scale: u32::try_from(*scale).ok()?,
                count: *count,
                sum,
            })
        };
        let scales = scales.iter().map(scale).collect::<Option<Vec<Scale>>>()?;
        Some(DecimalSum { scales })
    }
}
