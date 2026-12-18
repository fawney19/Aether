use super::database_driver_supports_usage_counter_flush;
use aether_data_runtime::DatabaseDriver;

#[test]
fn every_sql_driver_supports_usage_counter_flush() {
    assert!(database_driver_supports_usage_counter_flush(Some(
        DatabaseDriver::Postgres
    )));
    assert!(!database_driver_supports_usage_counter_flush(None));
}
