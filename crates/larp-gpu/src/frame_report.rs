//! Set LARP_FRAME_REPORT=1 for per-session CSV and summary files in logs/performance.
//! Lows invert the mean duration of the slowest ceil(N / k) intervals.
//! The draw threshold is a scene heuristic, so keep all intervals in the CSV.
use std::{
    collections::BTreeMap,
    io::{self, BufWriter, Write},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::*,
    },
    time::{Duration, Instant},
};
enum Event {
    Frame(Instant),
    Sample(f64, f64, f64),
    End(Sender<()>),
}
static TX: OnceLock<Option<SyncSender<Event>>> = OnceLock::new();
static LOST: AtomicU64 = AtomicU64::new(0);
fn send(e: Event) {
    if let Some(tx) = TX.get_or_init(|| {
        if std::env::var("LARP_FRAME_REPORT").as_deref() != Ok("1") {
            return None;
        }
        let (tx, rx) = sync_channel(4096);
        std::thread::Builder::new()
            .name("frame-report".into())
            .spawn(move || {
                let _ = record(rx);
            })
            .ok()?;
        Some(tx)
    }) {
        if tx.try_send(e).is_err() {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
    }
}
pub(crate) fn frame() {
    send(Event::Frame(Instant::now()))
}
pub(crate) fn sample(b: f64, c: f64, d: f64) {
    send(Event::Sample(b, c, d))
}
pub fn finish() {
    if let Some(Some(tx)) = TX.get() {
        let (a, b) = channel();
        if tx.try_send(Event::End(a)).is_ok() {
            let _ = b.recv_timeout(Duration::from_millis(750));
        }
    }
}
#[derive(Default)]
struct Stats {
    h: BTreeMap<u64, u64>,
    n: u64,
    total: u64,
    a: u64,
    b: u64,
}
impl Stats {
    fn add(&mut self, t: u64) {
        *self.h.entry(t).or_default() += 1;
        self.n += 1;
        self.total += t;
        self.a += (t > 50000) as u64;
        self.b += (t > 100000) as u64;
    }
    fn fps(&self, k: u64) -> f64 {
        let n = self.n.div_ceil(k);
        let mut left = n;
        let mut sum = 0;
        for (&t, &count) in self.h.iter().rev() {
            let m = count.min(left);
            sum += t * m;
            left -= m;
            if left == 0 {
                break;
            }
        }
        n as f64 * 1e6 / sum.max(1) as f64
    }
    fn show(&self) -> String {
        format!(
            "frames={} avg_fps={:.2} 1%_low={:.2} 0.1%_low={:.2} >50ms={} >100ms={}",
            self.n,
            self.fps(1),
            self.fps(100),
            self.fps(1000),
            self.a,
            self.b
        )
    }
}
fn record(rx: Receiver<Event>) -> io::Result<()> {
    let dir = std::env::current_exe()?.with_file_name("../logs/performance");
    std::fs::create_dir_all(&dir)?;
    let base = dir.join(format!(
        "{}-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
        std::process::id()
    ));
    let mut out = BufWriter::new(std::fs::File::create(base.with_extension("csv"))?);
    writeln!(
        out,
        "elapsed_ms,frame_ms,gpu_busy_pct,cpu_prepare_ms,draws_per_frame"
    )?;
    let (mut all, mut play) = (Stats::default(), Stats::default());
    let mut pending = Vec::new();
    let mut prev = None;
    let mut first = None;
    let mut checkpoint = Instant::now();
    while let Ok(event) = rx.recv() {
        let mut ack = None;
        match event {
            Event::Frame(t) => {
                let start = *first.get_or_insert(t);
                if let Some(p) = prev.replace(t) {
                    let us = t.duration_since(p).as_micros() as u64;
                    all.add(us);
                    pending.push(us);
                    writeln!(
                        out,
                        "{:.3},{:.3},,,",
                        t.duration_since(start).as_secs_f64() * 1000.,
                        us as f64 / 1000.
                    )?;
                }
            }
            Event::Sample(b, c, d) => {
                if d >= 2000. {
                    for &us in &pending {
                        play.add(us)
                    }
                }
                pending.clear();
                writeln!(
                    out,
                    "{},,{b:.3},{c:.3},{d:.1}",
                    first.map_or(0, |s| s.elapsed().as_millis())
                )?;
            }
            Event::End(a) => ack = Some(a),
        }
        if checkpoint.elapsed().as_secs() >= 5 || ack.is_some() {
            out.flush()?;
            std::fs::write(
                base.with_extension("txt"),
                format!(
                    "All: {}\nIntervals with >=2000 draws/frame (estimate): {}\nDropped events: {}\n",
                    all.show(),
                    play.show(),
                    LOST.load(Ordering::Relaxed)
                ),
            )?;
            checkpoint = Instant::now();
        }
        if let Some(a) = ack {
            let _ = a.send(());
            break;
        }
    }
    Ok(())
}
#[test]
fn lows() {
    let mut s = Stats::default();
    for _ in 0..998 {
        s.add(10000)
    }
    s.add(50000);
    s.add(150000);
    assert_eq!(s.fps(1000), 1e6 / 150000.);
    assert_eq!(s.fps(100), 1e7 / 280000.);
    assert_eq!((s.a, s.b), (1, 1));
}
