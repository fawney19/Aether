//! Local microbenchmark for computing the request size used by admission.
//! Run with cargo run --release -p aether-billing --example authorization_bench.
use aether_billing::AuthorizationBounds;
use serde_json::{json, Value};
use std::{hint::black_box, time::Instant};

fn measured(rounds: usize, mut operation: impl FnMut() -> usize) -> f64 {
    let started = Instant::now();
    for _ in 0..rounds {
        black_box(operation());
    }
    started.elapsed().as_secs_f64() * 1e6 / rounds as f64
}

fn baseline(body: &Value) -> usize {
    // The old gate serialized a copy for each of its two callers. This baseline
    // deliberately omits input checks performed by both old and new gates.
    serde_json::to_vec(black_box(body)).unwrap().len()
}

fn bound(body: &Value) -> usize {
    AuthorizationBounds::for_request("openai:chat", Some(black_box(body)), false)
        .unwrap()
        .input_tokens as usize
}

fn main() {
    println!("json_bytes,rounds,old_size_us,new_bound_us,two_old_sizes_us,one_reused_bound_us");
    for (size, rounds) in [(256, 20_000), (16_384, 500), (1_048_576, 10)] {
        let unit = "message 中文 \n🌐\t\" ";
        let content = unit.repeat(size / unit.len());
        let body = json!({
            "model":"example",
            "messages":[{"role":"user","content":content}],
            "max_completion_tokens":1000
        });
        let bytes = baseline(&body);
        assert_eq!(bound(&body), bytes);
        let mut samples = [const { Vec::new() }; 4];
        for sample in 0..23 {
            // Rotate measurement order and discard the first two warm-up rounds.
            for index in 0..4 {
                let mode = (sample + index) % 4;
                let duration = match mode {
                    0 => measured(rounds, || baseline(&body)),
                    1 => measured(rounds, || bound(&body)),
                    2 => measured(rounds, || baseline(&body) + baseline(&body)),
                    _ => measured(rounds, || {
                        let first = bound(&body);
                        first + black_box(first)
                    }),
                };
                if sample >= 2 {
                    samples[mode].push(duration);
                }
            }
        }
        let [old, new, double, once] = samples.map(|mut values| {
            values.sort_by(f64::total_cmp);
            values[values.len() / 2]
        });
        println!("{bytes},{rounds},{old:.3},{new:.3},{double:.3},{once:.3}");
    }
}
