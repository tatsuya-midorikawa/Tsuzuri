// Consolidated LLVM codegen, value layout, closures, tail calls, LTO, GPU, and traps integration suite.
#[path = "call_specialization.rs"]
mod call_specialization;
#[path = "closure_representation.rs"]
mod closure_representation;
pub(crate) mod common;
#[path = "cpu_dispatch.rs"]
mod cpu_dispatch;
#[path = "debug_info.rs"]
mod debug_info;
#[path = "direct_locals.rs"]
mod direct_locals;
#[path = "drop_plan.rs"]
mod drop_plan;
#[path = "gpu.rs"]
mod gpu;
#[path = "gpu_spirv.rs"]
mod gpu_spirv;
#[path = "gpu_vulkan_lowering.rs"]
mod gpu_vulkan_lowering;
#[path = "in_place_abi.rs"]
mod in_place_abi;
#[path = "llvm_handoff.rs"]
mod llvm_handoff;
#[path = "lto.rs"]
mod lto;
#[path = "multiversion.rs"]
mod multiversion;
#[path = "prebuilt_runtime.rs"]
mod prebuilt_runtime;
#[path = "simplify.rs"]
mod simplify;
#[path = "slot_forwarding.rs"]
mod slot_forwarding;
#[path = "specialization_report.rs"]
mod specialization_report;
#[path = "stack_frames.rs"]
mod stack_frames;
#[path = "tag_facts.rs"]
mod tag_facts;
#[path = "tail_recursion.rs"]
mod tail_recursion;
#[path = "targets.rs"]
mod targets;
#[path = "toolchain.rs"]
mod toolchain;
#[path = "trap_backtrace.rs"]
mod trap_backtrace;
#[path = "trap_locations.rs"]
mod trap_locations;
#[path = "value_layout.rs"]
mod value_layout;
