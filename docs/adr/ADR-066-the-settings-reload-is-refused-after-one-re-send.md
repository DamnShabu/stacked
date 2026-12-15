# ADR-066: After one re-send, the engine's settings reload is refused

**Status:** accepted
**Date:** 2026-12-15
**Related:** [ADR-001](ADR-001-in-process-hooking.md), `docs/analysis/flag-init.md` section 47

## Context

The engine's `DynamicFastVariableReloader` fetches Roblox's settings from `clientsettingscdn.roblox.com` every 120 s and replaces the document Cordial delivered, dropping every `DF*` override: the frame-rate target and the graphics-quality overrides among them. `client_settings::reassert_after_reload` answered by handing the document back after every reload, about thirty times an hour.

Two Headcount clients segfaulted near a re-send, each after a dozen clean ones: one between `7 override(s) applied` and the `handed back` line that always follows within milliseconds, one within 30 s of a re-send that had answered 0. There is no backtrace. That the re-send is the cause is INFERRED from where both logs stop; the mechanism (two writers to the flag store, or the quality overrides flipping texture quality off and on mid-game) is not known.

## Decision

The engine's lookup of `clientsettingscdn.roblox.com` through Cordial's bionic `getaddrinfo` (`native/netdb_compat.cpp`) is refused with `EAI_AGAIN` starting 60 s after launch delivery, before `DynamicFastVariableReloader`'s first fetch at 120 s, so even the first reload fails to fetch and the overrides are never dropped. Launch-time fetches of that host are done by 60 s. The one re-send remains only as the fallback path if a reload still gets through while the refusal is armed.

- **A refusal, not an address.** Nothing impersonates Roblox's server and no response is altered; the engine's fetch fails by name, the same failure an offline machine gives it. No engine code is touched (ADR-001): the engine's imported `getaddrinfo` already resolves to Cordial's shim, which exists because bionic and glibc disagree about `struct addrinfo`.
- **Self-checking.** If a reload line arrives while the refusal is armed (a connection the engine kept open, or a resolver that is not the bionic one), the refusal is dropped and the client returns to re-sending after every reload, and says so.
- **Alternate reload line.** On channel `zfixedupdateinputtest0020control` (2.749.0.1427), the reloader logs `[FLog::DynamicFastVariableReloader] Skipping flag cache write` instead of `finished flag fetch`, so `game_log::parse_line` treats both as `Event::FlagsReloaded`.
- **The cost.** Roblox's mid-session flag changes, including any it pushes to switch a feature off, do not reach a running client after the first two minutes; they arrive at the next launch, as `FFlag*` changes already do. Anything else the engine fetches from that host mid-session fails too.
- **`CORDIAL_KEEP_FLAGS=0`** turns it off and keeps the re-send after every reload.

## What this does not claim

That the crash is fixed, or that the refusal holds on a real client. Neither has been run: the unit test shows the shim refuses that host, and only that host, when armed (`EAI_AGAIN`, against `EAI_NONAME` unarmed in the same environment). A client log should show `the engine's next reload is refused` once, then `refused` lines every two minutes and no further `handed back` lines.
