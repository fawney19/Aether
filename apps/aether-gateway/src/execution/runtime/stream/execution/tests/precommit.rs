use super::*;

async fn execute_generic_sse_precommit(
    chunks: Vec<&str>,
    routing_policy: Value,
    provider_config: Option<Value>,
    stall: bool,
) -> Option<axum::http::Response<Body>> {
    execute_generic_stream_precommit(
        chunks,
        routing_policy,
        provider_config,
        stall,
        "text/event-stream",
    )
    .await
}

async fn execute_generic_stream_precommit(
    chunks: Vec<&str>,
    routing_policy: Value,
    provider_config: Option<Value>,
    stall: bool,
    content_type: &str,
) -> Option<axum::http::Response<Body>> {
    execute_stream_precommit_for_format(
        chunks,
        routing_policy,
        provider_config,
        stall,
        content_type,
        "openai:responses",
    )
    .await
}

async fn execute_stream_precommit_for_format(
    chunks: Vec<&str>,
    routing_policy: Value,
    provider_config: Option<Value>,
    stall: bool,
    content_type: &str,
    api_format: &str,
) -> Option<axum::http::Response<Body>> {
    let request_id = format!("generic-precommit-{}", uuid::Uuid::new_v4());
    let mut plan = native_anthropic_stream_plan(&request_id);
    plan.provider_api_format = api_format.to_string();
    plan.client_api_format = api_format.to_string();
    plan.timeouts = Some(ExecutionTimeouts {
        first_byte_ms: Some(20),
        ..Default::default()
    });
    let provider_catalog = provider_catalog_for_plan(&plan, provider_config);
    let data_state = crate::data::GatewayDataState::with_provider_transport_reader_for_tests(
        Arc::new(provider_catalog),
        DEVELOPMENT_ENCRYPTION_KEY,
    );
    let state = AppState::new()
        .unwrap()
        .with_data_state_for_tests(data_state);
    let chunks = chunks.into_iter().map(str::to_string).collect::<Vec<_>>();
    let content_type = content_type.to_string();
    let frames = stream! {
        yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Headers,
            payload: StreamFramePayload::Headers {
                status_code: 200,
                headers: BTreeMap::from([("content-type".to_string(), content_type)]),
                response_observation: None,
            },
        }));
        for chunk in chunks {
            yield Ok(ndjson_frame(StreamFrame {
                frame_type: StreamFrameType::Data,
                payload: StreamFramePayload::Data { text: Some(chunk), chunk_b64: None },
            }));
        }
        if stall { std::future::pending::<()>().await; }
        yield Ok(ndjson_frame(StreamFrame {
            frame_type: StreamFrameType::Eof,
            payload: StreamFramePayload::Eof { summary: None },
        }));
    }
    .boxed();
    let mut scope = AiAttemptRetryScope::Provider;
    let plan_kind = if api_format == "openai:image" {
        "openai_image_stream"
    } else {
        "openai_responses_stream"
    };
    execute_stream_from_frame_stream_with_retry_scope(
        &state,
        plan,
        "trace-generic-precommit",
        &test_decision(),
        plan_kind,
        Some(format!("{plan_kind}_success")),
        Some(json!({
            "request_id": request_id, "candidate_id": format!("candidate-{request_id}"),
            "candidate_index": 0, "retry_index": 0,
            "provider_api_format": api_format, "client_api_format": api_format,
            "routing_execution_policy": routing_policy,
        })),
        crate::infrastructure::clock::current_unix_ms(),
        Instant::now(),
        RequestStageTrace::from_env(),
        true,
        frames,
        false,
        None,
        Some(&mut scope),
        None,
        None,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn prefetch_handoff_preserves_large_responses_setup_event() {
    let event = format!(
        "event: response.created\ndata: {}\n\n",
        json!({"type":"response.created", "response": {
            "id":"resp-large-setup", "status":"in_progress", "output":[],
            "tools":[{"name":"write", "description":"x".repeat(64 * 1024)}]
        }})
    );
    let done = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp-large-setup\",\"status\":\"completed\",\"output\":[],\"usage\":{\"input_tokens\":7,\"output_tokens\":2}}}\n\n";
    // Include the two observed transport boundaries, exact/near budget
    // boundaries, and multiple prefetch chunks crossing the budget.
    for cuts in [
        vec![16_383],
        vec![16_384],
        vec![17_735],
        vec![17_741],
        vec![8_192, 17_735],
    ] {
        let mut chunks = Vec::new();
        let mut start = 0;
        for end in cuts {
            chunks.push(&event[start..end]);
            start = end;
        }
        chunks.push(&event[start..]);
        chunks.push(done);
        let response = execute_generic_sse_precommit(chunks, json!({}), None, false)
            .await
            .expect("large setup should commit at the bounded prefetch limit");
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            body.starts_with(&event),
            "setup bytes lost or duplicated at split {start}"
        );
        let events: Vec<Value> = body
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter(|payload| *payload != "[DONE]")
            .map(|payload| {
                serde_json::from_str(payload).expect("every SSE payload must be valid JSON")
            })
            .collect();
        assert_eq!(events.len(), 2, "events must be forwarded exactly once");
        assert_eq!(events[1]["type"], "response.completed");
    }
}

#[tokio::test]
async fn prefetch_handoff_keeps_audit_usage_and_private_conversion() {
    for private in [false, true] {
        let request_id = format!("handoff-audit-{}", uuid::Uuid::new_v4());
        let mut plan = if private {
            antigravity_gemini_stream_plan(&request_id)
        } else {
            native_anthropic_stream_plan(&request_id)
        };
        if !private {
            plan.provider_api_format = "openai:responses".into();
            plan.client_api_format = "openai:responses".into();
        }
        let context = json!({
            "request_id": request_id, "candidate_id": plan.candidate_id,
            "candidate_index":0, "retry_index":0,
            "provider_api_format": plan.provider_api_format,
            "client_api_format": plan.client_api_format,
            "needs_conversion": private, "has_envelope": private,
            "envelope_name": if private { "antigravity:v1internal" } else { "" },
        });
        let repository = Arc::new(InMemoryUsageReadRepository::default());
        let catalog = provider_catalog_for_plan(&plan, None);
        let state = AppState::new()
            .unwrap()
            .with_data_state_for_tests(
                crate::data::GatewayDataState::with_usage_repository_for_tests(Arc::clone(
                    &repository,
                ))
                .with_provider_catalog_reader(Arc::new(catalog))
                .with_encryption_key_for_tests(DEVELOPMENT_ENCRYPTION_KEY)
                .with_system_config_values_for_tests([(
                    "request_record_level".into(),
                    json!("full"),
                )]),
            )
            .with_usage_runtime_for_tests(UsageRuntimeConfig {
                enabled: true,
                ..Default::default()
            });
        let text = "hello".repeat(12_000);
        let payload = if private {
            json!({"response":{"candidates":[{"content":{"role":"model","parts":[{"text":text}]},
                    "finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":1234,"candidatesTokenCount":567},
                    "modelVersion":"gemini-3.7-flash-tiered"}})
        } else {
            json!({"type":"response.completed","response":{"id":"resp-handoff-usage","status":"completed",
                    "output":[{"type":"message","id":"msg-handoff","role":"assistant","status":"completed",
                        "content":[{"type":"output_text","text":text,"annotations":[]}]}],
                    "usage":{"input_tokens":1234,"output_tokens":567,"total_tokens":1801}}})
        };
        let input = format!("data: {payload}\n\n");
        // One complete large chunk exercises an already-emitted prefetch
        // result; the private path exercises incomplete normalization too.
        let chunks = if private {
            vec![input[..17_735].to_string(), input[17_735..].to_string()]
        } else {
            vec![input.clone()]
        };
        let frames = stream! {
            yield Ok::<Bytes, std::io::Error>(ndjson_frame(StreamFrame {
                frame_type:StreamFrameType::Headers,
                payload:StreamFramePayload::Headers { status_code:200,
                    headers:BTreeMap::from([("content-type".into(),"text/event-stream".into())]),
                    response_observation:None },
            }));
            for chunk in chunks {
                yield Ok(ndjson_frame(StreamFrame { frame_type:StreamFrameType::Data,
                    payload:StreamFramePayload::Data { text:Some(chunk),chunk_b64:None } }));
            }
            yield Ok(ndjson_frame(StreamFrame::eof()));
        }
        .boxed();
        let response = execute_stream_from_frame_stream(
            &state,
            plan,
            "trace-handoff-audit",
            &test_decision(),
            OPENAI_RESPONSES_STREAM_PLAN_KIND,
            Some("openai_responses_stream_success".into()),
            Some(context),
            crate::infrastructure::clock::current_unix_ms(),
            Instant::now(),
            RequestStageTrace::from_env(),
            false,
            frames,
            None,
        )
        .await
        .unwrap()
        .unwrap();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        let events: Vec<Value> = body
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter(|p| *p != "[DONE]")
            .map(|p| serde_json::from_str(p).unwrap())
            .collect();
        assert_eq!(
            events
                .iter()
                .filter(|e| e["type"] == "response.completed")
                .count(),
            1
        );
        assert!(body.contains(&text));
        let usage = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Some(u) = repository
                    .find_by_request_id(&request_id)
                    .await
                    .unwrap()
                    .filter(|u| u.status == "completed" || u.status == "failed")
                {
                    break u;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("usage should finalize");
        assert_eq!(usage.status, "completed", "{:?}", usage.error_message);
        assert_eq!(usage.input_tokens, 1234);
        assert_eq!(usage.output_tokens, 567);
        let captured = usage.response_body.as_ref().expect("provider capture");
        assert!(
            captured["metadata"].get("dropped_chunks").is_none(),
            "{captured}"
        );
        assert_eq!(captured["chunks"].as_array().unwrap(), &vec![payload]);
    }
}

#[tokio::test]
async fn generic_stream_success_regex_matches_fragmented_plain_body() {
    for chunks in [
        vec!["upstream CAPACITY ", "exhausted"],
        vec!["[upstream] CAPACITY ", "exhausted"],
    ] {
        assert!(execute_generic_stream_precommit(
                chunks,
                json!({"failover_rules": {"success_failover_patterns": [{"pattern": "(?i)capacity.*exhausted"}]}}),
                None,
                false,
                "text/plain",
            ).await.is_none());
    }
}

#[tokio::test]
async fn generic_stream_200_json_error_obeys_global_stop_rules() {
    for stop in [false, true] {
        let response = execute_generic_stream_precommit(
            vec![r#"{"error":{"type":"server_error","message":"do not retry"}}"#],
            if stop {
                json!({"failover_rules": {"error_stop_patterns": [{"pattern": "do not retry"}]}})
            } else {
                json!({})
            },
            None,
            false,
            "application/json",
        )
        .await;
        assert_eq!(response.is_some(), stop);
        if let Some(response) = response {
            assert!(response.status().is_server_error());
        }
    }
}

#[tokio::test]
async fn generic_sse_200_setup_then_error_retries_before_client_output() {
    let response = execute_generic_sse_precommit(vec![
            "event: response.created\ndata: {\"type\":\"response.created\"}\n\n",
            "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"type\":\"server_error\",\"message\":\"capacity exhausted\"}}}\n\n",
        ], json!({}), None, false).await;
    assert!(response.is_none());
}

#[tokio::test]
async fn generic_sse_global_stop_rule_overrides_retryable_embedded_error() {
    let response = execute_generic_sse_precommit(vec![
            "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"type\":\"server_error\",\"message\":\"capacity exhausted\"}}}\n\n",
        ], json!({ "failover_rules": { "error_stop_patterns": [{ "pattern": "capacity" }] } }), None, false).await;
    let response = response.expect("global stop must return a terminal response");
    assert!(response.status().is_server_error());
    to_bytes(response.into_body(), usize::MAX).await.unwrap();
}

#[tokio::test]
async fn generic_image_success_is_not_replayed_by_global_or_provider_success_regex() {
    let rule = json!({ "success_failover_patterns": [{ "pattern": "b64_json" }] });
    for (routing_policy, provider_config) in [
        (json!({ "failover_rules": rule }), None),
        (json!({}), Some(json!({ "failover_rules": rule }))),
    ] {
        let response = execute_stream_precommit_for_format(
            vec![r#"{"created":1,"data":[{"b64_json":"aGVsbG8="}]}"#],
            routing_policy,
            provider_config,
            false,
            "application/json",
            "openai:image",
        )
        .await
        .expect("successful image responses must retain their no-replay protection");
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("aGVsbG8="));
    }
}

#[tokio::test]
async fn generic_complete_setup_events_and_json_bodies_still_match_success_regex() {
    for (content_type, chunks) in [
            (
                "text/event-stream",
                vec![
                    "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"metadata\":{\"warning\":\"capacity",
                    " exhausted\"}}}\n\n",
                ],
            ),
            (
                "application/json",
                vec!["{\"warning\":\"capacity", " exhausted\"}"],
            ),
        ] {
            assert!(execute_generic_stream_precommit(
                chunks,
                json!({ "failover_rules": {
                    "success_failover_patterns": [{ "pattern": "capacity.*exhausted" }],
                } }),
                None,
                false,
                content_type,
            )
            .await
            .is_none());
        }
}

#[tokio::test]
async fn generic_fragmented_errors_apply_stop_rules_before_success_regex() {
    for (content_type, chunks) in [
            (
                "text/event-stream",
                vec![
                    "event: response.created\ndata: {\"type\":\"response.created\"}\n\n",
                    "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"type\":\"server_error\",\"message\":\"capacity",
                    " exhausted\"}}}\n\n",
                ],
            ),
            (
                "application/json",
                vec![
                    "{\"error\":{\"type\":\"server_error\",\"message\":\"capacity",
                    " exhausted\"}}",
                ],
            ),
            (
                "application/json",
                vec![r#"{"error":{"type":"server_error","message":"capacity exhausted"}}"#],
            ),
        ] {
            let response = execute_generic_stream_precommit(
                chunks,
                json!({ "failover_rules": {
                    "success_failover_patterns": [{ "pattern": "capacity" }],
                    "error_stop_patterns": [{ "status_codes": [500], "pattern": "capacity" }],
                } }),
                None,
                false,
                content_type,
            )
            .await
            .unwrap_or_else(|| panic!("partial errors must be parsed before applying success regex rules ({content_type})"));
            assert!(response.status().is_server_error());
            to_bytes(response.into_body(), usize::MAX).await.unwrap();
        }
}

#[tokio::test]
async fn generic_sse_global_error_stop_precedes_global_or_provider_success_regex() {
    let success_rules = json!({ "success_failover_patterns": [{ "pattern": "capacity" }] });
    let stop_rule = json!([{ "status_codes": [500], "pattern": "capacity" }]);
    for (routing_policy, provider_config) in [
        (
            json!({ "failover_rules": {
                    "success_failover_patterns": success_rules["success_failover_patterns"],
                    "error_stop_patterns": stop_rule,
                } }),
            None,
        ),
        (
            json!({ "failover_rules": { "error_stop_patterns": stop_rule } }),
            Some(json!({ "failover_rules": success_rules })),
        ),
    ] {
        let response = execute_generic_sse_precommit(
                vec!["event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"type\":\"server_error\",\"message\":\"capacity exhausted\"}}}\n\n"],
                routing_policy,
                provider_config,
                false,
            )
            .await
            .expect("a matching global stop rule must win over a 200 success regex");
        assert!(response.status().is_server_error());
        to_bytes(response.into_body(), usize::MAX).await.unwrap();
    }
}

#[tokio::test]
async fn generic_sse_success_regex_applies_to_global_and_provider_rules() {
    let rule = json!({ "success_failover_patterns": [{ "pattern": "(?i)CAPACITY" }] });
    for (global, provider) in [
        (json!({ "failover_rules": rule.clone() }), None),
        (json!({}), Some(json!({ "failover_rules": rule }))),
    ] {
        let response = execute_generic_sse_precommit(vec![
                "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"capacity exhausted\"}\n\n",
            ], global, provider, false).await;
        assert!(response.is_none());
    }
}

#[tokio::test]
async fn generic_sse_late_error_does_not_replay_committed_content() {
    let response = execute_generic_sse_precommit(vec![
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\n",
            "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"type\":\"server_error\",\"message\":\"late failure\"}}}\n\n",
        ], json!({}), None, false).await.expect("committed stream must not retry");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("hello"));
}

#[tokio::test]
async fn generic_sse_setup_timeout_ignores_removed_global_transport_stop_flag() {
    let response = execute_generic_sse_precommit(
        vec!["event: response.created\ndata: {\"type\":\"response.created\"}\n\n"],
        json!({ "failover_rules": { "stop_on_transport_errors": true } }),
        None,
        true,
    )
    .await;
    assert!(response.is_none());
}

#[tokio::test]
async fn generic_sse_setup_timeout_always_retries() {
    let response = execute_generic_sse_precommit(
        vec!["event: response.created\ndata: {\"type\":\"response.created\"}\n\n"],
        json!({}),
        None,
        true,
    )
    .await;
    assert!(response.is_none());
}
