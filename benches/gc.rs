//! GOOSE 基准（P1-6）：std::time 手写 bench（无外部依赖）。
//! 运行：cargo bench 或 cargo test --release --bench gc

use goose::{nest_scope, Nest};
use std::time::Instant;

/// 多次采样取中位数（审计建议：单样本统计弱）。
fn median_of(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// 分配吞吐：单线程 alloc N 个 16B 对象。
fn bench_alloc(n: usize) -> f64 {
    let mut samples = Vec::new();
    for _ in 0..5 {
        let mut nest = Nest::new("bench_alloc");
        let t0 = Instant::now();
        nest_scope!(nest, |s| {
            for _ in 0..n {
                let _ = s.alloc(0u64);
            }
        });
        let dt = t0.elapsed().as_secs_f64();
        nest.destroy();
        samples.push(n as f64 / dt);
    }
    median_of(samples)
}

/// collect STW 停顿：堆中有 N 个存活对象（全部 pin）时一次 collect 的耗时。
fn bench_collect_pause(n: usize) -> f64 {
    let mut samples = Vec::new();
    for _ in 0..5 {
        let mut nest = Nest::new("bench_collect");
        let mut roots = Vec::new();
        nest_scope!(nest, |s| {
            for _ in 0..n {
                let g = s.alloc(0u64);
                roots.push(unsafe { nest.root(&g) });
            }
        });
        let t0 = Instant::now();
        nest.collect();
        let dt = t0.elapsed().as_secs_f64();
        drop(roots);
        nest.destroy();
        samples.push(dt * 1e3); // ms
    }
    median_of(samples)
}

/// free-list 复用：alloc → collect → alloc 循环（churn）。
fn bench_churn(rounds: usize, per_round: usize) -> f64 {
    let mut samples = Vec::new();
    for _ in 0..5 {
        let mut nest = Nest::new("bench_churn");
        let t0 = Instant::now();
        for _ in 0..rounds {
            nest_scope!(nest, |s| {
                for _ in 0..per_round {
                    let _ = s.alloc(0u64);
                }
            });
            nest.collect();
        }
        let dt = t0.elapsed().as_secs_f64();
        nest.destroy();
        samples.push(rounds as f64 * per_round as f64 / dt);
    }
    median_of(samples)
}

fn main() {
    const N: usize = 100_000;
    const OBJS: usize = 50_000;
    println!("== GOOSE 基准（release）==");
    println!("alloc 吞吐（{N} × 16B）: {:.0} obj/s", bench_alloc(N));
    println!(
        "collect STW（{OBJS} 存活）: {:.3} ms",
        bench_collect_pause(OBJS)
    );
    println!("churn（10×{N}）: {:.0} obj/s", bench_churn(10, N));
}
