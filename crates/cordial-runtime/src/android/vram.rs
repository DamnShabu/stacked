//! GPU memory accounting and system-RAM spill for `RBXCRASH: OutOfMemoryGraphics`.
//!
//! The Android engine budgets as if memory were shared; on Windows WDDM spills
//! excess allocations to system RAM, whereas Linux drivers return
//! `VK_ERROR_OUT_OF_DEVICE_MEMORY` and the engine aborts. When a `DEVICE_LOCAL`
//! allocation hits `-2`, this retries once in a compatible non-device-local type
//! and logs both counts and spills on the 30 s health line via [`summary`].

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

static HOST_ALLOCATE: AtomicUsize = AtomicUsize::new(0);
static HOST_FREE: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_BUFFER_REQS: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_IMAGE_REQS: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_BUFFER_REQS2: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_BUFFER_REQS2_KHR: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_IMAGE_REQS2: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_IMAGE_REQS2_KHR: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_DEVICE_BUFFER_REQS: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_DEVICE_BUFFER_REQS_KHR: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_DEVICE_IMAGE_REQS: AtomicUsize = AtomicUsize::new(0);
static HOST_GET_DEVICE_IMAGE_REQS_KHR: AtomicUsize = AtomicUsize::new(0);

static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static PEAK_BYTES: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static SPILLED: AtomicU64 = AtomicU64::new(0);
static SPILLED_BYTES: AtomicU64 = AtomicU64::new(0);
static SPILLED_STEP: AtomicU64 = AtomicU64::new(0);
static LARGEST: AtomicU64 = AtomicU64::new(0);
/// Intersection of every non-zero `memoryTypeBits` the engine has seen, so a
/// spilled allocation only picks a system-memory type valid for every resource.
static COMPATIBLE_BITS: AtomicU32 = AtomicU32::new(u32::MAX);
/// The engine's live bytes per heap, so a log says which pool fills.
static HEAP_LIVE: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
/// The last 512 MiB step [`vk_allocate_memory`] announced.
static STEP: AtomicU64 = AtomicU64::new(0);
/// Handle -> (size, heap), so a free can be subtracted. The engine
/// sub-allocates, so this sees hundreds of calls, not one per texture.
static SIZES: Mutex<Option<HashMap<u64, (u64, usize)>>> = Mutex::new(None);
const STEP_BYTES: u64 = 512 << 20;
const SPILL_STEP_BYTES: u64 = 256 << 20;

const MIB: u64 = 1 << 20;
const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: u32 = 0x1;
const VK_MEMORY_HEAP_DEVICE_LOCAL_BIT: u32 = 0x1;

struct MemoryLayout {
    types: Vec<(u32, u32)>,
    heap_flags: Vec<u32>,
}

static TYPE_CACHE: OnceLock<MemoryLayout> = OnceLock::new();

fn sizes_lock() -> MutexGuard<'static, Option<HashMap<u64, (u64, usize)>>> {
    // A panic inside an extern "C" hook would poison the mutex and abort the
    // game on the next allocation or health line if we unwrapped.
    SIZES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resolve and interpose memory allocation and requirements commands.
/// Returns `None` for any command `vram` does not track.
pub(super) fn interpose(
    bytes: &[u8],
    resolve: impl FnOnce() -> *mut c_void,
) -> Option<*mut c_void> {
    let (slot, hook): (&AtomicUsize, *mut c_void) = match bytes {
        b"vkAllocateMemory" => (&HOST_ALLOCATE, vk_allocate_memory as *const () as *mut c_void),
        b"vkFreeMemory" => (&HOST_FREE, vk_free_memory as *const () as *mut c_void),
        b"vkGetBufferMemoryRequirements" => (
            &HOST_GET_BUFFER_REQS,
            vk_get_buffer_memory_requirements as *const () as *mut c_void,
        ),
        b"vkGetImageMemoryRequirements" => (
            &HOST_GET_IMAGE_REQS,
            vk_get_image_memory_requirements as *const () as *mut c_void,
        ),
        b"vkGetBufferMemoryRequirements2" => (
            &HOST_GET_BUFFER_REQS2,
            vk_get_buffer_memory_requirements2 as *const () as *mut c_void,
        ),
        b"vkGetBufferMemoryRequirements2KHR" => (
            &HOST_GET_BUFFER_REQS2_KHR,
            vk_get_buffer_memory_requirements2_khr as *const () as *mut c_void,
        ),
        b"vkGetImageMemoryRequirements2" => (
            &HOST_GET_IMAGE_REQS2,
            vk_get_image_memory_requirements2 as *const () as *mut c_void,
        ),
        b"vkGetImageMemoryRequirements2KHR" => (
            &HOST_GET_IMAGE_REQS2_KHR,
            vk_get_image_memory_requirements2_khr as *const () as *mut c_void,
        ),
        b"vkGetDeviceBufferMemoryRequirements" => (
            &HOST_GET_DEVICE_BUFFER_REQS,
            vk_get_device_buffer_memory_requirements as *const () as *mut c_void,
        ),
        b"vkGetDeviceBufferMemoryRequirementsKHR" => (
            &HOST_GET_DEVICE_BUFFER_REQS_KHR,
            vk_get_device_buffer_memory_requirements_khr as *const () as *mut c_void,
        ),
        b"vkGetDeviceImageMemoryRequirements" => (
            &HOST_GET_DEVICE_IMAGE_REQS,
            vk_get_device_image_memory_requirements as *const () as *mut c_void,
        ),
        b"vkGetDeviceImageMemoryRequirementsKHR" => (
            &HOST_GET_DEVICE_IMAGE_REQS_KHR,
            vk_get_device_image_memory_requirements_khr as *const () as *mut c_void,
        ),
        _ => return None,
    };
    let host_fn = resolve();
    if host_fn.is_null() {
        return Some(std::ptr::null_mut());
    }
    slot.store(host_fn as usize, Relaxed);
    Some(hook)
}

#[repr(C, align(8))]
struct AllocInfo([u8; 32]);

fn record_alloc(handle: u64, size: u64, type_index: u32) {
    let heap = heap_of_type(type_index).map_or(16, |h| h as usize);
    sizes_lock()
        .get_or_insert_with(HashMap::new)
        .insert(handle, (size, heap));
    if let Some(h) = HEAP_LIVE.get(heap) {
        h.fetch_add(size, Relaxed);
    }
    LARGEST.fetch_max(size, Relaxed);
    let live = LIVE_BYTES.fetch_add(size, Relaxed) + size;
    PEAK_BYTES.fetch_max(live, Relaxed);
    // Growth between health lines, timestamped: once per new 512 MiB high.
    let step = live / STEP_BYTES;
    if step > 0 && STEP.fetch_max(step, Relaxed) < step {
        println!(
            "[android] vulkan: engine graphics memory passed {} MiB; {}",
            step * 512,
            summary(),
        );
    }
}

fn pick_fallback(
    types: &[(u32, u32)],
    heap_flags: &[u32],
    orig: u32,
    compatible: u32,
) -> Option<u32> {
    let &(orig_flags, orig_heap) = types.get(orig as usize)?;
    let orig_heap_flags = heap_flags.get(orig_heap as usize).copied()?;
    if orig_heap_flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT == 0 {
        return None;
    }
    let want = orig_flags & !VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT;
    for (idx, &(t_flags, t_heap)) in types.iter().enumerate() {
        if idx >= 32 {
            break;
        }
        let non_device_local = heap_flags
            .get(t_heap as usize)
            .is_some_and(|&hf| hf & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT == 0);
        if non_device_local && (t_flags & want == want) && (compatible & (1u32 << idx) != 0) {
            return Some(idx as u32);
        }
    }
    None
}

/// `VkMemoryAllocateInfo`: sType, pNext, then allocationSize at 16 and
/// memoryTypeIndex at 24.
extern "C" fn vk_allocate_memory(
    device: *mut c_void,
    info: *const u8,
    allocator: *const c_void,
    memory_out: *mut u64,
) -> i32 {
    let f = HOST_ALLOCATE.load(Relaxed);
    if f == 0 {
        return -3; // VK_ERROR_INITIALIZATION_FAILED
    }
    type Fn_ = extern "C" fn(*mut c_void, *const u8, *const c_void, *mut u64) -> i32;
    // SAFETY: resolved from the host loader for exactly vkAllocateMemory.
    let f: Fn_ = unsafe { std::mem::transmute(f) };
    let rc = f(device, info, allocator, memory_out);
    if info.is_null() || memory_out.is_null() {
        return rc;
    }
    // SAFETY: the caller's own `VkMemoryAllocateInfo`, read unaligned.
    let (size, type_index) = unsafe {
        (
            std::ptr::read_unaligned(info.add(16) as *const u64),
            std::ptr::read_unaligned(info.add(24) as *const u32),
        )
    };
    if rc == 0 {
        // SAFETY: the driver reported success, so the handle is written.
        let handle = unsafe { *memory_out };
        record_alloc(handle, size, type_index);
        return 0;
    }

    let mut fail_reason = String::new();
    if rc == -2 {
        if let Some(layout) = memory_layout() {
            if let Some(&(_, orig_heap)) = layout.types.get(type_index as usize) {
                let is_device_local = layout
                    .heap_flags
                    .get(orig_heap as usize)
                    .is_some_and(|&hf| hf & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT != 0);
                if is_device_local {
                    let compat = COMPATIBLE_BITS.load(Relaxed);
                    match pick_fallback(&layout.types, &layout.heap_flags, type_index, compat) {
                        Some(fallback) => {
                            let mut copy = AllocInfo([0; 32]);
                            // SAFETY: `info` is the caller's valid `VkMemoryAllocateInfo`
                            // (32 bytes covering sType, pNext, allocationSize, memoryTypeIndex).
                            unsafe {
                                std::ptr::copy_nonoverlapping(info, copy.0.as_mut_ptr(), 32);
                            }
                            copy.0[24..28].copy_from_slice(&fallback.to_ne_bytes());
                            let rc2 = f(device, copy.0.as_ptr(), allocator, memory_out);
                            if rc2 == 0 {
                                // SAFETY: the driver reported success, so the handle is written.
                                let handle = unsafe { *memory_out };
                                let prev = SPILLED.fetch_add(1, Relaxed);
                                let total = SPILLED_BYTES.fetch_add(size, Relaxed) + size;
                                record_alloc(handle, size, fallback);
                                let step = total / SPILL_STEP_BYTES;
                                let new_step =
                                    step > 0 && SPILLED_STEP.fetch_max(step, Relaxed) < step;
                                if prev == 0 || new_step {
                                    let fallback_heap = layout.types[fallback as usize].1;
                                    println!(
                                        "[android] vulkan: device memory full, spilled {size} bytes from type {type_index} (heap {orig_heap}) to type {fallback} (heap {fallback_heap}); {}",
                                        summary(),
                                    );
                                }
                                return 0;
                            }
                            fail_reason = format!("; retry in type {fallback} failed rc={rc2}");
                        }
                        None => {
                            fail_reason = String::from(
                                "; no system-memory type compatible with every resource seen",
                            );
                        }
                    }
                }
            }
        }
    }

    FAILED.fetch_add(1, Relaxed);
    println!(
        "[android] vulkan: vkAllocateMemory FAILED rc={rc} ({}) size={size} type={type_index}{}; {}{fail_reason}",
        match rc {
            -1 => "OUT_OF_HOST_MEMORY",
            -2 => "OUT_OF_DEVICE_MEMORY",
            -10 => "TOO_MANY_OBJECTS",
            _ => "other",
        },
        heap_of_type(type_index).map(|h| format!(" heap={h}")).unwrap_or_default(),
        summary(),
    );
    rc
}

extern "C" fn vk_free_memory(device: *mut c_void, memory: u64, allocator: *const c_void) {
    if let Some((size, heap)) = sizes_lock().as_mut().and_then(|m| m.remove(&memory)) {
        LIVE_BYTES.fetch_sub(size, Relaxed);
        if let Some(h) = HEAP_LIVE.get(heap) {
            h.fetch_sub(size, Relaxed);
        }
    }
    let f = HOST_FREE.load(Relaxed);
    if f != 0 {
        // SAFETY: resolved from the host loader for exactly vkFreeMemory.
        let f: extern "C" fn(*mut c_void, u64, *const c_void) = unsafe { std::mem::transmute(f) };
        f(device, memory, allocator);
    }
}

fn note_compatible_bits(out: *mut u8, offset: usize) {
    if out.is_null() {
        return;
    }
    // SAFETY: `out` is the caller's non-null `VkMemoryRequirements` (bits at 16)
    // or `VkMemoryRequirements2` (bits at 32), just populated by the host driver.
    let bits = unsafe { std::ptr::read_unaligned(out.add(offset) as *const u32) };
    if bits != 0 {
        COMPATIBLE_BITS.fetch_and(bits, Relaxed);
    }
}

fn mem_reqs(slot: &AtomicUsize, device: *mut c_void, handle: u64, out: *mut u8) {
    let f = slot.load(Relaxed);
    if f == 0 {
        return;
    }
    // SAFETY: resolved from the host loader for this vkGet*MemoryRequirements command.
    let f: extern "C" fn(*mut c_void, u64, *mut u8) = unsafe { std::mem::transmute(f) };
    f(device, handle, out);
    note_compatible_bits(out, 16);
}

fn mem_reqs2(slot: &AtomicUsize, device: *mut c_void, info: *const c_void, out: *mut u8) {
    let f = slot.load(Relaxed);
    if f == 0 {
        return;
    }
    // SAFETY: resolved from the host loader for this vkGet*MemoryRequirements2/Device* command.
    let f: extern "C" fn(*mut c_void, *const c_void, *mut u8) = unsafe { std::mem::transmute(f) };
    f(device, info, out);
    note_compatible_bits(out, 32);
}

extern "C" fn vk_get_buffer_memory_requirements(
    device: *mut c_void,
    buffer: u64,
    out: *mut u8,
) {
    mem_reqs(&HOST_GET_BUFFER_REQS, device, buffer, out);
}

extern "C" fn vk_get_image_memory_requirements(device: *mut c_void, image: u64, out: *mut u8) {
    mem_reqs(&HOST_GET_IMAGE_REQS, device, image, out);
}

extern "C" fn vk_get_buffer_memory_requirements2(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_BUFFER_REQS2, device, info, out);
}

extern "C" fn vk_get_buffer_memory_requirements2_khr(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_BUFFER_REQS2_KHR, device, info, out);
}

extern "C" fn vk_get_image_memory_requirements2(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_IMAGE_REQS2, device, info, out);
}

extern "C" fn vk_get_image_memory_requirements2_khr(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_IMAGE_REQS2_KHR, device, info, out);
}

extern "C" fn vk_get_device_buffer_memory_requirements(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_DEVICE_BUFFER_REQS, device, info, out);
}

extern "C" fn vk_get_device_buffer_memory_requirements_khr(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_DEVICE_BUFFER_REQS_KHR, device, info, out);
}

extern "C" fn vk_get_device_image_memory_requirements(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_DEVICE_IMAGE_REQS, device, info, out);
}

extern "C" fn vk_get_device_image_memory_requirements_khr(
    device: *mut c_void,
    info: *const c_void,
    out: *mut u8,
) {
    mem_reqs2(&HOST_GET_DEVICE_IMAGE_REQS_KHR, device, info, out);
}

/// `VkPhysicalDeviceMemoryProperties2` with a `VkPhysicalDeviceMemoryBudgetPropertiesEXT`
/// chained, laid out by hand: memoryProperties at 16 (types at 20, heap count at
/// 276, heaps of {size, flags} at 280), budget struct separately.
#[repr(C, align(8))]
struct Props2([u8; 536]);
#[repr(C, align(8))]
struct Budget([u8; 272]);

fn query() -> Option<(Box<Props2>, Box<Budget>)> {
    let (f, phys) = super::vulkan::instance_fn(c"vkGetPhysicalDeviceMemoryProperties2")?;
    let mut budget = Box::new(Budget([0; 272]));
    budget.0[..4].copy_from_slice(&1000237000u32.to_ne_bytes()); // MEMORY_BUDGET_PROPERTIES_EXT
    let mut props = Box::new(Props2([0; 536]));
    props.0[..4].copy_from_slice(&1000059006u32.to_ne_bytes()); // MEMORY_PROPERTIES_2
    props.0[8..16].copy_from_slice(&(budget.as_mut() as *mut Budget as usize).to_ne_bytes());
    // SAFETY: the host's vkGetPhysicalDeviceMemoryProperties2, with the engine's
    // physical device and a correctly typed chain. A driver without
    // VK_EXT_memory_budget leaves the budget zeroed.
    let f: extern "C" fn(*mut c_void, *mut Props2) = unsafe { std::mem::transmute(f) };
    f(phys, props.as_mut());
    Some((props, budget))
}

fn rd<T: Copy>(b: &[u8], at: usize) -> T {
    // SAFETY: `at` is within the fixed-size buffers above.
    unsafe { std::ptr::read_unaligned(b.as_ptr().add(at) as *const T) }
}

fn memory_layout() -> Option<&'static MemoryLayout> {
    if let Some(c) = TYPE_CACHE.get() {
        return Some(c);
    }
    let (p, _) = query()?;
    let type_count = rd::<u32>(&p.0, 16).min(32) as usize;
    let types = (0..type_count)
        .map(|i| (rd::<u32>(&p.0, 20 + i * 8), rd::<u32>(&p.0, 20 + i * 8 + 4)))
        .collect();
    let heap_count = rd::<u32>(&p.0, 276).min(16) as usize;
    let heap_flags = (0..heap_count)
        .map(|h| rd::<u32>(&p.0, 288 + h * 16))
        .collect();
    let _ = TYPE_CACHE.set(MemoryLayout { types, heap_flags });
    TYPE_CACHE.get()
}

fn heap_of_type(type_index: u32) -> Option<u32> {
    memory_layout()?
        .types
        .get(type_index as usize)
        .map(|&(_, heap)| heap)
}

/// `vram: engine 3812 MiB live (peak 3900) in 512 allocs, largest 64 MiB, 0 failed, 0 spilled (0 MiB); heap0 engine 3700, 3900/7800 MiB used/budget, size 8188 DEVICE_LOCAL; heap1 ...`
pub fn summary() -> String {
    let count = sizes_lock().as_ref().map_or(0, |m| m.len());
    let mut s = format!(
        "vram: engine {} MiB live (peak {}) in {count} allocs, largest {} MiB, {} failed, {} spilled ({} MiB)",
        LIVE_BYTES.load(Relaxed) / MIB,
        PEAK_BYTES.load(Relaxed) / MIB,
        LARGEST.load(Relaxed) / MIB,
        FAILED.load(Relaxed),
        SPILLED.load(Relaxed),
        SPILLED_BYTES.load(Relaxed) / MIB,
    );
    if let Some((p, b)) = query() {
        let heaps = rd::<u32>(&p.0, 276).min(16) as usize;
        for (h, heap_live) in HEAP_LIVE.iter().enumerate().take(heaps) {
            let size = rd::<u64>(&p.0, 280 + h * 16);
            let flags = rd::<u32>(&p.0, 288 + h * 16);
            let budget = rd::<u64>(&b.0, 16 + h * 8);
            let usage = rd::<u64>(&b.0, 144 + h * 8);
            s += &format!(
                "; heap{h} engine {}, {}/{} MiB used/budget, size {}{}",
                heap_live.load(Relaxed) / MIB,
                usage / MIB,
                budget / MIB,
                size / MIB,
                if flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT != 0 {
                    " DEVICE_LOCAL"
                } else {
                    ""
                },
            );
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::pick_fallback;

    #[test]
    fn layout_matches_the_specification() {
        // 4 + 32*8 types, 4 count, pad to 8, 16 heaps of 16 bytes.
        assert_eq!(16 + 4 + 32 * 8 + 4 + 16 * 16, 536);
        // sType+pad, pNext, then two arrays of 16 u64.
        assert_eq!(16 + 16 * 8 + 16 * 8, 272);
    }

    #[test]
    fn pick_fallback_selects_lowest_compatible_system_type() {
        let types = [(0, 1), (1, 0), (1, 0), (6, 1), (14, 1), (7, 0)];
        let heap_flags = [1, 0];
        assert_eq!(pick_fallback(&types, &heap_flags, 1, 0b111011), Some(0));
        assert_eq!(pick_fallback(&types, &heap_flags, 5, u32::MAX), Some(3));
        assert_eq!(pick_fallback(&types, &heap_flags, 1, 0b111010), Some(3));
        assert_eq!(pick_fallback(&types, &heap_flags, 1, 0b000110), None);
        assert_eq!(pick_fallback(&types, &heap_flags, 0, u32::MAX), None);
        assert_eq!(pick_fallback(&types, &heap_flags, 99, u32::MAX), None);
    }
}
