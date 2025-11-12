use criterion::black_box;
use criterion::criterion_group;
use criterion::criterion_main;
use criterion::BenchmarkId;
use criterion::Criterion;
use std::thread;
use std::time::Duration;
use std::time::Instant;
use tokio::runtime::Runtime;
use tokio::sync::broadcast;

const NUM_CONSUMERS: usize = 4;
const NUM_MESSAGES: usize = 10_000;
const BROADCAST_CAPACITY: usize = NUM_MESSAGES;

#[derive(Clone, Copy, Debug, Default)]
struct LatencyStats {
    total: Duration,
    max: Duration,
    count: usize,
}

impl LatencyStats {
    fn record(&mut self, latency: Duration) {
        self.total += latency;
        if latency > self.max {
            self.max = latency;
        }
        self.count += 1;
    }

    fn merge(&mut self, other: LatencyStats) {
        self.total += other.total;
        if other.max > self.max {
            self.max = other.max;
        }
        self.count += other.count;
    }

    fn average(&self) -> Option<Duration> {
        if self.count == 0 {
            return None;
        }
        let divisor: u32 = self
            .count
            .try_into()
            .ok()
            .expect("latency sample count exceeded u32::MAX");
        Some(self.total / divisor)
    }
}

async fn tokio_broadcast_latency(consumers: usize, messages: usize) -> LatencyStats {
    let (tx, _) = broadcast::channel::<Instant>(BROADCAST_CAPACITY);
    let mut handles = Vec::with_capacity(consumers);

    for _ in 0..consumers {
        let mut rx = tx.subscribe();
        handles.push(tokio::spawn(async move {
            let mut stats = LatencyStats::default();
            for _ in 0..messages {
                match rx.recv().await {
                    Ok(sent) => {
                        let latency = sent.elapsed();
                        stats.record(latency);
                        black_box(latency);
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        panic!("broadcast receiver lagged behind by {skipped} messages");
                    }
                    Err(e) => panic!("broadcast receiver dropped: {e:?}"),
                }
            }
            stats
        }));
    }

    for _ in 0..messages {
        let now = Instant::now();
        tx.send(now).expect("broadcast send failed");
    }

    drop(tx);

    let mut aggregate = LatencyStats::default();
    for handle in handles {
        let stats = handle.await.expect("receiver task panicked");
        aggregate.merge(stats);
    }
    aggregate
}

fn spmc_latency(consumers: usize, messages: usize) -> LatencyStats {
    let (mut tx, rx) = spmc::channel::<Instant>();
    let mut handles = Vec::with_capacity(consumers);

    for _ in 0..consumers {
        let rx = rx.clone();
        handles.push(thread::spawn(move || {
            let mut stats = LatencyStats::default();
            for _ in 0..messages {
                let sent = rx.recv().expect("spmc sender dropped");
                let latency = sent.elapsed();
                stats.record(latency);
                black_box(latency);
            }
            stats
        }));
    }
    drop(rx);

    for _ in 0..messages * consumers {
        let now = Instant::now();
        tx.send(now).expect("spmc send failed");
    }

    let mut aggregate = LatencyStats::default();
    for handle in handles {
        let stats = handle.join().expect("spmc consumer panicked");
        aggregate.merge(stats);
    }
    aggregate
}

fn fanout_benchmarks(c: &mut Criterion) {
    let preview_runtime = Runtime::new().expect("failed to build tokio runtime");
    let preview_tokio =
        preview_runtime.block_on(tokio_broadcast_latency(NUM_CONSUMERS, NUM_MESSAGES));
    if let Some(avg) = preview_tokio.average() {
        println!(
            "[preview] tokio::broadcast avg latency: {:?} (max: {:?}, samples: {})",
            avg, preview_tokio.max, preview_tokio.count
        );
    }

    let preview_spmc = spmc_latency(NUM_CONSUMERS, NUM_MESSAGES);
    if let Some(avg) = preview_spmc.average() {
        println!(
            "[preview] spmc avg latency: {:?} (max: {:?}, samples: {})",
            avg, preview_spmc.max, preview_spmc.count
        );
    }

    let mut group = c.benchmark_group("fanout_latency");

    group.bench_function(BenchmarkId::new("tokio_broadcast", NUM_CONSUMERS), |b| {
        let runtime = Runtime::new().expect("failed to build tokio runtime");
        b.to_async(runtime).iter_custom(|iters| async move {
            let start = Instant::now();
            for _ in 0..iters {
                let stats = tokio_broadcast_latency(NUM_CONSUMERS, NUM_MESSAGES).await;
                if let Some(avg) = stats.average() {
                    black_box(avg);
                }
                black_box(stats.max);
            }
            start.elapsed()
        });
    });

    group.bench_function(BenchmarkId::new("spmc", NUM_CONSUMERS), |b| {
        b.iter_custom(|iters| {
            let start = Instant::now();
            for _ in 0..iters {
                let stats = spmc_latency(NUM_CONSUMERS, NUM_MESSAGES);
                if let Some(avg) = stats.average() {
                    black_box(avg);
                }
                black_box(stats.max);
            }
            start.elapsed()
        });
    });

    group.finish();
}

criterion_group!(fanout, fanout_benchmarks);
criterion_main!(fanout);
