//! Dates and timestamps: days and seconds since 1970-01-01, in the proleptic
//! Gregorian calendar, with ISO 8601 text.
//!
//! A date is an `i32` of days. A `Timestamp` does not say whether it is zoned:
//! its type does. A zoned one is an instant; a naive one is a wall clock time,
//! counted as if it were UTC.

use std::fmt::Write;

const DAY: i64 = 86_400;
const NANOS: u32 = 1_000_000_000;

/// Seconds since 1970-01-01T00:00:00, and nanoseconds after them
/// (`nanos < 1_000_000_000`). Ordered by time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp {
    pub secs: i64,
    pub nanos: u32,
}

/// A unit a timestamp can be truncated to. Weeks start on Monday.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TimeUnit {
    Year,
    Quarter,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
}

/// The days since 1970-01-01 of a date. `month` is 1 to 12; `day` may run
/// past the month's end, and then counts on into the next.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    // Years from March, so that the leap day ends one; 400 years are an era.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = i64::from((month + 9) % 12);
    let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month and day of a number of days since 1970-01-01. `days` is
/// that of an `i32` date or an `i64` of seconds.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u32;
    let month = ((month_from_march + 2) % 12 + 1) as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Reads text from the left.
struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn eat(&mut self, byte: u8) -> bool {
        match self.0.split_first() {
            Some((&first, rest)) if first == byte => {
                self.0 = rest;
                true
            }
            _ => false,
        }
    }

    /// The digits here, at most `max` of them: their value and their count.
    fn digits(&mut self, max: usize) -> (i64, usize) {
        let count = self
            .0
            .iter()
            .take(max)
            .take_while(|b| b.is_ascii_digit())
            .count();
        let value = self.0[..count]
            .iter()
            .fold(0, |value, b| value * 10 + i64::from(b - b'0'));
        self.0 = &self.0[count..];
        (value, count)
    }

    /// Exactly two digits, at most `max`.
    fn two(&mut self, max: u32) -> Option<u32> {
        let (value, count) = self.digits(2);
        (count == 2 && value <= i64::from(max)).then_some(value as u32)
    }

    /// `YYYY-MM-DD`, or a signed year of four digits or more, as days.
    fn date(&mut self) -> Option<i64> {
        let sign = if self.eat(b'-') {
            Some(-1)
        } else if self.eat(b'+') {
            Some(1)
        } else {
            None
        };
        let (year, count) = self.digits(if sign.is_some() { 12 } else { 4 });
        if count < 4 || !self.eat(b'-') {
            return None;
        }
        let year = sign.unwrap_or(1) * year;
        let month = self.two(12)?;
        if month == 0 || !self.eat(b'-') {
            return None;
        }
        let day = self.two(31)?;
        if day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(days_from_civil(year, month, day))
    }
}

/// `2026-01-31` as days since 1970-01-01.
pub fn parse_date(text: &str) -> Option<i32> {
    let mut cursor = Cursor(text.as_bytes());
    let days = cursor.date()?;
    if !cursor.0.is_empty() {
        return None;
    }
    i32::try_from(days).ok()
}

fn write_date(out: &mut String, days: i64) {
    let (year, month, day) = civil_from_days(days);
    // A year outside 0000-9999 is written with its sign.
    let _ = if (0..=9999).contains(&year) {
        write!(out, "{year:04}")
    } else if year < 0 {
        write!(out, "-{:04}", year.unsigned_abs())
    } else {
        write!(out, "+{year}")
    };
    let _ = write!(out, "-{month:02}-{day:02}");
}

pub fn format_date(days: i32) -> String {
    let mut out = String::new();
    write_date(&mut out, i64::from(days));
    out
}

impl Timestamp {
    /// None where `nanos` is a second or more.
    pub fn new(secs: i64, nanos: u32) -> Option<Timestamp> {
        (nanos < NANOS).then_some(Timestamp { secs, nanos })
    }

    fn from_units(value: i64, per_second: i64) -> Timestamp {
        Timestamp {
            secs: value.div_euclid(per_second),
            nanos: (value.rem_euclid(per_second) * (i64::from(NANOS) / per_second)) as u32,
        }
    }

    pub fn from_millis(millis: i64) -> Timestamp {
        Timestamp::from_units(millis, 1_000)
    }

    pub fn from_micros(micros: i64) -> Timestamp {
        Timestamp::from_units(micros, 1_000_000)
    }

    pub fn from_nanos(nanos: i64) -> Timestamp {
        Timestamp::from_units(nanos, 1_000_000_000)
    }

    /// Microseconds since 1970, dropping what is finer (toward the past);
    /// None where they do not fit.
    pub fn to_micros(&self) -> Option<i64> {
        let micros = i128::from(self.secs) * 1_000_000 + i128::from(self.nanos / 1_000);
        i64::try_from(micros).ok()
    }

    /// Midnight at the start of a date.
    pub fn from_date(days: i32) -> Timestamp {
        Timestamp {
            secs: i64::from(days) * DAY,
            nanos: 0,
        }
    }

    /// The days since 1970-01-01 of the day this falls on.
    pub fn days(&self) -> i64 {
        self.secs.div_euclid(DAY)
    }

    /// The date this falls on; None outside an `i32` date's range.
    pub fn date(&self) -> Option<i32> {
        i32::try_from(self.days()).ok()
    }

    pub fn year(&self) -> i64 {
        civil_from_days(self.days()).0
    }

    /// 1 to 12.
    pub fn month(&self) -> u32 {
        civil_from_days(self.days()).1
    }

    /// The day of the month, from 1.
    pub fn day(&self) -> u32 {
        civil_from_days(self.days()).2
    }

    fn second_of_day(&self) -> u32 {
        self.secs.rem_euclid(DAY) as u32
    }

    pub fn hour(&self) -> u32 {
        self.second_of_day() / 3600
    }

    pub fn minute(&self) -> u32 {
        self.second_of_day() / 60 % 60
    }

    pub fn second(&self) -> u32 {
        self.second_of_day() % 60
    }

    /// The ISO day of the week: 1 for Monday to 7 for Sunday.
    pub fn weekday(&self) -> u32 {
        // 1970-01-01 was a Thursday.
        (self.days() + 3).rem_euclid(7) as u32 + 1
    }

    /// The start of the `unit` this falls in. Saturates at the range's end.
    pub fn truncate(&self, unit: TimeUnit) -> Timestamp {
        let secs = match unit {
            TimeUnit::Second => self.secs,
            TimeUnit::Minute => self.secs.saturating_sub(self.secs.rem_euclid(60)),
            TimeUnit::Hour => self.secs.saturating_sub(self.secs.rem_euclid(3600)),
            _ => {
                let (year, month, _) = civil_from_days(self.days());
                let days = match unit {
                    TimeUnit::Year => days_from_civil(year, 1, 1),
                    TimeUnit::Quarter => days_from_civil(year, (month - 1) / 3 * 3 + 1, 1),
                    TimeUnit::Month => days_from_civil(year, month, 1),
                    TimeUnit::Week => self.days() - i64::from(self.weekday() - 1),
                    _ => self.days(),
                };
                days.saturating_mul(DAY)
            }
        };
        Timestamp { secs, nanos: 0 }
    }

    pub fn checked_add_seconds(&self, seconds: i64) -> Option<Timestamp> {
        Some(Timestamp {
            secs: self.secs.checked_add(seconds)?,
            nanos: self.nanos,
        })
    }

    /// The digits after the point of a second that this needs: 0 to 9.
    pub fn fraction_digits(&self) -> u8 {
        let mut nanos = self.nanos;
        if nanos == 0 {
            return 0;
        }
        let mut digits = 9;
        while nanos % 10 == 0 {
            nanos /= 10;
            digits -= 1;
        }
        digits
    }

    /// `2026-01-31T10:20:30.123`, `T` or a space, the seconds optional, then
    /// optionally `Z` or an offset (`+02`, `+0200`, `+02:00`); or a date
    /// alone, which is its midnight. Gives the timestamp, in UTC where an
    /// offset was written, and the offset in seconds.
    pub fn parse(text: &str) -> Option<(Timestamp, Option<i32>)> {
        let mut cursor = Cursor(text.as_bytes());
        let days = cursor.date()?;
        let mut secs = days.checked_mul(DAY)?;
        let mut nanos = 0;
        if cursor.0.is_empty() {
            return Some((Timestamp { secs, nanos }, None));
        }
        if !(cursor.eat(b'T') || cursor.eat(b' ')) {
            return None;
        }
        let hour = cursor.two(23)?;
        if !cursor.eat(b':') {
            return None;
        }
        let minute = cursor.two(59)?;
        secs = secs.checked_add(i64::from(hour * 3600 + minute * 60))?;
        if cursor.eat(b':') {
            secs = secs.checked_add(i64::from(cursor.two(59)?))?;
            if cursor.eat(b'.') {
                let (fraction, count) = cursor.digits(9);
                if count == 0 {
                    return None;
                }
                nanos = fraction as u32 * 10u32.pow(9 - count as u32);
            }
        }
        let offset = if cursor.eat(b'Z') {
            Some(0)
        } else {
            let sign = if cursor.eat(b'+') {
                1
            } else if cursor.eat(b'-') {
                -1
            } else {
                0
            };
            if sign == 0 {
                None
            } else {
                let hours = cursor.two(23)?;
                let colon = cursor.eat(b':');
                let minutes = if colon || !cursor.0.is_empty() {
                    cursor.two(59)?
                } else {
                    0
                };
                Some(sign * (hours * 3600 + minutes * 60) as i32)
            }
        };
        if !cursor.0.is_empty() {
            return None;
        }
        secs = secs.checked_sub(i64::from(offset.unwrap_or(0)))?;
        Some((Timestamp { secs, nanos }, offset))
    }

    /// `2026-01-31T10:20:30.123`, with `Z` where zoned, and as many fraction
    /// digits as the value needs.
    pub fn format(&self, zoned: bool) -> String {
        let mut out = String::new();
        write_date(&mut out, self.days());
        let _ = write!(
            out,
            "T{:02}:{:02}:{:02}",
            self.hour(),
            self.minute(),
            self.second()
        );
        let digits = usize::from(self.fraction_digits());
        if digits > 0 {
            let fraction = format!("{:09}", self.nanos);
            let _ = write!(out, ".{}", &fraction[..digits]);
        }
        if zoned {
            out.push('Z');
        }
        out
    }
}
