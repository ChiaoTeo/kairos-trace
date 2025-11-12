use criterion::criterion_group;
use criterion::criterion_main;
use criterion::BenchmarkId;
use criterion::Criterion;
use serde::Deserialize;
use serde::Serialize;

const SAMPLE_JSON: &str = r#"
{
    "timestamp": 1731234567890,
    "exchange": "binance",
    "symbol": "BTCUSDT",
    "bids": [
        {"price": 64231.12, "qty": 0.812},
        {"price": 64230.87, "qty": 1.203},
        {"price": 64229.98, "qty": 0.441}
    ],
    "asks": [
        {"price": 64232.01, "qty": 0.537},
        {"price": 64232.56, "qty": 0.914},
        {"price": 64233.11, "qty": 1.728}
    ],
    "meta": {
        "latency_us": 42,
        "source": "feed",
        "snapshot": false,
        "sequence": 123456789
    }
}
"#;

#[derive(Debug, Deserialize, Serialize)]
struct BookLevel {
    price: f64,
    qty: f64,
}

#[derive(Debug, Deserialize, Serialize)]
struct BookSnapshot {
    timestamp: u64,
    exchange: String,
    symbol: String,
    bids: Vec<BookLevel>,
    asks: Vec<BookLevel>,
    meta: BookMeta,
}

#[derive(Debug, Deserialize, Serialize)]
struct BookMeta {
    latency_us: u64,
    source: String,
    snapshot: bool,
    sequence: u64,
}

fn serde_json_parse() {
    let parsed: BookSnapshot =
        serde_json::from_slice(SAMPLE_JSON.as_bytes()).expect("serde_json parse failed");
    criterion::black_box(parsed);
}

fn simd_json_parse() {
    let mut buffer = SAMPLE_JSON.as_bytes().to_owned();
    let parsed: BookSnapshot =
        simd_json::serde::from_slice(buffer.as_mut_slice()).expect("simd-json parse failed");
    criterion::black_box(parsed);
}

fn serde_json_to_string(snapshot: &BookSnapshot) {
    let encoded = serde_json::to_vec(snapshot).expect("serde_json serialize failed");
    criterion::black_box(encoded);
}

fn simd_json_to_string(snapshot: &BookSnapshot) {
    let encoded = simd_json::to_vec(snapshot).expect("simd-json serialize failed");
    criterion::black_box(encoded);
}

fn json_benchmarks(c: &mut Criterion) {
    let mut group = c.benchmark_group("json_roundtrip");
    let snapshot: BookSnapshot =
        serde_json::from_slice(SAMPLE_JSON.as_bytes()).expect("initial parse failed");

    group.bench_function(BenchmarkId::new("serde_json/parse", "snapshot"), |b| {
        b.iter(serde_json_parse);
    });

    group.bench_function(BenchmarkId::new("simd_json/parse", "snapshot"), |b| {
        b.iter(simd_json_parse);
    });

    group.bench_function(BenchmarkId::new("serde_json/serialize", "snapshot"), |b| {
        b.iter(|| serde_json_to_string(&snapshot));
    });

    group.bench_function(BenchmarkId::new("simd_json/serialize", "snapshot"), |b| {
        b.iter(|| simd_json_to_string(&snapshot));
    });

    group.finish();
}

criterion_group!(json, json_benchmarks);
criterion_main!(json);
