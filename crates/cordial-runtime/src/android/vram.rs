//! What the engine holds in GPU memory, for `RBXCRASH: OutOfMemoryGraphics`.
//!
//! `vkAllocateMemory` and `vkFreeMemory` are forwarded unchanged and only
//! counted, so a user's log can say whether the engine really filled the card
//! (live bytes climbing to the heap size), was refused early by its own budget
//! (no failed call here), or hit a driver limit (a failed call well below the
//! heap). The 30 s health line carries [`summary`]; a failed call prints at once.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

pub(super) static HOST_ALLOCATE: AtomicUsize = AtomicUsize::new(0);
pub(super) static HOST_FREE: AtomicUsize = AtomicUsize::new(0);

static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static PEAK_BYTES: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static LARGEST: AtomicU64 = AtomicU64::new(0);
/// The engine's live bytes per heap, so a log says which pool fills.
static HEAP_LIVE: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
/// The last 512 MiB step [`vk_allocate_memory`] announced.
static STEP: AtomicU64 = AtomicU64::new(0);
/// Handle -> (size, heap), so a free can be subtracted. The engine
/// sub-allocates, so this sees hundreds of calls, not one per texture.
static SIZES: Mutex<Option<HashMap<u64, (u64, usize)>>> = Mutex::new(None);
const STEP_BYTES: u64 = 512 << 20;

const MIB: u64 = 1 << 20;

/// `VkMemoryAllocateInfo`: sType, pNext, then allocationSize at 16 and
/// memoryTypeIndex at 24.
pub(super) extern "C" fn vk_allocate_memory(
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
        let heap = heap_of_type(type_index).map_or(16, |h| h as usize);
        SIZES.lock().unwrap().get_or_insert_with(HashMap::new).insert(handle, (size, heap));
        if let Some(h) = HEAP_LIVE.get(heap) {
            h.fetch_add(size, Relaxed);
        }
        LARGEST.fetch_max(size, Relaxed);
        let live = LIVE_BYTES.fetch_add(size, Relaxed) + size;
        PEAK_BYTES.fetch_max(live, Relaxed);
        // Growth between health lines, timestamped: once per new 512 MiB high.
        let step = live / STEP_BYTES;
        if step > 0 && STEP.fetch_max(step, Relaxed) < step {
            println!("[android] vulkan: engine graphics memory passed {} MiB; {}", step * 512, summary());
        }
    } else {
        FAILED.fetch_add(1, Relaxed);
        println!(
            "[android] vulkan: vkAllocateMemory FAILED rc={rc} ({}) size={size} type={type_index}{}; {}",
            match rc {
                -1 => "OUT_OF_HOST_MEMORY",
                -2 => "OUT_OF_DEVICE_MEMORY",
                -10 => "TOO_MANY_OBJECTS",
                _ => "other",
            },
            heap_of_type(type_index).map(|h| format!(" heap={h}")).unwrap_or_default(),
            summary(),
        );
    }
    rc
}

pub(super) extern "C" fn vk_free_memory(device: *mut c_void, memory: u64, allocator: *const c_void) {
    if let Some((size, heap)) = SIZES.lock().unwrap().as_mut().and_then(|m| m.remove(&memory)) {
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

fn heap_of_type(type_index: u32) -> Option<u32> {
    let (p, _) = query()?;
    (type_index < 32).then(|| rd::<u32>(&p.0, 20 + type_index as usize * 8 + 4))
}

/// `vram: engine 3812 MiB live (peak 3900) in 512 allocs, largest 64 MiB, 0 failed; heap0 engine 3700, 3900/7800 MiB used/budget, size 8188 DEVICE_LOCAL; heap1 ...`
pub fn summary() -> String {
    let count = SIZES.lock().unwrap().as_ref().map_or(0, |m| m.len());
    let mut s = format!(
        "vram: engine {} MiB live (peak {}) in {count} allocs, largest {} MiB, {} failed",
        LIVE_BYTES.load(Relaxed) / MIB,
        PEAK_BYTES.load(Relaxed) / MIB,
        LARGEST.load(Relaxed) / MIB,
        FAILED.load(Relaxed),
    );
    if let Some((p, b)) = query() {
        let heaps = rd::<u32>(&p.0, 276).min(16) as usize;
        for h in 0..heaps {
            let size = rd::<u64>(&p.0, 280 + h * 16);
            let flags = rd::<u32>(&p.0, 288 + h * 16);
            let budget = rd::<u64>(&b.0, 16 + h * 8);
            let usage = rd::<u64>(&b.0, 144 + h * 8);
            s += &format!(
                "; heap{h} engine {}, {}/{} MiB used/budget, size {}{}",
                HEAP_LIVE[h].load(Relaxed) / MIB,
                usage / MIB,
                budget / MIB,
                size / MIB,
                if flags & 1 != 0 { " DEVICE_LOCAL" } else { "" },
            );
        }
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout_matches_the_specification() {
        // 4 + 32*8 types, 4 count, pad to 8, 16 heaps of 16 bytes.
        assert_eq!(16 + 4 + 32 * 8 + 4 + 16 * 16, 536);
        // sType+pad, pNext, then two arrays of 16 u64.
        assert_eq!(16 + 16 * 8 + 16 * 8, 272);
    }
}
