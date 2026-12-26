//! What each view should hold, worked out from the rows of its files.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

const MINUTE: i64 = 60;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

fn lines(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).expect("the data");
    text.lines()
        .map(|line| serde_json::from_str(line).expect("a line of JSON"))
        .collect()
}

/// Seconds since the start of March 2026 of a time in it.
fn seconds(time: &Value) -> i64 {
    let text = time.as_str().expect("a time");
    let part = |from: usize| text[from..from + 2].parse::<i64>().expect("a number");
    (part(8) - 1) * DAY + part(11) * HOUR + part(14) * MINUTE + part(17)
}

fn time(seconds: i64) -> Value {
    json!(format!(
        "2026-03-{:02}T{:02}:{:02}:{:02}Z",
        seconds / DAY + 1,
        seconds % DAY / HOUR,
        seconds % HOUR / MINUTE,
        seconds % MINUTE
    ))
}

/// The rows of a file that count: none that is more than `lateness` behind
/// the newest time of the rows before it.
fn on_time(path: &Path, lateness: i64) -> Vec<Value> {
    let mut newest = i64::MIN;
    let mut kept = Vec::new();
    for row in lines(path) {
        let at = seconds(&row["ts"]);
        if newest == i64::MIN || at >= newest - lateness {
            kept.push(row);
            newest = newest.max(at);
        }
    }
    kept
}

fn text(value: &Value) -> String {
    value.as_str().expect("a text").to_string()
}

fn int(value: &Value) -> i64 {
    value.as_i64().expect("an int")
}

/// A decimal as a whole number of `1 / scale`.
fn units(value: &Value, scale: f64) -> i64 {
    let number = match value {
        Value::String(text) => text.parse().expect("a decimal"),
        other => other.as_f64().expect("a number"),
    };
    (number * scale).round() as i64
}

pub fn of(view: &str, directory: &Path) -> Vec<Value> {
    match view {
        "per_window" => per_window(directory),
        "trending" => trending(directory),
        "sessions" => sessions(directory),
        "late_orders" => late_orders(directory),
        "daily" => daily(directory),
        "payments_eur" => payments(directory),
        "takeovers" => takeovers(directory),
        "customer_docs" => documents(directory),
        other => panic!("no view {other}"),
    }
}

fn per_window(directory: &Path) -> Vec<Value> {
    let mut windows: BTreeMap<(String, i64), (i64, i64)> = BTreeMap::new();
    for row in on_time(&directory.join("clicks.ndjson"), 30) {
        let start = seconds(&row["ts"]) / (5 * MINUTE) * (5 * MINUTE);
        let window = windows.entry((text(&row["user"]), start)).or_default();
        window.0 += 1;
        window.1 += int(&row["price"]);
    }
    let rows = windows.into_iter().map(|((user, start), (n, revenue))| {
        json!({"user": user, "start": time(start), "n": n, "revenue": revenue})
    });
    rows.collect()
}

fn trending(directory: &Path) -> Vec<Value> {
    let mut hours: BTreeMap<i64, BTreeMap<String, i64>> = BTreeMap::new();
    for row in on_time(&directory.join("clicks.ndjson"), MINUTE) {
        let hour = seconds(&row["ts"]) / HOUR * HOUR;
        *hours
            .entry(hour)
            .or_default()
            .entry(text(&row["url"]))
            .or_default() += 1;
    }
    let rows = hours.into_iter().map(|(hour, pages)| {
        let mut pages: Vec<(String, i64)> = pages.into_iter().collect();
        pages.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        pages.truncate(10);
        let top: Vec<Value> = pages
            .into_iter()
            .map(|(url, n)| json!({"url": url, "n": n}))
            .collect();
        json!({"hour": time(hour), "top": top})
    });
    rows.collect()
}

fn sessions(directory: &Path) -> Vec<Value> {
    let mut users: BTreeMap<String, Vec<(i64, String)>> = BTreeMap::new();
    for row in on_time(&directory.join("clicks.ndjson"), 5 * MINUTE) {
        let click = (seconds(&row["ts"]), text(&row["url"]));
        users.entry(text(&row["user"])).or_default().push(click);
    }
    let mut rows = Vec::new();
    for (user, mut clicks) in users {
        clicks.sort_by_key(|click| click.0);
        for session in clicks.chunk_by(|a, b| b.0 - a.0 <= 30 * MINUTE) {
            let path: Vec<&str> = session.iter().map(|click| click.1.as_str()).collect();
            let purchased = path.contains(&"/checkout/done");
            rows.push(json!({
                "user": user,
                "start": time(session[0].0),
                "end": time(session[session.len() - 1].0),
                "pages": session.len(),
                "path": path,
                "purchased": purchased,
                "abandoned": path.contains(&"/cart") && !purchased,
            }));
        }
    }
    rows
}

/// Each order that counts, with whether one of its shipments does and was
/// within the day after it.
fn shipped(directory: &Path) -> Vec<(Value, bool)> {
    let shipments = on_time(&directory.join("shipments.ndjson"), HOUR);
    on_time(&directory.join("orders.ndjson"), HOUR)
        .into_iter()
        .map(|order| {
            let paid = seconds(&order["ts"]);
            let done = shipments.iter().any(|shipment| {
                let at = seconds(&shipment["ts"]);
                shipment["order_id"] == order["id"] && at >= paid && at < paid + DAY
            });
            (order, done)
        })
        .collect()
}

fn late_orders(directory: &Path) -> Vec<Value> {
    let late = shipped(directory).into_iter().filter(|(_, done)| !done);
    late.map(|(o, _)| json!({"id": o["id"], "customer_id": o["customer_id"], "ts": o["ts"]}))
        .collect()
}

fn daily(directory: &Path) -> Vec<Value> {
    let mut days: BTreeMap<(String, i64), (i64, i64)> = BTreeMap::new();
    for (order, done) in shipped(directory) {
        let day = seconds(&order["ts"]) / DAY * DAY;
        let counts = days.entry((text(&order["warehouse"]), day)).or_default();
        counts.0 += 1;
        counts.1 += i64::from(done);
    }
    let rows = days.into_iter().map(|((warehouse, day), (orders, on_time))| {
        json!({"warehouse": warehouse, "day": time(day), "orders": orders, "on_time": on_time})
    });
    rows.collect()
}

fn payments(directory: &Path) -> Vec<Value> {
    let rates = on_time(&directory.join("rates.ndjson"), 10);
    let payments = on_time(&directory.join("payments.ndjson"), MINUTE);
    let rows = payments.into_iter().map(|p| {
        let at = seconds(&p["ts"]);
        let rate = rates
            .iter()
            .filter(|r| r["currency"] == p["currency"] && seconds(&r["ts"]) <= at)
            .max_by_key(|r| seconds(&r["ts"]))
            .map(|r| units(&r["rate"], 1e4));
        let cents = units(&p["amount"], 1e2);
        json!({
            "id": p["id"],
            "ts": p["ts"],
            "currency": p["currency"],
            "amount": cents as f64 / 1e2,
            "rate": rate.map(|rate| rate as f64 / 1e4),
            "eur": rate.map(|rate| (cents * rate) as f64 / 1e6),
        })
    });
    rows.collect()
}

fn takeovers(directory: &Path) -> Vec<Value> {
    let logins = on_time(&directory.join("logins.ndjson"), MINUTE);
    let succeeded = |login: &&Value| login["ok"] == json!(true);
    let mut rows = Vec::new();
    for success in logins.iter().filter(succeeded) {
        let at = seconds(&success["ts"]);
        let mine = |l: &&Value| l["user"] == success["user"] && seconds(&l["ts"]) < at;
        let since = logins
            .iter()
            .filter(mine)
            .filter(succeeded)
            .map(|l| seconds(&l["ts"]))
            .filter(|&t| t >= at - 10 * MINUTE)
            .max()
            .unwrap_or(at - 10 * MINUTE);
        let failures = logins
            .iter()
            .filter(mine)
            .filter(|l| !succeeded(l) && seconds(&l["ts"]) >= since);
        let fails = failures.count();
        if fails >= 3 {
            rows.push(json!({"user": success["user"], "at": success["ts"], "fails": fails}));
        }
    }
    rows
}

/// The rows of a log of changes, read to its end: those that are set, then
/// each change by the index of its row.
fn table(path: &Path) -> Vec<Value> {
    let mut rows: BTreeMap<i64, Value> = BTreeMap::new();
    for message in lines(path) {
        if let Some(set) = message["set"].as_array() {
            rows = (0..).zip(set.iter().cloned()).collect();
        }
        for entry in message["change"]["each"].as_array().into_iter().flatten() {
            let (id, change) = (int(&entry[0]), &entry[1]);
            if let Some(added) = change.get("add") {
                rows.insert(id, added.clone());
            } else if change.get("del").is_some() {
                rows.remove(&id);
            } else {
                let row = rows.get_mut(&id).expect("a row that is there");
                for (field, to) in change["in"].as_object().expect("fields") {
                    row[field] = to["set"].clone();
                }
            }
        }
    }
    rows.into_values().collect()
}

fn documents(directory: &Path) -> Vec<Value> {
    let orders = table(&directory.join("orders.changes"));
    let items = table(&directory.join("order_items.changes"));
    let customers = table(&directory.join("customers.changes"));
    let rows = customers.into_iter().map(|customer| {
        let mut lifetime = 0;
        let theirs = orders.iter().filter(|o| o["customer_id"] == customer["id"]);
        let theirs: Vec<Value> = theirs
            .map(|order| {
                let mut total = 0;
                let lines: Vec<Value> = items
                    .iter()
                    .filter(|item| item["order_id"] == order["id"])
                    .map(|item| {
                        total += int(&item["qty"]) * units(&item["price"], 1e2);
                        json!({"sku": item["sku"], "qty": item["qty"], "price": item["price"]})
                    })
                    .collect();
                lifetime += total;
                json!({"id": order["id"], "status": order["status"], "items": lines,
                       "total": total as f64 / 1e2})
            })
            .collect();
        json!({"id": customer["id"], "name": customer["name"], "email": customer["email"],
               "orders": theirs, "lifetime_value": lifetime as f64 / 1e2})
    });
    rows.collect()
}
