// Machine readout — sampled on its own thread so the UI never blocks on it.

use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use sysinfo::System;

/// One drive, as the panel and `/status` show it.
#[derive(Default, Clone)]
pub struct Disk {
    pub mount: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Default)]
pub struct Stats {
    pub cpu: f32,
    pub cpu_brand: String,
    pub gpus: Vec<String>,
    /// Percent, the busiest engine, the way Task Manager counts it.
    pub gpu_usage: f32,
    pub vram_used: u64,
    pub vram_total: u64,
    pub disks: Vec<Disk>,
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
        let sensor_gpus: Vec<String> = components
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

        // Each Windows call costs a few seconds when it is cold, and the three
        // do not depend on one another, so they run at the same time. This is
        // what makes the very first `/status` quick.
        let (adapters, vram_total, sample) = thread::scope(|scope| {
            let adapters = scope.spawn(video_adapters);
            let vram = scope.spawn(video_memory);
            let gpu = scope.spawn(gpu_once);
            (
                adapters.join().unwrap_or_default(),
                vram.join().unwrap_or(0),
                gpu.join().ok().flatten(),
            )
        });
        // Sensor names are often absent; the driver list never is.
        let mut gpus = sensor_gpus;
        if gpus.is_empty() {
            gpus = adapters;
        }
        let vram_total = if gpus.is_empty() { 0 } else { vram_total };
        if !gpus.is_empty() {
            // One sample now, so even the first `/status` carries real numbers
            // instead of the zero the slot starts with.
            if let Some(sample) = sample {
                if let Ok(mut slot) = gpu_slot().lock() {
                    *slot = sample;
                }
            }
            watch_gpu();
        }

        // Drives change slowly and listing them costs a walk of every volume, so
        // they are read at startup and then once every ten seconds.
        let mut disks = sysinfo::Disks::new_with_refreshed_list();
        let mut disk_list = disk_info(&disks);
        let mut disk_at = Instant::now();

        loop {
            system.refresh_cpu_usage();
            system.refresh_memory();
            if disk_at.elapsed() > Duration::from_secs(10) {
                disks.refresh();
                disk_list = disk_info(&disks);
                disk_at = Instant::now();
            }

            let stats = Stats {
                cpu: system.global_cpu_usage(),
                cpu_brand: cpu_brand.clone(),
                gpus: gpus.clone(),
                gpu_usage: gpu_slot().lock().map(|s| s.0).unwrap_or(0.0),
                vram_used: gpu_slot().lock().map(|s| s.1).unwrap_or(0),
                vram_total,
                disks: disk_list.clone(),
                ram_used: system.used_memory(),
                ram_total: system.total_memory(),
                cores: system.cpus().len(),
                uptime: System::uptime(),
                host: System::host_name().unwrap_or_default(),
                os: System::long_os_version().unwrap_or_default(),
            };
            if let Ok(mut slot) = latest().lock() {
                *slot = summary(&stats);
            }
            if tx.send(stats).is_err() {
                return; // window closed
            }
            thread::sleep(Duration::from_millis(1000));
        }
    });
}

/// Run a PowerShell line and hand back what it printed. Called directly, not
/// through cmd, so a script with quotes or pipes arrives whole.
fn powershell(script: &str) -> String {
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let Ok(mut child) = command.spawn() else {
        return String::new();
    };
    let mut text = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut text);
    }
    let _ = child.wait();
    text
}

/// The graphics adapters, straight from Windows, for machines whose sensors do
/// not list one. One call at startup, on the stats thread, never in the UI.
fn video_adapters() -> Vec<String> {
    powershell("Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        // Windows lists a software renderer beside the real card.
        .filter(|line| !line.to_lowercase().contains("microsoft basic"))
        .map(str::to_string)
        .collect()
}

/// The drives with a size, in mount order, at most six of them.
fn disk_info(disks: &sysinfo::Disks) -> Vec<Disk> {
    let mut out: Vec<Disk> = disks
        .list()
        .iter()
        .filter(|disk| disk.total_space() > 0)
        .map(|disk| Disk {
            mount: disk.mount_point().display().to_string(),
            total: disk.total_space(),
            free: disk.available_space(),
        })
        .collect();
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    out.truncate(6);
    out
}

static LATEST: OnceLock<Mutex<String>> = OnceLock::new();

fn latest() -> &'static Mutex<String> {
    LATEST.get_or_init(|| Mutex::new(String::new()))
}

/// The readout `/status` prints, and the answer the brain gets from its
/// `system_stats` tool — one text, so the spoken numbers are the shown numbers.
pub fn summary(stats: &Stats) -> String {
    if !stats.ready() {
        return "stats not ready yet".to_string();
    }
    let mut line = format!(
        "{} · {} · cpu {:.0}% · ram {:.1}/{:.1} GB · up {}",
        stats.host,
        stats.os,
        stats.cpu,
        gb(stats.ram_used),
        gb(stats.ram_total),
        uptime_text(stats.uptime)
    );
    if !stats.cpu_brand.is_empty() {
        line.push_str(&format!("\nCPU: {}", stats.cpu_brand));
    }
    if stats.gpus.is_empty() {
        line.push_str("\nGPU: none reported by the driver");
    } else if stats.vram_total > 0 {
        // A counter can over-read for a moment at startup; never show more used
        // than the card holds.
        line.push_str(&format!(
            "\nGPU: {} · {:.0}% · {:.1}/{:.1} GB vram",
            stats.gpus.join(", "),
            stats.gpu_usage,
            gb(stats.vram_used.min(stats.vram_total)),
            gb(stats.vram_total)
        ));
    } else {
        line.push_str(&format!(
            "\nGPU: {} · {:.0}%",
            stats.gpus.join(", "),
            stats.gpu_usage
        ));
    }
    if !stats.disks.is_empty() {
        let parts: Vec<String> = stats
            .disks
            .iter()
            .take(4)
            .map(|disk| {
                format!(
                    "{} {:.0}/{:.0} GB",
                    disk.mount.trim_end_matches('\\'),
                    gb(disk.total.saturating_sub(disk.free)),
                    gb(disk.total)
                )
            })
            .collect();
        line.push_str(&format!("\nDISKS: {}", parts.join(" · ")));
    }
    line
}

/// The newest readout, already formatted, for a tool call.
pub fn last_summary() -> String {
    wait_summary(Duration::from_secs(4))
}

/// The newest readout, but if the machine has only just started, wait a moment
/// for the first one instead of saying "not ready". The first readout is slow
/// because the disk and GPU numbers are read then.
pub fn wait_summary(timeout: Duration) -> String {
    let until = Instant::now() + timeout;
    loop {
        let text = latest().lock().map(|slot| slot.clone()).unwrap_or_default();
        if !text.is_empty() && text != "stats not ready yet" {
            return text;
        }
        if Instant::now() >= until {
            return if text.is_empty() {
                "The machine readout is not ready yet.".to_string()
            } else {
                text
            };
        }
        thread::sleep(Duration::from_millis(100));
    }
}

static GPU: OnceLock<Mutex<(f32, u64)>> = OnceLock::new();

/// The last GPU sample: busy percent and video memory in use.
fn gpu_slot() -> &'static Mutex<(f32, u64)> {
    GPU.get_or_init(|| Mutex::new((0.0, 0)))
}

/// The PowerShell that prints `usage;used` once.
fn gpu_script() -> &'static str {
    concat!(
        "$u = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue; ",
        "$v = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory -ErrorAction SilentlyContinue; ",
        "$a = ($u | Measure-Object UtilizationPercentage -Maximum).Maximum; ",
        "$b = ($v | Measure-Object DedicatedUsage -Maximum).Maximum; ",
        "if (-not $a) { $a = 0 }; if (-not $b) { $b = 0 }; ",
        "'{0};{1}' -f [math]::Round($a, 1), [int64]$b"
    )
}

fn parse_sample(line: &str) -> Option<(f32, u64)> {
    let (usage, used) = line.split_once(';')?;
    Some((
        usage.trim().parse::<f32>().ok()?,
        used.trim().parse::<u64>().ok()?,
    ))
}

/// One reading, taken before the first frame is drawn.
fn gpu_once() -> Option<(f32, u64)> {
    let text = powershell(gpu_script());
    text.lines().find_map(parse_sample)
}

/// One PowerShell process stays alive and prints a line every two seconds. A
/// fresh process each time costs a second of startup for a number that changes
/// every tick, and the first counter read is the slow one.
fn watch_gpu() {
    thread::spawn(|| loop {
        let script = format!("while ($true) {{ {}; Start-Sleep -Seconds 2 }}", gpu_script());
        let mut command = Command::new("powershell.exe");
        command.args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            script.as_str(),
        ]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        if let Ok(mut child) = command.spawn() {
            if let Some(stdout) = child.stdout.take() {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    let Some(sample) = parse_sample(&line) else {
                        continue;
                    };
                    if let Ok(mut slot) = gpu_slot().lock() {
                        *slot = sample;
                    }
                }
            }
            let _ = child.wait();
        }
        // The helper died or Windows refused it; wait, then try once more.
        thread::sleep(Duration::from_secs(5));
    });
}

/// Video memory on the main adapter, in bytes. Read once at startup.
///
/// `Win32_VideoController.AdapterRAM` is a 32-bit field, so Windows reports 4 GB
/// for a bigger card; `HardwareInformation.qwMemorySize` in the display driver
/// key keeps the real size. The old value stays as a fallback.
fn video_memory() -> u64 {
    let text = powershell(
        "$k = 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*'; \
         $q = (Get-ItemProperty -Path $k -Name 'HardwareInformation.qwMemorySize' -ErrorAction SilentlyContinue | \
         Measure-Object 'HardwareInformation.qwMemorySize' -Maximum).Maximum; \
         if (-not $q) { $q = (Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Measure-Object AdapterRAM -Maximum).Maximum }; \
         [int64]$q",
    );
    text.trim().parse().unwrap_or(0)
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
