/// The tests empty the database they are given, so only one with `_test` in its name is accepted.
pub fn test_db_url() -> String {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let name = url.rsplit('/').next().unwrap_or("").split('?').next();
    assert!(
        name.is_some_and(|n| n.contains("_test")),
        "TEST_DATABASE_URL must name a database with _test in it: the tests empty it"
    );
    url
}
