//! Average Intel GPU power from energy counters. Prefer device hwmon; use the RAPL
//! graphics (PP1/uncore) domain only for the integrated GPU on a single-package host.
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Adapter, Vendor, intel};
use crate::sensors::{Kind, Reading};
use crate::sysfs;

#[derive(Debug, Default)]
pub(super) struct Sampler {
    before: HashMap<(PathBuf, PathBuf), (u64, Instant)>,
}

impl Sampler {
    pub fn sample(&mut self, adapters: &mut [Adapter]) {
        self.sample_in(
            adapters,
            Path::new("/sys/class/drm"),
            Path::new("/sys/class/powercap"),
            Instant::now(),
        );
    }

    fn sample_in(&mut self, adapters: &mut [Adapter], drm: &Path, powercap: &Path, now: Instant) {
        let mut next = HashMap::new();
        for adapter in adapters
            .iter_mut()
            .filter(|adapter| adapter.vendor == Vendor::Intel)
        {
            if adapter
                .sensors
                .iter()
                .any(|reading| reading.kind == Kind::Power)
            {
                continue;
            }
            let Ok(device) = fs::canonicalize(drm.join(&adapter.card).join("device")) else {
                continue;
            };
            let Some((counter, range)) = energy_source(&device, powercap) else {
                continue;
            };
            let Some(value) = sysfs::read::<u64>(&counter) else {
                continue;
            };
            let key = (device, counter);
            if let Some(&(previous, at)) = self.before.get(&key)
                && let Some(watts) =
                    watts(previous, value, range, now.saturating_duration_since(at))
            {
                adapter.sensors.push(Reading::measured(
                    intel::CHIP,
                    "power draw",
                    Kind::Power,
                    watts,
                ));
            }
            next.insert(key, (value, now));
        }
        self.before = next;
    }
}

fn energy_source(device: &Path, powercap: &Path) -> Option<(PathBuf, Option<u64>)> {
    // Ignore per-GT and package energy: these are not whole-device measurements.
    let mut hwmon: Vec<_> = sysfs::numbered_dirs(device.join("hwmon"), "hwmon").collect();
    hwmon.sort();
    for chip in hwmon {
        if matches!(
            sysfs::read::<String>(chip.join("name")).as_deref(),
            Some("i915" | "xe")
        ) {
            let counter = chip.join("energy1_input");
            if counter.exists() {
                return Some((counter, None));
            }
        }
    }
    // Do not attribute a package's graphics plane to a discrete GPU or guess a
    // package association on multi-socket systems. 00:02.0 is the host Intel iGPU.
    if device.file_name()?.to_str()? != "0000:00:02.0" {
        return None;
    }
    let packages: Vec<_> = sysfs::numbered_dirs(powercap, "intel-rapl:")
        .filter(|path| {
            sysfs::read::<String>(path.join("name"))
                .is_some_and(|name| name.starts_with("package-"))
        })
        .collect();
    let [package] = packages.as_slice() else {
        return None;
    };
    let prefix = format!("{}:", package.file_name()?.to_str()?);
    let domains: Vec<_> = fs::read_dir(package)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix))
        })
        .map(|entry| entry.path())
        .filter(|path| sysfs::read::<String>(path.join("name")).as_deref() == Some("uncore"))
        .collect();
    let [domain] = domains.as_slice() else {
        return None;
    };
    let range = sysfs::read::<u64>(domain.join("max_energy_range_uj"))?;
    (range > 0).then(|| (domain.join("energy_uj"), Some(range)))
}

fn watts(before: u64, after: u64, range: Option<u64>, elapsed: Duration) -> Option<f32> {
    if elapsed.is_zero() || elapsed > Duration::from_secs(30) {
        return None;
    }
    if range.is_some_and(|range| before > range || after > range) {
        return None;
    }
    let delta = if after >= before {
        after - before
    } else {
        // A decrease far from a counter's endpoints is a reset, not a wrap.
        let range = range?;
        if before < range - range / 10 || after > range / 10 {
            return None;
        }
        range.checked_sub(before)?.checked_add(after)?
    };
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "energy-counter precision exceeds the displayed power precision"
    )]
    let watts = (delta as f64 / 1_000_000.0 / elapsed.as_secs_f64()) as f32;
    watts.is_finite().then_some(watts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "peepers-intel-power-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn write(&self, name: &str, value: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, value).unwrap();
        }
        fn package(&self, id: u8) {
            self.write(
                &format!("powercap/intel-rapl:{id}/name"),
                &format!("package-{id}"),
            );
            self.write(
                &format!("powercap/intel-rapl:{id}/intel-rapl:{id}:1/name"),
                "uncore",
            );
            self.write(
                &format!("powercap/intel-rapl:{id}/intel-rapl:{id}:1/max_energy_range_uj"),
                "10000000",
            );
            self.write(
                &format!("powercap/intel-rapl:{id}/intel-rapl:{id}:1/energy_uj"),
                "1000000",
            );
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn energy_delta_uses_elapsed_time_handles_wrap_and_rejects_resets_and_gaps() {
        let second = Duration::from_secs(1);
        assert_eq!(watts(1_000_000, 6_000_000, None, second), Some(5.0));
        assert_eq!(
            watts(1_000_000, 6_000_000, None, Duration::from_secs(2)),
            Some(2.5)
        );
        assert_eq!(
            watts(9_000_000, 1_000_000, Some(10_000_000), second),
            Some(2.0)
        );
        assert_eq!(watts(5_000_000, 0, Some(10_000_000), second), None);
        assert_eq!(watts(9_000_000, 1_000_000, None, second), None);
        assert_eq!(watts(0, 1, None, Duration::ZERO), None);
        assert_eq!(watts(0, 1, None, Duration::from_secs(60)), None);
        assert_eq!(watts(1, 1, None, second), Some(0.0));
    }

    #[test]
    fn rapl_is_only_used_for_the_host_igpu_with_one_unambiguous_package() {
        let fixture = Fixture::new();
        fixture.package(0);
        let root = fixture.0.join("powercap");
        let igpu = fixture.0.join("0000:00:02.0");
        let source = energy_source(&igpu, &root).unwrap();
        assert!(source.0.ends_with("intel-rapl:0:1/energy_uj"));
        assert_eq!(energy_source(&fixture.0.join("0000:03:00.0"), &root), None);
        fixture.package(1);
        assert_eq!(energy_source(&igpu, &root), None);
    }

    #[test]
    fn whole_device_hwmon_energy_takes_precedence_and_package_energy_is_not_used() {
        let fixture = Fixture::new();
        fixture.package(0);
        fixture.write("0000:00:02.0/hwmon/hwmon0/name", "xe");
        fixture.write("0000:00:02.0/hwmon/hwmon0/energy1_input", "100");
        fixture.write("0000:00:02.0/hwmon/hwmon0/energy2_input", "200");
        let source =
            energy_source(&fixture.0.join("0000:00:02.0"), &fixture.0.join("powercap")).unwrap();
        assert!(source.0.ends_with("energy1_input"));
        assert_eq!(source.1, None);
        fixture.write("0000:03:00.0/hwmon/hwmon0/name", "i915_gt0");
        fixture.write("0000:03:00.0/hwmon/hwmon0/energy1_input", "100");
        assert_eq!(
            energy_source(&fixture.0.join("0000:03:00.0"), &fixture.0.join("powercap")),
            None
        );
    }

    #[test]
    fn sampling_needs_consecutive_readings_and_keeps_existing_power() {
        let fixture = Fixture::new();
        fixture.package(0);
        fixture.write("0000:00:02.0/vendor", "0x8086");
        fixture.write("0000:00:02.0/device", "0x7d67");
        fs::create_dir_all(fixture.0.join("drm/card1")).unwrap();
        std::os::unix::fs::symlink(
            fixture.0.join("0000:00:02.0"),
            fixture.0.join("drm/card1/device"),
        )
        .unwrap();
        let mut adapter = super::super::Adapter::read(&fixture.0.join("drm/card1")).unwrap();
        let mut sampler = Sampler::default();
        let now = Instant::now();
        let run = |sampler: &mut Sampler, adapter: &mut Adapter, tick| {
            sampler.sample_in(
                std::slice::from_mut(adapter),
                &fixture.0.join("drm"),
                &fixture.0.join("powercap"),
                now + Duration::from_secs(tick),
            );
        };
        run(&mut sampler, &mut adapter, 0);
        assert_eq!(adapter.sensors, []);
        fixture.write("powercap/intel-rapl:0/intel-rapl:0:1/energy_uj", "3000000");
        run(&mut sampler, &mut adapter, 1);
        assert_eq!(adapter.sensors.len(), 1);
        assert_eq!(adapter.sensors[0].value(), 2.0);
        run(&mut sampler, &mut adapter, 2);
        assert_eq!(adapter.sensors.len(), 1);
        adapter.sensors.clear();
        fixture.write(
            "powercap/intel-rapl:0/intel-rapl:0:1/energy_uj",
            "unreadable",
        );
        run(&mut sampler, &mut adapter, 3);
        assert_eq!(adapter.sensors, []);
        fixture.write("powercap/intel-rapl:0/intel-rapl:0:1/energy_uj", "5000000");
        run(&mut sampler, &mut adapter, 4);
        assert_eq!(adapter.sensors, []);
    }

    #[test]
    #[ignore = "requires a live Intel GPU with readable energy counters"]
    fn live_intel_power() {
        let mut sampler = super::super::Sampler::default();
        sampler.sample();
        std::thread::sleep(Duration::from_millis(250));
        let readings: Vec<_> = sampler
            .sample()
            .into_iter()
            .filter(|adapter| adapter.vendor == Vendor::Intel)
            .flat_map(|adapter| {
                adapter
                    .sensors
                    .into_iter()
                    .filter(|reading| reading.kind == Kind::Power)
            })
            .collect();
        assert!(!readings.is_empty(), "No readable Intel GPU power counter");
        for reading in readings {
            println!("{}: {:.2} W", reading.label, reading.value());
        }
    }
}
