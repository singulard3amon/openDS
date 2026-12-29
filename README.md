# openDS

**openDS** is an open-source reimplementation of the engine of **Dark Souls: Prepare to Die
Edition** (the 2012 PC release), written from scratch in Rust. It reads the game files from
**your own copy** and aims to play, look and sound like the original. It targets macOS, Windows,
Linux and Linux handhelds such as the R36S (ArkOS).

> **Alpha (0.1.0-alpha.1).** Every map loads, and a new game plays from the title screen through
> the Undead Asylum, Firelink Shrine, the Undead Burg and on. Combat, enemy AI, bosses, magic,
> NPCs, shops, saves, sound, movies and cutscenes all work, but much is still approximate or
> missing. [docs/STATUS.md](docs/STATUS.md) lists what works, and [ROADMAP.md](ROADMAP.md) lists
> what comes next.

> **No game data is included.** You need your own PC copy of *Dark Souls: Prepare to Die
> Edition*. openDS is an unofficial fan project. It is not affiliated with or endorsed by
> FromSoftware or Bandai Namco. "Dark Souls" is their trademark.

## Contents

- [Highlights](#highlights)
- [Platforms](#platforms)
- [What you need](#what-you-need)
- [Build and run](#build-and-run)
  - [macOS](#macos)
  - [Windows](#windows)
  - [Linux](#linux)
  - [R36S / ArkOS (handheld)](#r36s--arkos-handheld)
  - [Movies (optional, all platforms)](#movies-optional-all-platforms)
- [Playing](#playing)
- [Running the tests](#running-the-tests)
- [Project layout](#project-layout)
- [How openDS is made](#how-opends-is-made)
- [Contributing](#contributing)
- [Licence and legal](#licence-and-legal)
- [Acknowledgements](#acknowledgements)

## Highlights

Everything comes from the game's own data, read at run time:

- **The world:** all maps with their materials, lightmaps, fog and lighting banks, the sky,
  water, draw groups, shadows and point lights.
- **The hero:** your class and gift, equipment swapping, levelling, hollowing and humanity,
  and DS1's own animations and timing. That covers rolls, backsteps, ladders, falls, kicks,
  jump and plunging attacks, two-handing, guarding, parries, backstabs and ripostes.
- **Combat:** damage from the game's parameter tables (weapon scaling, defences, poise and
  staggers). Status effects such as poison, toxic, bleed and curse work, along with lava, the
  slowing water and the poison swamp.
- **Enemies** run DS1's own compiled Lua AI scripts.
- **Bosses** run on the map's event scripts: fog walls, health bars, phases, tail cuts and
  VICTORY ACHIEVED.
- **Magic and items:** sorceries, miracles and pyromancies, bows and crossbows, throwables and
  consumables.
- **NPCs:** dialogue with voices and subtitles, shops, the Fire Keeper, and summoning Solaire
  and other NPC phantoms.
- **Menus** use DS1's own layouts and fonts: the title screen, character creation with name
  entry, the inventory, equipment, status, level up and the bonfire menu.
- **Sound** comes from the game's FMOD banks: music, ambience, voices, and footsteps that
  depend on the floor.
- **Movies and cutscenes:** the opening, title and ending movies (converted once with ffmpeg),
  and in-engine cutscenes with subtitles.
- **Saves:** four save slots, plus dev tools for testing (start anywhere, god mode, every item,
  max level, fast travel).

## Platforms

| Platform | Status |
|---|---|
| macOS on Apple Silicon | Main development platform. Builds without warnings, all tests pass, plays at 60 fps. |
| macOS on Intel | Should work the same way (Homebrew in `/usr/local` is found too). Not tested. |
| Windows 10/11 x86_64 | Built and played at the start of development (early December 2026), before audio, movies and saves were added. Not re-verified since; reports welcome. |
| Linux x86_64 / aarch64 desktop | Not tested yet. It uses the same OpenGL ES 2.0 path as the handhelds. |
| R36S and other RK3326 handhelds (ArkOS) | Experimental. **Not tested on hardware yet.** A launcher script is included. |

## What you need

1. **Your own copy of Dark Souls: Prepare to Die Edition for PC.** openDS reads its archives
   directly: `dvdbnd0.bhd5` to `dvdbnd3.bhd5` and their `.bdt` files, about 3.2 GB.
   - The **Remastered** edition uses different formats and is not supported.
   - DSfix and similar mods are not needed. They don't get in the way either.
   - Installs unpacked with UDSFM work only if the original `dvdbnd*` files are still there.
   - On Steam the files are in
     `steamapps/common/Dark Souls Prepare to Die Edition/DATA/`.
   - On a Mac, copy that `DATA` folder from a Windows PC, or use the folder inside a
     CrossOver/Whisky/Wine bottle where the game is installed.
2. **The latest stable Rust**, from [rustup.rs](https://rustup.rs). Development uses Rust 1.100.
3. **SDL2**, for the window, input and sound. The steps for each platform are below.
4. **A GPU with OpenGL 2.1** (macOS, Windows) or **OpenGL ES 2.0** (Linux).
5. **Memory:** about 4 GB at standard settings, or about 2 GB with `--low`.
6. **ffmpeg** (optional), used once to convert the game's movies so every platform can play
   them.

> **Always point openDS at the `DATA` folder**, the one that holds `dvdbnd0.bhd5`. The parent
> folder also works for the archives, but the converted movies are looked for next to the
> archives, in `DATA/movWW/opends/`.

## Build and run

Get the source first: download it as a ZIP from the repository page, or clone it with
`git clone` and the repository's URL. Then follow the steps for your platform inside the
`openDS` folder.

The build makes two programs:

- **`opends-play`** is the game.
- **`opends`** is a command-line tool for inspecting the game files. It's mostly for
  development.

### macOS

Tested on Apple Silicon.

```sh
# 1. Tools: Xcode command-line tools, Rust and SDL2 (Homebrew: https://brew.sh)
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
brew install sdl2

# 2. Build (links Homebrew's SDL2; build.rs finds it, no extra paths needed)
cargo build --release --no-default-features --features play --bins

# 3. Play
./target/release/opends-play "/path/to/DATA"
```

- The window opens at 640x480. Resize it, use `--size 1600 900`, or press F11 / Alt+Enter for
  fullscreen.
- macOS uses a legacy OpenGL 2.1 context, which runs on Metal.
- Homebrew's `sdl2` package is now `sdl2-compat` (the SDL2 API on SDL3). It works as is.
- To build SDL2 from source and link it statically instead, run
  `cargo build --release --features play --bins`. That needs `brew install cmake`.

### Windows

Windows 10/11 x86_64. This route (the GNU toolchain and a static SDL2 built from source) is the
one used during development.

```powershell
# 1. Tools (in PowerShell). Then open a NEW terminal so the PATH changes apply.
winget install Rustlang.Rustup
winget install BrechtSanders.WinLibs.POSIX.UCRT   # gcc (MinGW-w64)
winget install Kitware.CMake
winget install Ninja-build.Ninja
rustup default stable-x86_64-pc-windows-gnu
```

Check that `gcc --version` works. If it doesn't, add WinLibs' `mingw64\bin` folder to your
PATH. winget puts it under
`%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_*\mingw64\bin`.

```powershell
# 2. Build (set these three in every new terminal before building)
$env:CMAKE_GENERATOR = "Ninja"
$env:CMAKE_POLICY_VERSION_MINIMUM = "3.5"
$env:CFLAGS = "-std=gnu11"
cargo build --release --features play --bin opends-play

# 3. Play
.\target\release\opends-play.exe "C:\path\to\DATA"
```

- The result is a single `.exe` with SDL2 linked in, so no DLLs are needed.
- While the game is running, Windows locks `target\`. Close the game before rebuilding, or
  build into another folder with `$env:CARGO_TARGET_DIR = "target2"`.
- The MSVC toolchain may also work. It needs the Visual Studio Build Tools and CMake, and it
  hasn't been tried.

### Linux

x86_64 or aarch64 desktops and laptops. Not tested yet.

```sh
# 1. Tools: a C toolchain, pkg-config and SDL2's development files
sudo apt install build-essential pkg-config libsdl2-dev      # Debian / Ubuntu
# sudo dnf install gcc pkgconf-pkg-config SDL2-devel         # Fedora
# sudo pacman -S base-devel sdl2                             # Arch
# then Rust from https://rustup.rs

# 2. Build (links the system's SDL2)
cargo build --release --no-default-features --features play --bins

# 3. Play
./target/release/opends-play /path/to/DATA
```

- On Linux the game always runs fullscreen with an OpenGL ES 2.0 context. Mesa provides one
  on most desktops.
- Shadows are off by default on Linux. Try them with `OPENDS_SHADOWS=1`.
- On **aarch64** Linux the defaults are the handheld ones: `--low` and a 30 fps cap. Add
  `--high` and `--fps 0` on a strong ARM machine.

### R36S / ArkOS (handheld)

> **Experimental and untested on real hardware.** The R36S has 1 GB of RAM, and even `--low`
> currently peaks around 2 GB at map borders on a desktop. Expect it not to run well yet.
> Memory work is on the [roadmap](ROADMAP.md).

1. **Build an aarch64 Linux binary** that links SDL2 dynamically, so it uses the device's
   SDL2 with its KMSDRM video driver. Build it on an arm64 Linux machine (a Raspberry Pi 4/5,
   an arm64 VM, or an arm64 container on an Apple Silicon Mac):

   ```sh
   sudo apt install build-essential pkg-config libsdl2-dev
   cargo build --release --no-default-features --features play --bin opends-play
   ```

   The binary must not need a newer glibc than the device has. Check with `ldd --version` on
   the device, and build in an environment with the same or an older glibc (an older Ubuntu
   arm64 container, for example).

2. **Copy to the SD card:**

   ```
   /roms/ports/OpenDS.sh                  <- r36s/OpenDS.sh from this repository
   /roms/ports/openDS/opends-play         <- the binary from step 1
   /roms/ports/openDS/DATA/dvdbnd0.bhd5   <- your game files (dvdbnd0..3 .bhd5 and .bdt)
   /roms/ports/openDS/DATA/movWW/opends/  <- converted movies (optional, *.sd.mjpeg + *.mp3)
   ```

3. **Start it** from ArkOS's *Ports* menu. The launcher runs with
   `--low --tex 128 --far 120 --cache ./cache` and writes `openDS/opends.log`.

### Movies (optional, all platforms)

DS1's three movies use Windows-only codecs: the logo before the title screen, the opening,
and the ending credits. They are converted **once** into Motion-JPEG frames and MP3 sound,
which openDS decodes itself on every platform. ffmpeg is needed for the conversion only.

| Where | Install ffmpeg | Convert |
|---|---|---|
| macOS | `brew install ffmpeg` | `tools/convert_movies.sh "/path/to/DATA"` |
| Linux | `sudo apt install ffmpeg` | `tools/convert_movies.sh "/path/to/DATA"` |
| Windows | `winget install Gyan.FFmpeg` | `tools\convert_movies.bat "C:\path\to\DATA"` |
| R36S | Convert on a computer, then copy `DATA/movWW/opends/` | Only the `*.sd.mjpeg` and `*.mp3` files are needed (about 155 MB) |

The files land in `DATA/movWW/opends/` (about 560 MB for all of them). Without them the game
simply skips the movies. Any key, or pad A / B / Start, skips a movie.

## Playing

**Starting:**

- Run `opends-play` with the `DATA` folder as its argument. You can set `OPENDS_GAME_DIR`
  instead.
- The title screen works as in DS1: PRESS START, then NEW GAME.
- Choose a class and a gift, and enter a name (press A / Q on *Name*, then type; ACCEPT needs
  a name).
- Pick a save slot. The opening movie plays, and you wake up in the Undead Asylum.

**Saves:**

- There are four slots, saved as plain-text files in `~/.opends/` (Windows:
  `%USERPROFILE%\.opends\`).
- Set `OPENDS_SAVE_DIR` to use another folder.
- They are openDS's own saves. The original's `DRAKS0005.sl2` can't be imported yet.

### Controls

The keyboard uses DS1 PTDE's default PC layout, with mouse extras.
[docs/DEV_MODE.md](docs/DEV_MODE.md#controls-ds1-ptdes-default-pc-layout) has the full table,
including menus and Mac keyboards.

| Action | Keyboard / mouse | Gamepad (Xbox layout) |
|---|---|---|
| Move / camera | W A S D / mouse, I J K L or arrows | Left stick / right stick |
| Walk | Left Ctrl (hold) | Tilt the stick gently |
| Roll / backstep, dash (hold), jump (tap while dashing) | Space | B |
| Attack (R1) / heavy attack (R2) | H or left click / U | RB / RT |
| Guard (L1) / parry (L2) | Left Shift or right click / Tab | LB / LT |
| Action: talk, open, pick up, bonfire, ladder | Q or Enter | A |
| Use item (Estus) | E | X |
| Lock on | O or middle click | Right stick click |
| Two-hand weapon | Left Alt (or T) | Y |
| Quick slots: spell / item / left weapon / right weapon | R / F / C / V | D-pad up / down / left / right |
| Start menu (inventory, equipment, status, system) | End or Esc | Start |
| Gestures | G | Back / Select |
| Quit | Start menu > System > Quit Game | Start + Back |

### Useful options

| Option | What it does |
|---|---|
| `--low` / `--high` | Lighter settings for weak machines (textures boxed down to 256 px, no normal or specular maps), or the standard ones. |
| `--size 1600 900`, `--fullscreen` | Window size, or start fullscreen (F11 or Alt+Enter toggles it). |
| `--fps 30` | Frame-rate cap (0 = none). |
| `--slot 2`, `--no-title`, `--new-game` | Choose a save slot, skip the title screen, or start a new character in that slot. |
| `--no-movies`, `--no-audio` | Leave out the movies or all sound. |

Visual extras that are still being tuned are off by default. Turn them on with environment
variables, for example `OPENDS_SCATTER=1 OPENDS_REFLECT=1 ./target/release/opends-play …`:

| Variable | Effect |
|---|---|
| `OPENDS_SCATTER=1` | DS1's light scattering: the haze that tints Darkroot and far scenery. |
| `OPENDS_REFLECT=1` | Water mirrors the scene. |
| `OPENDS_TONE=1` | DrawParam tone correction. |
| `OPENDS_NO_SHADOWS=1` / `OPENDS_SHADOWS=1` | Shadows off (desktop) / on (Linux). |
| `OPENDS_LOG=1` | Diagnostics: frame rate, events, hits, saves and more. |

**Testing tools** are described in [docs/DEV_MODE.md](docs/DEV_MODE.md): start in front of any
boss (`--at list`), god mode (F1), every item (F4), max level (F6), fast travel between all
bonfires (F5), and headless screenshots. A `--at` session never touches your saves.

## Running the tests

```sh
# Unit tests only (no game needed):
cargo test --release --no-default-features

# Everything, including about 200 tests that load the real game data and play scenarios
# headlessly (maps, fights, events, menus):
OPENDS_GAME_DIR="/path/to/DATA" cargo test --release --no-default-features
```

- Without `OPENDS_GAME_DIR`, the real-data tests pass without running. Add `-- --nocapture`
  to see their `SKIPPED` notes.
- Set `OPENDS_REQUIRE_GAME=1` to make a missing install fail them instead.
- On macOS and Linux, keep `--no-default-features` so the tests use the system SDL2. On
  Windows, use the build's environment and drop that flag.

## Project layout

```
src/            the engine (~46k lines): one module per file format or system
  bhd5, bnd3, dcx, tpf, dds, flver, hkx, msb, param, fmg, emevd, esd, tae, fev, mtd, nvm, ...
                readers for the game's file formats
  map, character, anim, collide, player, actor, combat, speffect, game, ...
                world building, animation, physics and gameplay
  event, mapevent, talk, lua, aigoal
                DS1's event scripts, NPC talk scripts and Lua AI, run as the game does
  audio, mp3, fev, movie, jpeg, remo
                sound, movies and cutscenes
  instr         the layouts of the event-script instructions DS1 uses
  bin/play.rs   the game: window, rendering (OpenGL 2.1 / GLES 2), input, menus
  main.rs       the `opends` inspection tool
tests/          real-data and scenario tests (skipped without the game)
tools/          movie conversion scripts
r36s/           ArkOS launcher
docs/           status and dev-mode documentation
```

`opends "<DATA>" info | list | param | msb <map> | emevd <map> | esd <file> | tae <file> | ai <map>`
inspects the game files. It's useful when working on the engine.

## How openDS is made

openDS is developed by a solo developer working together with **Claude**, Anthropic's AI
assistant (through Claude Code). The engine code, tests and research notes were written
together in long pair-programming sessions. Behaviour is checked against the game's own data
wherever possible, and against recordings and screenshots of the original game and the
community wikis. Most fixes land with a test that loads the real game data and plays the
situation headlessly.

## Contributing

Bug reports, test results on new platforms and pull requests are welcome. Please read
[CONTRIBUTING.md](CONTRIBUTING.md) first. The short version: never attach game files, and
describe how the original behaves.

## Licence and legal

- openDS is free software under the **GNU General Public License v3.0 or later**. See
  [LICENSE](LICENSE).
- This repository holds **no game files or extracted assets**: no archives, textures, models,
  sounds, movies or saves. Do not add any.
- A few short in-game lines and names are quoted in comments and tests as references.
- To play, you need a legitimately owned copy of Dark Souls: Prepare to Die Edition.
- *Dark Souls* and all related names are trademarks of FromSoftware, Inc. and Bandai Namco
  Entertainment Inc. This project is not affiliated with or endorsed by them.

## Acknowledgements

- The Dark Souls modding and wiki communities, whose decades of format research and game
  knowledge made this possible:
  - The [Fextralife Dark Souls wiki](https://darksouls.wiki.fextralife.com) and the
    [Dark Souls wikidot](http://darksouls.wikidot.com) were used for game mechanics and values.
  - The community's research into DS1's event-script instructions (such as DarkScript3's
    documentation) showed how their arguments are laid out. openDS's own table
    (`src/instr.rs`) holds only those layouts, checked against the game's event files.
- [OpenMW](https://openmw.org), the inspiration for an engine that runs a classic game from its
  original files.
- The Rust crates [`sdl2`](https://crates.io/crates/sdl2), [`gl`](https://crates.io/crates/gl),
  [`png`](https://crates.io/crates/png) and [`flate2`](https://crates.io/crates/flate2).
