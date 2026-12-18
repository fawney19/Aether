use super::{client_frame_metadata, upstream_frame_metadata};
use axum::extract::ws::Message as AxumWsMessage;
use wreq::ws::message::Message as WreqWsMessage;

#[test]
fn opaque_frame_accounting_does_not_coalesce_audio_or_json_messages() {
    assert_eq!(
        client_frame_metadata(&AxumWsMessage::Text("{\"type\":\"session.update\"}".into())),
        (25, false)
    );
    assert_eq!(
        client_frame_metadata(&AxumWsMessage::Binary(vec![1, 2, 3].into())),
        (3, false)
    );
    assert_eq!(
        upstream_frame_metadata(&WreqWsMessage::Text("delta".into())),
        (5, false)
    );
}
