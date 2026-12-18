use super::GatewayDataState;
use aether_data_contracts::{
    repository::usage::{UsageReadRepository, UsageWriteRepository},
    DataLayerError,
};

impl GatewayDataState {
    pub(crate) fn report_reader(&self) -> Result<&dyn UsageReadRepository, DataLayerError> {
        self.usage_reader.as_deref().ok_or_else(|| {
            DataLayerError::InvalidConfiguration("analytics reader unavailable".into())
        })
    }

    pub(crate) fn report_writer(&self) -> Result<&dyn UsageWriteRepository, DataLayerError> {
        self.usage_writer.as_deref().ok_or_else(|| {
            DataLayerError::InvalidConfiguration("analytics writer unavailable".into())
        })
    }
}
