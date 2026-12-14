#!/usr/bin/env bash
# Build a distro-agnostic AppImage for Stacked.
#
# This is the packaging format with the most work still to prove out, and
# that is worth saying before the recipe: an AppImage's whole job is to carry
# its own copies of libraries a host might not have at the right version, and
# Stacked links four things a bare `ldd`-following bundler does not fully
# reach -- GTK4, libadwaita and WebKitGTK are ordinary DT_NEEDED dependencies
# that linuxdeploy's ELF walk does find, but WebKitGTK's own helper
# processes (WebKitWebProcess, WebKitNetworkProcess, WebKitGPUProcess), its
# injected bundle, and the bwrap and xdg-dbus-proxy it shells out to for its
# own sandbox are reached through absolute paths baked into
# libwebkitgtk-6.0.so, and GSettings schemas are found by path rather than by
# symbol. All of those are bundled below by hand rather than by the bundler.
# **Corrected 2026-10-01**: this used to say that making the baked-in paths
# resolve was AppRun's job, by mount namespace. That never reached the Roblox
# manager, which execs usr/bin/cordial-run directly and inside its own
# Flatpak, where no namespace can be made; v0.21.3 aborted the client there.
# The helper directory is now rewritten in the bundled library and staged by
# the client itself (see "pointing the bundled WebKitGTK" below, ADR-045).
# AppRun's namespace is left planting bwrap and xdg-dbus-proxy only.
#
# This paragraph used to end "nobody has launched one yet". Somebody has, on
# 2026-08-27: the shell starts and draws on Fedora 44 (Bluefin, GNOME,
# Wayland), first-run window, profile row, Roblox button. The schema handling
# below survived that; WEBKIT_EXEC_PATH did not.
#
# **And a user hit exactly that on 2026-09-02**, from an AppImage mounted at
# /tmp/.mount_Cordia...: `Failed to spawn child process
# "/usr/libexec/webkitgtk-6.0/WebKitNetworkProcess" (No such file or
# directory)`. Installing WebKitGTK on their host did not help, and could not
# have: only Fedora and its derivatives put the helpers under /usr/libexec.
# Debian and Ubuntu ship them at /usr/lib/x86_64-linux-gnu/webkitgtk-6.0 and
# Arch at /usr/lib/webkitgtk-6.0, so the package installs and the path the
# bundled Fedora library asks for is still empty.
#
# AppRun now makes those paths exist in a mount namespace of its own, and this
# script bundles what goes in them. Measured on 2026-09-02 against an AppImage
# built from this recipe, on a host standing in for one that has never
# installed WebKitGTK -- /usr/libexec an empty tmpfs, /usr/bin a copy of itself
# with bwrap and xdg-dbus-proxy removed: with the wrap, WebKitNetworkProcess
# and WebKitWebProcess both ran out of the image, loaded the image's own
# libwebkitgtk and injected bundle, the sandbox engaged on the planted bwrap,
# and a page finished loading; with CORDIAL_APPIMAGE_NO_WRAP=1, the same image
# on the same host produced the reported error verbatim. AppRun carries the
# full reading.
#
# Two caveats on that. The binaries inside the tested image came from the
# installed cordial rpm rather than from the cargo build below, because the
# machine it was measured on has no webkitgtk6.0-devel and cannot compile the
# webview feature; and the probe was a WebKitWebView, not the launcher's own
# sign-in view. That whole measurement was taken against a Fedora-built
# libwebkitgtk-6.0.so, which is no longer what this script bundles -- see the
# note beside the layout section below and in AppRun for what changed and
# what is now unverified because of it.
#
# **Built inside ubuntu:24.04, not Fedora, since ADR-032.** The base moved
# because the declared glibc floor is 2.39 and Fedora 44 is 2.43: eighteen
# bundled libraries came out needing a glibc no host older than Fedora 44
# had, which is what made v0.13.2's AppImage fail almost everywhere. Fedora
# was the base in the first place only because gtk4 was pinned at the `v4_20`
# Cargo feature; the code needs 4.12, and Ubuntu 24.04 carries 4.14.5 and
# libadwaita 1.5.0 -- see ADR-032 for why 22.04 (GTK 4.6) does not clear that
# bar either. The rest of this comment describes a Fedora 44 build and is
# kept for its reasoning, not as a description of what runs today.
#
# Usage:
#     packaging/appimage/build-appimage.sh [--outdir DIR]
#
# Needs: cargo, clang/clang++, cmake, pkg-config, the GTK4/libadwaita/
# WebKitGTK development headers, rsvg-convert (for the AppDir's PNG icon --
# AppImage integration tooling looks for one at the AppDir root even though
# Cordial's own icon is scalable SVG everywhere else), patchelf (the host's,
# not linuxdeploy's -- see the NO_STRIP/PATCHELF block below for what its
# bundled 0.15 does to a library with a .relr.dyn section), and network access
# to fetch linuxdeploy and appimagetool on first use.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)
outdir="$repo/dist/appimage"
while [ $# -gt 0 ]; do
    case "$1" in
        --outdir) outdir=$2; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

cd "$repo"
eval "$(packaging/version.sh)"
echo "==> building stacked ${CORDIAL_DESCRIBE}"

need() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "error: $1 is not installed" >&2
        exit 1
    }
}
for tool in cargo clang rsvg-convert readelf glib-compile-schemas patchelf; do
    need "$tool"
done

# A plain `git clone`, or a non-recursive `submodule update`, leaves
# mcpelauncher-linker's own nested bionic empty, and the first anyone hears of
# it is cordial-linker-sys's build script panicking several minutes into the
# cargo build. The pinned commits are already in the tree, so fetch them here.
#
# versioning.h is checked through mcpelauncher-linker's include/ symlink
# rather than at its real path, because that symlink is how the compiler
# reaches it: a checkout whose symlinks did not survive, or whose bionic is at
# some other commit, has linker.cpp present and still fails every file with
# "'android/versioning.h' file not found".
submodule_files=(
    third_party/mcpelauncher-linker/bionic/linker/linker.cpp
    third_party/mcpelauncher-linker/include/android/versioning.h
    third_party/libjnivm/CMakeLists.txt
)
submodules_present() {
    local f
    for f in "${submodule_files[@]}"; do
        [ -e "$f" ] || { echo "missing: $f" >&2; return 1; }
    done
}
if ! submodules_present; then
    echo "==> checking out submodules"
    git submodule update --init --recursive --force
    submodules_present || {
        echo "error: submodules are still incomplete after checkout." >&2
        echo "Check that git keeps symlinks here (git config core.symlinks)" >&2
        echo "and see git submodule status --recursive." >&2
        exit 1
    }
fi

# Where cargo will actually put the binaries. This used to be spelled `target/`
# at every use, which is right only when nothing exported CARGO_TARGET_DIR --
# and CLAUDE.md tells every agent working in a worktree to export one, because
# two builds sharing a target/ once produced two rlibs neither of which held a
# symbol plainly in the source. With one exported, cargo wrote into it and the
# very next line here read `target/release/cordial-run`, which did not exist.
target_dir="${CARGO_TARGET_DIR:-$repo/target}"

tools_dir="${CORDIAL_APPIMAGE_TOOLS_DIR:-$target_dir/appimage-tools}"
mkdir -p "$tools_dir"

# The architecture this container is actually running on, not the one Cordial
# is being cross-packaged for -- there is no cross-packaging here, linuxdeploy
# and appimagetool both run as ordinary binaries on the build host, and each
# ships a separate AppImage per architecture with no universal build. Fixed to
# the two names both projects' own release pages spell this way -- `uname -m`
# already returns exactly `x86_64` or `aarch64`, which is also how linuxdeploy
# and appimagetool name their own release assets, so no translation table is
# needed the way Debian's amd64/arm64 spelling needs one elsewhere in
# packaging/.
appimage_arch=$(uname -m)
case "$appimage_arch" in
    x86_64)
        linuxdeploy_sha256=c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d
        appimagetool_sha256=46fdd785094c7f6e545b61afcfb0f3d98d8eab243f644b4b17698c01d06083d1
        ;;
    aarch64)
        # Computed by hand against the actual release assets the same way the
        # x86_64 pair above was, not copied from anywhere that publishes them:
        # linuxdeploy/linuxdeploy releases/download/1-alpha-20251107-1/linuxdeploy-aarch64.AppImage
        # and AppImage/appimagetool releases/download/1.9.0/appimagetool-aarch64.AppImage,
        # fetched and hashed on 2026-09-23. Bump alongside the x86_64 sums if
        # either tool's pinned version ever changes.
        linuxdeploy_sha256=620095110d693282b8ebeb244a95b5e911cf8f65f76c88b4b47d16ae6346fcff
        appimagetool_sha256=04f45ea45b5aa07bb2b071aed9dbf7a5185d3953b11b47358c1311f11ea94a96
        ;;
    *)
        echo "error: no pinned linuxdeploy/appimagetool build for architecture '$appimage_arch'" >&2
        exit 1
        ;;
esac

fetch_pinned() {
    # A fixed release and its own sha256, computed by hand against the file
    # this pins and checked in here rather than trusted from a remote
    # checksums file, because neither AppImage/appimagetool nor
    # linuxdeploy/linuxdeploy publishes one on their release pages -- GitHub's
    # own asset listing carries a size and a download count, nothing more.
    # Bump the version and the sum together if either tool is ever updated.
    local url=$1 sha256=$2 dest=$3
    if [ -f "$dest" ] && echo "${sha256}  ${dest}" | sha256sum --check --status; then
        return 0
    fi
    curl --fail --location --retry 3 --output "$dest" "$url"
    echo "${sha256}  ${dest}" | sha256sum --check --status || {
        echo "error: $dest does not match the pinned checksum" >&2
        exit 1
    }
    chmod +x "$dest"
}

fetch_pinned \
    "https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-${appimage_arch}.AppImage" \
    "$linuxdeploy_sha256" \
    "$tools_dir/linuxdeploy-${appimage_arch}.AppImage"
fetch_pinned \
    "https://github.com/AppImage/appimagetool/releases/download/1.9.0/appimagetool-${appimage_arch}.AppImage" \
    "$appimagetool_sha256" \
    "$tools_dir/appimagetool-${appimage_arch}.AppImage"

# Both tools are themselves AppImages, and this normally needs FUSE to mount.
# A container has none, so this extracts and runs instead -- the same
# variable mocktail's own packages.yml sets around the equivalent step.
export APPIMAGE_EXTRACT_AND_RUN=1

# linuxdeploy carries its own binutils from 2020 and its own patchelf from
# 2022, and Fedora 44 emits a `.relr.dyn` (SHT_RELR, type 0x13) section in
# every system library. Neither bundled tool knows that section type, and both
# fail in a way that reads as something else entirely:
#
#   strip 2.35    -- "unknown type [0x13] section `.relr.dyn'" on 167 of the
#                    bundled libraries, and linuxdeploy exits 1 on the first.
#   patchelf 0.15 -- succeeds, and relocates .init to the end of the file
#                    without updating DT_INIT. 161 of 165 bundled .so files
#                    came out with DT_INIT still naming the old address; the
#                    loader called libcbor's at base+0x2cc, which is now the
#                    ELF header, and the AppImage took SIGSEGV in call_init
#                    before main. Nothing printed. It looked like a crash in
#                    Cordial.
#
# NO_STRIP costs nothing for the bundled libraries -- Fedora's are already
# stripped and their debug info lives in separate debuginfo packages. **It cost
# a great deal for ours, and this comment used to say otherwise.** Cordial's own
# two binaries carry full DWARF by `[profile.release]`, so leaving linuxdeploy's
# stripping off left roughly 350 MB of symbol tables inside the AppImage --
# which is why it was 176 MB against the rpm's 6. They are stripped above,
# before linuxdeploy runs, which is the right place: the reason to disable its
# stripping is what its 2020 binutils does to a `.relr.dyn` section, and that
# reason has nothing to do with our output. $PATCHELF is
# linuxdeploy's own override; the host's patchelf 0.18 leaves .init at 0x2cc
# and DT_INIT agreeing with it, checked on the same libcbor both ways.
export NO_STRIP=1
export PATCHELF="${PATCHELF:-$(command -v patchelf)}"

export CC=clang CXX=clang++
# `CORDIAL_GIT_SHA`, not a version. `Cargo.toml` is the version now and a
# packager may not override it -- a release job that stamped its own would
# be the second, disagreeing number this scheme exists to remove. The build
# happens outside a git checkout here, so the commit has to be passed in.
export CORDIAL_GIT_SHA="$CORDIAL_SHORTHASH"

# Both crates' `webview` features, never one alone -- see the identical
# comment in packaging/rpm/stacked.spec's %build and packaging/deb/build-deb.sh
# for the shape of the bug that taught this project to say so at every
# callsite: with only one crate's feature on, the linker collects
# webview::open silently and the binary carries no WebKitGTK, with no error
# anywhere in the build.
cargo build --release --locked \
    --features cordial-shell/webview,cordial-runtime/webview

readelf -d "$target_dir/release/cordial-run" | grep -qi webkit || {
    echo "cordial-run linked no WebKitGTK; the webview features did not take" >&2
    exit 1
}

appdir="$target_dir/appimage/AppDir"
rm -rf "$appdir"
mkdir -p "$appdir"

# `stacked` is the command AppRun execs; `cordial-run` is the loader it starts
# and gets no alias, because it is not what anyone should run by hand.
install -Dm755 "$target_dir/release/stacked" "$appdir/usr/bin/stacked"
# First-party plugins, read-only beside the binary. Until the native packages
# existed nothing installed these anywhere, so no built-in plugin was listed
# for anybody -- including Flatpak users, whose /app/share/cordial/plugins the
# code has looked in from the start and which had never existed. The path
# keeps Cordial's name because the code that reads it does.
for plugin in plugins/*/; do
    id=$(basename "$plugin")
    [ -f "$plugin/plugin.json" ] || continue
    install -Dm644 "$plugin/plugin.json" "$appdir/usr/share/cordial/plugins/$id/plugin.json"
    install -Dm644 "$plugin/main.ts"     "$appdir/usr/share/cordial/plugins/$id/main.ts"
done

install -Dm755 "$target_dir/release/cordial-run"   "$appdir/usr/bin/cordial-run"

# **Strip our own two binaries, which are almost entirely debug info.**
# `[profile.release]` in Cargo.toml sets `debug = true`, deliberately -- AGENTS.md
# leans on lldb and gdb against a running client and says so at length, and a
# runtime you cannot get a backtrace out of is not worth the disk it saves. But
# that is an argument about the build on a developer's machine, not about what a
# user downloads: `cordial-run` is 207.4 MB unstripped and 15.7 MB with
# `--strip-debug`, measured here, and the GTK launcher `stacked` replaced was
# another 175.7 MB; `stacked` itself has not been measured.
#
# Stripping at packaging time keeps both: full DWARF where somebody is debugging,
# and a package that is not thirteen times larger than it needs to be. rpmbuild
# and makepkg already do this by themselves, which is the whole reason the rpm
# and the Arch package were a tenth the size of the others.
#
# Done here, with the host's strip, before linuxdeploy sees the AppDir. NO_STRIP
# below turns off linuxdeploy's own stripping because its bundled binutils is
# from 2020 and mangles a `.relr.dyn` section -- but that is a reason to keep it
# away from Fedora's libraries, not a reason to ship ours unstripped.
strip --strip-debug "$appdir/usr/bin/stacked" "$appdir/usr/bin/cordial-run"

install -Dm644 packaging/io.github.damnshabu.Stacked.desktop \
    "$appdir/usr/share/applications/io.github.damnshabu.Stacked.desktop"
install -Dm644 packaging/io.github.damnshabu.Stacked.metainfo.xml \
    "$appdir/usr/share/metainfo/io.github.damnshabu.Stacked.metainfo.xml"
install -Dm644 packaging/icons/hicolor/scalable/apps/io.github.damnshabu.Stacked.svg \
    "$appdir/usr/share/icons/hicolor/scalable/apps/io.github.damnshabu.Stacked.svg"

licdir="$appdir/usr/share/licenses/stacked"
install -Dm644 LICENSE "$licdir/LICENSE"
install -Dm644 NOTICE "$licdir/NOTICE"
install -Dm644 THIRD-PARTY-NOTICES.md "$licdir/THIRD-PARTY-NOTICES.md"
install -Dm644 third_party/libbadcpu/LICENSE.upstream "$licdir/libbadcpu-MIT.txt"
install -Dm644 third_party/mcpelauncher-linker/LICENSE "$licdir/mcpelauncher-linker-MIT.txt"
install -Dm644 third_party/mcpelauncher-linker/core/NOTICE "$licdir/aosp-NOTICE.txt"
install -Dm644 third_party/libjnivm/LICENSE "$licdir/libjnivm-MIT.txt"
install -Dm644 third_party/mocktail-webview/LICENSE "$licdir/mocktail-webview-Apache-2.0.txt"
# bwrap and xdg-dbus-proxy are whole programs this AppImage now redistributes,
# not libraries swept up by a dependency walk, so their licences travel with
# them. Both are LGPL and both ship a COPYING under /usr/share/licenses.
for pkg in bubblewrap:bwrap-LGPL.txt xdg-dbus-proxy:xdg-dbus-proxy-LGPL.txt; do
    src=/usr/share/licenses/${pkg%%:*}/COPYING
    [ -f "$src" ] && install -Dm644 "$src" "$licdir/${pkg##*:}" || true
done

install -Dm755 packaging/appimage/AppRun "$appdir/AppRun"

# AppImage integration tooling (and appimagetool's own validation) wants a
# desktop file and an icon at the AppDir root, not only under usr/share/. A
# copy rather than a symlink, because appimagetool refuses to package a
# symlink pointing outside the tree it is squashing.
cp "$appdir/usr/share/applications/io.github.damnshabu.Stacked.desktop" \
    "$appdir/io.github.damnshabu.Stacked.desktop"
# Rasterised because AppImage's own integration (and thumbnailers that read
# AppImages without extracting them) commonly assume a PNG at the root even
# where the desktop's Icon= key resolves an SVG everywhere else -- 256x256
# matches the largest size Stacked's own icon theme directory would carry had
# one been rendered, and is large enough not to look soft in a file manager.
rsvg-convert --width 256 --height 256 \
    packaging/icons/hicolor/scalable/apps/io.github.damnshabu.Stacked.svg \
    -o "$appdir/io.github.damnshabu.Stacked.png"

echo "==> bundling shared libraries with linuxdeploy"
# Plain linuxdeploy, deliberately with no GTK plugin. linuxdeploy-plugin-gtk
# targets GTK3's module and schema layout; this workspace is GTK4 and
# libadwaita, which the plugin does not know how to bundle, and using it
# for the wrong toolkit version risks bundling GTK3 pieces alongside GTK4
# ones rather than helping. The library discovery linuxdeploy does on its
# own -- walking each --executable's ELF dependencies and copying what it
# finds into usr/lib, then rewriting rpaths -- is toolkit-agnostic and is
# the part actually needed here; GSettings schemas and the WebKitGTK helper
# binaries, which that walk cannot see because neither is a DT_NEEDED entry,
# are handled by hand below instead.
# `rpm -ql` was the only lookup this needed while the base was Fedora 44. It
# is not the base any more (ADR-032), and there is no rpm command in an
# Ubuntu container to fall back to -- so this asks whichever package manager
# is actually present. On Ubuntu 24.04 `libwebkitgtk-6.0-4` owns one
# directory for both purposes, `/usr/lib/x86_64-linux-gnu/webkitgtk-6.0`, with
# `injected-bundle` nested inside it; the two greps below still separate them
# because the `find -maxdepth 1` calls further down rely on that separation
# to avoid installing the bundle's .so as if it were a helper executable.
webkit_pkg_files() {
    if command -v rpm >/dev/null 2>&1 && rpm -q webkitgtk6.0 >/dev/null 2>&1; then
        rpm -ql webkitgtk6.0
    elif command -v dpkg-query >/dev/null 2>&1 && dpkg-query -L libwebkitgtk-6.0-4 >/dev/null 2>&1; then
        dpkg-query -L libwebkitgtk-6.0-4
    fi
}
# `[a-z0-9_]+-linux-gnu` rather than the literal `x86_64-linux-gnu`: this is
# Debian's multiarch triplet, which names the *build host's* architecture
# (aarch64-linux-gnu on the arm64 runner), not Cordial's own -- the pattern
# generalises to whichever container this actually runs in rather than
# assuming the one it was first measured against.
webkit_libexec=$(webkit_pkg_files | grep -E '/(libexec|lib64|lib/[a-z0-9_]+-linux-gnu)/webkitgtk-6.0$' | head -1)
webkit_bundle=$(webkit_pkg_files | grep -m1 '/webkitgtk-6.0/injected-bundle$' || true)
deploy_args=(--executable "$appdir/usr/bin/stacked" --executable "$appdir/usr/bin/cordial-run")
if [ -n "$webkit_libexec" ] && [ -d "$webkit_libexec" ]; then
    # Every helper binary passed as its own --executable, not just copied,
    # so linuxdeploy's dependency walk covers *their* DT_NEEDED entries too
    # -- a WebProcess is a separate executable with its own library needs,
    # not merely a data file sitting next to cordial-run.
    while IFS= read -r -d '' helper; do
        deploy_args+=(--executable "$helper")
    done < <(find "$webkit_libexec" -maxdepth 1 -type f -executable -print0)
else
    # Never make a stub lie: better a loud build failure than an AppImage
    # that silently ships a web view with no process to run it in, which is
    # exactly the "webview doesnt work" shape this project has already hit
    # once from the Flatpak missing a Cargo feature rather than a binary.
    echo "error: could not find webkitgtk-6.0's libexec directory (WebKitWebProcess, WebKitNetworkProcess)" >&2
    echo "  the AppImage's web view would have no process to run in" >&2
    exit 1
fi

# The injected bundle: a .so the WebProcess dlopens, from a second absolute
# path baked into libwebkitgtk-6.0.so (/usr/lib64/webkitgtk-6.0/injected-bundle
# on Fedora, /usr/lib/x86_64-linux-gnu/webkitgtk-6.0/injected-bundle on Debian).
# --library rather than --executable because it is dlopened, not exec'd, and
# linuxdeploy's walk still needs to see it or its own dependencies go
# unbundled.
if [ -n "$webkit_bundle" ] && [ -d "$webkit_bundle" ]; then
    while IFS= read -r -d '' so; do
        deploy_args+=(--library "$so")
    done < <(find "$webkit_bundle" -maxdepth 1 -name '*.so' -print0)
else
    echo "error: could not find webkitgtk-6.0's injected-bundle directory" >&2
    echo "  the AppImage's web processes would have no bundle to load" >&2
    exit 1
fi

# bwrap and xdg-dbus-proxy. WebKitGTK 6.0 has no API to turn its sandbox off
# -- the 4.x webkit_web_context_set_sandbox_enabled is gone -- and the sandbox
# is not in-process: the library execs /usr/bin/bwrap, and /usr/bin/xdg-dbus-proxy
# to filter the session bus, both by absolute path, both baked in beside the
# helper path above. The webkitgtk6.0 rpm Requires both by name, so a container
# with the WebKitGTK devel headers has them by construction; a *user's* machine
# that never installed WebKitGTK has neither, which is the whole case this
# AppImage is for. Passed as --executable so their own DT_NEEDED entries
# (libcap, libselinux) are bundled -- a planted binary that cannot start is
# the same gap one level down.
for tool in bwrap xdg-dbus-proxy; do
    tool_path=$(command -v "$tool" 2>/dev/null || true)
    if [ -z "$tool_path" ]; then
        echo "error: $tool is not installed" >&2
        echo "  WebKitGTK execs it by absolute path for its own sandbox, and the" >&2
        echo "  AppImage would carry no copy to plant on a host that lacks one" >&2
        exit 1
    fi
    deploy_args+=(--executable "$tool_path")
done

"$tools_dir/linuxdeploy-${appimage_arch}.AppImage" \
    --appdir "$appdir" \
    "${deploy_args[@]}" \
    --desktop-file "$appdir/io.github.damnshabu.Stacked.desktop" \
    --icon-file "$appdir/io.github.damnshabu.Stacked.png"

echo "==> laying out what WebKitGTK reaches by absolute path"
# linuxdeploy was just given each helper as an --executable so their own
# library dependencies land in usr/lib, but linuxdeploy places binaries named
# as --executable next to usr/bin, not back where WebKitGTK's ProcessLauncher
# expects to find them. The layout below is not decoration:
# crates/cordial-shell/src/webkit_helpers.rs copies the helpers and the
# injected bundle out of these two directories *by these names*, and AppRun
# plants the two sandbox tools from usr/bin. Change one here and change it
# there. (The arrows below are the Fedora-era binds AppRun used to make; they
# are history, kept with the measurement that follows.)
#
#   usr/libexec/webkitgtk-6.0          -> /usr/libexec/webkitgtk-6.0
#   usr/lib/webkitgtk-6.0/injected-bundle
#                                      -> /usr/lib64/webkitgtk-6.0, or, where
#                                         that cannot be bound, reached by
#                                         WEBKIT_INJECTED_BUNDLE_PATH
#   usr/bin/bwrap, usr/bin/xdg-dbus-proxy
#                                      -> /usr/bin/..., planted only on a host
#                                         that has none
#
# The environment variable that would have made all of this unnecessary,
# WEBKIT_EXEC_PATH, does not exist in the shipped library at all -- zero
# occurrences against thirty-odd other WEBKIT_* names -- and exporting it
# anyway, measured 2026-08-27, left MiniBrowser spawning the *host's*
# WebKitWebProcess. AppRun carries the full measurement and the byte offsets
# of each baked-in path.
#
# **That measurement was of a Fedora-built libwebkitgtk-6.0.so, and this
# script no longer bundles one.** Since ADR-032, `webkit_libexec` above
# resolves to `/usr/lib/x86_64-linux-gnu/webkitgtk-6.0` -- confirmed with
# `grep -abo` against Ubuntu 24.04's own library, 2026-09-13 -- which is a
# single directory serving both the helper processes and the injected
# bundle, not Fedora's split `/usr/libexec/webkitgtk-6.0` plus
# `/usr/lib64/webkitgtk-6.0`. AppRun now binds that merged path too, added
# and re-measured with a live Wayland display the same day: with only the
# Fedora binds, MiniBrowser out of the extracted AppImage failed outright
# with WebKitNetworkProcess not found; with the merged bind added, that
# spawn succeeds. It does not add up to a verified web view yet -- the
# WebProcess that spawns next aborts on its own, `Could not create default
# EGL display: EGL_BAD_PARAMETER`, for a reason not yet established. See
# AppRun for the full measurement and what has and has not been ruled out.
install -d "$appdir/usr/libexec/webkitgtk-6.0"
find "$webkit_libexec" -maxdepth 1 -type f -executable -exec \
    install -m755 {} "$appdir/usr/libexec/webkitgtk-6.0/" \;
install -d "$appdir/usr/lib/webkitgtk-6.0/injected-bundle"
find "$webkit_bundle" -maxdepth 1 -name '*.so' -exec \
    install -m755 {} "$appdir/usr/lib/webkitgtk-6.0/injected-bundle/" \;
# linuxdeploy puts --executable binaries in usr/bin already, but say so
# explicitly rather than depending on that: AppRun tests for these two paths
# by name and silently skips planting them if they are absent, which is
# exactly the kind of quiet gap this file exists to avoid.
for tool in bwrap xdg-dbus-proxy; do
    [ -x "$appdir/usr/bin/$tool" ] || install -m755 "$(command -v "$tool")" "$appdir/usr/bin/$tool"
done
# WebKitGTK also reads its own injected bundle and sandbox profile from
# beside the libexec directory in some layouts; copied best-effort rather
# than gated on, since an absent one is a narrower loss (likely the GPU
# process sandbox) than an absent helper binary is.
webkit_share=$(webkit_pkg_files | grep -m1 '/share/webkitgtk-6.0$' || true)
if [ -n "$webkit_share" ] && [ -d "$webkit_share" ]; then
    install -d "$appdir/usr/share/webkitgtk-6.0"
    cp -a "$webkit_share/." "$appdir/usr/share/webkitgtk-6.0/"
fi

echo "==> pointing the bundled WebKitGTK at a helper directory Stacked stages"
# The directory string compiled into libwebkitgtk-6.0.so is the only thing
# WebKitGTK consults for its helpers (WEBKIT_EXEC_PATH is developer-mode only),
# and the paths above exist on almost no host this AppImage runs on -- v0.21.3
# aborted the client on "Servers" for want of one, inside the Roblox manager's
# Flatpak, where no mount namespace could have made it exist. So the string is
# rewritten, same length, to /tmp/.stacked-webkit-<hash of the helpers>, and
# the client copies the helpers there before its first web view
# (crates/cordial-shell/src/webkit_helpers.rs, ADR-045). Recorded in NOTICE and
# in the licence directory, because it is a modification of an LGPL library.
#
# Debian's layout is assumed and checked rather than guessed at: one merged
# directory holding the helpers with injected-bundle inside it, so one string
# prefix covers both. The patcher refuses unless that prefix occurs only as
# whole strings, and the build stops if it refuses.
if [ "$webkit_bundle" != "$webkit_libexec/injected-bundle" ]; then
    echo "error: WebKitGTK's injected bundle ($webkit_bundle) is not inside its helper" >&2
    echo "  directory ($webkit_libexec); the helper-dir patch assumes Debian's merged layout" >&2
    exit 1
fi
webkit_lib="$appdir/usr/lib/libwebkitgtk-6.0.so.4"
helper_key=$(cat "$appdir"/usr/libexec/webkitgtk-6.0/WebKit*Process \
    "$appdir"/usr/lib/webkitgtk-6.0/injected-bundle/*.so | sha256sum | cut -d' ' -f1)
staged_dir=$(cargo run --release --locked -p cordial-shell --example patch_webkit_helper_dir -- \
    "$webkit_lib" "$webkit_libexec" "$helper_key")
install -d "$appdir/usr/share/stacked"
printf '%s\n' "$staged_dir" > "$appdir/usr/share/stacked/webkit-helper-dir"
{
    echo "libwebkitgtk-6.0.so.4 in this AppImage is Ubuntu's libwebkitgtk-6.0-4"
    echo "$(dpkg-query -W -f='${Version}' libwebkitgtk-6.0-4 2>/dev/null || echo '(version unknown)'),"
    echo "LGPL-2.1+/BSD, modified by the Stacked build: every occurrence of the C string"
    echo "  $webkit_libexec"
    echo "was overwritten in place with the equally long"
    echo "  $staged_dir"
    echo "so the library looks for its helper processes where Stacked puts them."
    echo "Nothing else was changed. The source is Ubuntu's webkitgtk source package"
    echo "of that version; the change is packaging/appimage/build-appimage.sh and"
    echo "crates/cordial-shell/src/webkit_helpers.rs in Stacked's own source."
} > "$licdir/webkitgtk-MODIFIED.txt"
webkit_copyright=/usr/share/doc/libwebkitgtk-6.0-4/copyright
[ -f "$webkit_copyright" ] && install -Dm644 "$webkit_copyright" "$licdir/webkitgtk-copyright.txt"

echo "==> completing the dependency closure linuxdeploy's excludelist dropped"
# linuxdeploy carries its own fixed list of libraries it assumes every host
# already has, and does not copy them regardless of what --executable or
# --library named -- see its own `excludelist`. That assumption is a
# reasonable one for a stock desktop and a wrong one for a minimal container,
# which is exactly what an AppImage's own premise ("runs on a host that
# installed nothing else for it") should not lean on. Measured here on
# 2026-09-13: linuxdeploy printed "Skipping deployment of blacklisted library
# .../libharfbuzz.so.0" while bundling this AppDir, and the resulting image
# then failed outright on a bare `ubuntu:24.04` container with
# `cordial-shell: error while loading shared libraries: libharfbuzz.so.0:
# cannot open shared object file` -- the exact host this AppImage claims to
# support, refusing it for a library the bundler decided was not its job.
#
# The fix computes the closure itself rather than trusting linuxdeploy's list
# or hardcoding names: read each bundled ELF's own `DT_NEEDED` entries with
# `patchelf --print-needed` (works on a stripped binary; that is section-
# header debug info, not this), skip anything already sitting in the AppDir
# and anything on the never-bundle list below, and copy the rest in from the
# build container by way of `ldconfig -p`. Copying can introduce a library
# that itself needs a further one linuxdeploy also skipped, so this runs to a
# fixed point rather than once.
#
# Two families are left to the host on purpose, and the first pass of this
# fix copied one of them in before that was noticed -- worth recording so it
# is not tried again. `stacked`/`cordial-run` carry `RUNPATH
# $ORIGIN/../lib` (`readelf -d`, this pass), and copying `libc.so.6` and
# `ld-linux-x86-64.so.2` into that directory put them ahead of the host's own
# in the dynamic linker's search order for `DT_NEEDED` resolution -- while the
# *interpreter* stays the host's regardless, fixed at link time in
# `PT_INTERP`, which the kernel loads by absolute path before RUNPATH exists
# to consult. Loading a foreign libc against the host's ld.so is the same
# mismatched-pair failure the bundled-loader prototype was rejected for
# elsewhere in this file, reached by RUNPATH instead of by rewriting
# `PT_INTERP` on purpose. `libstdc++.so.6`, `libgcc_s.so.1` and the rest of
# glibc's own component libraries carry the same ABI coupling to whichever
# libc actually loads and are excluded for the same reason. None of them
# needs bundling regardless: unlike `libharfbuzz`, they are present on any
# glibc host by construction, which is the entire justification the
# `objdump`-based glibc-symbol floor above relies on already.
#
# The second is the graphics stack: nothing renders without a matching driver
# underneath, and bundling a driver-adjacent library ties the AppImage to
# whatever GPU stack happened to be in the build container.
# The dynamic linker's own soname is not spelled the same way on every
# architecture -- glibc's aarch64 loader is `ld-linux-aarch64.so.1`, not the
# x86_64 `ld-linux-x86-64.so.2` -- so this is read off the interpreter this
# container's own compiler actually produced rather than assumed. `readelf -p
# .interp` on either of the two binaries just linked answers that directly,
# with no case statement mapping `uname -m` onto a loader name that could
# itself go stale on a third architecture.
ld_linux=$(readelf -p .interp "$appdir/usr/bin/stacked" 2>/dev/null \
    | grep -oE 'ld-linux[a-zA-Z0-9._-]*\.so\.[0-9]+' | head -1)
if [ -z "$ld_linux" ]; then
    echo "error: could not read the ELF interpreter out of stacked's .interp section" >&2
    exit 1
fi
#
# libwayland-* belongs to that family and was missed until v0.21.2. The host's
# Mesa links against the host's libwayland, and AppRun's LD_LIBRARY_PATH puts
# a bundled copy ahead of it: v0.21.2 shipped ubuntu:24.04's 1.22, Mesa 26
# built against 1.24 needs `wl_fixes_interface`, and every Vulkan ICD and
# Mesa's EGL failed to load with `undefined symbol: wl_fixes_interface`. The
# engine got no device and the window stayed an empty canvas, 0 presents.
never_bundle_libs="libEGL.so.1 libGLX.so.0 libGL.so.1 libOpenGL.so.0 libGLdispatch.so.0 libgbm.so.1 libdrm.so.2 libGLESv2.so.2 libwayland-client.so.0 libwayland-egl.so.1 libwayland-cursor.so.0 libwayland-server.so.0 libc.so.6 libm.so.6 libdl.so.2 libpthread.so.0 librt.so.1 libresolv.so.2 libutil.so.1 libnsl.so.1 libanl.so.1 libcrypt.so.1 $ld_linux libstdc++.so.6 libgcc_s.so.1"
is_never_bundled() {
    local name="$1" g
    for g in $never_bundle_libs; do
        [ "$name" = "$g" ] && return 0
    done
    return 1
}

# The list above only stops the closure pass copying these in; linuxdeploy's
# own walk copied libwayland-* before it ran, so remove what is already there.
for lib in $never_bundle_libs; do
    if [ -e "$appdir/usr/lib/$lib" ]; then
        rm -f "$appdir/usr/lib/$lib"
        echo "  removed $lib: the host's graphics stack must load its own"
    fi
done

# Bundled GIO TLS module: Ubuntu's libgio dlopen()s libgiognutls.so from its
# compiled-in /usr/lib/x86_64-linux-gnu/gio/modules, which does not exist on
# non-Debian hosts. Bundle only libgiognutls.so (not libproxy/gnome-proxy/dconf)
# before the closure loop so the loop also pulls in libgnutls and its deps.
echo "==> bundling GIO TLS module"
gio_modules_dir=$(pkg-config --variable=giomoduledir gio-2.0 2>/dev/null || true)
if [ -z "$gio_modules_dir" ] || [ ! -f "$gio_modules_dir/libgiognutls.so" ]; then
    echo "error: libgiognutls.so not found (pkg-config giomoduledir='$gio_modules_dir'; install glib-networking)" >&2
    exit 1
fi
install -d "$appdir/usr/lib/gio/modules"
install -m644 "$gio_modules_dir/libgiognutls.so" "$appdir/usr/lib/gio/modules/libgiognutls.so"
patchelf --set-rpath '$ORIGIN/../..' "$appdir/usr/lib/gio/modules/libgiognutls.so"
if command -v gio-querymodules >/dev/null 2>&1; then
    gio-querymodules "$appdir/usr/lib/gio/modules"
fi

pass=0
added=1
while [ "$added" -gt 0 ]; do
    pass=$((pass + 1))
    added=0
    while IFS= read -r -d '' elf; do
        while IFS= read -r needed; do
            [ -z "$needed" ] && continue
            is_never_bundled "$needed" && continue
            [ -e "$appdir/usr/lib/$needed" ] && continue
            src=$(ldconfig -p 2>/dev/null | awk -v n="$needed" '$1 == n { print $NF; exit }')
            if [ -z "$src" ] || [ ! -e "$src" ]; then
                echo "error: $elf needs $needed, which is neither bundled nor on this build host" >&2
                echo "  linuxdeploy's excludelist dropped it, assuming a host has it -- this one" >&2
                echo "  does not, so the AppImage would fail the same way on a real one" >&2
                exit 1
            fi
            cp -L "$src" "$appdir/usr/lib/$needed"
            chmod 644 "$appdir/usr/lib/$needed"
            patchelf --set-rpath '$ORIGIN' "$appdir/usr/lib/$needed"
            echo "  completed closure: $needed (needed by ${elf#"$appdir"/}, dropped by linuxdeploy's excludelist)"
            added=$((added + 1))
        done < <(patchelf --print-needed "$elf" 2>/dev/null || true)
    done < <(find "$appdir/usr/bin" "$appdir/usr/lib" "$appdir/usr/libexec" \
        -type f \( -executable -o -name '*.so*' \) -print0 2>/dev/null)
    echo "  pass $pass: completed $added"
done

echo "==> compiling GSettings schemas into the AppDir"
# Looked up by GIO through GSETTINGS_SCHEMA_DIR at runtime (see AppRun), not
# discoverable from any binary's DT_NEEDED entries, so linuxdeploy's walk
# above never touches this. Best-effort: GTK4/libadwaita read a handful of
# schemas for things like colour-scheme preference, and their absence is a
# fallback-to-default rather than a crash, which is a materially smaller risk
# than the WebKitGTK helper binaries above -- hence no hard failure here.
schemas_src=/usr/share/glib-2.0/schemas
if [ -d "$schemas_src" ]; then
    install -d "$appdir/usr/share/glib-2.0/schemas"
    cp "$schemas_src"/*.xml "$appdir/usr/share/glib-2.0/schemas/" 2>/dev/null || true
    glib-compile-schemas "$appdir/usr/share/glib-2.0/schemas"
else
    echo "warning: $schemas_src not found; the AppImage ships no compiled GSettings schemas" >&2
fi

echo "==> checking every bundled ELF against the glibc floor"
# **This is the check that already existed and was pointed at the wrong
# files, and v0.13.2 shipped broken because of it.**
#
# `check-glibc-floor.sh` was written after one `log10f@GLIBC_2.43` made
# v0.10.0's rpm uninstallable, and its own header predicted this exact
# outcome: "The AppImage had it too, and that one bundles no libc at all, so
# the format whose whole purpose is running anywhere would have run on Fedora
# 44 and nothing else." The release workflow then ran it over the two
# binaries under `target/release/` and nothing else -- so Cordial's own two
# binaries were held at GLIBC_2.39, and the
# hundred-odd libraries linuxdeploy copies out of this Fedora 44 container
# were never looked at.
#
# Measured on the shipped v0.13.2 AppImage on 2026-09-13: both Cordial
# binaries at GLIBC_2.39, and eighteen bundled libraries at GLIBC_2.43 --
# among them libgtk-4.so.1, libglib-2.0.so.0 and libwebkitgtk-6.0.so.4, which
# is to say the ones nothing can start without. On any host older than Fedora
# 44 the loader refuses them all before `main` and the user sees a wall of
# "version `GLIBC_2.43' not found", one line per library. It reads like
# missing dependencies. Every dependency is present; they are simply built
# against a libc the host has not got, and an AppImage cannot bundle the libc
# that would satisfy them.
#
# So the gate runs over the whole AppDir, here rather than only in CI, because
# this script is also run by hand and a check that only fires in a workflow is
# a check somebody can ship around.
mapfile -t appdir_elves < <(
    find "$appdir" -type f \( -name '*.so' -o -name '*.so.*' -o -perm -u+x \) -print0 \
        | xargs -0 -r file --mime-type -- \
        | awk -F': ' '$2 ~ /application\/x-(sharedlib|executable|pie-executable)/ {print $1}'
)
if [ "${#appdir_elves[@]}" -eq 0 ]; then
    echo "check-glibc-floor: found no ELF files in $appdir, which cannot be right" >&2
    exit 2
fi
echo "    ${#appdir_elves[@]} ELF files to check"
if ! "$repo/packaging/check-glibc-floor.sh" "${appdir_elves[@]}"; then
    cat >&2 <<'FLOOREOF'

The AppImage was not written.

One or more bundled libraries need a newer glibc than the floor, which means
this image would fail to start on every host older than the container it was
built in -- the failure mode v0.13.2 shipped with. The libraries named above
came out of this build container, so the fix is not in Stacked's own code:
either build the image on a base whose glibc is at or below the floor, or
bundle the loader and libc alongside them and exec through it. Do not raise
CORDIAL_GLIBC_FLOOR to make this pass; that silently drops distributions.
FLOOREOF
    exit 1
fi

echo "==> appimagetool"
outfile="$outdir/Stacked-${CORDIAL_DESCRIBE}-${appimage_arch}.AppImage"
mkdir -p "$outdir"
ARCH="$appimage_arch" "$tools_dir/appimagetool-${appimage_arch}.AppImage" "$appdir" "$outfile"

chmod +x "$outfile"
ls -lh "$outfile"
echo "built: $outfile"
echo
echo "Not yet launched: no AppImage has been run since \`stacked\` replaced the"
echo "GTK launcher. The last image that was, on 2026-08-27, was Fedora-built and"
echo "predates ADR-032 moving the base to ubuntu:24.04."
echo
echo "The web view: the bundled libwebkitgtk-6.0.so is patched to look for its"
echo "helper processes in /tmp/.stacked-webkit-<hash>, which the client stages"
echo "before its first web view (ADR-045). Measured 2026-10-01 inside the Roblox"
echo "manager's Flatpak and a Fedora 44 root. The GIO TLS module"
echo "(libgiognutls.so) is bundled via GIO_MODULE_DIR: a TLS handshake to"
echo "www.roblox.com through the bundled libgio succeeded in fedora:44, archlinux"
echo "and ubuntu:24.04 containers (2026-12-14). openSUSE has no"
echo "/etc/ssl/certs/ca-certificates.crt; AppRun binds the host bundle in under that"
echo "name (the bind was measured; a TLS handshake through it was not)."
