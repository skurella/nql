//! Where to go on from in the log, as a value.

use std::sync::Arc;

use nql::package::prelude::*;
use nql::types::value::Object;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Position {
    /// Every transaction that ends up to here has been given.
    pub lsn: u64,
    /// While the log may still hold transactions that the first rows have.
    pub window: Option<Window>,
}

/// The snapshot the first rows were read in: a transaction that commits before
/// `until` and is visible in it is in those rows already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    /// `xmin:xmax:xip,…`, as `pg_current_snapshot` writes it.
    pub snapshot: String,
    pub until: u64,
}

impl Window {
    /// Whether the committed transaction `xid`, the low 32 bits of its id, is
    /// in the snapshot.
    pub fn holds(&self, xid: u32) -> bool {
        // Transaction ids wrap: one is before another within half the circle.
        let before = |a: u32, b: u32| (a.wrapping_sub(b) as i32) < 0;
        let low = |text: &str| text.parse::<u64>().ok().map(|id| id as u32);
        let mut parts = self.snapshot.split(':');
        let (Some(min), Some(max)) = (parts.next().and_then(low), parts.next().and_then(low))
        else {
            return false;
        };
        let mut running = parts.next().unwrap_or("").split(',').filter_map(low);
        before(xid, min) || (before(xid, max) && !running.any(|r| r == xid))
    }
}

pub fn parse_lsn(text: &str) -> Option<u64> {
    let (high, low) = text.split_once('/')?;
    let high = u64::from(u32::from_str_radix(high, 16).ok()?);
    let low = u64::from(u32::from_str_radix(low, 16).ok()?);
    Some(high << 32 | low)
}

pub fn format_lsn(lsn: u64) -> String {
    format!("{:X}/{:X}", lsn >> 32, lsn & 0xffff_ffff)
}

impl Position {
    pub fn value(&self) -> Value {
        let text = |t: &str| Value::Text(t.into());
        let mut fields = vec![("lsn", text(&format_lsn(self.lsn)))];
        if let Some(window) = &self.window {
            fields.push(("snapshot", text(&window.snapshot)));
            fields.push(("until", text(&format_lsn(window.until))));
        }
        Value::Object(Arc::new(Object::from_pairs(fields)))
    }

    pub fn parse(value: &Value) -> Result<Position> {
        let found = match value {
            Value::Object(object) => {
                let text = |name: &str| {
                    object.iter().find_map(|(key, value)| match value {
                        Value::Text(text) if key == name => Some(text.to_string()),
                        _ => None,
                    })
                };
                let lsn = |name: &str| text(name).and_then(|t| parse_lsn(&t));
                let window = text("snapshot")
                    .zip(lsn("until"))
                    .map(|(snapshot, until)| Window { snapshot, until });
                lsn("lsn").map(|lsn| Position { lsn, window })
            }
            _ => None,
        };
        found.ok_or_else(|| PackageError::new("not a position of a Postgres log"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots() {
        let window = Window {
            snapshot: "5985:6134:5985,5988".to_string(),
            until: 1,
        };
        assert!(window.holds(5984));
        assert!(!window.holds(5985));
        assert!(window.holds(5986));
        assert!(!window.holds(5988));
        assert!(!window.holds(6134));
        let wrapped = Window {
            snapshot: "4294967290:4294967300:".to_string(),
            until: 1,
        };
        assert!(wrapped.holds(u32::MAX - 10));
        assert!(wrapped.holds(2));
        assert!(!wrapped.holds(10));
    }

    #[test]
    fn positions() {
        let position = Position {
            lsn: 0x1_0000_00ff,
            window: Some(Window {
                snapshot: "1:2:".to_string(),
                until: 3,
            }),
        };
        assert_eq!(Position::parse(&position.value()), Ok(position));
        assert!(Position::parse(&Value::Int(1)).is_err());
    }
}
