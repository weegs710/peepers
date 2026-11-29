//! Intel clock telemetry outside hwmon. Read actual and requested clocks separately:
//! i915's `cur_freq_mhz` and Xe's `cur_freq` are requests, not measured clocks.
//! See <https://docs.kernel.org/gpu/xe/xe_gt_freq.html> and i915's `intel_gt_sysfs_pm.c`.
use std::path::{Path, PathBuf};

use crate::sensors::Reading;
use crate::sysfs;

/// Distinguishes these readings from an Intel hwmon chip, which is collected separately.
pub(super) const CHIP: &str = "intel-drm";

pub(super) fn read(card: &Path, driver: Option<&str>) -> Vec<Reading> {
    match driver {
        Some("i915") => i915(card),
        Some("xe") => xe(&card.join("device")),
        _ => Vec::new(),
    }
}

fn i915(card: &Path) -> Vec<Reading> {
    let gts = numbered(card.join("gt"), "gt");
    if gts.is_empty() {
        // Older kernels expose only a card-wide clock. Do not duplicate the aggregate
        // on newer kernels or substitute it for an unreadable individual GT.
        return clocks(card, "graphics clock", "gt_act_freq_mhz", "gt_cur_freq_mhz");
    }
    gts.into_iter()
        .flat_map(|(id, path)| {
            clocks(
                &path,
                &clock_label(super::hex(&card.join("device/device")), id),
                "rps_act_freq_mhz",
                "rps_cur_freq_mhz",
            )
        })
        .collect()
}

fn xe(device: &Path) -> Vec<Reading> {
    numbered(device, "tile")
        .into_iter()
        .flat_map(|(tile, path)| {
            numbered(path, "gt")
                .into_iter()
                .flat_map(move |(gt, path)| {
                    clocks(
                        &path.join("freq0"),
                        &format!("GPU clock (tile {tile}, GT {gt})"),
                        "act_freq",
                        "cur_freq",
                    )
                })
        })
        .collect()
}

/// The kernel assigns a separate media GT to these Meteor/Arrow Lake PCI IDs.
/// Other secondary GTs keep their identity instead of being guessed to be media.
fn clock_label(device: Option<u16>, gt: u32) -> String {
    match gt {
        0 => "graphics clock".to_owned(),
        1 if matches!(
            device,
            Some(
                0x7d40
                    | 0x7d45
                    | 0x7d55
                    | 0x7d60
                    | 0x7dd5
                    | 0x7d51
                    | 0x7dd1
                    | 0x7d41
                    | 0x7d67
                    | 0xb640
            )
        ) =>
        {
            "media clock".to_owned()
        }
        _ => format!("GPU clock (GT {gt})"),
    }
}

fn numbered(root: impl AsRef<Path>, prefix: &'static str) -> Vec<(u32, PathBuf)> {
    let mut paths: Vec<_> = sysfs::numbered_dirs(root, prefix)
        .filter_map(|path| {
            let id = path
                .file_name()?
                .to_str()?
                .strip_prefix(prefix)?
                .parse()
                .ok()?;
            Some((id, path))
        })
        .collect();
    paths.sort_by_key(|(id, _)| *id);
    paths
}

fn clocks(path: &Path, label: &str, actual: &str, requested: &str) -> Vec<Reading> {
    [(false, actual), (true, requested)]
        .into_iter()
        .filter_map(|(diagnostic, file)| {
            // Zero is a valid idle reading. Missing, inaccessible or malformed counters
            // remain absent; a requested clock is never substituted for an actual one.
            let mhz = sysfs::read::<u32>(path.join(file))?;
            let label = if diagnostic {
                format!("requested {label}")
            } else {
                label.to_owned()
            };
            let reading = Reading::megahertz(CHIP, &label, mhz);
            Some(if diagnostic {
                reading.into_diagnostic()
            } else {
                reading
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "peepers-intel-{}-{}",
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
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn values(readings: &[Reading]) -> Vec<(&str, u32)> {
        readings
            .iter()
            .map(|reading| {
                assert_eq!(reading.chip, CHIP);
                assert_eq!(reading.kind, crate::sensors::Kind::Frequency);
                // Fixture clocks are small, whole MHz values.
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let value = reading.value() as u32;
                (reading.label.as_str(), value)
            })
            .collect()
    }

    #[test]
    fn i915_reads_each_gt_in_numeric_order_without_duplicating_legacy_clocks() {
        let card = Fixture::new();
        card.write("gt/gt10/rps_act_freq_mhz", "500\n");
        card.write("gt/gt2/rps_act_freq_mhz", "850\n");
        card.write("gt/gt2/rps_cur_freq_mhz", "833\n");
        card.write("gt_act_freq_mhz", "999");
        assert_eq!(
            values(&read(&card.0, Some("i915"))),
            [
                ("GPU clock (GT 2)", 850),
                ("requested GPU clock (GT 2)", 833),
                ("GPU clock (GT 10)", 500)
            ]
        );
    }

    #[test]
    fn known_media_gt_and_driver_targets_are_named_and_classified_separately() {
        let card = Fixture::new();
        card.write("device/device", "0x7d67");
        card.write("gt/gt0/rps_act_freq_mhz", "850");
        card.write("gt/gt0/rps_cur_freq_mhz", "900");
        card.write("gt/gt1/rps_act_freq_mhz", "500");
        card.write("gt/gt1/rps_cur_freq_mhz", "550");
        let readings = read(&card.0, Some("i915"));
        assert_eq!(
            values(&readings),
            [
                ("graphics clock", 850),
                ("requested graphics clock", 900),
                ("media clock", 500),
                ("requested media clock", 550),
            ]
        );
        assert!(!readings[0].is_diagnostic());
        assert!(readings[1].is_diagnostic());
        assert!(!readings[2].is_diagnostic());
        assert!(readings[3].is_diagnostic());
        assert_eq!(clock_label(Some(0x1234), 1), "GPU clock (GT 1)");
    }

    #[test]
    fn older_i915_cards_use_legacy_attributes_and_preserve_zero() {
        let card = Fixture::new();
        card.write("gt_act_freq_mhz", "0");
        card.write("gt_cur_freq_mhz", "550");
        assert_eq!(
            values(&read(&card.0, Some("i915"))),
            [("graphics clock", 0), ("requested graphics clock", 550)]
        );
    }

    #[test]
    fn xe_keeps_tiles_and_gts_distinct() {
        let card = Fixture::new();
        card.write("device/tile1/gt0/freq0/act_freq", "600");
        card.write("device/tile0/gt1/freq0/act_freq", "400");
        card.write("device/tile0/gt0/freq0/act_freq", "1200");
        card.write("device/tile0/gt0/freq0/cur_freq", "1300");
        card.write("device/tile0/gt0/freq0/max_freq", "2000");
        assert_eq!(
            values(&read(&card.0, Some("xe"))),
            [
                ("GPU clock (tile 0, GT 0)", 1200),
                ("requested GPU clock (tile 0, GT 0)", 1300),
                ("GPU clock (tile 0, GT 1)", 400),
                ("GPU clock (tile 1, GT 0)", 600)
            ]
        );
    }

    #[test]
    fn invalid_or_missing_actual_clocks_are_not_replaced_by_requests_or_aggregates() {
        let card = Fixture::new();
        card.write("gt/gt0/rps_act_freq_mhz", "-1");
        card.write("gt/gt0/rps_cur_freq_mhz", "600");
        card.write("gt/gt1/rps_act_freq_mhz", "not available");
        card.write("gt/gt2/rps_act_freq_mhz", "4294967296");
        card.write("gt_act_freq_mhz", "900");
        assert_eq!(
            values(&read(&card.0, Some("i915"))),
            [("requested graphics clock", 600)]
        );
        assert_eq!(read(&card.0, Some("xe")), []);
        assert_eq!(read(&card.0, None), []);
        assert_eq!(read(&card.0, Some("amdgpu")), []);
    }

    #[test]
    fn adapter_inventory_and_sensor_history_keep_clocks_alongside_hwmon() {
        let card = Fixture::new();
        card.write("device/vendor", "0x8086");
        card.write("device/device", "0x1234");
        std::os::unix::fs::symlink("/drivers/i915", card.0.join("device/driver")).unwrap();
        card.write("gt/gt0/rps_act_freq_mhz", "850");
        card.write("device/hwmon/hwmon0/name", "i915");
        card.write("device/hwmon/hwmon0/temp1_input", "45000");
        let adapter = super::super::Adapter::read(&card.0).unwrap();
        assert_eq!(adapter.sensors.len(), 2);
        assert_eq!(adapter.sensors[0].kind, crate::sensors::Kind::Temperature);
        let chips = super::super::tool_chips(&[adapter]);
        assert_eq!(chips.len(), 1);
        assert_eq!(chips[0].name, "i915");
        assert_eq!(values(&chips[0].readings), [("graphics clock", 850)]);
    }

    #[test]
    fn intel_clocks_reach_reports_and_recordings_with_stable_channels() {
        let card = Fixture::new();
        card.write("device/vendor", "0x8086");
        card.write("device/device", "0x1234");
        std::os::unix::fs::symlink("/drivers/xe", card.0.join("device/driver")).unwrap();
        card.write("device/tile0/gt0/freq0/act_freq", "850");
        card.write("device/tile0/gt0/freq0/cur_freq", "900");
        let mut adapter = super::super::Adapter::read(&card.0).unwrap();
        adapter.card = "card1".to_owned();
        let mut vitals = crate::telemetry::Sampler::default()
            .sample()
            .unwrap()
            .vitals;
        vitals.adapters = vec![adapter];
        vitals.chips = super::super::tool_chips(&vitals.adapters);
        let report = crate::report::Report::build(&vitals, &crate::cpu::Info::read(), &[]);
        let section = report
            .sections
            .iter()
            .find(|section| section.title == "Graphics sensors")
            .unwrap();
        assert_eq!(
            section.rows[0],
            ["card1", "GPU clock (tile 0, GT 0)", "850 MHz"]
        );
        assert!(!section.rows.iter().any(|row| row[1].contains("requested")));
        let diagnostic = report
            .sections
            .iter()
            .find(|section| section.title == "Graphics diagnostics")
            .unwrap();
        assert_eq!(
            diagnostic.rows[0],
            ["card1", "requested GPU clock (tile 0, GT 0)", "900 MHz"]
        );
        assert!(report.text().contains("850 MHz"));
        let mut recorder = crate::trace::Recorder::start(&vitals);
        vitals.adapters[0].sensors = vec![
            Reading::megahertz(CHIP, "requested GPU clock (tile 0, GT 0)", 1000).into_diagnostic(),
            Reading::megahertz(CHIP, "GPU clock (tile 0, GT 0)", 950),
        ];
        vitals.chips = super::super::tool_chips(&vitals.adapters);
        assert!(recorder.record(&vitals));
        let trace = recorder.finish();
        assert_eq!(trace.header.sensors.len(), 2);
        assert!(trace.header.sensors[0].id.contains("intel-drm-card1"));
        assert_eq!(trace.header.sensors[0].unit, "MHz");
        assert_eq!(trace.frames[0].sensors, [850.0, 900.0]);
        assert_eq!(trace.frames[1].sensors, [950.0, 1000.0]);
        let saved = serde_json::to_string(&trace).unwrap();
        let loaded: crate::trace::Trace = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded, trace);
    }

    #[test]
    #[ignore = "requires a live Intel GPU exposing clock telemetry"]
    fn live_intel_clocks() {
        let sample = crate::telemetry::Sampler::default().sample().unwrap();
        let adapters: Vec<_> = sample
            .vitals
            .adapters
            .iter()
            .filter(|adapter| adapter.vendor == super::super::Vendor::Intel)
            .collect();
        assert!(!adapters.is_empty(), "No Intel adapter found");
        for adapter in adapters {
            let clocks: Vec<_> = adapter
                .sensors
                .iter()
                .filter(|reading| reading.chip == CHIP)
                .collect();
            assert!(!clocks.is_empty(), "No Intel clocks on {}", adapter.card);
            for clock in clocks {
                println!("{}: {} = {} MHz", adapter.card, clock.label, clock.value());
                assert!(
                    sample
                        .vitals
                        .chips
                        .iter()
                        .any(|chip| chip.readings.contains(clock))
                );
            }
        }
    }
}
