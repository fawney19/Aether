use super::*;
use crate::formats::{
    context::FormatContext, openai::namespace::NamespaceToolAliases, registry::convert_request,
};

#[test]
fn streamed_chat_tool_call_records_responses_continuation_history() {
    let report_context = json!({
        "provider_api_format": "openai:chat",
        "client_api_format": "openai:responses",
        "mapped_model": "deepseek-v4-flash",
        "needs_conversion": true,
        "original_request_body": {
            "model": "deepseek-v4-flash",
            "input": [{"role": "user", "content": "perform a deep scan"}]
        }
    });
    let mut matrix = StreamingStandardFormatMatrix::default();
    matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "id": "chatcmpl_history_stream_test_1",
                "model": "deepseek-v4-flash",
                "choices": [{
                    "index": 0,
                    "delta": {
                        "tool_calls": [{
                            "index": 0,
                            "id": "call_history_stream_test_1",
                            "type": "function",
                            "function": {
                                "name": "create_discovery_manifest",
                                "arguments": "{\"root\":"
                            }
                        }]
                    },
                    "finish_reason": Value::Null
                }]
            })),
        )
        .expect("tool start should convert");
    matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "id": "chatcmpl_history_stream_test_1",
                "model": "deepseek-v4-flash",
                "choices": [{
                    "index": 0,
                    "delta": {
                        "tool_calls": [{
                            "index": 0,
                            "function": {"arguments": "\"src\"}"}
                        }]
                    },
                    "finish_reason": Value::Null
                }]
            })),
        )
        .expect("tool arguments should convert");
    let terminal = matrix
        .transform_line(
            &report_context,
            data_line(json!({
                "id": "chatcmpl_history_stream_test_1",
                "model": "deepseek-v4-flash",
                "choices": [{
                    "index": 0,
                    "delta": {},
                    "finish_reason": "tool_calls"
                }],
                "usage": {
                    "prompt_tokens": 10,
                    "completion_tokens": 4,
                    "total_tokens": 14
                }
            })),
        )
        .expect("tool finish should convert");
    let terminal_sse = String::from_utf8(terminal).expect("SSE should be utf8");
    assert!(terminal_sse.contains("event: response.function_call_arguments.done"));
    assert!(terminal_sse.contains("event: response.output_item.done"));
    assert!(terminal_sse.contains("event: response.completed"));
    let persisted = matrix
        .take_response_history_record()
        .expect("completed stream should expose one persistence record");
    assert!(persisted
        .storage_key
        .starts_with("ai:responses:history:v1:"));
    assert!(persisted.payload.contains("resp_history_stream_test_1"));
    assert!(matrix.take_response_history_record().is_none());

    let continuation = convert_request(
        "openai:responses",
        "openai:chat",
        &json!({
            "model": "deepseek-v4-flash",
            "previous_response_id": "resp_history_stream_test_1",
            "input": [{
                "type": "function_call_output",
                "call_id": "call_history_stream_test_1",
                "output": "manifest-created"
            }]
        }),
        &FormatContext::default(),
    )
    .expect("streamed response history should restore the next Chat request");
    assert_eq!(continuation["messages"][1]["role"], "assistant");
    assert_eq!(
        continuation["messages"][1]["tool_calls"][0]["id"],
        "call_history_stream_test_1"
    );
    assert_eq!(continuation["messages"][2]["role"], "tool");
    assert_eq!(
        continuation["messages"][2]["tool_call_id"],
        "call_history_stream_test_1"
    );
}

#[test]
fn streamed_chat_namespace_tool_call_restores_responses_identity() {
    let report_context = json!({
        "provider_api_format": "openai:chat",
        "client_api_format": "openai:responses",
        "mapped_model": "qwen",
        "needs_conversion": true,
        "original_request_body": {
            "model": "qwen",
            "input": [{"role": "user", "content": "write the report"}],
            "tools": [
                {
                    "type": "function",
                    "name": "vulnerability_report",
                    "parameters": {"type": "object", "properties": {}}
                },
                {
                    "type": "namespace",
                    "name": "mcp__vulnerability_report",
                    "description": "reporting tools",
                    "tools": [{
                        "type": "function",
                        "name": "vulnerability_report",
                        "description": "write the confirmed report",
                        "parameters": {
                            "type": "object",
                            "properties": {"report_path": {"type": "string"}},
                            "required": ["report_path"]
                        },
                        "strict": true
                    }]
                }
            ]
        }
    });
    let aliases = NamespaceToolAliases::from_report_context(&report_context);
    let chat_name = aliases
        .chat_name("mcp__vulnerability_report", "vulnerability_report")
        .expect("namespace child should have a Chat alias")
        .to_string();
    assert_ne!(chat_name, "vulnerability_report");

    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();
    output.extend(
        matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "id": "chatcmpl_namespace_stream_1",
                    "model": "qwen",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": "call_namespace_stream_1",
                                "type": "function",
                                "function": {
                                    "name": chat_name,
                                    "arguments": "{\"report_path\":"
                                }
                            }]
                        },
                        "finish_reason": Value::Null
                    }]
                })),
            )
            .expect("tool start should convert"),
    );
    output.extend(
        matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "id": "chatcmpl_namespace_stream_1",
                    "model": "qwen",
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "function": {"arguments": "\"reports/sql-001.md\"}"}
                            }]
                        },
                        "finish_reason": Value::Null
                    }]
                })),
            )
            .expect("tool arguments should convert"),
    );
    output.extend(
        matrix
            .transform_line(
                &report_context,
                data_line(json!({
                    "id": "chatcmpl_namespace_stream_1",
                    "model": "qwen",
                    "choices": [{
                        "index": 0,
                        "delta": {},
                        "finish_reason": "tool_calls"
                    }],
                    "usage": {
                        "prompt_tokens": 10,
                        "completion_tokens": 4,
                        "total_tokens": 14
                    }
                })),
            )
            .expect("tool finish should convert"),
    );

    let events = json_data_events(&output);
    let added = events
        .iter()
        .find(|event| event["type"] == "response.output_item.added")
        .expect("function-call item should start");
    assert_eq!(added["item"]["name"], "vulnerability_report");
    assert_eq!(added["item"]["namespace"], "mcp__vulnerability_report");
    let done = events
        .iter()
        .find(|event| event["type"] == "response.output_item.done")
        .expect("function-call item should complete");
    assert_eq!(done["item"]["name"], "vulnerability_report");
    assert_eq!(done["item"]["namespace"], "mcp__vulnerability_report");
    let completed = events
        .iter()
        .find(|event| event["type"] == "response.completed")
        .expect("response should complete");
    let function_call = completed["response"]["output"]
        .as_array()
        .expect("response output")
        .iter()
        .find(|item| item["type"] == "function_call")
        .expect("completed function call");
    assert_eq!(function_call["name"], "vulnerability_report");
    assert_eq!(function_call["namespace"], "mcp__vulnerability_report");

    let persisted = matrix
        .take_response_history_record()
        .expect("completed stream should expose response history");
    assert!(persisted.payload.contains("mcp__vulnerability_report"));
}

#[test]
fn transforms_chat_backed_function_call_metadata_to_chat_tool_calls() {
    let report_context = report_context("openai:responses", "openai:chat");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();

    for line in [
        data_line(json!({
            "type": "response.output_item.added",
            "response_id": "resp_chat_metadata_123",
            "output_index": 0,
            "item": {
                "type": "function_call",
                "id": "fc_chat_metadata_123",
                "call_id": "call_chat_metadata_123",
                "status": "completed",
                "arguments": "{\"query\":\"aether\"}",
                "name": "lookup",
                "metadata": {"source": "chat"},
                "internal_chat_message_metadata_passthrough": {
                    "turn_id": "turn_123"
                }
            }
        })),
        data_line(json!({
            "type": "response.completed",
            "response": {
                "id": "resp_chat_metadata_123",
                "object": "response",
                "model": "gpt-5",
                "status": "completed",
                "output": [],
            },
        })),
    ] {
        output.extend(
            matrix
                .transform_line(&report_context, line)
                .expect("chat-backed function call should convert"),
        );
    }

    let sse = String::from_utf8(output).expect("sse should be utf8");
    assert!(!sse.contains("unsupported_stream_event"), "{sse}");
    assert!(!sse.contains("Unsupported provider stream event"), "{sse}");
    assert!(sse.contains("\"id\":\"call_chat_metadata_123\""), "{sse}");
    assert!(sse.contains("\"name\":\"lookup\""), "{sse}");
    assert!(sse.contains("\\\"query\\\":\\\"aether\\\""), "{sse}");
    assert!(!sse.contains("internal_chat_message_metadata_passthrough"));
    assert!(!sse.contains("\"metadata\""));
}

#[test]
fn transforms_openai_responses_local_shell_call_to_claude_tool_use() {
    let report_context = report_context("openai:responses", "claude:messages");
    let mut matrix = StreamingStandardFormatMatrix::default();
    let mut output = Vec::new();

    for line in [
        data_line(json!({
            "type": "response.output_item.done",
            "response_id": "resp_shell_123",
            "output_index": 0,
            "item": {
                "type": "local_shell_call",
                "id": "lsc_123",
                "call_id": "call_shell_123",
                "status": "completed",
                "action": {
                    "type": "exec",
                    "command": ["pwd"],
                    "env": {},
                },
            },
        })),
        data_line(json!({
            "type": "response.completed",
            "response": {
                "id": "resp_shell_123",
                "object": "response",
                "model": "gpt-5.4",
                "status": "completed",
                "output": [],
            },
        })),
    ] {
        output.extend(
            matrix
                .transform_line(&report_context, line)
                .expect("local shell call should convert to a generic tool use"),
        );
    }

    let sse = String::from_utf8(output).expect("sse should be utf8");
    assert!(!sse.contains("unsupported_stream_event"), "{sse}");
    assert!(sse.contains("\"type\":\"tool_use\""), "{sse}");
    assert!(sse.contains("\"name\":\"local_shell\""), "{sse}");
    assert!(sse.contains("\\\"command\\\":[\\\"pwd\\\"]"), "{sse}");
    assert!(sse.contains("\"stop_reason\":\"tool_use\""), "{sse}");
}
