//! Bounded, in-memory resource history for Settings → Performance.
use futures::FutureExt;
use parking_lot::Mutex;
use runewatt_api::ext::{WsCommandSpec, WsExtension, WsFuture, WsRequest};
use runewatt_api::scope::Need;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Default)]
pub struct Performance {
    samples: Mutex<VecDeque<Value>>,
    generation: i64,
}

fn number(path: PathBuf) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn group() -> Option<PathBuf> {
    let root = PathBuf::from("/sys/fs/cgroup");
    let text = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let relative = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    let path = std::path::Path::new(relative.trim_start_matches('/'));
    if path.components().any(|c| !matches!(c, std::path::Component::Normal(_))) && !path.as_os_str().is_empty() {
        return None;
    }
    let full = root.join(path);
    if full.join("memory.current").exists() {
        Some(full)
    } else if root.join("memory.current").exists() {
        Some(root)
    } else {
        None
    }
}

fn stat(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(' ')?;
        (k == key).then(|| v.trim().parse().ok()).flatten()
    })
}

impl Performance {
    pub fn start() -> Arc<Self> {
        let me = Arc::new(Self { generation: runewatt_core::time::now().timestamp_millis(), ..Self::default() });
        let weak = Arc::downgrade(&me);
        let result = std::thread::Builder::new().name("performance".into()).spawn(move || {
            let Ok(mut sys) = System::new() else { return };
            let pid = sysinfo::get_current_pid().ok();
            let cg = group();
            let mut previous: Option<(Instant, u64)> = None;
            let mut seq = 0u64;
            loop {
                if weak.strong_count() == 0 {
                    break;
                }
                sys.refresh_cpu_usage();
                sys.refresh_memory();
                if let Some(pid) = pid {
                    sys.refresh_processes_specifics(
                        ProcessesToUpdate::Some(&[pid]),
                        true,
                        ProcessRefreshKind::nothing().with_cpu().with_memory(),
                    );
                }
                let cores = std::thread::available_parallelism().map_or(1., |n| n.get() as f64);
                let quota = cg.as_ref().and_then(|p| std::fs::read_to_string(p.join("cpu.max")).ok()).and_then(|s| {
                    let mut v = s.split_whitespace();
                    let q: f64 = v.next()?.parse().ok()?;
                    let period: f64 = v.next()?.parse().ok()?;
                    (period > 0.).then_some(q / period)
                });
                let capacity = quota.unwrap_or(cores).min(cores).max(0.001);
                let process = pid.and_then(|p| sys.process(p));
                let cpu = process.filter(|_| seq > 0).map(|p| (f64::from(p.cpu_usage()) / capacity).clamp(0., 100.));
                let memory = process.map(sysinfo::Process::memory);
                let now = Instant::now();
                let usage = cg
                    .as_ref()
                    .and_then(|p| std::fs::read_to_string(p.join("cpu.stat")).ok())
                    .and_then(|s| stat(&s, "usage_usec"));
                let container_cpu = usage.zip(previous).map(|(u, (at, old))| {
                    (u.saturating_sub(old) as f64 / now.duration_since(at).as_secs_f64() / 10_000. / capacity)
                        .clamp(0., 100.)
                });
                previous = usage.map(|u| (now, u));
                seq += 1;
                let sample = json!({"seq": seq, "at": runewatt_core::time::now().timestamp_millis(),
                    "process_cpu": cpu, "process_memory": memory, "host_cpu": sys.global_cpu_usage(),
                    "host_memory": sys.used_memory(), "host_memory_total": sys.total_memory(),
                    "cpu_capacity": capacity, "container_cpu": container_cpu,
                    "container_memory": cg.as_ref().and_then(|p| number(p.join("memory.current"))),
                    "container_memory_limit": cg.as_ref().and_then(|p| number(p.join("memory.max"))),
                });
                if let Some(me) = weak.upgrade() {
                    let mut samples = me.samples.lock();
                    if samples.len() == 300 {
                        samples.pop_front();
                    }
                    samples.push_back(sample);
                } else {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
        if let Err(e) = result {
            tracing::warn!("performance sampler unavailable: {e}");
        }
        me
    }
}

impl WsExtension for Performance {
    fn commands(&self) -> Vec<WsCommandSpec> {
        vec![WsCommandSpec::new(
            "runewatt/performance",
            Need::Admin,
            "Recent server and container resource samples; after is the last sequence received",
        )]
    }
    fn command(&self, ty: &str, req: WsRequest) -> Option<WsFuture> {
        if ty != "runewatt/performance" {
            return None;
        }
        let after = req.msg.get("after").and_then(Value::as_u64).unwrap_or(0);
        let samples = self.samples.lock();
        let last = samples.back().and_then(|s| s["seq"].as_u64()).unwrap_or(0);
        let reset =
            after > last || req.msg.get("generation").and_then(Value::as_i64).is_some_and(|g| g != self.generation);
        let result = json!({"generation": self.generation, "reset": reset, "samples": samples.iter().filter(|s| reset || s["seq"].as_u64().unwrap_or(0) > after).collect::<Vec<_>>()});
        Some(async move { Ok(result) }.boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_cpu_accounting_without_confusing_throttling_with_usage() {
        assert_eq!(stat("usage_usec 120000\nnr_throttled 3\n", "usage_usec"), Some(120000));
        assert_eq!(stat("nr_throttled 3\n", "usage_usec"), None);
    }
}
