//! Shared usage payloads, record mapping and wire compatibility.
//! The request path, billing and workers agree on a single UsageEvent.
//! Queue I/O, policy lookups, and settlement transactions live in runtime.
pub mod capture;
pub mod event;
pub mod event_capture_budget;
pub mod facts;
mod partition;
pub mod record;
pub mod request_metadata;
mod sequence;
mod settlement;

use aether_data_types::DataLayerError;

pub use event::{now_ms, UsageEvent, UsageEventData, UsageEventType, USAGE_EVENT_VERSION};
pub use partition::partition_for_subject;
pub use record::build_upsert_usage_record_from_event;
pub use sequence::{UsageEventEnvelope, UsageEventError, UsageEventKind};
pub use settlement::{SettlementDisposition, SettlementInput};
