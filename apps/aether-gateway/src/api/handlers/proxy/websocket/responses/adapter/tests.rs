use serde_json::json;

use super::{
    resolve_responses_websocket_adapter, ResponsesWebSocketProtocolAdapter,
    ResponsesWebSocketRelayDirective,
};
use crate::execution::orchestration::ResponsesWebSocketAdapter;

#[test]
fn standard_adapter_has_no_codex_extensions() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);

    assert_eq!(adapter.kind(), ResponsesWebSocketAdapter::Standard);
    assert!(!adapter.observes_upstream_events());
    assert_eq!(
        adapter.upstream_errors().handshake_failed,
        "responses_websocket_handshake_failed"
    );
    assert_eq!(
        adapter.upstream_errors().frontdoor_self_loop,
        "responses_websocket_frontdoor_self_loop"
    );
}

#[test]
fn standard_adapter_always_forwards_future_events_opaquely() {
    let adapter = resolve_responses_websocket_adapter(ResponsesWebSocketAdapter::Standard);
    let event = json!({
        "type": "response.future_capability.delta",
        "delta": {"future_shape": [1, {"nested": true}]},
        "unknown_top_level": {"must": "survive"},
    });

    assert_eq!(
        adapter.relay_directive_for_upstream_event(&event),
        ResponsesWebSocketRelayDirective::ForwardOriginal
    );
}
