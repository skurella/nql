//! `Decimal`: an exact decimal number, `coefficient * 10^-scale`, with any
//! `i128` coefficient (38 digits, and the whole of `i128`) and a scale of at
//! most 38.
//!
//! Equality, order and hash are by value (`1.5 == 1.50`); the scale is kept
//! for display.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use super::value::format_float;

/// The most digits a `Decimal` can have after the point.
pub const MAX_SCALE: u32 = 38;

/// The significant digits of a quotient that does not terminate.
const DIVISION_DIGITS: usize = 28;

/// An exact decimal. The coefficient is held in two halves, so that the
/// struct has the alignment of a `u64` and `Value` stays small.
#[derive(Clone, Copy)]
pub struct Decimal {
    low: u64,
    high: u64,
    scale: u32,
}

/// Why a text is not a `Decimal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseDecimalError {
    /// Not a number.
    Syntax,
    /// A number with too many digits, before or after the point.
    Range,
}

impl fmt::Display for ParseDecimalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParseDecimalError::Syntax => "not a number",
            ParseDecimalError::Range => "more than 38 digits",
        })
    }
}

impl std::error::Error for ParseDecimalError {}

/// `10^n`, for `n <= 38`.
fn pow10(n: u32) -> u128 {
    10u128.pow(n)
}

impl Decimal {
    pub const ZERO: Decimal = Decimal {
        low: 0,
        high: 0,
        scale: 0,
    };

    fn pack(coefficient: i128, scale: u32) -> Decimal {
        Decimal {
            low: coefficient as u64,
            high: (coefficient >> 64) as u64,
            scale,
        }
    }

    /// `coefficient * 10^-scale`; None where the scale is over `MAX_SCALE`.
    pub fn from_parts(coefficient: i128, scale: u32) -> Option<Decimal> {
        (scale <= MAX_SCALE).then(|| Decimal::pack(coefficient, scale))
    }

    pub fn from_i128(value: i128) -> Decimal {
        Decimal::pack(value, 0)
    }

    pub fn coefficient(&self) -> i128 {
        ((u128::from(self.high) << 64) | u128::from(self.low)) as i128
    }

    pub fn scale(&self) -> u32 {
        self.scale
    }

    pub fn is_zero(&self) -> bool {
        self.coefficient() == 0
    }

    pub fn is_negative(&self) -> bool {
        self.coefficient() < 0
    }

    /// The digits of the coefficient: 3 for `1.50`, 1 for `0.001`.
    pub fn digits(&self) -> u32 {
        digit_count(self.coefficient().unsigned_abs()).max(1)
    }

    /// The same value with no trailing zeros after the point.
    pub fn normalized(&self) -> Decimal {
        let mut coefficient = self.coefficient();
        let mut scale = self.scale;
        while scale > 0 && coefficient % 10 == 0 {
            coefficient /= 10;
            scale -= 1;
        }
        Decimal::pack(coefficient, scale)
    }

    /// The integer part and the fraction (in units of `10^-38`), both with
    /// the number's sign.
    fn split(&self) -> (i128, i128) {
        let unit = pow10(self.scale) as i128;
        let fraction = (self.coefficient() % unit) * pow10(MAX_SCALE - self.scale) as i128;
        (self.coefficient() / unit, fraction)
    }

    /// The value as an integer, if it is one.
    pub fn to_i128(&self) -> Option<i128> {
        let (integer, fraction) = self.split();
        (fraction == 0).then_some(integer)
    }

    /// The nearest float.
    pub fn to_f64(&self) -> f64 {
        self.to_string().parse().expect("a decimal is a float")
    }

    /// The shortest decimal that reads back as `x`; None for NaN, the
    /// infinities, and a number that needs too many digits.
    pub fn from_f64(x: f64) -> Option<Decimal> {
        if !x.is_finite() {
            return None;
        }
        format_float(x).parse().ok()
    }

    /// The same value at `scale`, or None where that would lose a digit or
    /// overflow.
    pub fn rescale(&self, scale: u32) -> Option<Decimal> {
        if scale > MAX_SCALE {
            return None;
        }
        let coefficient = if scale >= self.scale {
            self.coefficient()
                .checked_mul(pow10(scale - self.scale) as i128)?
        } else {
            let unit = pow10(self.scale - scale) as i128;
            if self.coefficient() % unit != 0 {
                return None;
            }
            self.coefficient() / unit
        };
        Some(Decimal::pack(coefficient, scale))
    }

    /// Rounded half-even to at most `scale` digits after the point; a number
    /// with no more than that is returned as it is.
    pub fn round(&self, scale: u32) -> Decimal {
        if scale >= self.scale {
            return *self;
        }
        let unit = pow10(self.scale - scale);
        let magnitude = self.coefficient().unsigned_abs();
        let (mut quotient, remainder) = (magnitude / unit, magnitude % unit);
        let half = unit / 2;
        if remainder > half || (remainder == half && quotient % 2 == 1) {
            quotient += 1;
        }
        // The quotient is at most a tenth of an `i128`, so it fits.
        let quotient = quotient as i128;
        let signed = if self.is_negative() {
            -quotient
        } else {
            quotient
        };
        Decimal::pack(signed, scale)
    }

    pub fn checked_neg(&self) -> Option<Decimal> {
        make(
            !self.is_negative(),
            Wide::from(self.coefficient().unsigned_abs()),
            self.scale,
        )
    }

    /// Both magnitudes at the larger of the two scales.
    fn aligned(&self, other: &Decimal) -> (Wide, Wide, u32) {
        let scale = self.scale.max(other.scale);
        let widen =
            |d: &Decimal| Wide::product(d.coefficient().unsigned_abs(), pow10(scale - d.scale));
        (widen(self), widen(other), scale)
    }

    pub fn checked_add(&self, other: &Decimal) -> Option<Decimal> {
        let (a, b, scale) = self.aligned(other);
        if self.is_negative() == other.is_negative() {
            make(self.is_negative(), a.add(b), scale)
        } else if a >= b {
            make(self.is_negative(), a.sub(b), scale)
        } else {
            make(other.is_negative(), b.sub(a), scale)
        }
    }

    pub fn checked_sub(&self, other: &Decimal) -> Option<Decimal> {
        let (a, b, scale) = self.aligned(other);
        let other_negative = !other.is_negative();
        if self.is_negative() == other_negative {
            make(self.is_negative(), a.add(b), scale)
        } else if a >= b {
            make(self.is_negative(), a.sub(b), scale)
        } else {
            make(other_negative, b.sub(a), scale)
        }
    }

    pub fn checked_mul(&self, other: &Decimal) -> Option<Decimal> {
        let product = Wide::product(
            self.coefficient().unsigned_abs(),
            other.coefficient().unsigned_abs(),
        );
        make(
            self.is_negative() != other.is_negative(),
            product,
            self.scale + other.scale,
        )
    }

    /// The remainder of the truncated division: the dividend's sign. None for
    /// a zero divisor.
    pub fn checked_rem(&self, other: &Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let (a, b, scale) = self.aligned(other);
        make(self.is_negative(), a.div_rem(b).1, scale)
    }

    /// The quotient rounded down, as Python's `//` on integers. None for a
    /// zero divisor or a quotient out of range.
    pub fn checked_floor_div(&self, other: &Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let (a, b, _) = self.aligned(other);
        let (mut quotient, remainder) = a.div_rem(b);
        let negative = self.is_negative() != other.is_negative();
        if negative && !remainder.is_zero() {
            quotient = quotient.add(Wide::from(1));
        }
        make(negative, quotient, 0)
    }

    /// The remainder of `checked_floor_div`: the divisor's sign, as Python's
    /// `%` on integers.
    pub fn checked_modulo(&self, other: &Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let (a, b, scale) = self.aligned(other);
        let remainder = a.div_rem(b).1;
        if self.is_negative() == other.is_negative() || remainder.is_zero() {
            make(self.is_negative(), remainder, scale)
        } else {
            make(other.is_negative(), b.sub(remainder), scale)
        }
    }

    /// The quotient: exact where it terminates and fits, else rounded
    /// half-even to 28 significant digits (fewer where that needs a scale
    /// over 38). An exact quotient has the scale of the dividend less the
    /// divisor's, or what it needs beyond that. None for a zero divisor or a
    /// quotient out of range.
    pub fn checked_div(&self, other: &Decimal) -> Option<Decimal> {
        if other.is_zero() {
            return None;
        }
        let ideal = i64::from(self.scale.saturating_sub(other.scale));
        if self.is_zero() {
            return Decimal::from_parts(0, ideal as u32);
        }
        let dividend = self.coefficient().unsigned_abs();
        let divisor = other.coefficient().unsigned_abs();
        let negative = self.is_negative() != other.is_negative();

        // Long division: the significant digits of the quotient, until it
        // terminates or there are more than any result keeps.
        let whole = dividend / divisor;
        let mut digits: Vec<u8> = match whole {
            0 => Vec::new(),
            _ => whole.to_string().bytes().map(|b| b - b'0').collect(),
        };
        let mut remainder = dividend % divisor;
        let mut scale = i64::from(self.scale) - i64::from(other.scale);
        while remainder != 0 && digits.len() < 40 {
            let (digit, rest) = Wide::product(remainder, 10).div_rem(Wide::from(divisor));
            remainder = rest.low;
            scale += 1;
            if digit.low != 0 || !digits.is_empty() {
                digits.push(digit.low as u8);
            }
        }

        // An exact quotient that fits.
        if remainder == 0 {
            let mut exact = digits.clone();
            let mut exact_scale = scale;
            while exact_scale > ideal && exact.last() == Some(&0) {
                exact.pop();
                exact_scale -= 1;
            }
            while exact_scale < 0 || (exact_scale < ideal && exact.len() < 38) {
                exact.push(0);
                exact_scale += 1;
            }
            if let Some(result) = from_digits(negative, &exact, exact_scale) {
                return Some(result);
            }
        }

        // Rounded half-even.
        let length = digits.len() as i64;
        let drop = (length - DIVISION_DIGITS as i64)
            .max(scale - i64::from(MAX_SCALE))
            .max(0);
        scale -= drop;
        if drop > length {
            return Decimal::from_parts(0, MAX_SCALE);
        }
        let keep = (length - drop) as usize;
        let dropped = digits.split_off(keep);
        let up = match dropped.split_first() {
            None => false,
            Some((&first, rest)) => {
                let sticky = remainder != 0 || rest.iter().any(|&d| d != 0);
                let odd = digits.last().is_some_and(|d| d % 2 == 1);
                first > 5 || (first == 5 && (sticky || odd))
            }
        };
        if up {
            let mut place = digits.len();
            loop {
                if place == 0 {
                    digits.insert(0, 1);
                    break;
                }
                place -= 1;
                if digits[place] == 9 {
                    digits[place] = 0;
                } else {
                    digits[place] += 1;
                    break;
                }
            }
        }
        while scale < 0 && digits.len() <= 40 {
            digits.push(0);
            scale += 1;
        }
        from_digits(negative, &digits, scale)
    }
}

/// The decimal with these digits at `scale`, if it fits.
fn from_digits(negative: bool, digits: &[u8], scale: i64) -> Option<Decimal> {
    if !(0..=i64::from(MAX_SCALE)).contains(&scale) {
        return None;
    }
    let mut magnitude = 0u128;
    for &digit in digits {
        magnitude = magnitude.checked_mul(10)?.checked_add(u128::from(digit))?;
    }
    Some(Decimal::pack(signed(negative, magnitude)?, scale as u32))
}

fn signed(negative: bool, magnitude: u128) -> Option<i128> {
    if negative {
        0i128.checked_sub_unsigned(magnitude)
    } else {
        i128::try_from(magnitude).ok()
    }
}

/// The decimal of a sign, a magnitude and a scale, dropping trailing zeros
/// only where it would not fit otherwise.
fn make(negative: bool, mut magnitude: Wide, mut scale: u32) -> Option<Decimal> {
    if magnitude.is_zero() {
        return Decimal::from_parts(0, scale.min(MAX_SCALE));
    }
    loop {
        let fits = magnitude.high == 0 && signed(negative, magnitude.low).is_some();
        if fits && scale <= MAX_SCALE {
            return Some(Decimal::pack(signed(negative, magnitude.low)?, scale));
        }
        let (quotient, remainder) = magnitude.div_rem(Wide::from(10));
        if scale == 0 || !remainder.is_zero() {
            return None;
        }
        magnitude = quotient;
        scale -= 1;
    }
}

fn digit_count(mut magnitude: u128) -> u32 {
    let mut count = 0;
    while magnitude != 0 {
        magnitude /= 10;
        count += 1;
    }
    count
}

/// An unsigned 256-bit integer, for exact intermediates. Ordered by `high`,
/// then `low`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Wide {
    high: u128,
    low: u128,
}

impl Wide {
    fn from(low: u128) -> Wide {
        Wide { high: 0, low }
    }

    fn is_zero(self) -> bool {
        self.high == 0 && self.low == 0
    }

    fn product(a: u128, b: u128) -> Wide {
        const MASK: u128 = u64::MAX as u128;
        let (a1, a0) = (a >> 64, a & MASK);
        let (b1, b0) = (b >> 64, b & MASK);
        let low = a0 * b0;
        let mid1 = a1 * b0;
        let mid2 = a0 * b1;
        let mid = (low >> 64) + (mid1 & MASK) + (mid2 & MASK);
        Wide {
            high: a1 * b1 + (mid1 >> 64) + (mid2 >> 64) + (mid >> 64),
            low: (mid << 64) | (low & MASK),
        }
    }

    fn add(self, other: Wide) -> Wide {
        let (low, carry) = self.low.overflowing_add(other.low);
        Wide {
            high: self.high + other.high + u128::from(carry),
            low,
        }
    }

    /// `self - other`, where `self >= other`.
    fn sub(self, other: Wide) -> Wide {
        let (low, borrow) = self.low.overflowing_sub(other.low);
        Wide {
            high: self.high - other.high - u128::from(borrow),
            low,
        }
    }

    /// Quotient and remainder, for a non-zero divisor below `2^255`.
    fn div_rem(self, divisor: Wide) -> (Wide, Wide) {
        if self.high == 0 && divisor.high == 0 {
            return (
                Wide::from(self.low / divisor.low),
                Wide::from(self.low % divisor.low),
            );
        }
        let mut quotient = Wide::from(0);
        let mut remainder = Wide::from(0);
        for bit in (0..256).rev() {
            let next = if bit >= 128 {
                (self.high >> (bit - 128)) & 1
            } else {
                (self.low >> bit) & 1
            };
            remainder = remainder.add(remainder).add(Wide::from(next));
            if remainder >= divisor {
                remainder = remainder.sub(divisor);
                if bit >= 128 {
                    quotient.high |= 1 << (bit - 128);
                } else {
                    quotient.low |= 1 << bit;
                }
            }
        }
        (quotient, remainder)
    }
}

impl FromStr for Decimal {
    type Err = ParseDecimalError;

    /// `[+-] digits [. digits] [(e|E) [+-] digits]`, with a digit before or
    /// after the point. The scale is the number of digits after the point
    /// less the exponent, and at least 0; trailing zeros are dropped only
    /// where the number would not fit otherwise.
    fn from_str(text: &str) -> Result<Decimal, ParseDecimalError> {
        let (negative, unsigned) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => (mantissa, Some(exponent)),
            None => (unsigned, None),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let is_digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if !is_digits(whole) || !is_digits(fraction) {
            return Err(ParseDecimalError::Syntax);
        }
        if whole.is_empty() && fraction.is_empty() {
            return Err(ParseDecimalError::Syntax);
        }
        let exponent = match exponent {
            None => 0,
            Some(exponent) => {
                let (sign, magnitude) = match exponent.as_bytes().first() {
                    Some(b'-') => (-1, &exponent[1..]),
                    Some(b'+') => (1, &exponent[1..]),
                    _ => (1, exponent),
                };
                if magnitude.is_empty() || !is_digits(magnitude) {
                    return Err(ParseDecimalError::Syntax);
                }
                // Beyond this every exponent behaves the same.
                sign * magnitude.parse::<i64>().unwrap_or(i64::MAX).min(1 << 40)
            }
        };

        // The significant digits and the scale they are at.
        let joined = format!("{whole}{fraction}");
        let mut digits = joined.trim_start_matches('0');
        let mut scale = fraction.len() as i64 - exponent;
        if digits.is_empty() {
            let scale = scale.clamp(0, i64::from(MAX_SCALE)) as u32;
            return Ok(Decimal::pack(0, scale));
        }
        loop {
            let too_long = scale > i64::from(MAX_SCALE) || digits.len() > 39;
            let too_big = digits.len() == 39 && signed_text(negative, digits).is_none();
            if !(too_long || too_big) || scale <= 0 {
                break;
            }
            let Some(shorter) = digits.strip_suffix('0') else {
                break;
            };
            digits = shorter;
            scale -= 1;
        }
        if scale > i64::from(MAX_SCALE) {
            return Err(ParseDecimalError::Range);
        }
        let mut digits = digits.to_string();
        if scale < 0 {
            if digits.len() as i64 - scale > 39 {
                return Err(ParseDecimalError::Range);
            }
            digits.extend(std::iter::repeat('0').take((-scale) as usize));
            scale = 0;
        }
        let coefficient = signed_text(negative, &digits).ok_or(ParseDecimalError::Range)?;
        Ok(Decimal::pack(coefficient, scale as u32))
    }
}

fn signed_text(negative: bool, digits: &str) -> Option<i128> {
    signed(negative, digits.parse().ok()?)
}

impl fmt::Display for Decimal {
    /// Plain digits, with `scale` of them after the point.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_negative() {
            f.write_str("-")?;
        }
        let digits = self.coefficient().unsigned_abs().to_string();
        let scale = self.scale as usize;
        if scale == 0 {
            return f.write_str(&digits);
        }
        if digits.len() > scale {
            let (whole, fraction) = digits.split_at(digits.len() - scale);
            write!(f, "{whole}.{fraction}")
        } else {
            write!(f, "0.{digits:0>scale$}")
        }
    }
}

impl fmt::Debug for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Decimal({self})")
    }
}

impl From<i64> for Decimal {
    fn from(value: i64) -> Decimal {
        Decimal::from_i128(i128::from(value))
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Decimal) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Decimal {}

impl Ord for Decimal {
    fn cmp(&self, other: &Decimal) -> Ordering {
        // Both parts are truncated toward zero, so they order as the value.
        self.split().cmp(&other.split())
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Decimal) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Hash for Decimal {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.split().hash(state);
    }
}
