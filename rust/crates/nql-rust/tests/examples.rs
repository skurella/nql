//! The example programs do what they say.

#[allow(dead_code)]
#[path = "../examples/etl.rs"]
mod etl;
#[allow(dead_code)]
#[path = "../examples/orders.rs"]
mod orders;

#[test]
fn orders_joins_structs_and_a_file() {
    let account = |name: &str, purchases, spent, carrier: Option<&str>| orders::Account {
        name: name.into(),
        purchases,
        spent,
        carrier: carrier.map(String::from),
    };
    assert_eq!(
        orders::accounts().unwrap(),
        [
            account("Ann", 2, 11_000, Some("rail")),
            account("Bo", 1, 500, None),
            account("Cy", 0, 0, None),
        ]
    );
    let shipments = orders::shipments(3).unwrap();
    let found: Vec<_> = shipments.iter().map(|s| (s.order, s.days)).collect();
    assert_eq!(found, [(10, 2), (12, 2)]);
    assert_eq!(orders::shipments(10).unwrap().len(), 3);
}

#[test]
fn etl_writes_a_csv_report() {
    let out = std::env::temp_dir().join(format!("nql-etl-{}.csv", std::process::id()));
    assert_eq!(etl::report(&out).unwrap().rows, 3);
    assert_eq!(
        std::fs::read_to_string(&out).unwrap(),
        "level,lines,failed,slowest\ninfo,4,0,88.5\nwarn,1,0,340.0\nerror,2,2,1203.0\n"
    );
    std::fs::remove_file(out).unwrap();
}
