// Machine readout — sampled on its own thread so the UI never blocks on it.

use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use sysinfo::System;

#[derive(Clone)]
pub struct Stats {
    pub cpu: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    pub cores: usize,
    pub uptime: u64,
    pub host: String,
    pub os: String,
    pub online: bool,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            cpu: 0.0,
            ram_used: 0,
            ram_total: 0,
            cores: 0,
            uptime: 0,
            host: String::new(),
            os: String::new(),
            online: false,
        }
    }
}

/// Push a fresh sample once a second until the channel closes.
pub fn spawn(tx: Sender<Stats>) {
    thread::spawn(move || {
        let mut system = System::new_all();
        // First cpu sample is always 0 — take one now so the UI starts honest.
        system.refresh_cpu_usage();
        thread::sleep(Duration::from_millis(300));

        loop {
            system.refresh_cpu_usage();
            system.refresh_memory();

            let stats = Stats {
                cpu: system.global_cpu_usage(),
                ram_used: system.used_memory(),
                ram_total: system.total_memory(),
                cores: system.cpus().len(),
                uptime: System::uptime(),
                host: System::host_name().unwrap_or_else(|| "this machine".to_string()),
                os: System::long_os_version().unwrap_or_default(),
                online: true,
            };
            if tx.send(stats).is_err() {
                return; // the window is gone
            }
            thread::sleep(Duration::from_millis(1000));
        }
    });
}

pub fn gb(bytes: u64) -> f32 {
    bytes as f32 / (1024.0 * 1024.0 * 1024.0)
}

pub fn uptime_text(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let minutes = (secs % 3_600) / 60;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}
