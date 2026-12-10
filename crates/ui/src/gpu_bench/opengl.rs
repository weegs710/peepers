//! Cards with no Vulkan driver. wgpu offers only the default `OpenGL` adapter and Mesa picks that
//! from `DRI_PRIME`, so peepers runs itself again with it set, once per card.
//! See: <https://docs.mesa3d.org/envvars.html#envvar-DRI_PRIME>

use std::process::Command;

use iced::wgpu::Backends;
use peepers_core::bench::Gpu;
use peepers_core::gpu::{Adapter, Vendor, open_slots};

/// The option the second copy of peepers is started with.
pub const FLAG: &str = "--opengl";
const NAME: &str = "name";
const RUN: &str = "run";

/// The driver's name for the card at `slot`, if `OpenGL` can test it.
pub(super) fn name(slot: &str) -> Result<String, String> {
    ask(NAME, slot)
}

pub(super) fn run(slot: &str) -> Result<Gpu, String> {
    serde_json::from_str(&ask(RUN, slot)?).map_err(|error| error.to_string())
}

fn ask(verb: &str, slot: &str) -> Result<String, String> {
    let output = Command::new("/proc/self/exe")
        .args([FLAG, verb, slot])
        .env(
            "DRI_PRIME",
            format!("pci-{}", slot.replace([':', '.'], "_")),
        )
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        // A driver that crashes says nothing.
        return Err(if said.is_empty() {
            format!("The OpenGL test of {slot} ended early: {}", output.status)
        } else {
            said
        });
    }
    // Drivers may print notes of their own first.
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .last()
        .map(str::to_owned)
        .ok_or_else(|| "OpenGL gave no answer".to_owned())
}

/// The second copy's side: prints what was asked about the card and returns the exit code.
#[must_use]
pub fn answer(verb: &str, slot: &str) -> i32 {
    match reply(verb, slot) {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

fn reply(verb: &str, slot: &str) -> Result<String, String> {
    let adapter = super::hardware(Backends::GL)
        .into_iter()
        .next()
        .ok_or("OpenGL offers no graphics adapter that can run the test")?;
    let info = adapter.get_info();
    let (device, queue) = super::open(&adapter)?;
    let card = Adapter::read_all()
        .into_iter()
        .find(|card| card.slot().as_deref() == Some(slot))
        .ok_or_else(|| format!("No graphics card at {slot}"))?;
    if !answered(slot, &open_slots(), card.vendor, info.vendor) {
        return Err(format!("OpenGL did not hand over the card at {slot}"));
    }
    match verb {
        NAME => Ok(info.name),
        RUN => serde_json::to_string(&super::measure(&info, &device, &queue)?)
            .map_err(|error| error.to_string()),
        _ => Err(format!("Unknown request {verb}")),
    }
}

/// Whether the adapter is the card asked for, as Mesa silently falls back to its default.
fn answered(slot: &str, opened: &[String], card: Vendor, reported: u32) -> bool {
    // Mesa names itself for some cards (nouveau, virgl), so only another maker's name is a mismatch.
    let another_maker = [Vendor::Amd, Vendor::Nvidia, Vendor::Intel]
        .into_iter()
        .any(|maker| maker != card && u32::from(maker.id()) == reported);
    opened.iter().any(|open| open == slot) && !another_maker
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adapter_counts_only_when_the_asked_card_was_opened() {
        let opened = ["0000:03:00.0".to_owned()];
        assert!(answered("0000:03:00.0", &opened, Vendor::Amd, 0x1002));
        assert!(!answered("0000:e8:00.0", &opened, Vendor::Amd, 0x1002));
    }

    #[test]
    fn another_makers_adapter_is_refused_and_mesas_own_name_is_not() {
        let opened = ["0000:01:00.0".to_owned()];
        assert!(!answered("0000:01:00.0", &opened, Vendor::Nvidia, 0x8086));
        assert!(answered("0000:01:00.0", &opened, Vendor::Nvidia, 0x1_0005));
    }
}
