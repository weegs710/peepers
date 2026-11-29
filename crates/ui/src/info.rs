use crate::theme::Element;
use crate::theme::styles;
use std::path::PathBuf;

use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, responsive, row, scrollable, space, table, text, text_input,
};
use iced::{Fill, Length, Task};
use peepers_core::cpu;
use peepers_core::report::{Report, Section};
use peepers_core::telemetry::Vitals;
use peepers_core::volumes;

use crate::notice::{self, Notice};
use crate::widgets::scrolling;
use crate::{blocking, storage};

#[derive(Debug, Clone)]
pub enum Message {
    Built(Box<Report>),
    Directory(String),
    Export,
    Exported(Result<PathBuf, String>),
    Dismiss,
}

#[derive(Debug)]
pub struct Info {
    report: Option<Report>,
    directory: String,
    notice: Option<Notice>,
}

impl Default for Info {
    fn default() -> Self {
        Self {
            report: None,
            directory: storage::default_folder(),
            notice: None,
        }
    }
}

impl Info {
    /// Gathers the report from what the machine reports right now.
    pub fn enter(latest: Option<&Vitals>) -> Task<Message> {
        latest.cloned().map_or_else(Task::none, |vitals| {
            blocking::run(move || {
                Box::new(Report::build(&vitals, &cpu::Info::read(), &volumes::read()))
            })
            .map(Message::Built)
        })
    }

    pub fn fading(&self) -> bool {
        notice::fading(self.notice.as_ref())
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Built(report) => self.report = Some(*report),
            Message::Directory(directory) => self.directory = directory,
            Message::Export => {
                if let Some(report) = &self.report {
                    let (text, directory) = (report.text(), PathBuf::from(&self.directory));
                    return blocking::run(move || {
                        storage::export(&directory, "system-information", &text)
                    })
                    .map(Message::Exported);
                }
            }
            Message::Exported(result) => {
                self.notice = Some(match result {
                    Ok(path) => Notice::success(format!("Saved {}", path.display())),
                    Err(error) => {
                        Notice::failure(format!("The report could not be saved: {error}"))
                    }
                });
            }
            Message::Dismiss => self.notice = None,
        }
        Task::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let Some(report) = &self.report else {
            return text("Collecting system information")
                .style(styles::text_secondary)
                .into();
        };
        let sections = report.sections.iter().map(section_view);
        let notice =
            notice::shown(self.notice.as_ref()).map(|notice| notice.view(Message::Dismiss));
        column![
            row![
                text("System information").size(24).style(styles::heading),
                space::horizontal(),
                text_input("Folder for the exported report", &self.directory)
                    .on_input(Message::Directory)
                    .width(360),
                button("Export").on_press(Message::Export),
            ]
            .spacing(12)
            .align_y(iced::Center),
        ]
        .extend(notice)
        .push(
            scrolling(column(sections).spacing(20))
                .width(Fill)
                .height(Fill),
        )
        .spacing(16)
        .padding(16)
        .into()
    }
}

/// Keep long device names, paths and addresses inside their own cells. Wide tables
/// scroll horizontally on small windows instead of squeezing their columns away.
fn section_view(section: &Section) -> Element<'_, Message> {
    let content: Element<'_, Message> = if section.rows.is_empty() {
        text("None reported").style(styles::text_secondary).into()
    } else {
        responsive(move |size| {
            let columns = section.columns.iter().enumerate().map(|(index, &heading)| {
                let numeric = matches!(
                    heading,
                    "Capacity" | "Used" | "Total" | "Upload" | "Download" | "Video memory"
                );
                let width = match heading {
                    "Property" => Length::Fixed(220.0),
                    "Value" => Fill,
                    "Mount point" | "Filesystem" => Length::Shrink,
                    "Model" | "Source" | "IP addresses" => Length::FillPortion(3),
                    "MAC address" => Length::Fixed(170.0),
                    _ if numeric => Length::Fixed(110.0),
                    _ => Length::FillPortion(1),
                };
                let alignment = if numeric { iced::Right } else { iced::Left };
                table::column(
                    text(heading)
                        .style(styles::table_heading)
                        .align_x(alignment),
                    move |cells: &Vec<String>| {
                        let cell = text(if cells[index].is_empty() {
                            "—"
                        } else {
                            &cells[index]
                        })
                        .wrapping(Wrapping::WordOrGlyph)
                        .align_x(alignment);
                        if heading == "Mount point" {
                            Element::from(container(cell).max_width(260))
                        } else {
                            cell.into()
                        }
                    },
                )
                .width(width)
                .align_x(alignment)
            });
            let minimum = if section.columns.len() > 4 {
                960.0
            } else {
                600.0
            };
            let table = table(columns, &section.rows).width(Fill).padding_y(6);
            if size.width < minimum {
                scrollable(container(table).width(minimum))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::default(),
                    ))
                    .spacing(6)
                    .into()
            } else {
                table.into()
            }
        })
        .height(Length::Shrink)
        .into()
    };
    column![
        text(section.title).size(20).style(styles::section_heading),
        content,
    ]
    .spacing(8)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use iced::Size;
    use iced_test::Simulator;

    fn fixture() -> Info {
        let rows = |values: &[&[&str]]| {
            values
                .iter()
                .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
                .collect()
        };
        Info {
            report: Some(Report {
                sections: vec![
                    Section {
                        title: "Storage",
                        columns: &["Device", "Model", "Type", "Capacity"],
                        rows: rows(&[&[
                            "nvme0n1",
                            "SAMSUNG MZAL81T0HFLB-00BL2",
                            "NVMe SSD",
                            "953.8 GiB",
                        ]]),
                    },
                    Section {
                        title: "Filesystems",
                        columns: &["Mount point", "Filesystem", "Source", "Used", "Total"],
                        rows: rows(&[
                            &["/", "zfs", "zpool/crypt/root", "2.1 GiB", "572.3 GiB"],
                            &[
                                "/home/test/Projects",
                                "zfs",
                                "zpool/crypt/home/test/Projects",
                                "8.6 GiB",
                                "578.8 GiB",
                            ],
                            &[
                                "/home/test/Downloads",
                                "zfs",
                                "zpool/crypt/home/test/Downloads",
                                "1.3 MiB",
                                "570.2 GiB",
                            ],
                            &["/tmp", "ext4", "/dev/zram1", "35.2 MiB", "11.1 GiB"],
                        ]),
                    },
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
                        rows: rows(&[&[
                            "wlo1",
                            "RTL8922AE 802.11be PCIe Wireless Network Adapter",
                            "02:00:00:00:00:01",
                            "192.0.2.17\n2001:db8:1234:5678:abcd:ef01:2345:6789\nfe80::1234:5678:abcd:ef01",
                            "439 B/s",
                            "382 B/s",
                        ]]),
                    },
                ],
            }),
            directory: "/tmp".to_owned(),
            ..Info::default()
        }
    }

    #[test]
    fn long_paths_wrap_without_overlapping_the_next_column_or_row() {
        let info = fixture();
        for width in [800.0, 1100.0, 1500.0] {
            let mut ui = Simulator::with_size(
                iced::Settings::default(),
                Size::new(width, 900.0),
                info.view(),
            );
            let mount = ui.find("/home/test/Projects").unwrap().bounds();
            let source = ui.find("zpool/crypt/home/test/Projects").unwrap().bounds();
            let next = ui.find("/home/test/Downloads").unwrap().bounds();
            assert!(mount.x + mount.width < source.x);
            assert!(mount.y + mount.height < next.y);
            assert!(source.y + source.height < next.y);
        }
    }

    #[test]
    #[ignore = "writes PNGs for visual review into PEEPERS_SHOTS"]
    fn render_info_tables() {
        let directory = std::env::var("PEEPERS_SHOTS").unwrap();
        let info = fixture();
        for width in [800_u16, 1100, 1500] {
            let mut ui = Simulator::with_size(
                iced::Settings::default(),
                Size::new(f32::from(width), 900.0),
                info.view(),
            );
            assert!(
                ui.snapshot(&Theme::Dark)
                    .unwrap()
                    .matches_image(format!("{directory}/Info-tables-{width}"))
                    .unwrap()
            );
        }
    }
}
