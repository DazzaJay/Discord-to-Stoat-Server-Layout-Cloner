use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::models::RateStatus;

pub struct RateLimiter {
    buckets: HashMap<String, Instant>,
    global_until: Option<Instant>,
    min_gap: Duration,
    last_request: Option<Instant>,
}

impl RateLimiter {
    pub fn new(min_gap: Duration) -> Self {
        Self {
            buckets: HashMap::new(),
            global_until: None,
            min_gap,
            last_request: None,
        }
    }

    pub fn wait_before_request(
        &mut self,
        bucket_key: &str,
        cancel: &AtomicBool,
        on_status: &dyn Fn(RateStatus),
    ) -> Result<(), String> {
        let now = Instant::now();
        let mut target = now;

        if let Some(last) = self.last_request {
            let paced = last + self.min_gap;
            if paced > target {
                target = paced;
            }
        }
        if let Some(global) = self.global_until {
            if global > target {
                target = global;
            }
        }
        if let Some(&bucket_until) = self.buckets.get(bucket_key) {
            if bucket_until > target {
                target = bucket_until;
            }
        }

        if target > now {
            sleep_until_cancelable(target, cancel, "Rate limit cooldown", on_status)?;
        }

        self.last_request = Some(Instant::now());
        on_status(RateStatus {
            waiting: false,
            label: "Ready".to_string(),
        });
        Ok(())
    }

    pub fn record_bucket_wait(&mut self, bucket_key: &str, wait_duration: Duration) {
        let until = Instant::now() + wait_duration;
        let entry = self.buckets.entry(bucket_key.to_string()).or_insert(until);
        if until > *entry {
            *entry = until;
        }
    }

    pub fn record_global_wait(&mut self, wait_duration: Duration) {
        let until = Instant::now() + wait_duration;
        match self.global_until {
            Some(prev) if prev > until => {}
            _ => self.global_until = Some(until),
        }
    }
}

pub fn sleep_cancelable(
    duration: Duration,
    cancel: &AtomicBool,
    reason: &str,
    on_status: &dyn Fn(RateStatus),
) -> Result<(), String> {
    sleep_until_cancelable(Instant::now() + duration, cancel, reason, on_status)
}

fn sleep_until_cancelable(
    target: Instant,
    cancel: &AtomicBool,
    reason: &str,
    on_status: &dyn Fn(RateStatus),
) -> Result<(), String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            on_status(RateStatus {
                waiting: false,
                label: "Cancelled".to_string(),
            });
            return Err("Operation cancelled by user.".to_string());
        }
        let now = Instant::now();
        if now >= target {
            break;
        }
        let remaining = target - now;
        if remaining > Duration::from_millis(250) {
            on_status(RateStatus {
                waiting: true,
                label: format!("{reason} ({:.1}s)", remaining.as_secs_f32()),
            });
        }
        let step = remaining.min(Duration::from_millis(100));
        thread::sleep(step);
    }
    on_status(RateStatus {
        waiting: false,
        label: "Ready".to_string(),
    });
    Ok(())
}
