use crate::execution::serving::bind_http_plan;
use aether_ai_formats::formats::shared::{
    standard_matrix::build_standard_request_body,
    stream_rewrite::maybe_build_ai_surface_stream_rewriter,
};
use aether_contracts::{ExecutionPlan, ProviderExecutionTarget};
use axum::{extract::OriginalUri, http::HeaderMap, routing::post, Json, Router};
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::execution::runtime::transport::{
    direct_upstream_response_byte_stream, DirectSyncExecutionRuntime,
};

#[tokio::test]
async fn bound_plugins_roundtrip_each_native_protocol() {
    let cases = [
        ("codex", "openai:responses", "claude:messages", "input",
         concat!("event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"plugin reply\"}\n\n",
                 "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"r\",\"status\":\"completed\"}}\n\n")),
        ("custom", "openai:chat", "claude:messages", "messages",
         concat!("data: {\"id\":\"c\",\"model\":\"mapped\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"plugin reply\"},\"finish_reason\":null}]}\n\n",
                 "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n")),
        ("custom", "gemini:generate_content", "claude:messages", "contents",
         "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"plugin reply\"}]},\"finishReason\":\"STOP\"}]}\n\n"),
        ("custom", "claude:messages", "openai:chat", "messages",
         concat!("event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"mapped\"}}\n\n",
                 "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"plugin reply\"}}\n\n",
                 "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
                 "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n")),
    ];
    for (provider, native, client, message_key, wire) in cases {
        let listener = crate::tests::support::bind_loopback_listener()
            .await
            .unwrap();
        let host = url::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let path = format!("/v1/plugins/{provider}/proxy/{native}");
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let router = Router::new().route(
            &path,
            post(
                move |OriginalUri(uri): OriginalUri,
                      headers: HeaderMap,
                      Json(body): Json<Value>| {
                    let tx = tx.clone();
                    async move {
                        tx.send((uri, headers, body)).await.unwrap();
                        ([("content-type", "text/event-stream")], wire)
                    }
                },
            ),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let request = json!({"model":"public-alias","max_tokens":64,"stream":true,
            "messages":[{"role":"user","content":"client question"}]});
        let request_path = if client == "claude:messages" {
            "/v1/messages"
        } else {
            "/v1/chat/completions"
        };
        let body = build_standard_request_body(
            &request,
            client,
            "mapped",
            provider,
            native,
            request_path,
            true,
            None,
            None,
        )
        .unwrap();
        let mut plan: ExecutionPlan = serde_json::from_value(json!({
            "request_id":"plugin-test","provider_id":"p","endpoint_id":"e","key_id":"k",
            "method":"POST","url":"https://provider.invalid/v1","stream":true,
            "client_api_format":client,"provider_api_format":native,"model_name":"public-alias",
            "headers":{"content-type":"application/json","authorization":"Bearer test-account"},
            "body":{"json_body":body}
        }))
        .unwrap();
        let _plugin_host = crate::providers::plugins::test_host(&host, "test-host-token").await;
        plan.target = ProviderExecutionTarget::Plugin {
            plugin_id: provider.into(),
        };
        let plan = bind_http_plan(plan, Some("mapped")).unwrap();
        let execution = DirectSyncExecutionRuntime::new()
            .execute_stream(&plan)
            .await
            .unwrap();
        assert_eq!(execution.status_code, 200, "{native}");
        let (uri, headers, received) = rx.recv().await.unwrap();
        assert_eq!(uri.path(), path);
        assert_eq!(headers["x-aether-plugin-token"], "test-host-token");
        assert_eq!(headers["authorization"], "Bearer test-account");
        let messages = received[message_key]
            .as_array()
            .expect("native request messages");
        assert!(
            messages
                .iter()
                .any(|v| v.to_string().contains("client question")),
            "{native}: {received}"
        );
        if native == "gemini:generate_content" {
            assert_eq!(
                uri.query(),
                Some("model=mapped&action=streamGenerateContent&alt=sse")
            );
        } else {
            assert_eq!(received["model"], "mapped");
        }

        let context = json!({"provider_api_format":native,"client_api_format":client,"needs_conversion":true});
        let mut rewriter = maybe_build_ai_surface_stream_rewriter(Some(&context)).unwrap();
        let mut upstream =
            direct_upstream_response_byte_stream(execution.prefetched_body, execution.response);
        let mut output = Vec::new();
        while let Some(chunk) = upstream.next().await {
            output.extend(rewriter.push_chunk(&chunk.unwrap()).unwrap());
        }
        output.extend(rewriter.finish().unwrap());
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("plugin reply"), "{native}: {output}");
        let finish = if client == "claude:messages" {
            "event: message_stop"
        } else {
            "data: [DONE]"
        };
        assert!(output.contains(finish), "{native}: {output}");
        server.abort();
    }
}

#[tokio::test]
async fn gemini_plugin_receives_real_executor_json_and_sse_requests() {
    use axum::response::IntoResponse;
    use futures_util::TryStreamExt;
    use url::Url;
    let socket = crate::tests::support::bind_loopback_listener()
        .await
        .unwrap();
    let host = Url::parse(&format!("http://{}", socket.local_addr().unwrap())).unwrap();
    let _host = crate::providers::plugins::test_host(&host, "secret").await;
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(post(
            |uri: http::Uri, headers: http::HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(
                    uri.path(),
                    "/v1/plugins/gemini/proxy/gemini:generate_content"
                );
                assert_eq!(headers["x-aether-plugin-token"], "secret");
                assert_eq!(headers["x-goog-api-key"], "provider-credential");
                assert!(headers.get("x-aether-internal-gateway-signature").is_none());
                assert!(headers.get("content-encoding").is_none());
                assert_eq!(body["contents"][0]["parts"][0]["text"], "hello");
                match uri.query() {
                    Some("model=upstream-model&action=generateContent") => {
                        Json(json!({"candidates":[{"content":{"parts":[{"text":"reply"}]}}]}))
                            .into_response()
                    }
                    Some("model=upstream-model&action=streamGenerateContent&alt=sse") => (
                        [(http::header::CONTENT_TYPE, "text/event-stream")],
                        "data: {\"candidates\":[{\"finishReason\":\"STOP\"}]}\n\n",
                    )
                        .into_response(),
                    _ => http::StatusCode::BAD_REQUEST.into_response(),
                }
            },
        ));
        axum::serve(socket, app).await.unwrap();
    });
    for streaming in [false, true] {
        let mut plan: ExecutionPlan = serde_json::from_value(json!({
            "request_id": "gemini-test", "provider_id": "p", "endpoint_id": "e", "key_id": "k",
            "method": "POST", "url": "https://provider.invalid/v1", "stream": streaming,
            "body": {"json_body": {"contents": [{"parts": [{"text": "hello"}]}]}},
            "headers": {
                "x-goog-api-key": "provider-credential", "x-aether-internal-gateway-signature": "internal",
                "content-type": "application/json", "content-encoding": "gzip"
            },
            "client_api_format": "gemini:generate_content", "provider_api_format": "gemini:generate_content",
            "model_name": "public-alias", "content_encoding": "gzip"
        })).unwrap();
        plan.target = ProviderExecutionTarget::Plugin {
            plugin_id: "gemini".into(),
        };
        let mut plan = bind_http_plan(plan, Some("upstream-model")).unwrap();
        // Typed plans resolve the executor's own origin, even when an older
        // network's host address was serialized by the gateway.
        plan.url = plan.url.replace(host.as_str(), "http://planner.invalid/");
        let encoded = serde_json::to_string(&plan).unwrap();
        assert!(!encoded.contains("secret"));
        let plan = serde_json::from_str::<ExecutionPlan>(&encoded).unwrap();
        let runtime = DirectSyncExecutionRuntime::new();
        if streaming {
            let execution = runtime.execute_stream(&plan).await.unwrap();
            assert_eq!(execution.status_code, 200);
            let chunks: Vec<_> =
                direct_upstream_response_byte_stream(execution.prefetched_body, execution.response)
                    .try_collect()
                    .await
                    .unwrap();
            assert_eq!(
                chunks.concat(),
                b"data: {\"candidates\":[{\"finishReason\":\"STOP\"}]}\n\n"
            );
        } else {
            let result = runtime.execute_sync(&plan).await.unwrap();
            assert_eq!(result.status_code, 200);
            assert_eq!(
                result.body.unwrap().json_body.unwrap()["candidates"][0]["content"]["parts"][0]
                    ["text"],
                "reply"
            );
        }
    }
    server.abort();
}
