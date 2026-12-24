//! Graphics cards through NVIDIA's library, or through nvidia-smi where that does not load.
use dash_types::Gpu;
use nvml_wrapper::{
    Nvml,
    enum_wrappers::device::{Clock, TemperatureSensor},
    error::NvmlError,
};
use std::{
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

const FRESH: Duration = Duration::from_millis(900);
/// After a failure of the library, how long to use nvidia-smi before trying it again.
const RETRY: Duration = Duration::from_secs(60);
const MIB: f64 = 1024.0 * 1024.0;

#[derive(Default)]
struct State {
    nvml: Option<Nvml>,
    nvml_failed: Option<Instant>,
    /// Neither the library nor nvidia-smi gave anything: a PC without an NVIDIA card is not asked every second.
    nothing: Option<Instant>,
    last: Option<(Instant, Vec<Gpu>)>,
}

#[derive(Default)]
pub struct Reader(Mutex<State>);

impl Reader {
    pub fn read(&self) -> Option<Vec<Gpu>> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, gpus)) = &state.last
            && at.elapsed() < FRESH
        {
            return Some(gpus.clone());
        }
        if state.nothing.is_some_and(|at| at.elapsed() < RETRY / 6) {
            return None;
        }
        let gpus = state.ask_nvml().or_else(from_nvidia_smi);
        state.nothing = gpus.is_none().then(Instant::now);
        state.last = gpus.clone().map(|g| (Instant::now(), g));
        gpus
    }
}

impl State {
    fn ask_nvml(&mut self) -> Option<Vec<Gpu>> {
        if self.nvml.is_none() {
            if self.nvml_failed.is_some_and(|at| at.elapsed() < RETRY) {
                return None;
            }
            self.nvml = Nvml::init().ok();
        }
        let gpus = self.nvml.as_ref().and_then(|n| read_all(n).ok());
        if gpus.is_none() {
            // Also after a driver update, when the loaded library no longer works.
            self.nvml = None;
            self.nvml_failed = Some(Instant::now());
        }
        gpus.filter(|g| !g.is_empty())
    }
}

fn read_all(nvml: &Nvml) -> Result<Vec<Gpu>, NvmlError> {
    let mut out = Vec::new();
    for i in 0..nvml.device_count()? {
        let device = nvml.device_by_index(i)?;
        let memory = device.memory_info()?;
        out.push(Gpu {
            name: device.name().unwrap_or_else(|_| format!("GPU {i}")),
            used_mib: Some(memory.used as f64 / MIB),
            total_mib: Some(memory.total as f64 / MIB),
            util: device.utilization_rates().ok().map(|u| f64::from(u.gpu)),
            temp: device
                .temperature(TemperatureSensor::Gpu)
                .ok()
                .map(f64::from),
            bandwidth_gbs: bandwidth(
                device.max_clock_info(Clock::Memory).ok(),
                device.memory_bus_width().ok(),
            ),
        });
    }
    Ok(out)
}

/// GB/s. The driver gives half the data rate: 10501 MHz on 384 bits is an RTX 4090's 1008 GB/s.
fn bandwidth(clock_mhz: Option<u32>, bus_bits: Option<u32>) -> Option<f64> {
    let (clock, bits) = (clock_mhz.filter(|c| *c > 0)?, bus_bits.filter(|b| *b > 0)?);
    Some(f64::from(clock) * 2.0 * f64::from(bits) / 8.0 / 1000.0)
}

fn from_nvidia_smi() -> Option<Vec<Gpu>> {
    let mut command = Command::new("nvidia-smi");
    command.args([
        "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu",
        "--format=csv,noheader,nounits",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let text = output_within(command, Duration::from_secs(6))?;
    Some(parse_smi(&text)).filter(|g| !g.is_empty())
}

/// Stdout of a program that must end in time; nvidia-smi can hang with a broken driver.
fn output_within(mut command: Command, limit: Duration) -> Option<String> {
    use std::{io::Read, process::Stdio};
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return reader.join().ok(),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            Ok(Some(_)) => return None,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn parse_smi(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split(',').map(str::trim).collect();
            let [name, used, total, util, temp, ..] = parts.as_slice() else {
                return None;
            };
            // `[N/A]` where the card does not say.
            let number = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite());
            Some(Gpu {
                name: name.to_string(),
                used_mib: number(used),
                total_mib: number(total),
                util: number(util),
                temp: number(temp),
                bandwidth_gbs: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bandwidth_matches_known_cards() {
        assert_eq!(
            bandwidth(Some(10501), Some(384)).map(f64::round),
            Some(1008.0)
        );
        assert_eq!(
            bandwidth(Some(9751), Some(384)).map(f64::round),
            Some(936.0)
        );
        assert_eq!(
            bandwidth(Some(7501), Some(192)).map(f64::round),
            Some(360.0)
        );
        assert_eq!(bandwidth(None, Some(192)), None);
        assert_eq!(bandwidth(Some(7501), Some(0)), None);
    }

    #[test]
    fn nvidia_smi_lines_with_and_without_values() {
        let gpus = parse_smi(
            "NVIDIA GeForce RTX 4090, 1234, 24564, 7, 41\nOther, [N/A], 8192, [N/A], 50\nbroken\n",
        );
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].used_mib, Some(1234.0));
        assert_eq!(gpus[1].used_mib, None);
        assert_eq!(gpus[1].temp, Some(50.0));
    }
}
