# Development

Building, testing and releasing QSO Studio.

[Back to the README](../README.md)

## Building from source

Install stable Rust with [rustup](https://rustup.rs) and a C compiler. Use MSVC Build Tools
on Windows, Xcode Command Line Tools on macOS or `build-essential` on Linux.
On Ubuntu, install the desktop build dependencies used by the [release workflow](../.github/workflows/build.yml).

```sh
sudo apt-get install build-essential pkg-config libasound2-dev libudev-dev libwebkit2gtk-4.1-dev libgtk-3-dev
```

From the repository root, build the executable in `target/release/`.

```sh
cargo build --release -p qso-studio
```

To create a distribution archive, run `packaging/package.sh` in Bash. It rebuilds the app
and **replaces `dist/`**. On Windows, use Git Bash with 7-Zip on PATH. Set `QSO_STUDIO_ISCC`
to Inno Setup 6's `ISCC.exe` to build the installer alongside the ZIP.

On macOS, `./build.sh` builds and signs `~/Applications/QSO Studio.app` and bundles `jt9`
when WSJT-X and its required libraries are available. If QSO Studio is operating, the script
waits for **Stop** before replacing the app (`FORCE_INSTALL=1` skips the wait). It reopens
the app if it was running.

## Dry run

A dry run uses a simulated radio and silent audio. It skips physical devices, WSJT-X imports
and LoTW uploads. By default it keeps its data under `simulation/` in the data folder.
Explicit `QSO_STUDIO_DATA`, `QSOSTUDIO_SIM_LOG` and `QSOSTUDIO_SIM_ALL` paths are honored,
so use separate test paths. `QSOSTUDIO_SIM_OUT` no longer opens a physical output.

After a desktop build, run one of these examples from the repository root in a fresh shell
with port 8076 free. Confirm **DRY RUN: simulated radio, silent audio** in **Activity**.

**Windows PowerShell** (close this shell afterward to clear the simulation settings)

```powershell
$data = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
$env:QSOSTUDIO_SIMULATE = '1'
$env:QSO_STUDIO_DATA = $data.FullName
$env:QSOSTUDIO_SIM_LOG = Join-Path $data.FullName 'dry.adi'
.\target\release\qso-studio.exe --port 8076
```

**macOS and Linux**

```sh
data=$(mktemp -d) &&
  QSOSTUDIO_SIMULATE=1 QSO_STUDIO_DATA="$data" QSOSTUDIO_SIM_LOG="$data/dry.adi" \
  target/release/qso-studio --port 8076
```

## Testing

[GitHub Actions](../.github/workflows/ci.yml) runs workspace tests and a headless build on
Linux, macOS and Windows for pull requests and pushes to `main`. Linux also runs Clippy
and Windows checks the C decoder against a WAV recording. Changes limited to `README.md`
and `docs/` skip CI. New updates cancel older runs for the same PR or branch.

Use stable Rust with Clippy and a C compiler. The `ci` profile keeps release optimizations
for DSP, disables LTO and uses parallel code generation. To reproduce release checks,
replace `--profile ci` with `--release` in the first three commands.

```sh
cargo test --locked --workspace --profile ci
cargo clippy --locked --workspace --profile ci --all-targets -- -D warnings
cargo build --locked --profile ci -p qso-studio --no-default-features

# Compare verified log updates to complete rebuilds on disposable logs
cargo test --locked --release -p qso-station --lib log_view_latency -- --ignored --nocapture

# Optional synthetic loopback and timed FT8 replay (use jt9 by default)
cargo test --locked --release -p qso-ftx --test ota_loopback -- --ignored --nocapture
cargo test --locked --release -p qso-ftx --test ft8_replay -- --ignored --nocapture

# Seeded FT8 and FT4 signals, including fading, drift, overlap and noise
cargo test --locked --release -p qso-ftx --test decoder_stress -- --ignored --nocapture

# Repeatable FT2 and WSPR receive benchmarks with synthetic signals
cargo test --locked --release -p qso-ftx --test ft2_bench -- --ignored --nocapture
cargo test --locked --release -p qso-ftx --test wspr_tests benchmark_native_receive -- --ignored --nocapture
```

- **Engine and sequencing tests** (`crates/ftx/tests`) run the sequencer through each scenario:
  - full contacts in each mode;
  - give-ups and busy stations;
  - new-country priority;
  - Manual and one-shot behaviour.
- **Over-the-air loopback** (`crates/ftx/tests/ota_loopback.rs`) tests calling and decoding end
  to end with no radio:
  1. it synthesizes a busy band, with noise and a DX station at a set SNR and clock offset;
  2. the app's two decoders run in parallel with the same depth adjustment used on the air.
     The summary reports elapsed time and how often the built-in decoder took over.
  3. At the DX end, `jt9` decodes each transmission. For compound calls, it first hears the
     earlier CQ recording so it can resolve a hashed callsign. Only the current reply counts.
- **Timed FT8 replay** (`crates/ftx/tests/ft8_replay.rs`) runs nine recordings three times
  and reports when local rows were ready, final decode times, fallbacks and matches
  against WSJT-X. The nine recordings contain 90 reference rows and 87 distinct
  messages. For repeated messages in a slot, the distinct count uses the strongest copy.
  Set `QSO_STUDIO_REPLAY_PASSES` to change the run length or `QSO_STUDIO_REPLAY_DEPTH`
  to request depth 1, 2 or 3. Set `QSO_STUDIO_REPLAY_LOCAL=1` to time just the built-in
  decoder at that fixed depth, even without WSJT-X. For replay only,
  `QSO_STUDIO_REPLAY_LOCAL_DEPTH` overrides the built-in depth independently.
  The first pass lists missed and additional messages.
- **Directory replay** uses the same `ft8_replay` command. Set `QSO_STUDIO_REPLAY_DIR`
  to a folder of single-period WAVs (12 kHz mono, 16-bit PCM), and
  `QSO_STUDIO_REPLAY_MODE` to `FT8` or `FT4`. For example, unpack one of the
  on-air suites
  and point it at the folder containing the 240 recordings. It reads each file once
  at the live cutoff, padding shorter files with silence. By default it compares
  the built-in decoder with offline `jt9` at the same depth, without station context.
  Messages must agree within 5 Hz for FT8 or 8 Hz for FT4. A result unique to one
  decoder needs independent verification. Use `QSO_STUDIO_REPLAY_LOCAL=1` to skip
  the external comparison. Unset `QSO_STUDIO_REPLAY_DIR` to return to the nine fixtures.
- **Generic CQ a-priori decoding** uses the native station's generic CQ template
  in directory replay, fresh native runs of the three-way comparison, and
  miss attribution, with no local or DX callsign context. Set
  `QSOSTUDIO_NATIVE_CQ_AP=0` to reproduce the previous replay configuration.
  Use the same setting for comparison and attribution.
- **Three-way comparison** runs QSO Studio, WSJT-X and JTDX Contest Edition
  against the same recordings at the live audio cutoff. With Python 3.11 or
  newer, unpack the on-air suites under one directory (`ft8_onair_1h`,
  `ft4_onair_1h`, optional `crowded_band`). Run from the repository root with
  the two decoder executables on your path or supply their full paths.

  ```sh
  python scripts/decoder_compare.py --mode FT8 --suite /path/to/suites --wsjtx jt9 --jtdx jtdxjt9 --output target/compare-ft8
  ```

  Use `--mode FT4` with a new output directory for FT4. Add `--limit 5` for a
  smoke test. For a depth comparison, use `--jtdx-preset default --depth 2`
  for Normal and `--jtdx-preset default --depth 3` for Deep in separate
  output directories. Depth applies to all three fresh runs. The original
  `suite` preset adds MaxDec options for JTDX FT8. Archived TSVs retain
  their original settings. The directory contains per-decoder TSVs and `summary.json`.
  Reuse matching prior runs with `--wsjtx-tsv`, `--jtdx-tsv` or `--qso-tsv`.
  Use the same recordings and cutoff. `missing_wsjtx.tsv` lists every in-band
  WSJT-X message the native decoder missed, weakest first. Add
  `--require-wsjtx-coverage` to return a failing status for any miss across the
  selected recordings, or when WSJT-X returned no in-band messages. Extra
  messages cannot offset a miss. Counts show agreement by message and
  frequency, with SNR bins from the reference decoder. Native Deep totals
  include display-only history matches. The native replay clears signal tracks
  at gaps in the WAV timestamps, between dates and before undated fixtures.
  Counts measure recovery after the full
  search finishes, regardless of the reply deadline. Only the crowded files
  have reference lists. JTDX reports internal receive time. The WSJT-X time
  includes starting its process for each slot.
- **Miss attribution** explains each reference message the native decoder
  missed. It replays the recordings with a trace of every search candidate,
  then checks each reference message against the audio and tries the native
  demodulator from the best match. Each miss is labeled with the first stage
  that lost it: no nearby candidate, failed sync, failed decode, or a correct
  message rejected by the message checks. The label also says whether the
  message decodes when started from the best match. For misses that
  synchronize but don't decode, it compares the soft bits with the message's
  true codeword. It reports wrong-sign bits and the information each bit
  carries, both at the decoder's scale and at the best scale. It also reports
  whether LDPC then decodes, side by side with decoded messages. Pass the
  archived reference TSVs and, for JTDX, its raw output to count its
  annotations.

  ```sh
  python scripts/decoder_attribution.py --mode FT8 --wavs /path/to/suites/ft8_onair_1h --wsjtx-tsv wsjtx.tsv --jtdx-tsv jtdx.tsv --jtdx-log jtdx.log --raw target/attrib/ft8-raw.tsv --summary target/attrib/ft8.json
  ```

  Use `--depth 2` for Normal and `--reuse` to analyze an existing `--raw` file
  again. Include all reference files in the original run so the replay has
  a probe for each message you want to analyze.
  The raw replay and the optional `--details` file name stations, so
  keep them private. The printed summary contains only counts.
- **Synthetic stress** runs 24 seeded periods per mode at depth 2 by default.
  Set `QSO_STUDIO_REPLAY_DEPTH` to select depth, `QSO_STUDIO_STRESS_PASSES` to
  increase the number of seeds and `QSO_STUDIO_STRESS_JT9=1` to compare offline
  WSJT-X. The test reports recovery by signal level and scenario, latency and
  unexpected messages. No radio is used.
- **FT2 reference replay** uses the JTDX CE synthetic FT2 suite.
  Set `QSO_STUDIO_FT2_REFERENCE` to the directory containing the WAVs and
  `ft2_periods_truth.tsv`. Set `QSO_STUDIO_FT2_CAPTURE_SAMPLES=38400` for the
  live cutoff or leave it unset for all 45,000 samples. Run
  `cargo test --locked --release -p qso-ftx --test ft2_tests decodes_jtdx_reference -- --ignored --nocapture`.
  The test reports a correction for one manifest entry in `260829_235100.wav`.
  WSJT-X confirmed the free-text correction on the time-doubled audio.
- **WSPR cross-checks** use `QSO_STUDIO_WSPR_SAMPLE` pointing to the
  [WSJT-X sample 150426_0918.wav](https://sourceforge.net/projects/wsjt/files/samples/WSPR/150426_0918.wav/download)
  and `QSO_STUDIO_WSPRD` pointing to the standalone WSJT-X `wsprd` executable.
  Run `cargo test --locked --release -p qso-ftx --test wspr_tests -- --include-ignored --nocapture --test-threads=1`
  to check both directions and time the receiver.

On Windows, use the [station soak test](../Tests/Windows-StationSoak.ps1) after building
the release executable. It uses temporary settings, a simulated station and a free loopback
port. It checks the idle station APIs and reports timing, memory, threads and handles.
It stops its own test process when finished. It does not exercise physical audio or RF.

```powershell
.\Tests\Windows-StationSoak.ps1 -DurationSeconds 600 -IntervalSeconds 2
```

## Web interface and releases

- **Web page:** `Resources/web` (plain HTML, CSS and JavaScript; no build step; built into the
  app). With `QSOSTUDIO_WEB_DIR=$PWD/Resources/web`, the app serves the files from there, so a
  page reload picks up edits. The data comes from `/api/<name>` (`crates/station/src/api.rs`).
  See the [interface guide](ui-design.md) for shared controls, labels and layout checks.
- **Waterfall themes:** `Resources/web/themes.js`. After changing one, run
  `node --test Tests/web/themes.test.js`: it checks that signals, lines and text can be seen.
- **Working panel:** `node --test Tests/web/contact.test.js` checks which events it lists.
- **Releases** run through `.github/workflows/build.yml` on version tags. The workflow tests
  and packages Windows (ZIP and installer), macOS and Linux (x86-64 and ARM64), then publishes
  a GitHub Release. To release, set `version` in Cargo.toml, commit, then
  `git tag v<version> && git push origin v<version>` (a tag that doesn't match the version stops
  before anything builds).

## Third-party notices

`Resources/THIRD-PARTY-LICENSES.txt` goes into every package. It lists WSJT-X, JS8Call, KISS FFT, the
WebView2 loader and the Rust libraries. Regenerate it after changing `Cargo.lock` and before a release.
Use Python 3.11 or later and the pinned version of cargo-about from the repository root.

```sh
cargo install cargo-about --version 0.9.3 --locked --features cli
python packaging/licenses/generate.py
```

The script fetches the locked crates, generates notices from their local files and checks each target
in [about.toml](../packaging/licenses/about.toml) against `cargo tree` before writing the file.
Run `python packaging/licenses/generate.py --check` to check the existing file for missing crates and
whitespace errors without cargo-about.

Review any new license for GPL compatibility before adding it to the accepted list.
Edit hand-maintained notices in [about.hbs](../packaging/licenses/about.hbs). These include the two
macOS Security framework crates that cargo-about 0.9.3 misses. When updating them, verify their
versions and license files against the locked crates.

## Layout

```
crates/
  common/    shared types: modes, bands, calls, grids, paths
  ftx/       FT8/FT4, FT2, WSPR, SuperFox reception, optional jt9 and QSO sequencing
  radio/     CAT (Yaesu, Kenwood, FX-4CR, Icom, FT-817, Hamlib's rigctld), PTT, serial ports, unkey-on-crash
  js8/       JS8 modem, message coding and assembly
  sstv/      SSTV decoder and encoder
  audio/     radio audio in and out, resampling, the waterfall
  data/      the log and statistics, LoTW queue, PSK Reporter, propagation, regions
  lotw/      LoTW signing: certificates, station locations, TQSL's upload format
  station/   the station: decoding, Tx timing, logging; the web page's server and API
  app/       the program: window, menus, command line
Sources/FTX/ FT8/FT4 encoder and decoder (C, from ft8_lib)
Resources/   icons, country file (cty.dat), jt9 notice, TQSL's config.xml
  web/         the page (Leaflet in web/vendor)
packaging/   Info.plist, Linux desktop entry and installer, package.sh
Tests/       sample recordings, C decoder tests
```
