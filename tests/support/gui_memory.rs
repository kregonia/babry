/// 将本次启动的后台、CLI、GUI、截图进程和它们的子进程放进同一个新进程组。
/// 不按进程名过滤；不把合成器、驱动显存和测试进程自身算作 Babry RSS。
mod gui_memory {
    use std::{
        fs,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::Duration,
    };
    pub const IDLE: usize = 0;
    pub const PANEL: usize = 1;
    pub const HANDOFF: usize = 2;
    pub const EDITOR: usize = 3;
    pub const REGION: usize = 4;
    pub const RETURNED: usize = 5;
    const PHASES: [&str; 6] = ["idle", "panel", "handoff", "editor", "region", "returned"];
    pub struct Meter {
        phase: Arc<AtomicUsize>,
        worker: Option<thread::JoinHandle<[[u64; 3]; 6]>>,
    }
    impl Meter {
        pub fn new(group: u32) -> Self {
            let phase = Arc::new(AtomicUsize::new(IDLE));
            let flag = phase.clone();
            let worker = thread::spawn(move || {
                let mut readings = [[0; 3]; 6];
                loop {
                    let stage = flag.load(Ordering::Acquire);
                    if stage >= PHASES.len() {
                        break;
                    }
                    let mut sum = [0_u64; 2];
                    for entry in fs::read_dir("/proc").unwrap().flatten() {
                        let Some(pid) = entry
                            .file_name()
                            .to_str()
                            .and_then(|s| s.parse::<i32>().ok())
                        else {
                            continue;
                        };
                        // SAFETY: getpgid 只是查询内核进程组，进程退出时返回 -1。
                        if unsafe { libc::getpgid(pid) } != group as i32 {
                            continue;
                        }
                        if let Ok(status) = fs::read_to_string(entry.path().join("status")) {
                            for (i, key) in ["VmRSS:", "VmHWM:"].iter().enumerate() {
                                sum[i] += status
                                    .lines()
                                    .find_map(|s| s.strip_prefix(key))
                                    .and_then(|v| v.split_whitespace().next())
                                    .and_then(|v| v.parse::<u64>().ok())
                                    .unwrap_or(0)
                                    * 1024;
                            }
                        }
                    }
                    let r = &mut readings[stage];
                    r[0] = r[0].max(sum[0]);
                    r[1] = r[1].max(sum[1]);
                    r[2] += 1;
                    thread::sleep(Duration::from_millis(8));
                }
                readings
            });
            Self {
                phase,
                worker: Some(worker),
            }
        }
        pub fn phase(&self, n: usize) {
            self.phase.store(n, Ordering::Release);
        }
        pub fn finish(mut self) -> serde_json::Value {
            self.phase(usize::MAX);
            let rows = self.worker.take().unwrap().join().unwrap();
            let mut report = serde_json::Map::new();
            for (i, [rss, hwm, samples]) in rows.into_iter().enumerate() {
                let limit = if matches!(i, IDLE | PANEL | RETURNED) {
                    80_000_000
                } else {
                    160_000_000
                };
                println!(
                    "{}: 合计峰值 RSS {:.2} MB；同组高水位之和 {:.2} MB；{samples} 个采样",
                    PHASES[i],
                    rss as f64 / 1e6,
                    hwm as f64 / 1e6
                );
                assert!(
                    samples > 0 && rss > 0 && hwm <= limit,
                    "{}: rss={rss}, hwm={hwm}, limit={limit}",
                    PHASES[i]
                );
                report.insert(PHASES[i].into(),serde_json::json!({"rss_peak_bytes":rss,"sum_hwm_bytes":hwm,"samples":samples,"limit_bytes":limit}));
            }
            report.into()
        }
    }
    impl Drop for Meter {
        fn drop(&mut self) {
            self.phase(usize::MAX);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}
