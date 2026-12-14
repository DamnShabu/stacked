//! Which Roblox engine is on this disk, read out of `libroblox.so`.
//!
//! This is the half of "is there an update" that used to be missing. The other
//! operand — what Roblox has published — [`changelog`](crate::changelog) has
//! answered all along, because the release notes are titled by the engine
//! major. What nothing could answer was *which engine is here*, so the updater
//! compared a known number against `None` and reported that it could not tell.
//! [`cache::recorded_version`](crate::cache::recorded_version) only knows a
//! version for a build Cordial fetched itself, and until this crate could fetch
//! one it knew nothing at all.
//!
//! The engine has always known. It stamps its version on every log file it
//! writes, and the string is in the binary as an ASCII literal.
//!
//! ## This is a string search, not disassembly
//!
//! AGENTS.md draws that line and this stays the right side of it: the scan
//! reads a literal, the same thing `strings` prints, and takes away nothing
//! about how the engine works. It moved here from `cordial-runtime`'s
//! `load.rs`, which is a binary and therefore could not be called by the
//! updater — the value it produced was already being set into
//! `CORDIAL_ENGINE_VERSION` for the user agent, so the number was reachable by
//! the engine and by nothing else.
//!
//! That function's history is the reason for the `None`s below. It was a
//! hardcoded `"2.732.0.1043"` with a comment claiming it was the engine's own
//! answer, while the engine in the APK was 2.730.0.790 — so Cordial told the
//! server one version and the client was another, and nothing caught it across
//! an APK update. Returning `None` when the shape is not unique is the point:
//! skipping the claim is honest and inventing one is what caused that.
//!
//! ## Measured on the build in this cache, 2026-08-20
//!
//! ```text
//! maximal runs of [0-9.] in libroblox.so, 9..=20 characters, four numeric
//! parts, first part 2:  ["2.734.0.917"]
//! ```
//!
//! Exactly one, which is what the uniqueness rule needs. The near misses are
//! what make the rule earn its place: the same binary carries `2.16.840.1.101.3.4.2.1`
//! and friends, and every one of them is either longer than the cap or not four
//! parts once the *whole* run is taken rather than a substring of it. Matching
//! inside a longer run is the mistake — a regexp for the four-part shape finds
//! nine candidates in this file and this scan finds one.
//!
//! ## Streaming, because the engine is 117 MB
//!
//! `load.rs` read the whole object into a `Vec`. It could afford to: it was
//! about to map the thing anyway. The updater is a background thread on a
//! launcher window, so this reads in blocks and carries the digit run across
//! the boundary.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The engine object, and the name of the file inside a lib directory.
pub const LIBRARY: &str = "libroblox.so";

/// How much of a digit run is worth keeping. Longer than the longest version
/// this shape can express, so a run that reaches it is already not one.
const MAX_RUN: usize = 20;
const MIN_RUN: usize = 9;

/// The version of the engine extracted into `lib_dir`, if it can be read.
///
/// **Answered from a stamp file when the engine has not changed, because the
/// scan is 8.8% of Cordial's startup CPU.** Measured with `perf` on
/// 2026-09-01: `version_of` and `version_in_run` together were the largest
/// named cost in Cordial's own code during startup, larger than the looper,
/// and more than half of everything attributed to `cordial-run`. The client
/// calls this once per launch through `load.rs`'s `engine_version` to tell the
/// server which build it is, so every launch walked 118 MB looking for a
/// string that only changes when the APK does.
///
/// The scan has no early exit by design -- it must reach EOF to notice a
/// second differing candidate -- so it cannot be made cheap, only skipped.
/// `diagnostics.rs` already declined to show an `Engine` line for this reason,
/// on the grounds that "a diagnostics command that takes several seconds is
/// one people stop running"; the cost was understood there and unmeasured
/// here.
///
/// Keyed on the library's length and modification time. That is the pair every
/// build tool uses for the same job, and the failure it admits -- a file
/// replaced within the same timestamp granularity and at exactly the same
/// length -- would be a Roblox build byte-identical in size to the one it
/// replaced, extracted inside the same nanosecond. A wrong answer there is a
/// stale version string, which is the bug this function's caller was written
/// to fix, so [`version_of`] stays available for anything that must not guess.
pub fn installed_version(lib_dir: &Path) -> Option<String> {
    let library = lib_dir.join(LIBRARY);
    let stamp = stamp_of(&library);
    if let Some(stamp) = &stamp {
        if let Some(cached) = cached_version(lib_dir, stamp) {
            // An empty record is a remembered "the shape was not unique here".
            // Kept, because rescanning 118 MB every launch to reach the same
            // answer is the case this exists to avoid.
            return if cached.is_empty() {
                None
            } else {
                Some(cached)
            };
        }
    }
    let found = version_of(&library);
    if let Some(stamp) = &stamp {
        remember(lib_dir, stamp, found.as_deref().unwrap_or(""));
    }
    found
}

/// The stamp file's name. Beside the engine, because that is the directory
/// that is rewritten whenever the engine is.
const VERSION_STAMP: &str = ".cordial-engine-version";

/// `<len> <mtime_nanos>` for the library, or `None` if it cannot be read.
fn stamp_of(library: &Path) -> Option<String> {
    let meta = std::fs::metadata(library).ok()?;
    let modified = meta.modified().ok()?;
    let nanos = modified
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(format!("{} {}", meta.len(), nanos))
}

/// The remembered version for this stamp, if the stamp still matches.
fn cached_version(lib_dir: &Path, stamp: &str) -> Option<String> {
    let text = std::fs::read_to_string(lib_dir.join(VERSION_STAMP)).ok()?;
    // `<stamp>\n<version>`, and the version may be empty.
    let (recorded, version) = text.split_once('\n')?;
    (recorded == stamp).then(|| version.trim_end().to_string())
}

/// Record the answer. Best effort: a read-only lib directory is a slow launch,
/// not a broken one, so a failure here is not reported and not an error.
fn remember(lib_dir: &Path, stamp: &str, version: &str) {
    let path = lib_dir.join(VERSION_STAMP);
    let tmp = path.with_extension("new");
    // Written and renamed like every other document this project keeps, so a
    // process killed mid-write leaves the old stamp rather than a torn one
    // that would be read back as a version.
    if std::fs::write(&tmp, format!("{stamp}\n{version}\n")).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Whether there is an engine in `lib_dir` at all.
pub fn present(lib_dir: &Path) -> bool {
    lib_dir.join(LIBRARY).is_file()
}

/// The path of the engine in `lib_dir`, whether or not it exists.
pub fn library_in(lib_dir: &Path) -> PathBuf {
    lib_dir.join(LIBRARY)
}

/// The version literal in one `libroblox.so`.
pub fn version_of(library: &Path) -> Option<String> {
    let file = std::fs::File::open(library).ok()?;
    scan(file)
}

#[inline]
fn is_run_char(b: u8) -> bool {
    b.is_ascii_digit() || b == b'.'
}

/// The scan itself, over anything readable.
///
/// Separate from the file so the rules can be tested against bytes rather than
/// against a Roblox binary. Nothing in this repository may hold one — ADR-015
/// and the README's rule about never committing a Roblox byte — so a test
/// fixture here is a handful of ASCII this crate wrote itself, and the real
/// build is measured by the probe instead.
pub fn scan<R: Read>(mut source: R) -> Option<String> {
    let mut found: Option<String> = None;
    let mut buf = vec![0u8; 256 * 1024];
    let mut filled = 0usize;
    let mut prev_is_run_char = false;

    loop {
        let eof = loop {
            match source.read(&mut buf[filled..]) {
                Ok(0) => break true,
                Ok(n) => {
                    filled += n;
                    if filled == buf.len() {
                        break false;
                    }
                }
                // A read error part way through is not "no version": it is not
                // knowing, which is the same answer and reached honestly.
                Err(_) => return None,
            }
        };

        let limit = if eof {
            filled
        } else {
            filled.saturating_sub(MAX_RUN + 1)
        };
        let mut pos = 0usize;

        while pos < limit {
            // Every valid version starts with "2.", so skip 8-byte words with no '2'.
            while pos + 8 <= limit {
                let word = u64::from_ne_bytes(buf[pos..pos + 8].try_into().unwrap());
                let mask = word ^ (0x0101_0101_0101_0101u64 * (b'2' as u64));
                if (mask.wrapping_sub(0x0101_0101_0101_0101u64) & !mask & 0x8080_8080_8080_8080u64)
                    == 0
                {
                    pos += 8;
                    continue;
                }
                break;
            }
            if pos >= limit {
                break;
            }
            if buf[pos] == b'2' && pos + 1 < filled && buf[pos + 1] == b'.' {
                let preceded = if pos > 0 {
                    is_run_char(buf[pos - 1])
                } else {
                    prev_is_run_char
                };
                if !preceded {
                    let max_end = filled.min(pos + MAX_RUN + 1);
                    let mut end = pos + 2;
                    while end < max_end && is_run_char(buf[end]) {
                        end += 1;
                    }
                    if end - pos <= MAX_RUN {
                        if let Some(candidate) = version_in_run(&buf[pos..end]) {
                            match &found {
                                // Two distinct candidates means the shape is not unique
                                // in this build and the assumption behind reading it
                                // has stopped holding. Say nothing rather than pick.
                                Some(previous) if *previous != candidate => return None,
                                _ => found = Some(candidate),
                            }
                        }
                    }
                    pos = end;
                    continue;
                }
            }
            pos += 1;
        }

        if eof {
            break;
        }
        prev_is_run_char = is_run_char(buf[pos - 1]);
        buf.copy_within(pos..filled, 0);
        filled -= pos;
    }
    found
}

/// Whether a whole run of `[0-9.]` starting with `2.` is the engine's version literal.
///
/// The whole run, never a substring of it. `2.16.840.1.101.3.4.2.1` contains
/// `2.16.840.1`, which is the four-part shape and is an OID.
fn version_in_run(run: &[u8]) -> Option<String> {
    if run.len() < MIN_RUN || run.len() > MAX_RUN {
        return None;
    }
    let mut dots = 0usize;
    let mut part_len = 0usize;
    for &b in &run[2..] {
        if b == b'.' {
            if part_len == 0 {
                return None;
            }
            dots += 1;
            part_len = 0;
        } else {
            part_len += 1;
        }
    }
    if dots == 2 && part_len > 0 {
        std::str::from_utf8(run).ok().map(str::to_string)
    } else {
        None
    }
}

/// The engine major — `734` out of `2.734.0.917`.
///
/// The same component [`crate::version::major_of`] takes out of the
/// `0.734.x.y` the version endpoint serves, and the same number Roblox titles
/// its release notes by. That the two version schemes agree on this one field
/// is what makes "installed engine 734, newest release notes 734" a comparison
/// rather than a coincidence.
pub fn major_of(version: &str) -> Option<u32> {
    crate::version::major_of(version)
}

#[cfg(test)]
mod tests {

    /// **The stamp answers, and a changed engine invalidates it.**
    ///
    /// Both halves matter: without the cache the client walks 118 MB at every
    /// launch, and without the invalidation it would report the previous
    /// build's version after an APK update -- which is exactly the bug
    /// `load.rs`'s `engine_version` was written to fix, reintroduced.
    #[test]
    fn the_version_is_remembered_until_the_engine_changes() {
        let dir = std::env::temp_dir().join(format!("cordial-engine-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let library = dir.join(super::LIBRARY);

        // A fixture this crate wrote itself: ADR-015 forbids a Roblox byte here.
        std::fs::write(&library, b"noise 2.736.0.1408 noise").unwrap();
        assert_eq!(
            super::installed_version(&dir).as_deref(),
            Some("2.736.0.1408")
        );
        assert!(
            dir.join(super::VERSION_STAMP).is_file(),
            "the answer must be recorded"
        );

        // The stamp is what is read now: corrupt the library and the recorded
        // answer still stands, which is what proves the scan was skipped.
        std::fs::write(&library, b"noise 2.736.0.1408 noise").unwrap();
        let stamp = super::stamp_of(&library).unwrap();
        super::remember(&dir, &stamp, "9.9.9.9");
        assert_eq!(super::installed_version(&dir).as_deref(), Some("9.9.9.9"));

        // A different engine has a different length, so the stamp misses and
        // the real scan runs again.
        std::fs::write(&library, b"noise 2.800.0.1 and more bytes than before").unwrap();
        assert_eq!(super::installed_version(&dir).as_deref(), Some("2.800.0.1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An ambiguous build is remembered as ambiguous rather than rescanned.
    #[test]
    fn not_knowing_is_cached_too() {
        let dir = std::env::temp_dir().join(format!("cordial-engine-ambig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let library = dir.join(super::LIBRARY);
        // Two different four-part candidates: the scan answers None.
        std::fs::write(&library, b"a 2.736.0.1408 b 2.800.0.1409 c").unwrap();
        assert_eq!(super::installed_version(&dir), None);

        let recorded = std::fs::read_to_string(dir.join(super::VERSION_STAMP)).unwrap();
        assert!(
            recorded.ends_with("\n\n"),
            "an empty version is the record: {recorded:?}"
        );
        assert_eq!(
            super::installed_version(&dir),
            None,
            "and it is answered from the stamp"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
    use super::*;

    /// Not a Roblox byte anywhere near this file: the fixture is a version
    /// string this test wrote, surrounded by the shapes that were observed
    /// beside the real one.
    fn haystack(version: &str) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"\0\0some symbol name\0");
        v.extend_from_slice(version.as_bytes());
        v.extend_from_slice(b"\0GCC: (GNU) 14.2.0\0");
        v
    }

    #[test]
    fn the_version_literal_is_found() {
        assert_eq!(
            scan(&haystack("2.734.0.917")[..]),
            Some("2.734.0.917".into())
        );
    }

    #[test]
    fn an_oid_is_not_a_version() {
        // The measured near miss, and the reason the whole run is taken rather
        // than a match inside it: this string contains `2.16.840.1`, which has
        // four numeric parts and starts with 2. A substring search reports it.
        let mut v = haystack("2.734.0.917");
        v.extend_from_slice(b"\0" as &[u8]);
        v.extend_from_slice(b"2.16.840.1.101.3.4.2.1");
        v.extend_from_slice(b"\0");
        assert_eq!(scan(&v[..]), Some("2.734.0.917".into()));
    }

    #[test]
    fn two_different_candidates_answer_nothing() {
        // The rule that keeps this honest. A build where the shape is no longer
        // unique is a build this cannot read, and picking one would put a
        // number in front of the user that nothing established.
        let mut v = haystack("2.734.0.917");
        v.extend_from_slice(b"2.700.1.2\0");
        assert_eq!(scan(&v[..]), None);
    }

    #[test]
    fn the_same_candidate_twice_is_still_an_answer() {
        let mut v = haystack("2.734.0.917");
        v.extend_from_slice(b"2.734.0.917\0");
        assert_eq!(scan(&v[..]), Some("2.734.0.917".into()));
    }

    #[test]
    fn a_run_that_spans_a_read_boundary_is_still_one_run() {
        // The whole reason this streams. A version literal that happens to land
        // across a block boundary must not be read as two shorter runs, and it
        // must not be read as a version by the half that is four parts on its
        // own either.
        let mut v = vec![b'\0'; 256 * 1024 - 4];
        v.extend_from_slice(b"2.734.0.917\0");
        assert_eq!(scan(&v[..]), Some("2.734.0.917".into()));
    }

    #[test]
    fn a_file_of_digits_is_not_a_version_and_is_not_held_in_memory() {
        // The cap doing its job: one run of a megabyte is one candidate that is
        // far too long, and nothing accumulates.
        let v = vec![b'7'; 1024 * 1024];
        assert_eq!(scan(&v[..]), None);
    }

    #[test]
    fn nothing_at_all_is_none_rather_than_a_guess() {
        assert_eq!(scan(&b""[..]), None);
        assert_eq!(
            scan(&haystack("0.734.0.917")[..]),
            None,
            "the desktop scheme is not this one"
        );
        assert_eq!(
            scan(&haystack("2.734.0")[..]),
            None,
            "three parts is not the shape"
        );
    }

    #[test]
    fn the_major_is_the_one_the_release_notes_are_titled_by() {
        assert_eq!(major_of("2.734.0.917"), Some(734));
    }

    #[test]
    fn an_absent_library_is_not_readable_and_says_so_by_returning_nothing() {
        let dir = std::env::temp_dir().join("cordial-update-engine-absent");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!present(&dir));
        assert_eq!(installed_version(&dir), None);
    }

    fn reference_scan<R: Read>(mut source: R) -> Option<String> {
        let mut found: Option<String> = None;
        let mut run: Vec<u8> = Vec::with_capacity(MAX_RUN + 1);
        let mut overlong = false;
        let mut buf = vec![0u8; 256 * 1024];

        loop {
            let n = match source.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(_) => return None,
            };
            for &b in &buf[..n] {
                if b.is_ascii_digit() || b == b'.' {
                    if run.len() == MAX_RUN {
                        overlong = true;
                        run.clear();
                    } else if !overlong {
                        run.push(b);
                    }
                    continue;
                }
                if !overlong {
                    if let Some(candidate) = reference_version_in_run(&run) {
                        match &found {
                            Some(previous) if *previous != candidate => return None,
                            _ => found = Some(candidate),
                        }
                    }
                }
                run.clear();
                overlong = false;
            }
        }
        if !overlong {
            if let Some(candidate) = reference_version_in_run(&run) {
                match &found {
                    Some(previous) if *previous != candidate => return None,
                    _ => found = Some(candidate),
                }
            }
        }
        found
    }

    fn reference_version_in_run(run: &[u8]) -> Option<String> {
        if run.len() < MIN_RUN || run.len() > MAX_RUN {
            return None;
        }
        let text = std::str::from_utf8(run).ok()?;
        let parts: Vec<&str> = text.split('.').collect();
        if parts.len() != 4 {
            return None;
        }
        if !parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
        (parts[0] == "2").then(|| text.to_string())
    }

    #[test]
    fn scan_matches_reference_across_random_and_boundary_inputs() {
        const ALPHABET: &[u8] = b"0123456789.2\0x";
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next_u64 = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };

        let check = |label: &str, data: &[u8]| {
            let expected = reference_scan(data);
            let actual = scan(data);
            assert_eq!(actual, expected, "mismatch on {label} (len={})", data.len());
        };

        // Pseudo-random inputs across small and 256 KiB boundary-spanning lengths.
        for case in 0..200 {
            let len = match case % 4 {
                0 => (next_u64() % 96) as usize,
                1 => 256 * 1024 - 40 + (next_u64() % 80) as usize,
                2 => 512 * 1024 - 32 + (next_u64() % 64) as usize,
                _ => (next_u64() % 4096) as usize,
            };
            let mut buf = Vec::with_capacity(len);
            for _ in 0..len {
                buf.push(ALPHABET[(next_u64() as usize) % ALPHABET.len()]);
            }
            // Plant versions, OIDs, and overlong runs near buffer boundaries and ends.
            if buf.len() >= 32 {
                let target = if buf.len() > 256 * 1024 {
                    256 * 1024 - 24 + (next_u64() as usize % 24)
                } else {
                    (next_u64() as usize) % (buf.len() - 24)
                };
                let planted: &[u8] = match case % 5 {
                    0 => b"\x002.734.0.917\0",
                    1 => b"\x002.16.840.1.101.3.4.2.1\0",
                    2 => b"2.123456789012345678901\0",
                    3 => b"92.734.0.917\0",
                    _ => b"\x002.738.0.1397x",
                };
                let end = (target + planted.len()).min(buf.len());
                buf[target..end].copy_from_slice(&planted[..end - target]);
            }
            check(&format!("random-{case}"), &buf);
        }

        // Targeted boundary placements around 256 KiB (including `limit = filled - 21`).
        for offset in (256 * 1024 - 32)..=(256 * 1024 + 8) {
            for payload in [
                &b"2.734.0.917"[..],
                b"2.734.0.917\0",
                b"02.734.0.917\0",
                b"2.16.840.1.101.3.4.2.1\0",
                b"2.00000000000000000000.2.734.0.917\0",
            ] {
                let mut buf = vec![b'\0'; offset + payload.len() + 16];
                buf[offset..offset + payload.len()].copy_from_slice(payload);
                check(&format!("boundary-{offset}"), &buf);
            }
        }
    }
}

#[cfg(test)]
mod scan_the_real_build {
    /// **Scanning the APK does not find the version; scanning the engine
    /// does.** Measured on this host, 2026-09-13, against the build Sober had:
    /// `split_config.x86_64.apk` gave `None` and the 118,732,400-byte
    /// `libroblox.so` extracted from it gave `Some("2.738.0.1397")`.
    ///
    /// That is not a curiosity. `cordial-shell`'s `install::extract_engine`
    /// returns the *archive* it took the engine out of, and its caller used to
    /// scan that -- so every user whose build came from Sober or from an APK
    /// they chose themselves had no recorded version at all, and
    /// `Checked::installed` reading `None` makes "is there an update" answer no
    /// for ever. The comment at that call site claimed it had fixed exactly
    /// that, and had not.
    ///
    /// Kept as a guard against somebody simplifying the two scans back into
    /// one. Ignored because it needs a Roblox build, which this repository may
    /// not hold; `CORDIAL_TEST_APK` and `CORDIAL_TEST_LIB` name one.
    #[test]
    #[ignore = "needs a Roblox build; set CORDIAL_TEST_APK and CORDIAL_TEST_LIB"]
    fn the_version_is_in_the_engine_and_not_in_the_archive_around_it() {
        let apk = std::env::var("CORDIAL_TEST_APK").expect("CORDIAL_TEST_APK");
        let lib = std::env::var("CORDIAL_TEST_LIB").expect("CORDIAL_TEST_LIB");
        let from_apk = super::version_of(std::path::Path::new(&apk));
        let from_lib = super::version_of(std::path::Path::new(&lib));
        println!("apk: {from_apk:?}\nlib: {from_lib:?}");
        assert!(from_lib.is_some(), "the engine carries a version");
        assert_ne!(
            from_apk, from_lib,
            "and reading it off the archive does not find it"
        );
    }
}
