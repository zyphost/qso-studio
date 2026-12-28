# QSO Studio

> **This is a modified version** of [jbohack/qso-studio](https://github.com/jbohack/qso-studio), kept by
> zyphost since 2026-12-28. It adds color themes, a gain slider and a time tag switch to the waterfall. The original has the releases,
> documentation and support; please don't report this version's problems there.

**FT8 and FT4 operating, mapping and logging for Windows, macOS and Linux.**

Pick a station from the Call Roster or let QSO Studio rank CQs by the countries, bands and grids
you still need. Follow the exchange on your desktop, phone or tablet. QSO Studio logs completed
contacts in ADIF and can upload them to Logbook of the World (LoTW). It also receives and sends
SSTV pictures, JS8 messages and WSPR beacons.

[**Download the latest release**](https://github.com/jbohack/qso-studio/releases/latest) ·
[Getting started](#getting-started) · [Documentation](#documentation) · [FAQ](#faq) ·
[Support](#support)

[![CI](https://github.com/jbohack/qso-studio/actions/workflows/ci.yml/badge.svg)](https://github.com/jbohack/qso-studio/actions/workflows/ci.yml)
[![License GPL v3 or later](https://img.shields.io/badge/license-GPLv3%2B-blue)](LICENSE)

![QSO Studio Dashboard showing a simulated FT8 contact, live map, waterfall and ranked CQs](docs/dashboard.png)

*Simulated station data.*

## Features

| Feature | What you can do |
|---|---|
| **Dashboard** | Follow the current contact, map, waterfall, spectrum and ranked CQs in one window. |
| **Live map** | See who's calling you, today's contacts and lines between stations working each other. Toggle the lines with **QSOs**. Choose **Clean**, **Detailed** or **Political** (coloured countries with their names, and US, Canadian and Australian state and province lines) in the map legend. |
| **Station selection** | Prioritize new countries, bands and grids. Automatic selection skips stations already worked on the same band that UTC day. |
| **Decoding** | Select Native, WSJT-X, JTDX CE or Hybrid for FT8 and FT4. FT2 uses Native. |
| **Experimental modes** | [FT2](docs/modes.md#ft2-operating), [Super Hound](docs/modes.md#super-hound) and [WSPR monitoring and beacon](docs/modes.md#wspr) use native codecs. |
| **SSTV** | [Receive and send slow-scan TV pictures](docs/modes.md#sstv) on the SSTV calling frequencies, with a gallery of both. |
| **JS8** | [Typed messages](docs/modes.md#js8) with stations using JS8Call, at every speed at once, with its own decoder. |
| **Radio control** | Use native CAT drivers or Hamlib, with transmit watchdogs and high-SWR protection on radios that report SWR. |
| **Logging** | Save contacts in ADIF, play an optional sound when logged and queue LoTW uploads while offline. |
| **PSK Reporter** | See where you're heard and compare signal reports in both directions. |
| **Phone and tablet** | Operate through a browser on a trusted local network. |

## Getting started

You need an amateur radio licence to transmit. Listening, and a [dry run](docs/development.md#dry-run)
with a simulated radio, need neither a licence nor a radio.

### Download and install

Open the [latest release](https://github.com/jbohack/qso-studio/releases/latest) and choose the
package for your computer under **Assets**, or [build it yourself](docs/development.md#building-from-source).

| Platform | Package and installation |
|---|---|
| **Windows 10 or 11** (x86-64) | Run the `-setup.exe` installer, or extract the portable ZIP and open `QSO Studio.exe`. Requires WebView2, included in Windows 11. [Windows setup notes](packaging/windows/README.txt) |
| **macOS 11 or later** | Extract the ZIP matching your Mac (`arm64` for Apple silicon, `x86_64` for Intel) and move `QSO Studio.app` to Applications. If there's no ZIP for your Mac, [build it](docs/development.md#building-from-source). |
| **Linux** (x86-64 or ARM64) | Extract the matching `.tar.gz` and run `./qso-studio`. `./install.sh` adds a menu entry and icon, and `./install.sh --remove` removes them. [Linux setup notes](packaging/linux/INSTALL.txt) |

The downloads aren't signed by Apple or Microsoft, so the first launch may be blocked:

- **macOS:** open the app once, then choose **Open Anyway** under System Settings › Privacy & Security.
- **Windows:** in the SmartScreen message, choose **More info**, then **Run anyway**.

### Requirements

- **To operate:** a [supported radio](docs/radios.md#radios) with CAT control and an audio connection
  to the computer.
- **Clock:** FT8 needs the computer's clock right to within about a second.
- **Linux:** install `libwebkit2gtk-4.1`, `libgtk-3` and `libasound2`. The program needs them to start,
  even with `--headless`. Your account may need to be in the `dialout` group to use the serial port.
- **Optional:** [LoTW uploads](docs/logging.md#lotw) need your LoTW callsign certificate. WSJT-X adds its
  [`jt9` decoder](docs/decoding.md#decoding). Some radios need Hamlib, which WSJT-X includes.

**Tested radios:** Yaesu FT-991A, Xiegu G7250, and FX-4CR running F5BUD firmware 2.19 over USB.
QSO Studio should also work with many other radios, through its built-in drivers or
[Hamlib](docs/radios.md#radios), but they haven't been tested.
[Reports](https://github.com/jbohack/qso-studio/issues) from other radios are welcome.

### First launch

1. Open **Settings** and confirm your call sign and grid. QSO Studio imports available WSJT-X
   settings on first launch, including radio, audio and transmit settings.
2. Check **Radio** for the model, serial port, speed and PTT method. On a dual-port Yaesu
   under Windows, CAT uses the CP210x **Enhanced** COM port.
3. Check the input and output in **Audio**. If devices have identical names, rename them
   in Windows so you can tell them apart.
4. Select the band and FT8 or FT4. Look for signals on the waterfall and decoded messages
   in **Band Activity**. Check **Activity** for connection or audio errors.
5. **LoTW uploads are on by default.** To prevent automatic uploads, turn off **Upload each QSO to
   LoTW as it's logged** in **Settings › LoTW** before operating.
6. Review the [radio safeguards](docs/radios.md#radio-and-safety). When you're
   ready, choose [Manual](docs/operating.md#manual) to pick a station or [Automatic](docs/operating.md#automatic) to run a strategy.

> [!IMPORTANT]
> Connecting does not start operating. **Stop** cancels upcoming transmissions and lets the
> current one finish. **Halt Tx** stops transmit audio immediately, cancels pending transmissions
> and requests PTT release. Use **Ctrl+.** on Windows or Linux, or **⌘.** on macOS.

Want to explore without a radio? [Try a dry run](docs/development.md#dry-run) with simulated hardware and silent audio.

### Phone and tablet

| Call Roster | Band Activity |
|:---:|:---:|
| <img src="docs/phone-roster.png" width="290" alt="Phone roster showing new country, band and grid flags"> | <img src="docs/phone-band.png" width="290" alt="Phone band controls and decoded FT8 messages"> |

*Phone views with simulated station data.*

Turn on local network access in **Settings › Web page** on the station computer, then open the address
shown there on the phone or tablet. [More about phones and tablets](docs/operating.md#phone-and-tablet).

> [!WARNING]
> **Share only on a trusted network.** Anyone who can reach the page can read the log and
> operate the station, including starting transmissions, without a password.

## Documentation

| Guide | What it covers |
|---|---|
| [Operating](docs/operating.md) | Manual and automatic operation, how stations are chosen, goals, propagation, POTA and SOTA, pages, keyboard shortcuts |
| [Other modes](docs/modes.md) | FT2, SuperFox, WSPR, SSTV and JS8 |
| [Radios and safety](docs/radios.md) | Supported radios, PTT, SWR protection, watchdogs, split operation and timing |
| [Decoding](docs/decoding.md) | The decoders and their settings |
| [LoTW, confirmations and QRZ](docs/logging.md) | Certificates, uploads, confirmations and awards |
| [Files and command line](docs/files.md) | Data folder, recovery, running without a window |
| [Development](docs/development.md) | Building, testing, releases and code layout |

## Online services

Decoding, operating and logging work offline. These features contact other services:

| Service | When | What is sent |
|---|---|---|
| Esri map tiles | A map is shown in the Clean or Detailed style | The map area viewed |
| OpenStreetMap Nominatim | A new grid square needs a state or region name | The grid square's coordinates |
| PSK Reporter | See [Pages](docs/operating.md#pages) | Your call sign |
| NOAA and HamQSL | Space weather | No station details |
| LoTW uploads | [Automatic uploads](docs/logging.md#lotw) are on by default. You can also upload the whole log manually. | Signed contacts once a certificate and station location are available |
| LoTW confirmations | [Manual sync](docs/logging.md#confirmations-and-awards) or optional six-hour sync | Your LoTW username, password and confirmation date filter |
| LoTW checks for QRZ Logbook | [Manual checks](docs/logging.md#qrz-logbook) or optional hourly checks | Your saved LoTW username and password, station call sign and last import time go to LoTW |
| ARRL's list of LoTW users | Weekly | No station details |
| WSPRnet and WSPR.live | You choose to upload spots or look up reports | See [WSPR](docs/modes.md#wspr) |
| POTA and SOTA feeds, DXVerify | You refresh the feeds or press **Verify** | See [Operating](docs/operating.md#pota-and-sota) and [Super Hound](docs/modes.md#super-hound) |

## FAQ

**Do I need WSJT-X?** No. QSO Studio has a [built-in decoder](docs/decoding.md#decoding). If WSJT-X is
running and controls the radio, QSO Studio leaves CAT alone, listens on the shared audio
input and follows WSJT-X's band and mode.

**What happens to my existing log?** QSO Studio seeds its own [ADIF log](docs/files.md#files) once from
the WSJT-X log. Writing new contacts back to `wsjtx_log.adi` is optional.

**Can I operate offline?** Local decoding and logging work offline. Map tiles, new region
lookups, PSK Reporter and LoTW need internet access. Pending uploads survive restarts.

**Does it support DXpeditions?** QSO Studio recognizes standard Fox/Hound exchanges.
See [SuperFox reception](docs/modes.md#ft2-and-superfox-reception). See [frequency handling](docs/radios.md#transmit-and-receive-frequencies).

**Can I try it without a radio?** Yes. Use a [dry run](docs/development.md#dry-run). The `--headless` option
alone only hides the window and can still operate real hardware.

## Troubleshooting

| Symptom | What to check |
|---|---|
| No decodes | Check **Settings › Audio**, the waterfall, band and mode. Look in **Activity** for audio or radio errors. |
| Radio won't connect | Check the [radio type](docs/radios.md#radios), port and speed, and whether WSJT-X owns the radio. On Linux, check serial port permissions. |
| Phone can't connect | Check [network sharing](docs/operating.md#phone-and-tablet) on the station computer and use the address shown there. |
| Uploads are waiting | Check the certificate (and its password), the station location in **Settings › LoTW** and internet access. The activity log says what's missing. [Queued uploads](docs/logging.md#lotw) retry every five minutes. |
| Log or settings warning | Follow the [file recovery instructions](docs/files.md#files) before restarting. |

## Support

[Report a bug or request a feature](https://github.com/jbohack/qso-studio/issues). For bugs,
include your operating system, QSO Studio version, radio model and steps to reproduce.

For troubleshooting, open **Activity › Copy support report** on the station computer. Review
the JSON before sharing it. The report includes diagnostic event categories and session
counts for FT8 and FT4, including decoder fallbacks, skipped periods and last and maximum
decode times in milliseconds. It excludes contact details, device names and file paths.

QSO Studio is free. If it's useful to you, you can support its development on
[Ko-fi](https://ko-fi.com/jbohack). The same link is at the end of Settings.

## License

Copyright © 2026 jbohack, Graphite, and the QSO Studio contributors.

QSO Studio is free software: you can redistribute it and/or modify it under the terms of the
[GNU General Public License](LICENSE), version 3 or (at your option) any later version. It comes
with no warranty.

## Credits

QSO Studio builds on the work below, which keeps its own licenses.
[THIRD-PARTY-LICENSES.txt](Resources/THIRD-PARTY-LICENSES.txt) has the notices for the code and the
Rust libraries, and comes with every package.

- **[WSJT-X](https://wsjt.sourceforge.io)** (GPL version 3 or later). Parts of the decoders, code tables
  and protocol details follow its source. Local macOS builds can also bundle its `jt9` decoder and FFTW,
  run as a separate program (`Resources/JT9-NOTICE.txt`).

  > The algorithms, source code, look-and-feel of WSJT-X and related programs, and protocol
  > specifications for the modes FSK441, FST4, FST4W, FT4, FT8, JT4, JT6M, JT9, JT44, JT65, JTMS, Q65,
  > QRA64, ISCAT, and MSK144 are Copyright © 2001-2021 by one or more of the following authors: Joseph
  > Taylor, K1JT; Bill Somerville, G4WJS; Steven Franke, K9AN; Nico Palermo, IV3NWV; Greg Beam, KI7MT;
  > Michael Black, W9MDB; Edson Pereira, PY2SDR; Philip Karn, KA9Q; and other members of the WSJT
  > Development Group.

- **[JS8Call](https://github.com/js8call/js8call)** © 2018 Jordan Sherer (KN4CRD), © 2025 Allan Bazinet
  (W6BAZ) and contributors (GPL version 3 or later). The JS8 modem and message coding (`crates/js8`) are
  written from its source and use its word list and tables. The JS8 test recordings are also from JS8Call.
- **[ft8_lib](https://github.com/kgoba/ft8_lib)** by Kārlis Goba (MIT, `Sources/FTX/LICENSE-ft8_lib.txt`):
  the base of the FT8 and FT4 decoder, and the FT8 test recordings.
- **[KISS FFT](https://github.com/mborgerding/kissfft)** by Mark Borgerding (BSD-3-Clause).
- **[TrustedQSL](https://www.arrl.org/tqsl-download)** (TQSL) 11.35 `config.xml`: © 2001-2015 American Radio
  Relay League, Inc., portions © 2003-2026 The TrustedQSL Developers (BSD-style,
  `Resources/tqsl/LICENSE.txt`). The signer follows TQSL's file formats.
- **[Leaflet](https://leafletjs.com)** 1.9.4 for the maps (BSD-2-Clause,
  `Resources/web/vendor/LICENSE-leaflet.txt`).
- **Map data:** tiles and imagery © Esri and its partners. State and region names ©
  [OpenStreetMap contributors](https://www.openstreetmap.org/copyright) (ODbL). The Political map is made with
  [Natural Earth](https://www.naturalearthdata.com) (public domain).
- **Country file** `cty.dat` by Jim Reisert, AD1C ([country-files.com](https://www.country-files.com)).

QSO Studio is an independent project. It is not made, endorsed or supported by the ARRL, the WSJT
Development Group, the JS8Call developers or any other project or service named here.
