// Machine readout — sampled on its own thread so the UI never blocks on it.

use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use sysinfo::System;

#[derive(Default)]
pub struct Stats {
    pub cpu: f32,
    pub cpu_brand: String,
    pub gpus: Vec<String>,
    pub ram_used: u64,
    pub ram_total: u64,
    pub cores: usize,
    pub uptime: u64,
    pub host: String,
    pub os: String,
}

impl Stats {
    /// True once real numbers have arrived (the default has no RAM total).
    pub fn ready(&self) -> bool {
        self.ram_total > 0
    }
}

/// Push a fresh sample once a second until the channel closes.
pub fn spawn(tx: Sender<Stats>) {
    thread::spawn(move || {
        let mut system = System::new_all();
        // The first cpu reading is always 0; take it now so the UI starts honest.
        system.refresh_cpu_usage();
        thread::sleep(Duration::from_millis(300));

        // The CPU name and the graphics adapters do not change, so they are read
        // once, the same way the Tauri system_info command reported them.
        let cpu_brand = system
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .unwrap_or_default();
        let components = sysinfo::Components::new_with_refreshed_list();
        let mut gpus: Vec<String> = components
            .list()
            .iter()
            .filter_map(|component| {
                let label = component.label().to_lowercase();
                if label.contains("gpu") || label.contains("graphics") || label.contains("vga") {
                    Some(component.label().to_string())
                } else {
                    None
                }
            })
            .collect();
        // Sensor names are often absent; the driver list never is.
        if gpus.is_empty() {
            gpus = video_adapters();
        }

        loop {
            system.refresh_cpu_usage();
            system.refresh_memory();

            let stats = Stats {
                cpu: system.global_cpu_usage(),
                cpu_brand: cpu_brand.clone(),
                gpus: gpus.clone(),
                ram_used: system.used_memory(),
                ram_total: system.total_memory(),
                cores: system.cpus().len(),
                uptime: System::uptime(),
                host: System::host_name().unwrap_or_default(),
                os: System::long_os_version().unwrap_or_default(),
            };
            if tx.send(stats).is_err() {
                return; // window closed
            }
            thread::sleep(Duration::from_millis(1000));
        }
    });
}

/// The graphics adapters, straight from Windows, for machines whose sensors do
/// not list one. One call at startup, on the stats thread, never in the UI.
fn video_adapters() -> Vec<String> {
    let out = crate::shell::run(
        "powershell -NoProfile -Command \"Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name\"",
        Duration::from_secs(15),
    );
    out.stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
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
