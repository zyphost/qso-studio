# Operating guide

Calling and answering stations, choosing who to work, portable operating and the pages of the app.

[Back to the README](../README.md)

## Manual

Choose how to start a contact.

- **Call** next to a CQ, **Answer** next to a station calling you, or double-click any decode.
  QSO Studio works one contact, then stops. If you select a station late, what's left
  of the message still goes out in the current period, up to about 8 s into it for FT8 or 2.5 s
  for FT4. Later calls wait for the next period of the same parity. FT2 always needs a full
  waveform. An opening call cut by more than 4 s of FT8 or 1 s of FT4 doesn't count toward
  the retry limit. Reports and sign-offs still count.
- **Call CQ** calls until someone answers, works them, then stops.

Switching to Manual while the automation is running lets the current contact finish first.

## Automatic

Pick a strategy and press **Start**. Stay with the station while it operates.

| Strategy | What it does |
|---|---|
| **CQ** | Calls CQ and works whoever answers |
| **Answer** | Answers other stations' CQs, best first |
| **Adaptive** | Answers CQs first. When the band is quiet, calls CQ for a few cycles and then goes back to answering. |

CQ and Answer were called Run and Hunt, and Adaptive was called Auto, in earlier versions. Your
saved strategy still works.

## How stations are chosen

- **Priority**:
  1. stations calling you;
  2. new countries;
  3. countries new on this band;
  4. new grids;
  5. then the strongest signal.
- **Skipped**: stations already worked on this band today (UTC), contest CQs, and CQs directed
  somewhere you're not (`CQ DX` from your own country, `CQ JA` and so on). DX means another
  country, here and for DX only.
- **DX only** (the button on the Dashboard, Band Activity and Call Roster): Answer and Adaptive answer
  only CQs from other countries than yours, CQs go out as `CQ DX` (unless Settings › Directed CQ
  has a word of its own), and the lists and maps show only DX. A station calling you is still
  shown and answered, whatever its country.

<details>
<summary>Retries, late answers and logging rules</summary>

- **Gives up** after 2 unanswered calls (configurable), or 4 repeats once a contact is under way,
  then leaves that station alone for 10 minutes.
  - If they keep repeating their report after a give-up, the same contact resumes (grid, start
    time and report kept) for one more round of 4; after that they're left alone for 5 minutes.
- **Moves on** as soon as the station it's calling is heard working someone else. The exceptions:
  - new countries are kept through their pileup (up to 8 periods);
  - so are stations you picked yourself;
  - once such a station is free again (calling CQ), it gets at least one more call; and periods
    spent waiting through its pileup don't count against the contact once it answers.
- **Late answers are still taken.** Giving up only stops the calling: if the station answers a
  period or two later, the contact goes ahead.
- **Logged** when RR73 is sent (CQ), or when RR73, RRR or 73 is received (Answer). A station that
  repeats its R-report within 3 minutes (it missed your RR73) gets RR73 again, never a second log
  entry. A log entry without a grid takes the one the station sent earlier, if heard.
- **False decodes ignored.** A decode that needed the decoder's guess at your call ("a2" and up),
  from a station not heard on its own in the last 30 minutes, isn't treated as a call to you: those
  are usually noise (impossible calls and grids).

</details>

## Goals

Open **Goals** from the sidebar or **More** on a phone. An active goal also appears
on the Dashboard unless privacy mode is on. On the station
computer, choose **New goal** or open a station's details to watch its call or received grid.
Choose the bands and modes, then **Preview matches** to count recent CQs. **Save & watch**
highlights matches and explains them on the Dashboard and in the Call Roster. Only one goal
can be active. **Matches goal** filters the roster on this screen only.

- Watch exact calls (including portable suffixes), countries or four-character grid squares.
  Keep watching, set an expiry, or finish when all targets are worked or confirmed.
  Optional in-app notices repeat at most once per target and band in ten minutes.
- For **New grid squares** and **New entity**, the starting point is what you've already
  worked in those bands and modes. Only later contacts count. **Pause** keeps that starting
  point. **Start over** replaces it with the current log.
- Progress uses the station and WSJT-X logs. A contact needs the same station call and
  station grid, including grid precision. Changing either suspends the goal. Confirmation
  uses `LOTW_QSL_RCVD=Y` or [matched LoTW receipts](logging.md#confirmations-and-awards).
  The LoTW user badge and an upload alone don't count.
- To highlight several groups alongside the active goal, paste up to 64 exact calls per
  group, choose **Keep watching**, then **Save as watchlist**. Pinned lists add badges and a
  **Watchlists** filter to the roster. They follow their own bands, modes and expiry. Only
  the active goal can notify or affect Answer. **Watch** promotes a list to the active goal.
- Watch leaves normal selection in place. To **Answer first**, select Automatic and Answer
  on the station computer while connected and idle on a matching band and mode. Press
  **Start** separately. Callers still come first. Among eligible CQs, Answer considers new
  countries first, then goal matches, then its usual priorities. A match never bypasses
  exclusions or interrupts a contact. Manual, Adaptive and CQ keep their usual behavior.
- Completion or pausing returns Answer to normal priority. Use **Stop** or **Halt Tx** to stop
  operating. Preference clears on stop, disconnect, sleep, restart, a band or mode change,
  a change of station or goal, or enabling privacy mode. A saved Watch survives restart.
  A phone on the trusted network can view, pause and activate saved goals in Watch.
  Privacy mode hides goal details on all screens.

## Personal propagation and Band Scout

Under **Propagation › My station**, compare recent reception by destination, band and mode.
Choose **View path** on an entity in Awards to check the same destination here. For an
all-band or all-mode cell, the station's current band or mode fills in the missing choice.
Worked and confirmed totals use the same scoped log as Awards. A contact alone never
counts as listening coverage. **Create goal** carries the destination, band and mode into
an editable draft. **Active now** lists other openings on this band and mode. Inspect
a sample to see calls and matching watchlists, or open **Live roster** to filter the
current roster by destination. Clear the filter or leave the roster to reset it.

**Active** requires at least one minute monitored, three distinct calls and two periods in
the current five-minute window. **Uncommon** also requires ten or more monitored days for
this UTC hour with that path heard on at most two. Time spent transmitting, retuning, missing
audio and interrupted periods don't qualify as quiet listening. PSK Reporter provides separate,
delayed evidence of who heard you. An opening is an observation, never a command to call.

Turn on **Record listening history** in **Settings › Operating** to retain local aggregates
in `history-v1/` for 1–90 days. Recording defaults off. History is scoped by station call
and grid and stores no archive of decoded calls. The hourly comparison uses up to 30 days,
requiring five monitored minutes per qualifying hour. Clear history separately from your log.

On the station computer, open **Plan an activation** on the portable operating page and
enter the planned Maidenhead grid. The planner compares saved reception by band, mode
and UTC hour over the last 30 completed days within your retention setting. A band and
hour needs at least five minutes of valid listening on each of three days. Results rank
by the share of those days with an identified station heard. A four-character grid
includes its subsquares. A six-character grid requires a matching saved subsquare.
Home-grid history, when shown, is a separate reference. The planner uses local history
with Privacy mode off and makes no radio or logging changes.

In **Propagation › Band Scout**, select up to six bands in the current mode, review the order
and choose 30 or 60 seconds per band. Start locally while idle. On a supported direct serial
connection, Scout sets the dial over CAT, as band changes do. If the radio doesn't take the
command or doesn't report the new dial within 10 seconds, it asks you to move the dial by hand.
Either way it checks idle receive readback and the exact requested frequency, waits for complete
periods and ranks samples using goal matches, new entities and eligible CQs. A phone can follow
and stop a survey. Scout samples never queue a call or start operation.
With the FX-4CR profile, Scout offers the same 80 m through 6 m presets as the Dashboard.

At the end Scout returns to the original dial the same way and verifies it before you resume. If disrupted, reconnect the same
receiver, restore the original frequency and use **Verify return dial**. A pending check in
`scout-recovery-v1.json` blocks operating across restarts. Frequency readback cannot establish
VFO, split, mode or antenna configuration. Check those yourself. Select **Start** separately.

## POTA and SOTA

Open **POTA / SOTA** on the station computer with Privacy mode off. You can prepare
a trip, log contacts and export files offline. No separate logger, mapping service
or format converter is required for these steps.

1. **Prepare the site.** In **Offline reference atlas**, enter references manually
   or import a regional CSV. Save sites for later. Enter a Maidenhead grid or
   coordinates, or request device location once if the browser supports it.
   The plot shows distance and direction to reference points without map tiles.
   Verify park boundaries and the summit activation zone yourself. Copy your
   position and references into the form and check them before starting.
2. **Confirm the activation while idle.** Enter one or more parks with optional
   location codes, a summit, or both. A field grid applies to on-air messages,
   reception history, distance calculations, reporting and the local log. The
   saved home grid remains in Settings. With a different field grid, automatic LoTW
   uploads use a [station location](logging.md#lotw) for that grid when you have one. Otherwise
   they are suspended for those contacts. Use the correct station location when signing.
3. **Operate from the Dashboard.** Use Call, Answer or Manual Call CQ for each
   contact. Automatic contacts stay in the ordinary log without portable tags.
   Confirm the other station's exact call, parks, summit and any separate station
   identity for the next matching QSO on this band and mode within 15 minutes.
   Confirming a site or partner never starts transmission.
4. **Check progress.** Expand the Dashboard strip for separate park and summit
   counts, the last saved contact and review notes. The local estimates track
   10 qualifying QSOs per park and UTC day and 4 distinct summit stations.
   A repeat on another band can advance a park while the summit count stays put.
   The programs determine official credit. With web access enabled, **Share
   counts on LAN** lets a phone follow progress for this activation. References,
   partner details, draft, history, exports and activation controls stay local.
5. **Finish or resume.** Stop operating and end logging before moving. Restart,
   Privacy mode or a new UTC day requires a fresh confirmation. An interrupted
   trip reopens as a draft. If a different field grid expires at UTC midnight,
   the app stops operating and restores the home grid. Confirm the location
   again before operating from the field.
6. **Review the files.** Check the preview and warnings, then download one
   [POTA ADIF](https://docs.pota.app/docs/activator_reference/ADIF_for_POTA_reference.html)
   per park, location and UTC date or SOTA V2 CSV for a summit activation or
   chaser day. Park-to-park and summit-to-summit records retain both ends.
   POTA hunt ADIF is for your records. Upload activator logs and SOTA files
   yourself. Check the UTC date, call, reports and references before submitting.

**Reference lists.** Put a park list in `catalog-imports/pota.csv` or a
[summit list](https://www.sotadata.org.uk/summitslist.csv) in
`catalog-imports/sota.csv` in the [data folder](files.md#files). The atlas accepts
regional subsets with `reference,name,latitude,longitude` or
`SummitCode,SummitName,Latitude,Longitude` headers. Importing replaces the list
for that program. Manual sites and pinned sites missing from the replacement
remain available. The file date indicates cache age. Check any validity dates
against the current program list.

**Hunting and chasing.** Refresh the POTA and SOTA feeds separately. Summit
reports come through [Spothole](https://spothole.app/help/usage/clients).
Reports become cached after five minutes or a refresh failure and expire within
30 minutes. **Heard here** requires a recent local decode of that call on the
same band, with a matching mode when reported. **New references** uses this
callsign's local log. The roster marks possible cross-activation contacts.
Review and confirm references yourself. Spots cannot tune, call or tag a QSO
on their own. **Prepare a self-spot** copies details for you to check and post
on the program website. Privacy mode clears the active labels and spot cache.

## Pages

| Page | What it shows |
|---|---|
| **Dashboard** | Map, current contact, waterfall, CQs from the latest period and clock check |
| **Band Activity** | Full decode lists (as in WSJT-X), Rx frequency, Tune |
| **Call Roster** | Everyone heard recently, with new country, band and grid flags, distance and LoTW status |
| **[Goals](#goals)** | Watch a call, country or grid, follow progress and optionally answer matching CQs first |
| **Map** | Stations on the air and the grids you've worked |
| **Propagation** | Space weather, personal paths, UTC listening history and receive-only Band Scout |
| **[WSPR](modes.md#wspr)** | Monitor WSPR signals, review spots and manage beacon sessions |
| **[SSTV](modes.md#sstv)** | Receive and send slow-scan TV pictures, and browse both |
| **[JS8](modes.md#js8)** | Read and send JS8Call messages |
| **PSK Reporter** | Reception map, signal reports, distances and receivers by band and continent |
| **Log** | Your log |
| **Statistics** | Contact counts and other figures |
| **Activity** | What the app did, and why |
| **Settings** | Station, radio, audio, operating, LoTW, QRZ Logbook, web page |

In **Settings**, use **Jump to section** to reach any section available on your
device. **Back to top** returns to Station. Support is below LoTW confirmations.

**Dashboard** can zoom to the station you're working. The waterfall highlights your Tx
while sending and the other station while listening. Choose its colors in the menu above
it: dark and light themes, one color on black (Night), two colors (Mono), or WSJT-X's
palettes. **Gain** makes signals brighter or dimmer there without
changing reception, and **Times** hides or shows the time of each period. Each device
remembers its own choices. The clock check shows the latest
period's median time offset (DT), orange beyond ±0.5 s and red beyond ±1 s.

**PSK Reporter** shows who heard you in the past 15 minutes, the farthest receiver,
median SNR and a map coloured by SNR. **Both ways** compares reports with your own decodes.
QSO Studio queries [PSK Reporter](https://pskreporter.info) every five minutes while the page
is open or you've transmitted in the past hour. It sends your call sign. Reports lag 5–10 minutes.
After a busy or rate-limit response, QSO Studio waits 15 minutes before trying again.

**Space Weather** updates NOAA feeds every 15 minutes and requests HamQSL data at most once
per hour. Manual refresh follows the same HamQSL limit.

**Hide worked today** (on CQs Now and the Call Roster) drops stations you already worked on this
band today. The station you're working and stations calling you always stay. The choice is saved
on each device.

CQs Now, Band Activity and the Call Roster share a call sign filter. Type part of a call
(`K1ABC`, `VK` or `/P`) to see matches, including stations being called. The filter resets
on restart. Each phone has its own filter.

## Keyboard shortcuts

| Action | Windows and Linux | macOS |
|---|---|---|
| **Halt Tx immediately** | Ctrl+. | ⌘. |
| Start or stop automation, or call CQ in Manual | Ctrl+Enter | ⌘↩ |
| Switch between Automatic and Manual | Ctrl+Shift+M | ⇧⌘M |
| Skip the current contact | Ctrl+Shift+K | ⇧⌘K |
| Move Tx to a clear frequency | Ctrl+Shift+F | ⇧⌘F |
| Toggle privacy mode to hide your call and grid | Ctrl+Shift+P | ⇧⌘P |

## Phone and tablet

| Call Roster | Band Activity |
|:---:|:---:|
| <img src="phone-roster.png" width="290" alt="Phone roster showing new country, band and grid flags"> | <img src="phone-band.png" width="290" alt="Phone band controls and decoded FT8 messages"> |

*Phone views with simulated station data.*

> [!WARNING]
> **Share only on a trusted network.** Anyone who can reach the page can read the log and
> operate the station, including starting transmissions, without a password.

New installations listen only on this computer. Existing installations keep their saved sharing
preference. To share, open **Settings › Web page** on the station computer, enable local network
access and confirm. Open the displayed address on the phone or tablet, then use Share › Add to
Home Screen. On a headless computer you can reach the local page through an SSH tunnel such as
`ssh -L 8075:127.0.0.1:8075 user@station`, then open `http://127.0.0.1:8075/`.

Disable sharing to restore local-only access. The desktop window keeps working.

- **Phone and tablet** controls include Start, Stop, Halt Tx, Tune, mode, band, frequency, calling
  stations and operating settings. The phone stacks pages with tabs along the bottom. Tablets
  use a sidebar.
- **On the station computer**, use the local page for station identity, connection, radio and
  audio devices, SWR limit, LoTW, file access, privacy, support reports and network sharing.
- The maps load tiles from Esri. Everything else comes from the computer running QSO Studio
  (the Political map is bundled and needs no internet).

## Application sounds

In **Settings › Audio › Application sounds** on the station computer, choose speakers or
headphones and press **Test** to hear the log sound. This also sets the output for new
country alerts and the high-SWR alarm. **Output (to radio)** stays dedicated to transmit
audio. The system-wide playback device stays unchanged.

**System default** follows the computer's current output. If that output is the radio,
QSO Studio mutes chimes and shows a warning. A selected device that is unplugged or
ambiguous also stays silent until it is available again. The high-SWR alarm can still
use another safe output. On macOS, System default uses macOS sounds and a specific
device uses QSO Studio's synthesized chimes.

## Field battery saver

Turn on **Settings › Power › Field battery saver** on the station computer. The setting
is saved across restarts and applies to the app window and connected web pages. It is off
by default.

The waterfall updates about every three seconds while in view and stops requesting data
when hidden. The period bar updates four times per second and the Dashboard map redraws
less often. Use **Refresh** on PSK Reporter and Space Weather to request fresh online data
when you need it. The profile keeps state and controls responsive and uses the same audio,
decoder and PTT timing.

## State and region names

The map uses grids heard in `ALL.TXT` and can fall back to country locations for small
countries. Grids spanning a border can show both regions, such as Maryland / Pennsylvania.
Names come from [OpenStreetMap](https://www.openstreetmap.org)'s Nominatim, looked up once per
grid square and kept in `regions.json`. Only the grid square's coordinates are sent.
