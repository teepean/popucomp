# popucomp (OpenPopulous)

A clean-room Rust + SDL3 reimplementation of Bullfrog's **Populous** (1989) and **The Promised Lands**.

No copyrighted game data is included in this repository or in release archives. Provide your own legally obtained original **Amiga `.adf`** disk image(s) (or extracted directory) and/or **MS-DOS `DATA/`** folder.

## Features

- **Hybrid, Amiga-only, and DOS-only asset loading** — reads your original files directly into RAM at startup (~10 ms, strictly read-only, zero disk cache generated).
- **Exact fixed-point simulation** (`pop_sim`) — Bullfrog PRNG, heightmap/tile compiler, settlements, knights, combat, phenomena, divine powers, conquest progression, and DOS `.GAM` save/load.
- **320×200 software framebuffer renderer** — integer-friendly aspect-preserved scaling, HiDPI support, isometric terrain, Amiga 3D cliff skirts (`0x4c`/`0x4d`), minimap, rotated diamond HUD, and stone-border dialogs.
- **Amiga presentation & audio** — `load.pic` title menu, 3-phase bouncing-island intro diorama, victory screen mouth lip-sync, 4-channel Paula audio mixer, Hubbard/Hanlon trackers, and dynamic heartbeat.
- **2-player TCP lockstep multiplayer** — fresh-map host rule sync, saved-landscape checksum validation, in-game chat, and graceful disconnect/desync recovery back to paused 1-player mode.
- **Portable static-SDL3 release builds** — Linux (`x64`), Windows (`x64` & `arm64`), and macOS Universal (`arm64` + `x86_64`).

## Providing Original Game Assets

`popucomp` supports three asset modes depending on what you supply:

| Mode | Required Input | Highlights |
| --- | --- | --- |
| **Hybrid** *(recommended)* | Both `--amiga` and `--dos` | All 10 worlds, 99 Original + 99 Promised Lands levels, `KEYS.DAT`, VGA icons/font, Amiga tiles (default; switchable via `--tiles dos`), Amiga 3D cliff skirts & monsters, Paula SFX/music/speech, intro diorama, victory lip-sync. |
| **Amiga-only** | `--amiga <adf\|dir>` | Amiga land files & tiles, 3D cliff skirts & monsters, Paula SFX/music/speech, intro diorama, victory lip-sync, 99 levels (falls back to clean-room 8×8 UI font if `populous.prg` is unrecognized). |
| **DOS-only** | `--dos <DATA_DIR>` | All 10 worlds, 99 Original + 99 Promised Lands levels, `KEYS.DAT`, VGA tiles/sprites/icons/font, fallback title/victory screens (no Amiga Paula audio). |

### Auto-Discovery

When neither `--amiga` nor `--dos` is passed, `popucomp` searches the current working directory and its parent directory for:

1. A `DATA/` directory (case-insensitive) containing `WORLD.DAT`.
2. `.adf` files directly in the current working directory, or inside subdirectories whose name contains `populous` (falling back to the parent directory if none are found in the current working directory).

### Explicit Paths

```bash
# Hybrid (Amiga tiles preferred by default)
./popucomp --amiga "/path/to/Populous.adf" --dos "/path/to/DATA"

# Hybrid with DOS terrain tiles (keeps Amiga cliff skirts, monsters, audio, and intro)
./popucomp --amiga "/path/to/Populous.adf" --dos "/path/to/DATA" --tiles dos

# Multiple Amiga disks or extracted directories (--amiga is repeatable)
./popucomp --amiga "/path/to/Disk1.adf" --amiga "/path/to/Disk2.adf"

# Amiga-only
./popucomp --amiga "/path/to/Populous.adf"

# DOS-only
./popucomp --dos "/path/to/DATA"
```

If no usable assets are found, `popucomp` opens a diagnostic dialog listing missing items and searched paths (press `Esc` to exit).

## CLI Options

```text
popucomp (OpenPopulous)
Usage: popucomp [OPTIONS]

Options:
  --amiga <path>             Amiga ADF or extracted data directory (repeatable)
  --dos <path>               DOS DATA directory
  --saves <dir>              Save game directory (default: saves)
  --tiles amiga|dos          Preferred tile source in Hybrid mode (default: amiga)
  --host <port>              Host a 2-player TCP lockstep session
  --connect <host:port>      Connect to a 2-player TCP lockstep host
  --headless-verify <dir>    Render title/intro/gameplay/victory PPMs and exit
  -h, --help                 Show this help message
```

## Controls

Gameplay and Paint Map bindings are loaded from `DATA/KEYS.DAT` when present (otherwise using the built-in identical default tables), plus window/utility shortcuts and extra Paint helpers.

### Global Shortcuts

| Key | Action |
| --- | --- |
| `Alt+Enter` | Toggle fullscreen |
| `F12` | Save screenshot (`screenshot_0001.ppm`, ...) to `--saves` |
| `Ctrl+Esc` | Quit |

### Title, Intro Diorama & Victory Screens

| Screen | Input | Action |
| --- | --- | --- |
| Title Menu | `1` / click `TUTORIAL` | Start Tutorial |
| Title Menu | `2` / click `CONQUEST` | Start Conquest |
| Title Menu | `3` / click `CUSTOM` | Start Custom game |
| Intro Diorama | Any key or left-click | Return to Title Menu |
| Victory Screen | Any key or click | Continue to next conquest map (or Title Menu after final map) |

### Gameplay (`KEYS.DAT` Table 0)

| Key | Action |
| --- | --- |
| `Shift+S` | Slower simulation speed (`frame_delay + 1`) |
| `Alt+S` | Faster simulation speed (`frame_delay - 1`, range `2.0–24.0 Hz`, default `~6.1 Hz`) |
| `Z` | Toggle Pause |
| `G` | Open Game Setup dialog |
| `B` / `Shift+B` | Open Opponent / Own Player Options |
| `F9` | Open 2-player Chat modal |
| `F10` / `Shift+F10` | Toggle Music / Toggle SFX |
| `Ctrl+M` | Cycle input mode (`0` keyboard cursor → `1` mouse → `2` magnet → `4` raise/lower) |
| `/` | Human Auto-Flatten settlement under cursor |
| `Num *` | 3-tick Raise Land burst |
| `Num +` / `Enter` | Raise Land / Lower Land at cursor |
| `P` / `Q` / `S` / `K` / `V` / `F` / `W` | Place Papal Magnet / Earthquake / Swamp / Create Knight / Volcano / Flood / Armageddon |
| `NumLock` | Cycle query selection across onscreen entities |
| `F1` | Swap camera with minimap cursor |
| `F2` | Center camera on queried entity |
| `F3` / `F4` | Cycle own Knights / active Fights |
| `F5` / `F6` | Center camera on Papal Magnet / Leader (else Magnet) |
| `F7` / `F8` | Cycle own non-castle Towns / all own Settlements |
| `Shift+F1` / `Shift+F2` / `Shift+F3` / `Shift+F4` | Behavior Mode: **Settle** / **Go to Magnet** / **Gather** / **Fight** |
| `Numpad 1–4, 6–9` (or Arrows, `Home`, `PgUp`, `End`, `PgDn`) | Move keyboard cursor (mode `0`) or scroll camera `±1` |
| `Shift` + direction | Scroll camera `±1` |
| `Alt` + direction | Fast-scroll camera `±8` |
| `Ctrl` + direction | Move minimap cursor |

### Mouse Controls

- **Minimap:** Click to jump camera to that tile.
- **Diamond HUD buttons:** Click to trigger divine powers, scroll camera, switch tools (Query / Raise-Lower / Magnet), change behavior mode, jump to leader/fights/knights/settlements, toggle audio, pause, chat, or open dialogs. Right-clicking Deity Options opens the opponent's options.
- **Viewport:** Left-click raises land / Right-click lowers land (or queries/places magnet/swamp depending on the active tool).

### Paint Map Mode (`KEYS.DAT` Table 1 + Helpers)

| Key | Action |
| --- | --- |
| `F1` / `Shift+F1` | Spawn Good Walker / Good Leader |
| `F2` / `Shift+F2` | Spawn Evil Walker / Evil Leader |
| `F3` / `F4` / `F5` | Place or cycle Tree / Rock / Erase tile |
| `F6` / `Shift+F6` | Good mana `×2 + 500` / Halve Good mana |
| `F7` / `Shift+F7` | Evil mana `×2 + 500` / Halve Evil mana |
| `F8` | 180° mirror map |
| `F9` or `Delete` | Clear entire map to sea |
| `=` / `-` | Next / Previous landscape world |
| `1`–`9` | Switch directly to world `0`–`8` |

### Modal Dialogs

`Esc` closes/cancels, `Enter` confirms, `Tab` / `Up` / `Down` / `Left` / `Right` navigate items, `Backspace` / `Delete` edit text fields. Press `Esc` while waiting for a TCP peer to cancel the pending handshake.

## 2-Player TCP Lockstep Multiplayer

You can start a session from the in-game **Game Setup → Two Players** modal (default port `19890`) or directly from the command line:

```bash
# Host (plays Evil by default when launched via --host)
./popucomp --host 19890

# Client (plays Good by default when launched via --connect)
./popucomp --connect 127.0.0.1:19890
```

- **Fresh maps:** The host's seed, world, game options, player permissions, aggression, rate, and paint mode are authoritative and synced via the 22-byte handshake.
- **Saved landscapes:** Both peers load the same `.GAM` save and verify identical checksums before starting.
- **Disconnects / desyncs:** Turn packets carry the PRNG seed low byte and checksum; mismatches or timeouts (>5 s) cleanly drop back to paused 1-player mode with a status banner.

## Pre-Built Releases

Download portable static-SDL3 binaries from [GitHub Releases](https://github.com/teepean/popucomp/releases):

- `popucomp-linux-x64.tar.gz` (`x86_64-unknown-linux-gnu`)
- `popucomp-windows-x64.zip` (`x86_64-pc-windows-msvc`)
- `popucomp-windows-arm64.zip` (`aarch64-pc-windows-msvc`)
- `popucomp-macos-universal.tar.gz` (`arm64` + `x86_64` Universal `popucomp.app` bundle)

Linux and Windows archives contain `popucomp` (or `popucomp.exe`) and this `README.md`. The macOS archive contains `popucomp.app` and this `README.md` — launch `popucomp.app` from Finder, or pass CLI flags via `./popucomp.app/Contents/MacOS/popucomp` (e.g., `--amiga`, `--dos`, `--host`, `--connect`, `--headless-verify`).

## Building from Source

The default Cargo feature is `sdl-static`, which compiles SDL3 from source via `sdl3-src` and links it statically into `popucomp`.

### Linux

Install build tools and SDL3 system development headers:

```bash
# Ubuntu / Debian
sudo apt-get update && sudo apt-get install -y \
  pkg-config cmake ninja-build \
  libasound2-dev libpulse-dev libpipewire-0.3-dev libjack-dev libsndio-dev \
  libx11-dev libxext-dev libxrandr-dev libxcursor-dev libxfixes-dev libxi-dev \
  libxss-dev libxtst-dev libxkbcommon-dev \
  libwayland-dev libdecor-0-dev wayland-protocols \
  libdrm-dev libgbm-dev libgl1-mesa-dev libgles2-mesa-dev libegl1-mesa-dev \
  libdbus-1-dev libibus-1.0-dev libudev-dev libusb-1.0-0-dev \
  libfribidi-dev libthai-dev

# Arch Linux
sudo pacman -S --needed \
  alsa-lib cmake fribidi hidapi ibus jack libdecor libgl libpulse libthai \
  libusb libx11 libxcursor libxext libxfixes libxi libxinerama libxkbcommon \
  libxrandr libxrender libxss libxtst mesa ninja pipewire sndio \
  vulkan-headers wayland wayland-protocols
```

Build and verify zero external `libSDL3.so` dependency:

```bash
cargo build --release
ldd target/release/popucomp
```

For faster iterative development using a system-installed SDL3 shared library:

```bash
cargo build --no-default-features --features sdl-system
```

### macOS (Local Build & Universal Binary)

```bash
xcode-select --install
brew install cmake ninja

# Native build (Apple Silicon or Intel, static SDL3)
cargo build --release
```

To build a Universal binary (`arm64` + `x86_64`) on macOS:

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=11.0
export CMAKE_OSX_DEPLOYMENT_TARGET=11.0

cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin

mkdir -p target/universal/release
lipo -create \
  target/aarch64-apple-darwin/release/popucomp \
  target/x86_64-apple-darwin/release/popucomp \
  -output target/universal/release/popucomp

lipo -info target/universal/release/popucomp
```

To wrap the universal binary into a Finder-launchable `popucomp.app` bundle (matching the release archive):

```bash
mkdir -p popucomp.app/Contents/MacOS
cp target/universal/release/popucomp popucomp.app/Contents/MacOS/popucomp
chmod +x popucomp.app/Contents/MacOS/popucomp
cat > popucomp.app/Contents/Info.plist <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key>
  <string>popucomp</string>
  <key>CFBundleIdentifier</key>
  <string>com.teepean.popucomp</string>
  <key>CFBundleName</key>
  <string>popucomp</string>
  <key>CFBundleDisplayName</key>
  <string>popucomp</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>CFBundleVersion</key>
  <string>0.1.0</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

# Launch via Finder, or run from Terminal with CLI options:
./popucomp.app/Contents/MacOS/popucomp --amiga "/path/to/Populous.adf" --dos "/path/to/DATA"
```

### Windows

With Rust (MSVC toolchain), CMake, and Visual Studio Build Tools (**Desktop development with C++**; also select the **MSVC ARM64 build tools** component for ARM64):

```powershell
# x64 (static SDL3)
cargo build --release --target x86_64-pc-windows-msvc

# ARM64 (cross-compiled from x64 or native Windows ARM64, static SDL3)
rustup target add aarch64-pc-windows-msvc
cargo build --release --target aarch64-pc-windows-msvc
```

## Testing & Headless Verification

Run the workspace test suite:

```bash
cargo test --workspace
```

Render verification frames (`title.ppm`, `intro.ppm`, `gameplay.ppm`, `victory.ppm`, each `320×200` P6 PPM) without opening a window:

```bash
# Hybrid
./target/release/popucomp \
  --amiga "/path/to/Populous.adf" \
  --dos "/path/to/DATA" \
  --headless-verify /tmp/popucomp_verify_hybrid

# Amiga-only
./target/release/popucomp \
  --amiga "/path/to/Populous.adf" \
  --headless-verify /tmp/popucomp_verify_amiga

# DOS-only
./target/release/popucomp \
  --dos "/path/to/DATA" \
  --headless-verify /tmp/popucomp_verify_dos
```

## Workspace Layout

- `crates/pop_sim` — Pure-Rust deterministic game simulation, AI, world generator, `.GAM` save/load, progression, and lockstep wire protocol.
- `crates/pop_assets` — OFS/FFS ADF reader, PowerPacker 2.0 (`PP20`) decruncher, Amiga hunk parser, Amiga/DOS decoders, and unified in-memory `AssetPack`.
- `crates/pop_app` — SDL3 frontend (`popucomp`), 320×200 framebuffer & isometric renderer, Paula/tracker audio mixer, intro diorama, victory lip-sync, dialogs, input mapper, and TCP lockstep transport.

## Disclaimer

*Populous* and *Populous: The Promised Lands* are trademarks/copyrights of Bullfrog Productions / Electronic Arts. `popucomp` is an independent clean-room engine reimplementation and is not affiliated with or endorsed by EA or Bullfrog.
