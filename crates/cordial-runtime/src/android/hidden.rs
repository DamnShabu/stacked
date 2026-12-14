//! Hiding the window while the game keeps running, and showing it again.
//!
//! **Asked for by a launcher, not a person at the window.** A launcher running
//! several clients wants the ones nobody is watching out of the way -- off the
//! screen, off the taskbar -- without ending their sessions. `SIGUSR1` hides
//! the window and `SIGUSR2` shows it; both are idempotent, so a launcher that
//! lost track can always say what it wants rather than toggle and hope.
//!
//! Not the compositor's minimise. A client may only *ask* to be minimised
//! (`xdg_toplevel.set_minimized`), niri ignores the request outright, and
//! restoring is the compositor's call, not ours. Unmapping our own toplevel
//! works on every compositor and on X11, and it is ours to undo.
//!
//! On Wayland GTK owns the toplevel, and `gtk_widget_hide` on it keeps the
//! `wl_surface` -- GDK destroys only the xdg role and attaches a null buffer
//! (`gdk_wayland_surface_hide_surface`, GTK 4.22). That matters twice: the
//! engine's canvas is a subsurface of that `wl_surface`, so it is unmapped with
//! its parent and comes back with it; and `wayland::window_closed` reads the
//! surface going away as the window closing, which a hide therefore is not.
//!
//! While hidden, presents are paced to [`HIDDEN_FPS`], or to the launcher's
//! minimised cap when that is lower. Nothing is drawn to a
//! screen, but the engine would otherwise go on rendering at full rate for a
//! window nobody can see. The visibility the keepalive gate reads also says
//! "not visible", so the engine's own idle throttle is free to go lower still.
//!
//! The state is published as `<profile>/window-state`, `shown` or `hidden`,
//! for as long as the pump runs. A launcher started after a hide can tell which
//! windows it has to show again, and -- because `SIGUSR1`'s default action is
//! to terminate -- a launcher signals only a client that has the file: one
//! from a build before this would be killed outright instead of hidden.

use std::ffi::c_int;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// The present rate while hidden. Low enough to cost next to nothing, high
/// enough that the engine's per-frame work (scripts on `RenderStepped`, the
/// network tick it schedules alongside) keeps moving.
pub const HIDDEN_FPS: u64 = 10;

const SIGUSR1: c_int = 10;
const SIGUSR2: c_int = 12;

const NO_REQUEST: u8 = 0;
const HIDE: u8 = 1;
const SHOW: u8 = 2;

/// What the last signal asked for, until the pump acts on it. The only thing
/// the handler touches.
static REQUESTED: AtomicU8 = AtomicU8::new(NO_REQUEST);

/// Whether the window is hidden now, for the render thread's present pacing.
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// Present rate cap when the window is unfocused or minimised (fps, 0 = none).
static BACKGROUND_CAP_FPS: AtomicU64 = AtomicU64::new(0);

/// When the last paced present went out, in nanoseconds since [`epoch`].
static LAST_PRESENT_NS: AtomicU64 = AtomicU64::new(0);

extern "C" {
    fn signal(signum: c_int, handler: usize) -> usize;
}

extern "C" fn on_hide(_sig: c_int) {
    REQUESTED.store(HIDE, Ordering::Relaxed);
}

extern "C" fn on_show(_sig: c_int) {
    REQUESTED.store(SHOW, Ordering::Relaxed);
}

/// Take `SIGUSR1`/`SIGUSR2`, then say so with a `shown` state -- in that
/// order, so no launcher signals before the handlers are in.
///
/// Installed with the terminating handlers, after engine bring-up, for the
/// same reason they are: whatever the engine installed for these comes first
/// and is replaced here.
pub fn install() {
    // SAFETY: plain `extern "C" fn(c_int)` handlers that store one atomic.
    unsafe {
        signal(SIGUSR1, on_hide as *const () as usize);
        signal(SIGUSR2, on_show as *const () as usize);
    }
    publish(false);
}

/// Act on a pending hide or show. Called from the pump, on the thread that
/// owns the window.
pub fn apply() {
    let wanted = match REQUESTED.swap(NO_REQUEST, Ordering::Relaxed) {
        HIDE => true,
        SHOW => false,
        _ => return,
    };
    if HIDDEN.load(Ordering::Relaxed) == wanted {
        return;
    }
    super::backend_set_hidden(wanted);
    HIDDEN.store(wanted, Ordering::Relaxed);
    publish(wanted);
    println!("[android] window {}", if wanted { "hidden" } else { "shown" });
}

/// [`page_out_anon`] off the calling thread, once a window is out of sight
/// (minimised, or hidden by a launcher, which also reads as not visible):
/// it costs the game a hitch of a second or so as pages it still uses fault
/// back, which nobody sees while it is hidden or minimised. In a game on
/// 2.749 it took a client from 941 MB to about 400 MB, holding there at full
/// frame rate. `CORDIAL_NO_TRIM=1` turns it off.
pub fn trim_in_background(why: &'static str) {
    if std::env::var_os("CORDIAL_NO_TRIM").is_some() {
        return;
    }
    std::thread::spawn(move || {
        let (_, bytes) = page_out_anon();
        println!("[cordial] memory trim ({why}): paged out up to {} MiB", bytes >> 20);
    });
}

/// The trim for a window that is still on screen: `MADV_COLD` instead of
/// `MADV_PAGEOUT`. Paging a running game out to swap made it fault the pages
/// it still uses back in from disk while being played, the half-second-plus
/// stutters on a Steam Deck (Headcount #68). Cold pages stay resident and are
/// only the first to go if memory actually runs short, so RSS does not drop
/// until then, but nothing stalls.
pub fn cool_in_background(why: &'static str) {
    if std::env::var_os("CORDIAL_NO_TRIM").is_some() {
        return;
    }
    std::thread::spawn(move || {
        let (_, bytes) = advise_anon(libc::MADV_COLD);
        println!("[cordial] memory trim ({why}): marked up to {} MiB cold", bytes >> 20);
    });
}

/// Whether the window is hidden by request.
pub fn is_hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

/// Set the background present cap (frames per second, 0 = uncapped).
/// While the window is hidden via `SIGUSR1` the lower of it and
/// [`HIDDEN_FPS`] applies; see [`cap_fps`].
pub fn set_background_cap(fps: u64) {
    BACKGROUND_CAP_FPS.store(fps, Ordering::Relaxed);
}

/// The present cap in force now, in frames per second, 0 for none.
pub fn current_cap() -> u64 {
    cap_fps(HIDDEN.load(Ordering::Relaxed), BACKGROUND_CAP_FPS.load(Ordering::Relaxed))
}

/// The cap for a window that is or is not hidden, under a background cap.
///
/// Hidden used to mean exactly [`HIDDEN_FPS`], whatever the launcher asked for
/// a window out of sight, so a launcher's Hide drew ten frames a second where
/// minimising the same window drew the one it had asked for (Headcount #66). A
/// hidden window is also not visible, so the background cap is by then the
/// launcher's minimised one: the lower of the two wins, and [`HIDDEN_FPS`]
/// stays the ceiling when no cap was asked for.
fn cap_fps(hidden: bool, background: u64) -> u64 {
    match (hidden, background) {
        (true, 0) => HIDDEN_FPS,
        (true, b) => b.min(HIDDEN_FPS),
        (false, b) => b,
    }
}

/// When the next paced present may go, and the deadline to remember for it.
///
/// The deadline is remembered, not the moment the sleep returned. Measuring
/// from the wake-up added each sleep's overshoot and the rest of the frame to
/// every interval, so a 30 fps cap ran at 29.9 with a 33.4 ms median in a
/// user's log, and the error grew with the cap. A present that is already late
/// goes at once and starts a new cadence from now, so a stall is not repaid
/// with a burst.
fn next_slot(last: u64, now: u64, interval: u64) -> (u64, u64) {
    let due = last.saturating_add(interval);
    if last != 0 && now < due {
        (due - now, due)
    } else {
        (0, now)
    }
}

/// Hold a present back until the cap from [`current_cap`] allows it.
/// Runs on the engine's render thread, inside `vkQueuePresentKHR`; a shown,
/// focused window pays only relaxed loads.
pub fn pace_present() {
    let fps = current_cap();
    if fps == 0 {
        return;
    }
    let interval = 1_000_000_000 / fps;
    let now = epoch().elapsed().as_nanos() as u64;
    let (wait, slot) = next_slot(LAST_PRESENT_NS.load(Ordering::Relaxed), now, interval);
    if wait > 0 {
        std::thread::sleep(Duration::from_nanos(wait));
    }
    LAST_PRESENT_NS.store(slot, Ordering::Relaxed);
}

/// Remove the state on the way out: from here on the handlers are of no use,
/// and a launcher must not read the client as one it can hide.
pub fn clear_state() {
    let path = state_file();
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            eprintln!("[android] could not remove {}: {e}", path.display());
        }
        _ => {}
    }
}

fn publish(hidden: bool) {
    let path = state_file();
    let state: &[u8] = if hidden { b"hidden\n" } else { b"shown\n" };
    if let Err(e) = std::fs::write(&path, state) {
        eprintln!("[android] could not write {}: {e}", path.display());
    }
}

fn state_file() -> std::path::PathBuf {
    crate::profile::active().join("window-state")
}

fn epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// Ask the kernel to page out this process's private anonymous memory, the
/// way Windows' `EmptyWorkingSet` trims a minimised game. Pages still in use
/// fault back in from swap or zram; with no swap the kernel cannot evict
/// anonymous pages and this does nothing. Returns (regions, bytes) advised.
pub fn page_out_anon() -> (usize, usize) {
    advise_anon(libc::MADV_PAGEOUT)
}

fn advise_anon(advice: libc::c_int) -> (usize, usize) {
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else { return (0, 0) };
    let (mut regions, mut bytes) = (0, 0);
    for line in maps.lines() {
        let mut f = line.split_whitespace();
        let (Some(range), Some(perms)) = (f.next(), f.next()) else { continue };
        let path = f.nth(3).unwrap_or("");
        // Private writable anonymous memory and the brk heap; never stacks.
        if perms != "rw-p" || !(path.is_empty() || path == "[heap]") {
            continue;
        }
        let Some((a, b)) = range.split_once('-') else { continue };
        let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16)) else {
            continue;
        };
        // SAFETY: MADV_PAGEOUT and MADV_COLD only change residency, never
        // contents, of a range this process has mapped.
        if unsafe { libc::madvise(a as *mut libc::c_void, b - a, advice) } == 0 {
            regions += 1;
            bytes += b - a;
        }
    }
    (regions, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presents_are_paced_only_while_hidden() {
        // The two halves share the statics, so one test drives both in order.
        let t = Instant::now();
        for _ in 0..5 {
            pace_present();
        }
        assert!(t.elapsed() < Duration::from_millis(50), "shown: no pacing");

        HIDDEN.store(true, Ordering::Relaxed);
        let t = Instant::now();
        for _ in 0..4 {
            pace_present();
        }
        HIDDEN.store(false, Ordering::Relaxed);
        // The first may go at once; the next three wait an interval each.
        let floor = Duration::from_nanos(3 * 1_000_000_000 / HIDDEN_FPS);
        assert!(t.elapsed() >= floor, "hidden: {:?} < {floor:?}", t.elapsed());

        // Background cap paces when shown.
        set_background_cap(20);
        let t = Instant::now();
        for _ in 0..3 {
            pace_present();
        }
        set_background_cap(0);
        let bg_floor = Duration::from_nanos(2 * 1_000_000_000 / 20);
        assert!(t.elapsed() >= bg_floor, "background cap: {:?} < {bg_floor:?}", t.elapsed());
    }

    #[test]
    fn hidden_takes_the_lower_of_its_own_rate_and_the_launchers() {
        assert_eq!(cap_fps(false, 0), 0, "shown and focused: never paced");
        assert_eq!(cap_fps(false, 30), 30);
        assert_eq!(cap_fps(true, 0), HIDDEN_FPS);
        assert_eq!(cap_fps(true, 1), 1, "a launcher's minimised cap of 1 holds when hidden");
        assert_eq!(cap_fps(true, 30), HIDDEN_FPS, "never faster than HIDDEN_FPS while hidden");
    }

    #[test]
    fn the_cadence_does_not_drift_by_the_oversleep() {
        let interval = 1_000_000_000 / 30;
        // First present: nothing to wait for.
        assert_eq!(next_slot(0, 5, interval), (0, 5));
        // Early: wait out the remainder and remember the deadline itself.
        let (wait, slot) = next_slot(1_000, 1_000 + interval / 2, interval);
        assert_eq!((wait, slot), (interval - interval / 2, 1_000 + interval));
        // A thousand frames each woken 100 us late still end on the exact
        // cadence, because the next deadline is reckoned from the last one.
        let (mut last, mut now) = (1u64, 1u64);
        for _ in 0..1000 {
            let (wait, slot) = next_slot(last, now, interval);
            now += wait + 100_000;
            last = slot;
        }
        assert_eq!(last, 1 + 1000 * interval);
        // Late: go now and restart from here rather than bursting to catch up.
        assert_eq!(next_slot(1_000, 1_000 + 3 * interval, interval), (0, 1_000 + 3 * interval));
    }

    #[test]
    fn a_trim_keeps_memory_contents() {
        let data: Vec<u64> = (0..1_000_000).collect();
        let (regions, _) = page_out_anon();
        assert!(regions > 0, "no anonymous region was advised");
        assert!(data.iter().enumerate().all(|(i, &v)| v == i as u64));
    }
}
