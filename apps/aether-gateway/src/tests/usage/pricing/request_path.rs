//! Loopback only. Exercise admission, real HTTP conversion and async wallet settlement.
use std::time::{Duration, Instant};

use super::*;

const USER: &str = "request-path-user";
const LOCAL_KEY: &str = "local-request-path-fixture";
const BASE_USD: f64 = 0.0105; // 1,000 input tokens at $3/M plus 500 output at $15/M.

async fn local_chat(Json(plan): Json<Value>) -> Json<Value> {
    let body = &plan["body"]["json_body"];
    assert_eq!(body["model"], OPENAI_SPEC.provider_model_name);
    assert_eq!(body["messages"][0]["role"], "user");
    assert!(body.get("input").is_none());
    Json(json!({
        "request_id": plan["request_id"],
        "status_code": 200,
        "headers": {"content-type": "application/json"},
        "body": {"json_body": {
            "id": "chatcmpl-local", "object":"chat.completion", "created": 1700000000,
            "model": OPENAI_SPEC.provider_model_name,
            "choices": [{"index":0, "message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":1000,"completion_tokens":500,"total_tokens":1500}
        }},
        "telemetry": {"elapsed_ms": 1}
    }))
}

async fn local_gateway(convert: bool) -> StartedGateway {
    let mut auth = sample_auth_snapshot(OPENAI_SPEC, "request-path-key", USER);
    if convert {
        auth.api_key_allowed_api_formats = Some(vec!["openai:responses".into()]);
        auth.user_allowed_api_formats = auth.api_key_allowed_api_formats.clone();
    }
    let runtime = Router::new().route("/v1/execute/sync", any(local_chat));
    start_billing_gateway_for_auth(OPENAI_SPEC, LOCAL_KEY, auth, runtime).await
}

async fn measure_path(convert: bool, runs: usize) -> Vec<(f64, f64)> {
    let gateway = local_gateway(convert).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (path, body) = if convert {
        (
            "responses",
            json!({"model":"gpt-5","input":"hello","max_output_tokens":500}),
        )
    } else {
        (
            "chat/completions",
            json!({"model":"gpt-5","messages":[{"role":"user","content":"hello"}],"max_tokens":500}),
        )
    };
    let url = format!("{}/v1/{path}", gateway.gateway_url);
    let mut samples = Vec::with_capacity(runs);
    for index in 1..=runs {
        let id = format!("request-path-{convert}-{index}");
        let request = client
            .post(&url)
            .bearer_auth(LOCAL_KEY)
            .header(TRACE_ID_HEADER, &id)
            .json(&body);
        let start = Instant::now();
        let response = request.send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        let response_ms = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );

        let expected = quantize_cost(BASE_USD * CUSTOMER_RATE * index as f64);
        let wallet = tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let wallet = gateway
                    .wallet_repository
                    .find(WalletLookupKey::UserId(USER))
                    .await
                    .unwrap()
                    .unwrap();
                if wallet.total_consumed + 1e-9 >= expected {
                    break wallet;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the wallet must reflect the completed request");
        let wallet_ms = start.elapsed().as_secs_f64() * 1000.0;

        let reply: Value = serde_json::from_slice(&bytes).unwrap();
        if convert {
            assert_eq!(reply["object"], "response");
            assert!(reply["output"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["content"][0]["text"] == "ok"));
        } else {
            assert_eq!(reply["choices"][0]["message"]["content"], "ok");
        }
        assert_cost_close(wallet.total_consumed, expected);
        assert_cost_close(wallet.balance, 10.0 - expected);
        let event =
            wait_for_usage_status(gateway.usage_repository.as_ref(), &id, "completed").await;
        assert_eq!(event.total_tokens, 1500);
        assert_cost_close(event.total_cost_usd, BASE_USD);
        assert_cost_close(event.actual_total_cost_usd, BASE_USD * UPSTREAM_RATE);
        assert_cost_close(event.billing_cost().unwrap(), BASE_USD * CUSTOMER_RATE);
        samples.push((response_ms, wallet_ms));
    }
    gateway.shutdown();
    samples
}

#[test]
fn converted_responses_charge_the_customer_rate_only_once() {
    run_async_test_on_large_stack("converted_responses", async {
        measure_path(true, 2).await;
    });
}

#[test]
#[ignore = "manual loopback benchmark using in-memory repositories and a local execution stub"]
fn gateway_to_wallet_latency() {
    run_async_test_on_large_stack("gateway_to_wallet_latency", async {
        println!("mode,n,http_p50_ms,http_p95_ms,wallet_observed_p50_ms,wallet_observed_p95_ms");
        for (mode, convert) in [("chat", false), ("responses_to_chat", true)] {
            let samples = measure_path(convert, 45).await;
            let (mut response, mut wallet): (Vec<_>, Vec<_>) = samples.into_iter().skip(5).unzip();
            response.sort_by(f64::total_cmp);
            wallet.sort_by(f64::total_cmp);
            println!(
                "{mode},40,{:.3},{:.3},{:.3},{:.3}",
                response[19], response[37], wallet[19], wallet[37]
            );
        }
    });
}
