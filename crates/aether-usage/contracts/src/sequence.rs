//! Optional sequence metadata for per-subject ordering. The queue protocol
//! uses the versioned envelope and snake_case lifecycle in the event module.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UsageEventKind {
    Started,
    Streaming,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UsageEventError {
    #[error("usage event id cannot be empty")]
    MissingEventId,
    #[error("usage request id cannot be empty")]
    MissingRequestId,
    #[error("usage subject id cannot be empty")]
    MissingSubjectId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageEventEnvelope {
    pub event_id: String,
    pub request_id: String,
    pub subject_id: String,
    pub kind: UsageEventKind,
    pub sequence: u64,
}

impl UsageEventEnvelope {
    pub fn validate(&self) -> Result<(), UsageEventError> {
        if self.event_id.trim().is_empty() {
            return Err(UsageEventError::MissingEventId);
        }
        if self.request_id.trim().is_empty() {
            return Err(UsageEventError::MissingRequestId);
        }
        if self.subject_id.trim().is_empty() {
            return Err(UsageEventError::MissingSubjectId);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::UsageEventEnvelope;
    use crate::UsageEventKind;

    #[test]
    fn envelope_rejects_missing_identity() {
        let event = UsageEventEnvelope {
            event_id: String::new(),
            request_id: "request".to_string(),
            subject_id: "user".to_string(),
            kind: UsageEventKind::Completed,
            sequence: 1,
        };
        assert!(event.validate().is_err());
    }
}
