<p align="center">
  <img src="packaging/icons/hicolor/scalable/apps/io.github.damnshabu.Stacked.svg" alt="" width="96">
</p>

<h1 align="center">Stacked</h1>

<p align="center">
  <strong>Type <code>stacked</code>. Play Roblox. That's the whole launcher.</strong><br>
  The official Roblox Android client, running as a native Linux program.<br>
  No emulator, no container, no virtual machine.
</p>

<p align="center">
  <a href="https://github.com/DamnShabu/stacked/releases/latest"><img src="https://img.shields.io/github/v/release/DamnShabu/stacked?label=release&color=4c1" alt="Latest release"></a>
  <a href="https://github.com/DamnShabu/stacked/actions/workflows/test.yml"><img src="https://github.com/DamnShabu/stacked/actions/workflows/test.yml/badge.svg" alt="Tests"></a>
  <a href="https://github.com/DamnShabu/stacked/releases"><img src="https://img.shields.io/github/downloads/DamnShabu/stacked/total" alt="Downloads"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/DamnShabu/stacked" alt="Licence: GPL-3.0"></a>
</p>

<table align="center">
  <tr>
    <td><img src="docs/media/cordial-doors.gif" alt="DOORS running in Stacked: a candle-lit corridor in first person" width="380"></td>
    <td><img src="docs/media/cordial-rivals.gif" alt="RIVALS running in Stacked: a first-person duel, rifle raised" width="380"></td>
  </tr>
  <tr>
    <td align="center"><sub>DOORS</sub></td>
    <td align="center"><sub>RIVALS</sub></td>
  </tr>
</table>

<p align="center"><sub>Unmodified games, recorded on Cordial, the engine Stacked is built on.</sub></p>

> [!WARNING]
> **Use an account you can afford to lose.** Roblox doesn't support
> third-party clients and has banned accounts for using them, sometimes by
> mistake.

---

### Thirty seconds to playing

1. Grab the package for your system from the
   [latest release](https://github.com/DamnShabu/stacked/releases/latest).
2. Install it:

   | System | |
   |---|---|
   | Debian, Ubuntu | `sudo apt install ./stacked_*.deb` |
   | Fedora | `sudo dnf install ./stacked-*.rpm` |
   | Arch | `sudo pacman -U stacked-*.pkg.tar.zst` |
   | Flatpak | `flatpak install --user Stacked-*.flatpak` |
   | Anything else | `chmod +x Stacked-*.AppImage && ./Stacked-*.AppImage` |

3. Run `stacked`. The first launch fetches Roblox for you and checks its
   signature, or reuses the copy Sober already downloaded.

The packages hook up the website's **Play** button themselves; with the
AppImage, run `./Stacked-*.AppImage desktop install` once. Every file is
signed with Sigstore. Requirements, building from source and the state of
each package are in [`docs/install.md`](docs/install.md).

---

### What makes it different

|  |  |
|---|---|
| **The game is the only window** | No launcher, no splash screen to click through. The website's Play button opens straight into the game. |
| **It updates Roblox for you** | A newer Roblox build is installed before the game starts, and verified first. |
| **Your monitor sets the frame rate** | Targets your screen's refresh rate instead of a fixed 60, with GameMode and low-latency presentation on by default. |
| **Fullscreen keeps the cursor** | The pointer stays on the game, so a second monitor can't steal a click. |
| **It tells you what's wrong** | `stacked doctor` checks your machine and says how to fix what it finds. |
| **Not a cheat, by construction** | No script execution, hooking or memory access. The code is absent, not switched off ([ADR-001](docs/adr/ADR-001-in-process-hooking.md)). |

---

### Everyday commands

```bash
stacked                              # play
stacked play --profile alt           # another account, signed in separately
stacked config set fps_cap 90        # fix the frame rate; `stacked config` lists every setting
stacked flags import --from sober    # bring your FastFlags over from Sober
stacked plugins install x.tar.zst    # add a plugin (docs/plugins.md)
stacked logs --zip                   # a redacted report to attach to an issue
```

**F11** toggles fullscreen. The rest is in [`docs/usage.md`](docs/usage.md).

**Several accounts at once?** [Headcount](https://github.com/DamnShabu/headcount)
is the account manager built on Stacked: launch a set of accounts into one
server with a click, and leave macros running in the background. Running more
than one client is against Roblox's terms, so use alts.

---

### What doesn't work yet

Signing in, playing, keyboard and mouse, typing, audio, voice chat,
controllers and two accounts side by side all work. These still bite:

- **No window at all** on COSMIC, KWin and some wlroots compositors
  ([cordial#38](https://github.com/luohoa97/cordial/issues/38)).
- **A crash at launch** on some machines, the Steam Deck among them.
- **A dead keyboard** after joining an experience, sometimes. Less often than
  it was, not gone.
- **Touchscreens** had a crash on first touch. It's fixed in the code but
  nobody has confirmed it on a real touchscreen yet.

Above-60 fps on a fast screen and cursor confinement across real multiple
monitors are untested. Wayland is the main target; X11 works and gets less
attention. Every open bug, and where it stands, is in
[`docs/known-issues.md`](docs/known-issues.md).

---

### Questions

<details>
<summary><b>Something went wrong. What first?</b></summary>

Run `stacked doctor`. If Play in the browser does nothing, run `stacked` in a
terminal to see why. "Profile is already open" means another client has it:
close that one, or use `--profile`. After a crash, attach the zip from
`stacked logs --zip` to [an issue](https://github.com/DamnShabu/stacked/issues).
</details>

<details>
<summary><b>I use Sober. How do I switch?</b></summary>

Stacked reuses the Roblox build Sober downloaded, `stacked flags import --from
sober` copies your FastFlags, and `stacked desktop install` points the Play
button at Stacked. You sign in once more. Sober keeps working alongside it.
</details>

<details>
<summary><b>I used Cordial. What carries over?</b></summary>

Everything: profiles, sign-ins, flags and settings live in the same
`~/.local/share/cordial` and `~/.config/cordial`. Both can be installed at
once; a profile open in one is locked in the other.
</details>

<details>
<summary><b>Is it faster than Sober?</b></summary>

Nobody has measured them side by side. Stacked uses the same defaults Sober
does and targets your screen's refresh rate rather than 60.
</details>

<details>
<summary><b>How does it actually work?</b></summary>

A ported Android linker loads Roblox's unmodified `libroblox.so`, `libjnivm`
stands in for Android's Java runtime, and a framework layer answers the
platform calls the engine makes. Stacked ships no part of Roblox. More in
[`docs/architecture.md`](docs/architecture.md).
</details>

<details>
<summary><b>How do I uninstall it?</b></summary>

`stacked desktop remove`, then remove the package. Profiles stay in
`~/.local/share/cordial` until you delete them.
</details>

---

### Contributing

Start with [`CONTRIBUTING.md`](CONTRIBUTING.md). Why things are the way they
are is in [`docs/adr/`](docs/adr). Help is in [`SUPPORT.md`](.github/SUPPORT.md),
vulnerabilities go to [`SECURITY.md`](SECURITY.md), and everyone follows the
[Code of Conduct](CODE_OF_CONDUCT.md).

If Stacked got you playing, a star helps other Linux players find it.

### Credits and licence

GPL-3.0-or-later ([`LICENSE`](LICENSE)); third-party components keep their own
licences ([`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)).

- **[Cordial](https://github.com/luohoa97/cordial)**, by luohoa97 and
  contributors. Almost everything that makes Roblox run here is theirs.
- **Sober** proved a native Roblox client on Linux was possible. Its public
  issue tracker is a research source here; its code was never read.
- **mocktail** (Apache-2.0) is credited where its designs were adapted.

Stacked is not affiliated with or endorsed by Roblox Corporation.
