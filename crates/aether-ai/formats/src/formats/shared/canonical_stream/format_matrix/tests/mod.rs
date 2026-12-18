use super::{StreamingStandardFormatMatrix, StreamingStandardTerminalObserver};
use serde_json::{json, Value};

mod completion;
mod conversion;
mod errors;
mod gemini;
mod structured_entry;
mod terminal_observation;
mod tools;
mod usage;

fn report_context(provider_api_format: &str, client_api_format: &str) -> Value {
    json!({
        "provider_api_format": provider_api_format,
        "client_api_format": client_api_format,
        "mapped_model": "test-model",
    })
}

fn data_line(value: Value) -> Vec<u8> {
    format!("data: {}\n", value).into_bytes()
}

fn strict_report_context(provider: &str, client: &str) -> Value {
    let mut context = report_context(provider, client);
    context["routing_execution_policy"] = json!({"strict_format_conversion": true});
    context
}

fn json_data_events(bytes: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|payload| *payload != "[DONE]")
        .filter_map(|payload| serde_json::from_str(payload).ok())
        .collect()
}

fn event_only_line(event: &str) -> Vec<u8> {
    format!("event: {event}\n").into_bytes()
}
