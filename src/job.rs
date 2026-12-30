use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Control {
    decision: std::sync::atomic::AtomicU8,
    cancel: AtomicBool,
    limit: std::sync::atomic::AtomicU32,
    gate: Mutex<Option<Instant>>,
    paused: AtomicBool,
}
impl Control {
    pub fn choose(&self, choice: &str) {
        self.decision.store(
            match choice {
                "update" => 1,
                "skip" => 2,
                _ => 3,
            },
            Ordering::Release,
        );
    }
    pub fn wait_choice(&self) -> Result<bool> {
        loop {
            self.checkpoint()?;
            match self.decision.load(Ordering::Acquire) {
                1 => return Ok(true),
                2 => return Ok(false),
                3 => {
                    self.cancel();
                    bail!("Отменено")
                }
                _ => std::thread::sleep(Duration::from_millis(80)),
            }
        }
    }
    pub fn set_limit(&self, mbps: u32) {
        self.limit.store(mbps, Ordering::Relaxed);
    }
    pub fn limited(&self) -> bool {
        self.limit.load(Ordering::Relaxed) > 0
    }
    pub fn throttle(&self, n: usize) -> Result<()> {
        loop {
            self.checkpoint()?;
            let limit = self.limit.load(Ordering::Relaxed);
            if limit == 0 {
                return Ok(());
            }
            let mut gate = self.gate.lock().unwrap();
            let now = Instant::now();
            let wait = gate.unwrap_or(now).saturating_duration_since(now);
            if wait.is_zero() {
                *gate = Some(now + Duration::from_secs_f64(n as f64 / (limit as f64 * 125000.)));
                return Ok(());
            }
            drop(gate);
            std::thread::sleep(wait.min(Duration::from_millis(50)));
        }
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub fn pause(&self, value: bool) {
        self.paused.store(value, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    pub fn checkpoint(&self) -> Result<()> {
        loop {
            if self.cancelled() {
                bail!("Операция отменена");
            }
            if !self.paused.load(Ordering::Acquire) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

pub type Emitter = Arc<dyn Fn(Value) + Send + Sync + 'static>;

#[derive(Clone)]
pub struct Job {
    pub control: Arc<Control>,
    pub emit: Emitter,
    last: Arc<Mutex<Instant>>,
}
impl Job {
    pub fn new(emit: Emitter) -> Self {
        Self {
            control: Default::default(),
            emit,
            last: Arc::new(Mutex::new(Instant::now())),
        }
    }
    pub fn check(&self) -> Result<()> {
        self.control.checkpoint()
    }
    pub fn stage(&self, phase: &str, label: &str) {
        (self.emit)(
            json!({"event":"progress","phase":phase,"label":label,"percent":0,"speed":0,"done":0,"total":0}),
        );
    }
    pub fn progress(&self, phase: &str, label: &str, done: u64, total: u64, speed: u64) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if done < total && last.elapsed() < Duration::from_millis(100) {
            return;
        }
        *last = Instant::now();
        drop(last);
        (self.emit)(json!({"event":"progress","phase":phase,"label":label,
            "done":done,"total":total,"percent":((done as f64/total.max(1) as f64)*100.0).min(100.0),"speed":speed}));
    }
    #[cfg(test)]
    pub fn silent() -> Self {
        Self::new(Arc::new(|_| {}))
    }
}
