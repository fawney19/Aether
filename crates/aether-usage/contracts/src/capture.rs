//! Preserve facts needed by pricing before applying the diagnostic body budget.
use std::sync::Arc;

use crate::request_metadata::{
    attach_client_request_body_metadata, attach_provider_request_body_metadata,
    attach_provider_response_body_metadata, attach_provider_response_model_metadata,
    clear_client_request_body_metadata, clear_provider_request_body_metadata,
    request_body_derived_facts_action, RequestBodyDerivedFactsAction,
};
use crate::UsageEvent;

pub fn prepare_event_capture_memory(
    event: &mut UsageEvent,
    budget: Arc<crate::event_capture_budget::EventCaptureMemoryBudget>,
) {
    preserve_request_facts(event);
    preserve_provider_response_facts(event);
    event.data.apply_capture_memory_budget(budget);
}

pub(crate) fn prepare_decoded_event_capture_memory(
    event: &mut UsageEvent,
    budget: Arc<crate::event_capture_budget::EventCaptureMemoryBudget>,
) {
    preserve_request_facts_with_legacy_missing(event, true);
    preserve_provider_response_facts(event);
    event.data.apply_capture_memory_budget(budget);
}

pub fn preserve_request_facts(event: &mut UsageEvent) {
    preserve_request_facts_with_legacy_missing(event, false);
}

fn preserve_request_facts_with_legacy_missing(
    event: &mut UsageEvent,
    preserve_implicit_missing: bool,
) {
    let data = &mut event.data;
    match request_body_derived_facts_action(data.request_body.as_ref(), data.request_body_state) {
        RequestBodyDerivedFactsAction::Refresh => {
            data.request_metadata = attach_client_request_body_metadata(
                data.request_metadata.take(),
                data.request_body.as_ref(),
            );
        }
        RequestBodyDerivedFactsAction::Clear => {
            // Legacy wire events can carry derived facts without either capture field.
            // An explicit typed `none` still authoritatively clears those facts.
            if !preserve_implicit_missing
                || data.request_body.is_some()
                || data.request_body_state.is_some()
            {
                data.request_metadata =
                    clear_client_request_body_metadata(data.request_metadata.take());
            }
        }
        RequestBodyDerivedFactsAction::Preserve => {}
    }
    match request_body_derived_facts_action(
        data.provider_request_body.as_ref(),
        data.provider_request_body_state,
    ) {
        RequestBodyDerivedFactsAction::Refresh => {
            data.request_metadata = attach_provider_request_body_metadata(
                data.request_metadata.take(),
                data.endpoint_api_format
                    .as_deref()
                    .or(data.api_format.as_deref()),
                data.target_model.as_deref().or(Some(data.model.as_str())),
                Some(data.model.as_str()),
                data.provider_request_body.as_ref(),
            );
        }
        RequestBodyDerivedFactsAction::Clear => {
            if !preserve_implicit_missing
                || data.provider_request_body.is_some()
                || data.provider_request_body_state.is_some()
            {
                data.request_metadata =
                    clear_provider_request_body_metadata(data.request_metadata.take());
            }
        }
        RequestBodyDerivedFactsAction::Preserve => {}
    }
}

pub fn preserve_provider_response_facts(event: &mut UsageEvent) {
    let metadata = event.data.request_metadata.take();
    let metadata =
        attach_provider_response_body_metadata(metadata, event.data.response_body.as_ref());
    event.data.request_metadata = attach_provider_response_model_metadata(
        metadata,
        event.data.request_body.as_ref(),
        event.data.request_body_state,
        event.data.api_format.as_deref(),
        event.data.response_body.as_ref(),
        event.data.response_body_state,
        event.data.endpoint_api_format.as_deref(),
    );
}
