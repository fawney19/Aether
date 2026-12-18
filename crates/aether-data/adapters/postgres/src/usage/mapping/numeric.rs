use aether_data_contracts::DataLayerError;

pub(in crate::usage) const MAX_SUPPORTED_UNIX_SECS: u64 = 253_402_300_799;

pub(in crate::usage) fn optional_unix_secs_to_i64(
    field_name: &str,
    value: Option<u64>,
) -> Result<Option<i64>, DataLayerError> {
    value
        .map(|value| {
            i64::try_from(value).map_err(|_| {
                DataLayerError::UnexpectedValue(format!("{field_name} exceeds i64: {value}"))
            })
        })
        .transpose()
}

pub(in crate::usage) fn optional_i64_to_unix_secs(
    field_name: &str,
    value: Option<i64>,
) -> Result<Option<u64>, DataLayerError> {
    value
        .map(|value| {
            u64::try_from(value).map_err(|_| {
                DataLayerError::UnexpectedValue(format!("{field_name} is negative: {value}"))
            })
        })
        .transpose()
}

pub(in crate::usage) fn to_i32(value: u64) -> Result<i32, DataLayerError> {
    i32::try_from(value).map_err(|_| {
        DataLayerError::UnexpectedValue(format!("invalid usage integer value: {value}"))
    })
}

pub(in crate::usage) fn to_u64(value: i32, field_name: &str) -> Result<u64, DataLayerError> {
    u64::try_from(value)
        .map_err(|_| DataLayerError::UnexpectedValue(format!("invalid {field_name}: {value}")))
}
