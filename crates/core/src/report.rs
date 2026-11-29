use std::fs;

use crate::cpu::{CacheKind, Info};
use crate::disk;
use crate::format::{bytes, frequency, rate, uptime};
use crate::network;
use crate::telemetry::Vitals;
use crate::volumes::Volume;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub title: &'static str,
    pub columns: &'static [&'static str],
    pub rows: Vec<Vec<String>>,
}

/// What this machine is, gathered for display and for saving as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub sections: Vec<Section>,
}

impl Report {
    #[must_use]
    pub fn build(vitals: &Vitals, cpu: &Info, volumes: &[Volume]) -> Self {
        Self {
            sections: vec![
                system(vitals),
                processor(cpu, vitals),
                memory(vitals),
                storage(vitals),
                filesystems(volumes),
                networking(vitals),
                graphics(vitals),
                graphics_sensors(vitals, false),
                graphics_sensors(vitals, true),
            ],
        }
    }

    /// The report as plain text, one titled block per section.
    #[must_use]
    pub fn text(&self) -> String {
        let blocks: Vec<String> = self
            .sections
            .iter()
            .map(|section| {
                let rows: Vec<Vec<String>> = std::iter::once(
                    section
                        .columns
                        .iter()
                        .map(|column| (*column).to_owned())
                        .collect(),
                )
                .chain(
                    section
                        .rows
                        .iter()
                        .map(|row| row.iter().map(|cell| cell.replace('\n', ", ")).collect()),
                )
                .collect();
                let widths: Vec<usize> = (0..section.columns.len())
                    .map(|index| {
                        rows.iter()
                            .map(|row| row[index].chars().count())
                            .max()
                            .unwrap_or(0)
                    })
                    .collect();
                let lines: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .zip(&widths)
                            .map(|(cell, width)| format!("{cell:<width$}"))
                            .collect::<Vec<_>>()
                            .join("  ")
                            .trim_end()
                            .to_owned()
                    })
                    .collect();
                format!("[{}]\n{}\n", section.title, lines.join("\n"))
            })
            .collect();
        format!("System information\n\n{}", blocks.join("\n"))
    }
}

fn row(key: &str, value: impl Into<String>) -> Vec<String> {
    vec![key.to_owned(), value.into()]
}

fn file(path: &str) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

/// The `PRETTY_NAME` of the distribution, from `os-release`.
fn distribution() -> Option<String> {
    fs::read_to_string("/etc/os-release")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("PRETTY_NAME=")
                .map(|name| name.trim_matches('"').to_owned())
        })
}

fn system(vitals: &Vitals) -> Section {
    Section {
        title: "System",
        columns: &["Property", "Value"],
        rows: vec![
            row("Host name", file("/proc/sys/kernel/hostname")),
            row("Operating system", distribution().unwrap_or_default()),
            row("Kernel", file("/proc/sys/kernel/osrelease")),
            row("Up time", uptime(vitals.uptime)),
            row(
                "Load average",
                format!(
                    "{:.2} {:.2} {:.2}",
                    vitals.load.one, vitals.load.five, vitals.load.fifteen
                ),
            ),
        ],
    }
}

fn processor(cpu: &Info, vitals: &Vitals) -> Section {
    let mut rows = vec![
        row("Model", cpu.model.clone().unwrap_or_default()),
        row("Sockets", cpu.packages.to_string()),
        row("Cores", cpu.cores.to_string()),
        row("Logical processors", vitals.cpu.cores.len().to_string()),
        row("NUMA nodes", cpu.numa_nodes.to_string()),
        row(
            "Virtualization",
            cpu.virtualization.unwrap_or("not supported"),
        ),
    ];
    rows.extend(cpu.max_khz.map(|khz| row("Maximum speed", frequency(khz))));
    for cache in &cpu.caches {
        let kind = match cache.kind {
            CacheKind::Data => " data",
            CacheKind::Instruction => " instruction",
            CacheKind::Unified => "",
        };
        rows.push(row(
            &format!("L{}{kind} cache", cache.level),
            format!("{} x {}", cache.instances, bytes(cache.size)),
        ));
    }
    rows.extend(
        cpu.governor
            .as_ref()
            .map(|governor| row("Governor", governor.clone())),
    );
    Section {
        title: "Processor",
        columns: &["Property", "Value"],
        rows,
    }
}

fn memory(vitals: &Vitals) -> Section {
    let memory = &vitals.memory;
    Section {
        title: "Memory",
        columns: &["Property", "Value"],
        rows: vec![
            row("Installed", bytes(memory.total)),
            row("Available", bytes(memory.available)),
            row("Swap", bytes(memory.swap_total)),
        ],
    }
}

fn storage(vitals: &Vitals) -> Section {
    Section {
        title: "Storage",
        columns: &["Device", "Model", "Type", "Capacity"],
        rows: vitals
            .disks
            .iter()
            .map(|disk| {
                let kind = match disk.kind {
                    disk::Kind::Nvme => "NVMe SSD",
                    disk::Kind::Ssd => "SSD",
                    disk::Kind::Hdd => "Hard disk",
                };
                vec![
                    disk.name.clone(),
                    disk.model.clone().unwrap_or_default(),
                    kind.to_owned(),
                    bytes(disk.size),
                ]
            })
            .collect(),
    }
}

fn filesystems(volumes: &[Volume]) -> Section {
    Section {
        title: "Filesystems",
        columns: &["Mount point", "Filesystem", "Source", "Used", "Total"],
        rows: volumes
            .iter()
            .map(|volume| {
                vec![
                    volume.mount.display().to_string(),
                    volume.filesystem.clone(),
                    volume.source.clone(),
                    bytes(volume.used()),
                    bytes(volume.total),
                ]
            })
            .collect(),
    }
}

fn networking(vitals: &Vitals) -> Section {
    let rows = vitals
        .interfaces
        .iter()
        .filter(|interface| {
            matches!(
                interface.kind,
                network::Kind::Ethernet | network::Kind::Wireless
            )
        })
        .map(|interface| {
            let addresses: Vec<String> = interface
                .ipv4
                .iter()
                .map(ToString::to_string)
                .chain(interface.ipv6.iter().map(ToString::to_string))
                .collect();
            vec![
                interface.name.clone(),
                interface.model.clone().unwrap_or_default(),
                interface.mac.clone().unwrap_or_default(),
                addresses.join("\n"),
                rate(interface.send_per_second),
                rate(interface.receive_per_second),
            ]
        })
        .collect();
    Section {
        title: "Network",
        columns: &[
            "Interface",
            "Model",
            "MAC address",
            "IP addresses",
            "Upload",
            "Download",
        ],
        rows,
    }
}

fn graphics(vitals: &Vitals) -> Section {
    let rows = vitals
        .adapters
        .iter()
        .map(|adapter| {
            vec![
                adapter.card.clone(),
                adapter
                    .model
                    .clone()
                    .unwrap_or_else(|| format!("{:04x}", adapter.device)),
                adapter.driver.clone().unwrap_or_default(),
                adapter
                    .vram
                    .map_or_else(String::new, |pool| bytes(pool.total)),
            ]
        })
        .collect();
    Section {
        title: "Graphics",
        columns: &["Device", "Model", "Driver", "Video memory"],
        rows,
    }
}

fn graphics_sensors(vitals: &Vitals, diagnostics: bool) -> Section {
    use crate::sensors::Kind;

    Section {
        title: if diagnostics {
            "Graphics diagnostics"
        } else {
            "Graphics sensors"
        },
        columns: &["Device", "Sensor", "Value"],
        rows: vitals
            .adapters
            .iter()
            .flat_map(|adapter| {
                adapter
                    .sensors
                    .iter()
                    .filter(|reading| reading.is_diagnostic() == diagnostics)
                    .map(|reading| {
                        let value = reading.value();
                        let unit = reading.kind.unit();
                        let value = match reading.kind {
                            Kind::Power | Kind::Voltage | Kind::Current => {
                                format!("{value:.2} {unit}")
                            }
                            _ => format!("{value:.0} {unit}"),
                        };
                        vec![adapter.card.clone(), reading.label.clone(), value]
                    })
                    .chain(
                        adapter
                            .unavailable_sensors()
                            .into_iter()
                            .filter(|_| !diagnostics)
                            .map(|label| {
                                vec![
                                    adapter.card.clone(),
                                    label.to_owned(),
                                    "Not reported".to_owned(),
                                ]
                            }),
                    )
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::Sampler;
    use crate::volumes;

    fn report() -> Report {
        let vitals = Sampler::default().sample().unwrap().vitals;
        Report::build(&vitals, &Info::read(), &volumes::read())
    }

    #[test]
    fn every_section_is_present_and_titled() {
        for section in report().sections {
            assert!(
                section
                    .rows
                    .iter()
                    .all(|row| row.len() == section.columns.len())
            );
        }
        let titles: Vec<_> = report()
            .sections
            .iter()
            .map(|section| section.title)
            .collect();
        assert_eq!(
            titles,
            [
                "System",
                "Processor",
                "Memory",
                "Storage",
                "Filesystems",
                "Network",
                "Graphics",
                "Graphics sensors",
                "Graphics diagnostics"
            ]
        );
    }

    #[test]
    fn the_text_aligns_each_section_and_names_the_machine() {
        let text = report().text();
        assert!(text.starts_with("System information\n\n[System]\n"));
        assert!(text.contains("\n[Processor]\n"));
        assert!(text.contains(&file("/proc/sys/kernel/hostname")));
    }

    #[test]
    fn this_machine_reports_its_memory_and_a_disk() {
        let report = report();
        assert!(
            report.sections[2]
                .rows
                .iter()
                .any(|row| row[0] == "Installed" && !row[1].is_empty())
        );
        assert_ne!(report.sections[3].rows.len(), 0);
    }

    #[test]
    fn filesystems_keep_paths_and_sizes_in_separate_columns() {
        let section = filesystems(&[Volume {
            source: "zpool/crypt/home/test/Projects".to_owned(),
            mount: "/home/test/Projects".into(),
            filesystem: "zfs".to_owned(),
            total: 10 * 1024 * 1024,
            available: 6 * 1024 * 1024,
        }]);
        assert_eq!(
            section.columns,
            ["Mount point", "Filesystem", "Source", "Used", "Total"]
        );
        assert_eq!(
            section.rows[0],
            [
                "/home/test/Projects",
                "zfs",
                "zpool/crypt/home/test/Projects",
                "4.0 MiB",
                "10.0 MiB"
            ]
        );
    }

    #[test]
    fn exported_tables_align_headers_and_keep_all_addresses_on_the_interface_row() {
        let report = Report {
            sections: vec![Section {
                title: "Network",
                columns: &["Interface", "IP addresses"],
                rows: vec![vec!["wlo1".to_owned(), "192.0.2.1\n2001:db8::1".to_owned()]],
            }],
        };
        assert_eq!(
            report.text(),
            "System information\n\n[Network]\nInterface  IP addresses\nwlo1       192.0.2.1, 2001:db8::1\n"
        );
    }
}
