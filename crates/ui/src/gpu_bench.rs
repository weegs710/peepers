pub mod opengl;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use iced::futures::executor::block_on;
use iced::wgpu::{
    self, AdapterInfo, Backend, Backends, BindGroupDescriptor, BindGroupEntry, Buffer,
    BufferDescriptor, BufferUsages, CommandEncoderDescriptor, ComputePassDescriptor,
    ComputePipeline, ComputePipelineDescriptor, Device, DeviceDescriptor, DeviceType,
    DownlevelFlags, InstanceDescriptor, Limits, PollType, Queue, ShaderModuleDescriptor,
    ShaderSource,
};
use peepers_core::bench::{Gpu, GpuKind};
use peepers_core::gpu::Adapter;

use crate::graph::level;

/// How long each kernel runs on an adapter.
const PHASE: Duration = Duration::from_millis(1500);
const WORKGROUP: u32 = 256;
/// Rounds each invocation of the compute kernel loops, and the operations one round performs:
/// a fused multiply-add counts as two, the multiply and add after it as two more.
const ROUNDS: u64 = 4096;
const OPERATIONS_PER_ROUND: u64 = 4;
/// Rounds written out in each turn of the loop.
const UNROLL: u64 = 16;
/// Workgroups the compute kernel is dispatched over.
const COMPUTE_GROUPS: u32 = 4096;
/// Bytes in each buffer of the copy kernel, and the vectors of four floats that make them up.
const COPY_BYTES: u64 = 64 << 20;
const VECTOR_BYTES: u64 = 16;
const BATCH: usize = 8;

fn compute_source() -> String {
    // Vulkan adds a bounds counter to every turn, which a one-round body would mostly measure.
    let body =
        "a = fma(a, b, 0.5);\n        b = b * 0.9999 + 0.0001;\n        a = a * 0.5;\n        "
            .repeat(usize::try_from(UNROLL).unwrap_or(1));
    let turns = ROUNDS / UNROLL;
    format!(
        "
@group(0) @binding(0) var<storage, read_write> sink: array<f32>;

@compute @workgroup_size({WORKGROUP})
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    var a = f32(id.x) * 0.001 + 1.0;
    var b = 1.0001;
    for (var turn = 0u; turn < {turns}u; turn = turn + 1u) {{
        {body}
    }}
    sink[id.x] = a + b;
}}
"
    )
}

fn copy_source() -> String {
    format!(
        "
@group(0) @binding(0) var<storage, read> input: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> output: array<vec4<f32>>;

@compute @workgroup_size({WORKGROUP})
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    output[id.x] = input[id.x] + vec4<f32>(1.0);
}}
"
    )
}

/// A graphics adapter the benchmark can run on, named the way the graphics driver names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    pub kind: GpuKind,
    vendor: u32,
    device: u32,
    /// The `PCI` address to ask `OpenGL` for, when Vulkan offers nothing for the card.
    opengl: Option<String>,
}

/// What tells one physical adapter from another, which the PCI ids do and the name may not.
pub type Id = (u32, u32);

impl Candidate {
    #[must_use]
    pub fn id(&self) -> Id {
        (self.vendor, self.device)
    }

    fn of(info: &AdapterInfo) -> Self {
        Self {
            name: title(info),
            kind: kind(info),
            vendor: info.vendor,
            device: info.device,
            opengl: None,
        }
    }
}

/// The hardware adapters that can run the kernels, once each: software renderers are not what the
/// machine's GPU does, and a loader that lists one device through two driver manifests would
/// otherwise show it twice.
fn hardware(backends: Backends) -> Vec<wgpu::Adapter> {
    let mut seen = HashSet::new();
    wgpu::Instance::new(&InstanceDescriptor {
        backends,
        ..InstanceDescriptor::default()
    })
    .enumerate_adapters(backends)
    .into_iter()
    .filter(|adapter| {
        let info = adapter.get_info();
        let flags = adapter.get_downlevel_capabilities().flags;
        info.device_type != DeviceType::Cpu
            && flags.contains(DownlevelFlags::COMPUTE_SHADERS)
            && seen.insert((info.vendor, info.device))
    })
    .collect()
}

/// The adapters peepers opens itself: Vulkan's, or the default `OpenGL` one on a machine with no
/// Vulkan and no `PCI` card to ask for by address, such as an ARM board.
fn direct() -> Vec<wgpu::Adapter> {
    let vulkan = hardware(Backends::VULKAN);
    if vulkan.is_empty() && Adapter::read_all().is_empty() {
        hardware(Backends::GL)
    } else {
        vulkan
    }
}

fn kind(info: &AdapterInfo) -> GpuKind {
    // OpenGL does not say what an adapter is; wgpu guesses from its name.
    match info.device_type {
        _ if info.backend == Backend::Gl => GpuKind::Other,
        DeviceType::IntegratedGpu => GpuKind::Integrated,
        DeviceType::DiscreteGpu => GpuKind::Discrete,
        _ => GpuKind::Other,
    }
}

/// The cards no candidate stands for.
pub fn uncovered<'a>(adapters: &'a [Adapter], candidates: &[Candidate]) -> Vec<&'a Adapter> {
    adapters
        .iter()
        .filter(|adapter| {
            !candidates.iter().any(|candidate| {
                candidate.id() == (u32::from(adapter.vendor.id()), u32::from(adapter.device))
            })
        })
        .collect()
}

/// An `OpenGL` candidate for each card Vulkan misses and `OpenGL` can reach.
fn through_opengl(found: &[Candidate]) -> Vec<Candidate> {
    uncovered(&Adapter::read_all(), found)
        .into_iter()
        .filter_map(|card| {
            let slot = card.slot()?;
            Some(Candidate {
                name: format!("{} (OpenGL)", opengl::name(&slot).ok()?),
                kind: GpuKind::Other,
                vendor: u32::from(card.vendor.id()),
                device: u32::from(card.device),
                opengl: Some(slot),
            })
        })
        .collect()
}

#[must_use]
pub fn candidates() -> Vec<Candidate> {
    let mut found: Vec<_> = direct()
        .iter()
        .map(|adapter| Candidate::of(&adapter.get_info()))
        .collect();
    found.extend(through_opengl(&found));
    found
}

/// Benchmarks the hardware adapters whose ids are in `selected`, or all of them when it is `None`.
///
/// # Errors
///
/// Fails when none of them is available or one cannot be used.
pub fn run(selected: Option<&HashSet<Id>>) -> Result<Vec<Gpu>, String> {
    let chosen = |candidate: &Candidate| selected.is_none_or(|ids| ids.contains(&candidate.id()));
    let adapters = direct();
    let listed: Vec<_> = adapters
        .iter()
        .map(|adapter| Candidate::of(&adapter.get_info()))
        .collect();
    let in_process = adapters
        .iter()
        .zip(&listed)
        .filter(|(_, candidate)| chosen(candidate))
        .map(|(adapter, _)| {
            let (device, queue) = open(adapter)?;
            measure(&adapter.get_info(), &device, &queue)
        });
    let through_opengl = through_opengl(&listed)
        .into_iter()
        .filter(chosen)
        .filter_map(|candidate| candidate.opengl)
        .map(|slot| opengl::run(&slot));
    let results = in_process
        .chain(through_opengl)
        .collect::<Result<Vec<_>, String>>()?;
    if results.is_empty() {
        Err("None of the selected graphics adapters could be used".to_owned())
    } else {
        Ok(results)
    }
}

fn open(adapter: &wgpu::Adapter) -> Result<(Device, Queue), String> {
    // OpenGL cards often fall short of the default limits, which the kernels do not need.
    let required_limits = if adapter.get_info().backend == Backend::Gl {
        adapter.limits()
    } else {
        Limits::default()
    };
    block_on(adapter.request_device(&DeviceDescriptor {
        required_limits,
        ..DeviceDescriptor::default()
    }))
    .map_err(|error| format!("{}: {error}", adapter.get_info().name))
}

/// The driver's name for an adapter, marked when `OpenGL` is how it was reached.
fn title(info: &AdapterInfo) -> String {
    if info.backend == Backend::Gl {
        format!("{} (OpenGL)", info.name)
    } else {
        info.name.clone()
    }
}

fn measure(info: &AdapterInfo, device: &Device, queue: &Queue) -> Result<Gpu, String> {
    Ok(Gpu {
        adapter: title(info),
        kind: kind(info),
        gigaflops: compute(device, queue),
        bandwidth: copy(device, queue)?,
    })
}

/// Billions of single-precision operations per second.
fn compute(device: &Device, queue: &Queue) -> f32 {
    let invocations = u64::from(WORKGROUP) * u64::from(COMPUTE_GROUPS);
    let sink = buffer(device, invocations * 4);
    let pipeline = pipeline(device, &compute_source());
    let bind = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: sink.as_entire_binding(),
        }],
    });
    let (elapsed, dispatches) = time(device, queue, &pipeline, &bind, COMPUTE_GROUPS);
    level(invocations * ROUNDS * OPERATIONS_PER_ROUND * dispatches) / elapsed.as_secs_f32() / 1e9
}

fn copy(device: &Device, queue: &Queue) -> Result<u64, String> {
    let (source, target) = (buffer(device, COPY_BYTES), buffer(device, COPY_BYTES));
    let pipeline = pipeline(device, &copy_source());
    let bind = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: source.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: target.as_entire_binding(),
            },
        ],
    });
    let groups = u32::try_from(COPY_BYTES / VECTOR_BYTES / u64::from(WORKGROUP))
        .map_err(|error| error.to_string())?;
    let (elapsed, dispatches) = time(device, queue, &pipeline, &bind, groups);
    let moved = COPY_BYTES * 2 * dispatches;
    Ok(moved.saturating_mul(1000)
        / u64::try_from(elapsed.as_millis())
            .unwrap_or(u64::MAX)
            .max(1))
}

/// Dispatches in batches until [`PHASE`] has passed, returning the time and how many dispatches ran.
fn time(
    device: &Device,
    queue: &Queue,
    pipeline: &ComputePipeline,
    bind: &wgpu::BindGroup,
    groups: u32,
) -> (Duration, u64) {
    let (began, mut dispatches) = (Instant::now(), 0_u64);
    while began.elapsed() < PHASE {
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            for _ in 0..BATCH {
                pass.dispatch_workgroups(groups, 1, 1);
            }
        }
        queue.submit([encoder.finish()]);
        drop(device.poll(PollType::wait_indefinitely()));
        dispatches += BATCH as u64;
    }
    (began.elapsed(), dispatches)
}

fn buffer(device: &Device, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: None,
        size,
        usage: BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

fn pipeline(device: &Device, source: &str) -> ComputePipeline {
    let module = device.create_shader_module(ShaderModuleDescriptor {
        label: None,
        source: ShaderSource::Wgsl(source.into()),
    });
    device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use peepers_core::gpu::Vendor;

    fn card(name: &str, device: u16) -> Adapter {
        Adapter {
            card: name.to_owned(),
            vendor: Vendor::Amd,
            device,
            model: None,
            driver: None,
            primary: false,
            busy: None,
            vram: None,
            gtt: None,
            link_speed: None,
            link_width: None,
            sensors: Vec::new(),
        }
    }

    #[test]
    fn the_unrolled_loop_still_does_every_round() {
        let source = compute_source();
        let written = u64::try_from(source.matches("fma(").count()).unwrap();
        assert!(source.contains(&format!("turn < {}u", ROUNDS / UNROLL)));
        assert_eq!(written * (ROUNDS / UNROLL), ROUNDS);
    }

    #[test]
    fn only_the_cards_with_no_candidate_are_left_for_opengl() {
        let cards = [card("card0", 1), card("card1", 2)];
        let found = [Candidate {
            name: "One".to_owned(),
            kind: GpuKind::Discrete,
            vendor: 0x1002,
            device: 1,
            opengl: None,
        }];
        assert_eq!(uncovered(&cards, &found), [&cards[1]]);
        assert_eq!(uncovered(&cards, &[]), [&cards[0], &cards[1]]);
    }

    #[test]
    #[ignore = "needs a hardware graphics adapter"]
    fn every_selected_hardware_adapter_gets_a_score() {
        let everything: HashSet<_> = candidates().iter().map(Candidate::id).collect();
        let results = run(Some(&everything)).unwrap();
        let names: HashSet<_> = results.iter().map(|gpu| &gpu.adapter).collect();
        assert_eq!(
            names.len(),
            results.len(),
            "each adapter is benchmarked once"
        );
        assert!(
            results
                .iter()
                .all(|gpu| gpu.gigaflops > 0.0 && gpu.bandwidth > 0)
        );
    }
}
