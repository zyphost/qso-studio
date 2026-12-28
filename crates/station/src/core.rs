//! The station: listens, decodes, works stations and logs them, with the radio on CAT.
//! Everything here runs under one lock: a 50 ms tick, web
//! requests, and jobs posted back from the decoder, the PTT timer and background loads. PTT itself
//! never waits for that lock: it runs on the timing thread (timer.rs).

mod deep;

use crate::diagnostics::{DiagnosticEvent, Diagnostics};
use crate::files::{self, simulate};
use crate::local_log::{LocalLog, Update as LogUpdate};
use crate::log_views;
use crate::receive::{Period, Receiver as ReceiveIdentity, Reception};
use crate::settings::{DecoderChoice, Origin, Settings, OPERATING_KEYS};
use crate::timer::{self, WorkItem};
use crate::{fmt, sound, superhound};
use qso_audio::{ExactPlayback, PlaybackStart, RxAudio, RxState, TxAudio};
use qso_common::{adif, paths, Bands, Calls, Coord, CqInfo, FtxMode, Geo, Report};
use qso_data::{CountryFile, LoTW, LogEntry, LogStats, PskContext, PskReporter, RegionLookup, SpaceWeather};
use qso_ftx::{EngineContext, Event, OpMode, QSOEngine as QsoEngine, QSORecord as QsoRecord, Step, TxKind, TxPlan};
use qso_ftx::{Decode, EarlyDecoder, FtxDecoder, FtxEncoder, JT9Context as Jt9Context, JT9Decoder as Jt9Decoder};
use qso_radio::{ports, PttMethod, Radio, RigKind, State as RadioState};

/// DX: a call from another country (DXCC entity) than `my_call`'s. A call whose country isn't
/// known (a hashed `<...>`, a typo) isn't DX; with our own country unknown, every known one is.
pub fn dx(cty: &CountryFile, my_call: &str, call: &str) -> bool {
    match cty.entity(call) {
        None => false,
        Some(e) => cty.entity(my_call).is_none_or(|me| me.name != e.name),
    }
}
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub type Job = Box<dyn FnOnce(&mut Inner) + Send>;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub const TUNE_LIMIT: f64 = 120.0;
/// How long before the audio the transmitter is keyed.
pub const PTT_LEAD: f64 = 0.4;
/// Time to hand a new waveform to the audio output before it plays.
const HANDOFF: f64 = 0.05;
/// Time for the FX-4CR dial readback before the radio can key.
const FX4CR_HANDOFF: f64 = 0.15;
/// While operating, how long a decode waits for the period's last audio to arrive.
const OPERATING_AUDIO_WAIT: f64 = 0.1;
/// The early pass takes a few milliseconds at Fast depth. One this slow means the computer is
/// busy: skip it for the next eight periods (two minutes of FT8), so it never competes with
/// the final decode for the processor.
const EARLY_SLOW_MS: i64 = 400;
const EARLY_BACKOFF_PERIODS: i64 = 8;
/// Too little time is left before the final decode after this (WSJT-X abandons its first
/// early pass at 13.4 s).
const EARLY_MARGIN: f64 = 1.0;

/// How much of the start of a message sent in `slot` is cut when it's scheduled at `now`, with
/// the radio keyed `lead` seconds before the audio (negative: time to spare).
fn tx_cut(m: FtxMode, slot: i64, now: f64, lead: f64, handoff: f64) -> f64 {
    let start = m.start_of_slot(slot);
    (now + handoff).max(start) + lead - (start + m.tx_start())
}

/// A call made at `now` to a station heard in `heard_slot`, planned for `planned`: when the
/// period it would answer in is under way but too far gone to start, how far into it.
fn missed_reply_period(m: FtxMode, heard_slot: i64, planned: i64, now: f64) -> Option<f64> {
    let current = m.slot(now);
    ((current - heard_slot).rem_euclid(2) == 1 && planned > current).then(|| now - m.start_of_slot(current))
}

/// `slot`, or when its start would be cut by more than `limit` seconds, the next period of the
/// same parity that can start on time.
fn on_time_slot(m: FtxMode, slot: i64, now: f64, lead: f64, handoff: f64, limit: f64) -> i64 {
    let over = tx_cut(m, slot, now, lead, handoff) - limit;
    if over <= 0.0 {
        return slot;
    }
    let behind = (over / m.period()).ceil() as i64;
    slot + behind + (behind & 1)
}

/// The nearest gap with room for our signal: 500 Hz and up, as most stations' receive passbands
/// start there.
pub const LOWEST_TX_HZ: i32 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    ToMe = 0,
    Cq = 1,
    Mine = 2,
    Other = 3,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::ToMe => "toMe",
            Kind::Cq => "cq",
            Kind::Mine => "mine",
            Kind::Other => "other",
        }
    }
}

/// One line in Band Activity: a decode or one of our transmissions.
#[derive(Debug, Clone)]
pub struct DecodeRow {
    pub id: u64,
    pub decode: Option<Decode>,
    pub slot: i64,
    pub mode: FtxMode,
    pub utc: String,
    pub snr: Option<i32>,
    pub dt: Option<f64>,
    pub freq: i32,
    pub message: String,
    pub kind: Kind,
    pub call: String,
    pub band: String,
    pub country: String,
    pub new_country: bool,
    pub new_country_band: bool,
    pub new_grid: bool,
    pub worked_band: bool,
    pub lotw: bool,
}

impl DecodeRow {
    /// "HHMMSS" as "HH:MM:SS".
    pub fn clock(utc: &str) -> String {
        if utc.len() != 6 {
            return utc.to_string();
        }
        format!("{}:{}:{}", &utc[0..2], &utc[2..4], &utc[4..6])
    }
    fn tokens(&self) -> Vec<String> {
        Calls::tokens(&self.message)
    }
}

/// A station heard recently (GridTracker's Call Roster).
#[derive(Debug, Clone)]
pub struct RosterEntry {
    pub call: String,
    pub grid: String,
    pub snr: i32,
    pub freq: i32,
    pub last_heard: f64,
    pub message: String,
    pub kind: Kind,
    pub country: String,
    pub continent: String,
    pub km: Option<f64>,
    pub bearing: Option<f64>,
    pub new_country: bool,
    pub new_country_band: bool,
    pub new_grid: bool,
    pub worked_band: bool,
    pub worked_any: bool,
    pub lotw: bool,
    pub directed: Option<String>,
    pub decode: Decode,
}

impl RosterEntry {
    /// GridTracker-style label for why it's interesting.
    pub fn tag(&self) -> Option<&'static str> {
        if self.new_country {
            Some("New Country")
        } else if self.new_country_band {
            Some("New Band Country")
        } else if self.new_grid {
            Some("New Grid")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct EventLine {
    pub id: u64,
    pub time: f64,
    pub text: String,
}

#[derive(Debug, Clone, Copy)]
pub struct TunerResult {
    pub at: f64,
    pub seconds: f64,
    pub swr: Option<f64>,
    pub atu: bool,
}

pub fn tuner_text(r: &TunerResult) -> String {
    let mut s = format!(
        "{}{} s",
        if r.atu { "Tuner done in " } else { "Radio stopped transmitting after " },
        (r.seconds.round() as i64).max(1)
    );
    if let Some(swr) = r.swr {
        s += &format!(" · SWR {swr:.1}");
        if swr > 2.0 {
            s += ", still high";
        }
    }
    s
}

/// Transmitting was stopped for a high SWR: shown on every open page until dismissed.
#[derive(Debug, Clone)]
pub struct SwrAlert {
    pub id: u64,
    pub at: f64,
    pub swr: f64,
    pub limit: f64,
    pub band: String,
    pub dial_hz: u64,
    /// Where the alarm sounded ("MacBook Pro Speakers"), if it did.
    pub sounded_on: Option<String>,
}

/// SWR readings in a row over the limit that stop a transmission: one could be a glitch.
pub const SWR_STRIKES: u32 = 2;

/// Two other stations in a QSO with each other, heard in the last few minutes, for the map.
pub struct OtherQso {
    pub a: String,
    pub b: String,
    pub a_at: Coord,
    pub b_at: Coord,
    pub b_exact: bool,
    pub message: String,
}

/// Today's QSOs placed on the map (one per call and band).
pub struct ContactPin {
    pub call: String,
    pub band: String,
    pub time: f64,
    pub country: String,
    pub sent: String,
    pub rcvd: String,
    pub km: Option<f64>,
    pub bearing: Option<f64>,
    pub at: Coord,
}

/// Scheduled transmissions: PTT on/off work items, and when PTT goes on.
struct PendingTx {
    slot: i64,
    ptt_at: f64,
    off_at: f64,
    shift: i32,
    ticket: Option<u64>,
    exact: Option<Arc<ExactPlayback>>,
    tracked: Option<TrackedTx>,
    on: Arc<WorkItem>,
    off: Arc<WorkItem>,
}

/// Match a keyed message to the first sample reported by the audio output.
struct TrackedTx {
    closing: Option<ClosingTx>,
    finish_log: bool,
    call: String,
    band: String,
    mode: FtxMode,
    generation: u64,
    play_at: f64,
    keyed: Arc<AtomicBool>,
    audio_start: Arc<PlaybackStart>,
}

/// Only a transmitted R-report or RR73 for this contact can enable a whole-message hint.
struct ClosingTx {
    slot: i64,
    sequence_epoch: u64,
    receiver: ReceiveIdentity,
    call: String,
    start: f64,
    step: Step,
}

impl PendingTx {
    /// Cancels both jobs and returns whether the slot was far enough ahead to mark unsent.
    fn cancel(&self, now: f64, current: bool) -> bool {
        let pending = self.off_at > now && self.exact.as_ref().map_or_else(
            || self.ptt_at > now + if self.ticket.is_some() { 0.0 } else { 0.02 },
            |exact| exact.cancel_pending(),
        );
        if pending || current {
            self.on.cancel();
            self.off.cancel();
        }
        pending
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogScope {
    Session,
    Today,
    All,
}

impl LogScope {
    pub fn parse(s: &str) -> Option<LogScope> {
        match s {
            "session" => Some(LogScope::Session),
            "today" => Some(LogScope::Today),
            "all" => Some(LogScope::All),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            LogScope::Session => "session",
            LogScope::Today => "today",
            LogScope::All => "all",
        }
    }
}

#[derive(Clone, Copy)]
struct DecodeStamp {
    period: Period,
    sequence_epoch: u64,
}

impl DecodeStamp {
    fn to_decode(self, r: &qso_ftx::Raw) -> Decode {
        let p = self.period;
        let mut d = Decode::new(p.slot, p.receiver.mode, r.snr, r.dt, r.freq, r.text.clone(), p.receiver.dial);
        d.ap = r.ap;
        d
    }

    fn to_decodes(self, raw: &[qso_ftx::Raw]) -> Vec<Decode> {
        raw.iter().map(|r| self.to_decode(r)).collect()
    }

    /// A later period may already have been processed, including one without a decode job.
    fn can_sequence(self, now: f64) -> bool {
        let mode = self.period.receiver.mode;
        let limit = if mode == FtxMode::Ft2 {
            // An obsolete FT2 decode is still visible, but must not advance the contact.
            mode.start_of_slot(self.period.slot + 1)
        } else {
            mode.start_of_slot(self.period.slot + 1) + mode.decode_at()
        };
        now >= mode.start_of_slot(self.period.slot) && now < limit
    }
}

/// Audio received so far in a period, for the display-only early pass.
struct EarlyJob {
    samples: Vec<f32>,
    stamp: DecodeStamp,
}

/// What the decode worker is asked to decode.
struct DecodeJob {
    samples: Vec<f32>,
    stamp: DecodeStamp,
    depth: i32,
    deep: bool,
    me: String,
    dx: String,
    dx_freq: Option<i32>,
    closing: bool,
    ctx: Jt9Context,
    decoder: DecoderChoice,
    sfrx_generation: Option<u64>,
}

/// Seconds since an arbitrary start, never jumping (unlike the wall clock).
fn uptime() -> f64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64()
}

pub struct Inner {
    ft2_active_dial: Option<u64>,
    pub(crate) beacon: Option<crate::beacon::Beacon>,
    pub(crate) beacon_cooldown: Option<Instant>,
    pub(crate) wspr: Option<crate::wspr::WsprSession>,
    pub(crate) wspr_decoder: Option<crate::wspr::Decoder>,
    pub(crate) wspr_version: u64,
    pub(crate) wspr_history: crate::wspr_history::History,
    pub(crate) wspr_reports: crate::wspr_reports::Reports,
    pub(crate) wspr_rows: VecDeque<crate::wspr::Received>,
    pub(crate) sstv: Option<crate::sstv::Session>,
    pub(crate) sstv_monitor: Arc<Mutex<crate::sstv::Monitor>>,
    pub(crate) sstv_version: u64,
    pub(crate) sstv_tx: Option<crate::sstv_tx::Sending>,
    pub(crate) js8: Option<crate::js8::Session>,
    /// This session's JS8 contacts, newest first.
    pub(crate) js8_qsos: Vec<QsoRecord>,
    pub(crate) js8_monitor: Arc<Mutex<crate::js8::Monitor>>,
    pub(crate) js8_version: u64,
    pub(crate) sstv_outgoing: Option<crate::sstv_tx::Outgoing>,
    pub(crate) sstv_picture_id: u64,
    pub(crate) sstv_resume: Option<crate::sstv::Resume>,
    pub(crate) external_rx: Option<crate::external_rx::ExternalRx>,
    diagnostics: Diagnostics,
    pub s: Settings,
    pub radio: Arc<Radio>,
    pub rx: Arc<RxAudio>,
    pub tx: Arc<TxAudio>,
    pub engine: QsoEngine,
    pub lotw: Arc<LoTW>,
    pub regions: Arc<RegionLookup>,
    pub space: Arc<SpaceWeather>,
    pub psk: Arc<PskReporter>,
    pub cty: Arc<CountryFile>,
    pub(crate) goals: crate::goals::Goals,
    pub(crate) awards: crate::awards::Awards,
    pub(crate) qrz: crate::qrz::QrzSync,
    pub(crate) history: crate::history::History,
    pub(crate) scout: crate::scout::Scout,
    pub(crate) pota: crate::pota::Pota,
    pub(crate) catalog: Option<Arc<crate::catalog::Store>>,
    psk_ctx: Arc<Mutex<PskContext>>,
    jobs: Sender<Job>,
    decode_tx: SyncSender<DecodeJob>,
    /// Retunes and receive source changes invalidate even an empty decode batch.
    reception: Reception,
    /// At most one provisional built-in pass, outside the actionable row history.
    preview: Option<(DecodeStamp, Vec<DecodeRow>, bool)>, // true for late, display-only results
    /// Display-only rows from the period still being received, until its own decode arrives.
    /// Kept apart from `preview`, which may still hold the previous period's late rows.
    early: Option<(DecodeStamp, Vec<DecodeRow>)>,
    /// A rendezvous with the early worker (None in tests): a busy worker skips a period.
    early_tx: Option<SyncSender<EarlyJob>>,
    /// The last period given an early pass, and the first to try again after a slow one.
    early_slot: i64,
    early_resume: i64,
    /// Operator actions can invalidate sequencing while leaving received messages valid.
    sequence_epoch: u64,

    closing_tx: Option<ClosingTx>,
    /// The last time the radio was keyed for a transmission (not Tune).
    pub last_tx_at: Option<f64>,
    /// Bumped by every settings change, so the phone's Settings page reloads.
    pub settings_version: u64,

    // Live state
    pub tuner_started: Option<f64>,
    pub tuner_requested_at: Option<f64>,
    pub tuner_swr: Option<f64>,
    tuner_was_atu: bool,
    pub tuner_result: Option<TunerResult>,
    followed_rx: Option<i32>,
    fox_noted: Option<String>,
    pub rows: VecDeque<DecodeRow>,
    pub roster: Vec<RosterEntry>,
    pub events: VecDeque<EventLine>,
    /// Newest first.
    pub qsos: Vec<QsoRecord>,
    pub session_start: f64,
    pub answers_sent: i32,
    pub run_qsos: i32,
    pub hunt_qsos: i32,
    pub manual_qsos: i32,
    pub stats: Arc<LogStats>,
    pub phase: String,
    pub running: bool,
    pub decoder_in_use: String,
    pub(crate) native_only: bool,
    pub transmitting: bool,
    pub tx_text: String,
    pub tuning: bool,
    pub tune_started: Option<f64>,
    pub wsjtx_dial_hz: u64,
    pub wsjtx_running: bool,
    pub(crate) sfrx: Option<crate::sfrx::AudioRx>,
    pub(crate) super_hound: Option<superhound::Session>,
    pub(crate) superfox_rx: Option<crate::superfox::SuperFoxRx>,
    pub last_decode_ms: i64,
    pub notice: Option<String>,
    /// The "too late for this period" notice and the period its call goes out in.
    late_notice: Option<(i64, String)>,
    pub swr_alert: Option<SwrAlert>,
    /// High-SWR readings in a row in this transmission, and the last reading counted.
    swr_strikes: u32,
    swr_seen: u32,
    sim_reading_at: f64,
    pub web_urls: Vec<String>,
    /// The page's server, so "Web page on the local network" takes effect at once.
    pub web_server: Option<Arc<crate::web::WebServer>>,
    pub last_tx_report: String,
    no_power_warned: bool,
    best_po: Option<(i32, i32, String)>,
    weak_high: i32,

    // Worked-before sets, from the logs.
    worked_call_band: HashSet<String>,
    worked_calls: HashSet<String>,
    worked_entities: HashSet<String>,
    worked_entity_band: HashSet<String>,
    worked_grid_band: HashSet<String>,
    pub grid_cache: HashMap<String, String>,
    lotw_users: HashSet<String>,

    processed: HashSet<i64>,
    tx_slots: HashSet<i64>,
    pending: Vec<PendingTx>,
    sent_in_slot: HashMap<i64, (String, i32)>,
    /// Contacts the engine finished on roger reports, held until our RR73 or their sign-off.
    unsent_log: Vec<QsoRecord>,
    last_follow: f64,
    disconnected_by_hand: bool,
    last_alert: HashMap<String, f64>,
    /// Set by the main loop when the computer has just woken: what was scheduled is stale.
    woke_from_sleep: bool,
    pub(crate) shutting_down: bool,

    audio_retry_at: f64,
    audio_lost_at: Option<f64>,
    band_seen: String,
    radio_was_connected: bool,
    radio_lost_at: Option<f64>,
    radio_retry_at: f64,
    pub(crate) log_generation: u64,
    log_views: Option<log_views::Worker>,
    local_log: Option<LocalLog>,
    local_log_warning: Option<String>,
    settings_warning: Option<String>,
    settings_recovery: bool,
    /// Changed by the sequencer (Tx or Rx frequency), written once nothing is about to key.
    settings_dirty: bool,
    auto_connect_at: Option<f64>,
}

impl Inner {
    // MARK: Setup

    fn new(s: Settings, origin: Origin, jobs: Sender<Job>, decode_tx: SyncSender<DecodeJob>) -> Inner {
        let resources = crate::resources_dir();
        let cty = Arc::new(CountryFile::open_default(Some(&resources)));
        let psk_ctx = Arc::new(Mutex::new(PskContext::default()));
        let data = files::support_dir();
        let diagnostics = Diagnostics::start(data.clone());
        diagnostics.record(DiagnosticEvent::StationStarted);
        let radio = if simulate() {
            let mode = s.mode.parse().unwrap_or(FtxMode::Ft8);
            Radio::new_simulated(s.dial(&s.manual_band, mode).unwrap_or(7_074_000))
        } else {
            Radio::new()
        };
        let mut me = Inner {
            beacon: None,
            beacon_cooldown: None,
            ft2_active_dial: None,
            wspr: None,
            wspr_decoder: None,
            wspr_version: 0,
            wspr_history: crate::wspr_history::History::new(data.clone()),
            wspr_reports: crate::wspr_reports::Reports::new(),
            wspr_rows: VecDeque::new(),
            sstv: None,
            sstv_monitor: crate::sstv::Monitor::new(&data),
            sstv_version: 0,
            sstv_tx: None,
            sstv_outgoing: None,
            js8: None,
            js8_qsos: vec![],
            js8_monitor: crate::js8::Monitor::new(&data),
            js8_version: 0,
            sstv_picture_id: 0,
            sstv_resume: None,
            external_rx: None,
            diagnostics,
            radio: Arc::new(radio),
            rx: Arc::new(RxAudio::new()),
            tx: Arc::new(TxAudio::new()),
            engine: QsoEngine::new(qso_common::now()),
            lotw: Arc::new(LoTW::new(&data)),
            regions: Arc::new(RegionLookup::open_default()),
            space: Arc::new(SpaceWeather::new()),
            psk: Arc::new(PskReporter::new(cty.clone())),
            goals: crate::goals::Goals::open(&data, &s, &cty),
            awards: crate::awards::Awards::open(&data),
            qrz: crate::qrz::QrzSync::open(&data),
            history: crate::history::History::start(data.clone(), &s, cty.clone()),
            scout: crate::scout::Scout::new(data.join("scout-recovery-v1.json")),
            pota: crate::pota::Pota::recover_draft(),
            catalog: None,
            cty,
            psk_ctx,
            jobs,
            decode_tx,
            reception: Reception::default(),
            preview: None,
            early: None,
            early_tx: None,
            early_slot: i64::MIN,
            early_resume: i64::MIN,
            sequence_epoch: 0,
            closing_tx: None,
            last_tx_at: None,
            settings_version: 0,
            tuner_started: None,
            tuner_requested_at: None,
            tuner_swr: None,
            tuner_was_atu: false,
            tuner_result: None,
            followed_rx: None,
            fox_noted: None,
            rows: VecDeque::new(),
            roster: Vec::new(),
            events: VecDeque::new(),
            qsos: Vec::new(),
            session_start: qso_common::now(),
            answers_sent: 0,
            run_qsos: 0,
            hunt_qsos: 0,
            manual_qsos: 0,
            stats: Arc::new(LogStats::default()),
            phase: "Stopped".into(),
            running: false,
            decoder_in_use: String::new(),
            native_only: std::env::var_os("QSOSTUDIO_OWN_DECODER").is_some(),
            transmitting: false,
            tx_text: String::new(),
            tuning: false,
            tune_started: None,
            wsjtx_dial_hz: 0,
            wsjtx_running: false,
            sfrx: None,
            superfox_rx: None,
            super_hound: None,
            last_decode_ms: 0,
            notice: None,
            late_notice: None,
            swr_alert: None,
            swr_strikes: 0,
            swr_seen: 0,
            sim_reading_at: 0.0,
            web_urls: Vec::new(),
            web_server: None,
            last_tx_report: String::new(),
            no_power_warned: false,
            best_po: None,
            weak_high: 0,
            worked_call_band: HashSet::new(),
            worked_calls: HashSet::new(),
            worked_entities: HashSet::new(),
            worked_entity_band: HashSet::new(),
            worked_grid_band: HashSet::new(),
            grid_cache: HashMap::new(),
            lotw_users: HashSet::new(),
            processed: HashSet::new(),
            tx_slots: HashSet::new(),
            pending: Vec::new(),
            sent_in_slot: HashMap::new(),
            unsent_log: Vec::new(),
            last_follow: 0.0,
            disconnected_by_hand: false,
            last_alert: HashMap::new(),
            woke_from_sleep: false,
            shutting_down: false,
            audio_retry_at: 0.0,
            audio_lost_at: None,
            band_seen: String::new(),
            radio_was_connected: false,
            radio_lost_at: None,
            radio_retry_at: 0.0,
            log_generation: 0,
            log_views: None,
            local_log: None,
            local_log_warning: None,
            settings_warning: None,
            settings_recovery: matches!(origin, Origin::Unreadable(_)),
            settings_dirty: false,
            auto_connect_at: None,
            s,
        };
        me.lotw.set_signer(&me.s.lotw_signer);
        if !simulate() {
            // Startup, before the station lock exists: TQSL's files may be read here.
            me.lotw.refresh_tqsl();
        }
        if !simulate() && me.s.lotw_location.is_empty() {
            let call = me.s.my_call.to_uppercase();
            let own = me.lotw.native_locations();
            let tqsl = me.lotw.tqsl_locations();
            me.s.lotw_location = own
                .iter()
                .find(|l| l.call() == call)
                .map(|l| l.name.clone())
                .or_else(|| tqsl.iter().find(|l| l.call.to_uppercase() == call).or(tqsl.first()).map(|l| l.name.clone()))
                .unwrap_or_default();
        }
        if !simulate() && me.s.lotw_upload {
            for warning in me.lotw.health(&me.s.my_call, &me.s.lotw_location) {
                me.log(format!("LoTW: {warning}"));
            }
        }
        if matches!(origin, Origin::Defaults | Origin::Wsjtx) {
            me.save_station_settings();
        }
        me.engine.set_mode(me.op_mode());
        me.sync_engine();
        {
            let jobs = me.jobs.clone();
            me.radio.set_on_split_problem(Some(Arc::new(move |text: &str| {
                let text = text.to_string();
                let _ = jobs.send(Box::new(move |me: &mut Inner| {
                    me.log(text.clone());
                    me.notice = Some(text);
                }));
            })));
        }
        {
            let jobs = me.jobs.clone();
            me.lotw.set_report(Arc::new(move |text: String| {
                let _ = jobs.send(Box::new(move |me: &mut Inner| me.log(text)));
            }));
        }
        if let Origin::Unreadable(why) = &origin {
            let text = format!(
                "Couldn't read {} ({why}). Running with temporary settings. Repair it and restart to load it, or move it aside before saving new settings.",
                Settings::path().display()
            );
            me.log(text.clone());
            me.notice = Some(text.clone());
            me.settings_warning = Some(text);
        }
        if origin == Origin::Wsjtx {
            me.log("Imported station, radio and audio settings from WSJT-X");
        }
        me.log("QSO Studio started");
        if let Some(value) = std::env::var_os(crate::external_rx::PORT_ENV) {
            match value.to_str().and_then(|v| v.parse::<u16>().ok()).filter(|port| *port != 0) {
                Some(port) => match crate::external_rx::ExternalRx::bind(port) {
                    Ok(receiver) => {
                        me.log(format!("FT2 receive-only listener on 127.0.0.1:{port}"));
                        me.external_rx = Some(receiver);
                    }
                    Err(e) => me.log(format!("FT2 receive-only listener couldn't bind to 127.0.0.1:{port} ({e})")),
                },
                None => me.log(format!("{} requires a UDP port from 1 to 65535", crate::external_rx::PORT_ENV)),
            }
        }
        if simulate() {
            me.log("DRY RUN: simulated radio, silent audio");
        }
        if !matches!(origin, Origin::Unreadable(_)) {
            me.import_log_once();
        }
        me.start_local_log();
        me.reload_log();
        me.load_grid_history();
        me.load_lotw();
        me.apply_field_battery_saver();
        if !simulate() {
            let ctx = me.psk_ctx.clone();
            me.psk.set_context(Arc::new(move || ctx.lock().unwrap().clone()));
            me.psk.start();
            // Standalone: take the radio straight away (never while WSJT-X has it). Operating still
            // waits for Start.
            me.auto_connect_at = Some(uptime() + 1.5);
        }
        // Space weather starts when Propagation is first opened.
        me.restart_audio();
        me
    }

    pub(crate) fn apply_field_battery_saver(&self) {
        self.psk_context();
        self.space.set_background_paused(self.s.field_battery_saver);
    }

    fn psk_context(&self) {
        let call = Calls::clean(&self.s.my_call);
        let call = if call.len() >= 3 { call } else { String::new() };
        let grid = self.s.operating_grid().to_owned();
        let active = self.transmitted_lately();
        *self.psk_ctx.lock().unwrap() = PskContext { call, grid, active, background_paused: self.s.field_battery_saver };
    }

    /// Transmitted in the last hour: PSK Reporter is asked about us only then (or while its page
    /// is open).
    pub fn transmitted_lately(&self) -> bool {
        self.last_tx_at.map(|t| qso_common::now() - t < 3600.0).unwrap_or(false)
    }

    pub fn post(&self, job: impl FnOnce(&mut Inner) + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    pub fn mode(&self) -> FtxMode {
        self.s.mode.parse().unwrap_or(FtxMode::Ft8)
    }

    pub fn op_mode(&self) -> OpMode {
        OpMode::from_id(&self.s.op_mode).unwrap_or(OpMode::Auto)
    }

    /// Connects the radio by itself (at launch, or when WSJT-X quits), unless turned off or
    /// disconnected by hand.
    fn auto_connect(&mut self) {
        if !self.s.connect_at_launch
            || self.disconnected_by_hand
            || simulate()
            || self.radio_connected()
            || !self.radio_reachable()
            || Radio::wsjtx_running()
        {
            return;
        }
        if matches!(self.radio.state(), RadioState::Failed(_)) {
            return;
        }
        let place = self.s.rig_config().place();
        self.log(format!("Connecting to the radio on {place}"));
        self.connect_radio();
    }

    /// The first time: copy WSJT-X's log into QSO Studio's own.
    fn import_log_once(&mut self) {
        if simulate() || self.s.imported_wsjtx_log {
            return;
        }
        match files::import_wsjtx_log() {
            Ok(copied) => {
                self.s.imported_wsjtx_log = true;
                self.save_station_settings();
                if let Some(n) = copied {
                    self.log(format!("Copied WSJT-X's log ({n} QSOs) into QSO Studio's log"));
                }
            }
            // Nothing was written: the copy is tried again at the next start.
            Err(e) => self.log(format!("Couldn't copy WSJT-X's log into QSO Studio's log ({e}). QSO Studio tries again at the next start.")),
        }
    }

    fn save_station_settings(&mut self) -> bool {
        // A file repaired in place belongs to the next startup, not these temporary settings.
        if self.settings_recovery && !Settings::path().symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            return false;
        }
        let result = self.s.save().err().map(|e| format!(
            "Couldn't save settings to {}. Check the file and folder permissions and try saving again ({e}).",
            Settings::path().display()
        ));
        let saved = result.is_none();
        if saved {
            self.settings_recovery = false;
            self.settings_dirty = false;
        }
        if result != self.settings_warning {
            if let Some(text) = &result {
                self.log(text.clone());
                self.notice = Some(text.clone());
            } else if self.notice == self.settings_warning {
                self.notice = None;
            }
            self.settings_warning = result;
        }
        saved
    }

    pub(crate) fn save_history_settings(&mut self, enabled: bool, retention_days: u16) -> bool {
        let previous = (self.s.record_listening_history, self.s.history_retention_days);
        self.s.record_listening_history = enabled;
        self.s.history_retention_days = retention_days;
        if self.save_station_settings() {
            self.settings_version += 1;
            true
        } else {
            (self.s.record_listening_history, self.s.history_retention_days) = previous;
            false
        }
    }

    pub fn save(&mut self, key: &str) {
        self.pota.discard_changed_station(&self.s);
        self.sync_portable_grid();
        self.save_station_settings();
        if !OPERATING_KEYS.contains(&key) {
            self.settings_version += 1;
        }
    }

    /// For the Tx and Rx frequency moves the sequencer makes: a save reads, writes and syncs a file
    /// under the station lock, which must not delay scheduling or keying.
    fn save_later(&mut self) {
        self.settings_dirty = true;
    }

    /// Writes deferred changes once no transmission is about to key (or on the air).
    fn save_when_idle(&mut self, now: f64) {
        if !self.settings_dirty || self.pending.iter().any(|p| !p.off.is_cancelled() && p.ptt_at < now + 2.0 && p.off_at > now) {
            return;
        }
        // Once per change: a failure shows its warning, and the next save tries again.
        self.settings_dirty = false;
        self.save_station_settings();
    }

    /// Keep the persisted station identity separate from the grid used on air.
    /// The activation writer checks for idle operation again before installing a site.
    pub(crate) fn sync_portable_grid(&mut self) {
        let now = qso_common::now();
        let grid = self.pota.effective_grid(&self.s, now);
        let field = (!grid.eq_ignore_ascii_case(&self.s.my_grid))
            .then(|| (grid.to_owned(), now as i64 / 86_400));
        if field != self.s.field_grid {
            // Also covers privacy mode, which can discard the site while operating.
            if self.receiver_busy() || self.wspr.is_some() || self.sstv_active() || self.js8.is_some() || self.scout.active() {
                self.halt_tx();
            }
            self.s.field_grid = field;
            self.reset_listening();
            self.sync_engine();
            self.settings_version += 1;
        }
    }

    fn check_field_day(&mut self, now: f64) {
        // A site is confirmed for one UTC day, whether or not its grid differs from home.
        let site_over = self.pota.day_over(now);
        if site_over || self.s.field_grid.as_ref().is_some_and(|(_, day)| *day != now as i64 / 86_400) {
            self.pota.expire_site();
            self.sync_portable_grid();
            self.notice = Some("Field day ended. Home grid restored. Confirm your site before operating again.".into());
        }
    }

    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    /// Watches the SWR while QSO Studio transmits (not while tuning: a tuner starts high), and
    /// stops everything when it's over the limit on `SWR_STRIKES` readings in a row.
    fn watch_swr(&mut self) {
        let limit = self.s.swr_limit;
        let ours = self.radio.transmitting() && !self.tuning && !self.radio.tuner_tuning();
        if limit <= 0.0 || !ours {
            self.swr_strikes = 0;
            self.swr_seen = 0;
            return;
        }
        if simulate() {
            // Dry runs: QSOSTUDIO_SIM_SWR=4 makes the simulated radio read that, once a second.
            let now = qso_common::now();
            if let Some(v) = std::env::var("QSOSTUDIO_SIM_SWR").ok().and_then(|v| v.parse::<f64>().ok()) {
                if now - self.sim_reading_at >= 1.0 {
                    self.sim_reading_at = now;
                    self.radio.simulate_reading(v);
                }
            }
        }
        let p = self.radio.tx_peaks();
        if p.readings == self.swr_seen {
            return; // nothing new since the last look
        }
        self.swr_seen = p.readings;
        let Some(swr) = p.last_swr else { return };
        if swr < limit {
            self.swr_strikes = 0;
            return;
        }
        self.swr_strikes += 1;
        if self.swr_strikes >= SWR_STRIKES {
            self.swr_strikes = 0;
            self.trip_swr(swr, limit);
        }
    }

    fn trip_swr(&mut self, swr: f64, limit: f64) {
        self.halt_tx();
        let band = self.band();
        let id = next_id();
        self.play_sound("Alarm", Some(id));
        self.log(format!("High SWR ({swr:.1}, the limit is {limit:.1}) on {band}: stopped transmitting"));
        self.diagnostics.record(DiagnosticEvent::HighSwrStop);
        self.swr_alert = Some(SwrAlert {
            id,
            at: qso_common::now(),
            swr,
            limit,
            band,
            dial_hz: self.radio.dial_hz(),
            sounded_on: None,
        });
    }

    pub fn sync_engine(&mut self) {
        if self.goals.change_station(&self.s) {
            self.wspr_clear();
            self.invalidate_receive();
            self.scout.station_changed();
            self.reload_log();
        }
        // A manual Call CQ runs the engine in Run whatever the operating mode: a settings change
        // mustn't switch it to Hunt (and end it) halfway.
        let op = self.op_mode();
        let one_shot = self.engine.is_one_shot();
        let s = &mut self.engine.settings;
        let my_call = self.s.my_call.to_uppercase();
        if s.my_call != my_call {
            self.sequence_epoch += 1;
        }
        let my_grid = self.s.operating_grid().to_uppercase();
        if s.my_call != my_call || s.my_grid != my_grid {
            self.unsent_log.clear();
        }
        s.my_call = my_call;
        s.my_grid = my_grid;
        s.mode = if one_shot && s.mode == OpMode::Run { OpMode::Run } else { op };
        s.cq_parity = if self.s.tx_first { 0 } else { 1 };
        s.cq_word = self.s.cq_word.clone();
        s.max_calls = self.s.max_calls.max(1) as i64;
        s.max_calls_ft4 = self.s.max_calls_ft4.max(1) as i64;
        s.max_calls_ft2 = self.s.max_calls_ft2.max(1) as i64;
        s.skip_worked = self.s.skip_worked;
        s.dx_only = self.s.dx_only;
        s.watchdog_minutes = self.s.watchdog_minutes as i64;
        self.psk_context();
    }

    pub fn restart_audio(&mut self) {
        self.invalidate_receive();
        if !simulate() {
            self.rx.start(&self.s.audio_in, self.s.in_right);
        }
    }

    /// Reopens the input when it has stopped delivering audio (the radio was power-cycled, USB
    /// reset, the computer woke), or when the device was missing and may be back: without this
    /// the app stays deaf until it's restarted.
    fn watch_audio(&mut self) {
        let now = uptime();
        if let (Some(lost), RxState::Running(name)) = (self.audio_lost_at, self.rx.state()) {
            if self.rx.silent_for() < 2.0 {
                self.audio_lost_at = None;
                self.diagnostics.record(DiagnosticEvent::AudioRecovered);
                self.log(format!("Audio from {name} is back (after {} s)", (now - lost) as i64));
                if self.notice.as_deref().is_some_and(|n| n.starts_with("No audio from")) {
                    self.notice = None;
                }
            }
        }
        if now < self.audio_retry_at {
            return;
        }
        match self.rx.state() {
            RxState::Running(name) if self.rx.silent_for() > 5.0 => {
                self.audio_retry_at = now + 10.0;
                match self.audio_lost_at {
                    None => {
                        self.audio_lost_at = Some(now - self.rx.silent_for());
                        self.diagnostics.record(DiagnosticEvent::AudioInterrupted);
                        self.log(format!("No audio from {name}: opening it again (every 10 s until it's back)"));
                    }
                    Some(lost) if now - lost > 30.0 && self.notice.is_none() => {
                        self.notice = Some(format!(
                            "No audio from {name} for {} s. Is the radio on and its USB cable connected? (If the computer was asleep, it comes back by itself.)",
                            (now - lost) as i64
                        ));
                    }
                    _ => {}
                }
                self.restart_audio();
            }
            RxState::NoDevice(_) | RxState::Failed(_) => {
                self.audio_retry_at = now + 10.0;
                self.restart_audio();
            }
            _ => {}
        }
    }

    /// The radio moved to another band by hand while operating: the station being worked isn't
    /// there, and the QSO would be logged on the new band. Stop; Start again to operate there.
    fn watch_band(&mut self) {
        if self.ft2_active_dial.is_some_and(|hz| self.radio.dial_hz() != hz) {
            self.halt_tx();
            self.log("FT2 dial changed: stopped. Select a preset or verify the custom dial.");
        }
        // Off every band, ours must not stay keyed or queued, whatever the band's name did.
        let dial = self.radio.dial_hz();
        if (self.running || self.tx_queued() || self.tuning) && self.radio_connected() && dial > 0 && ham_band(dial).is_none() {
            self.halt_tx();
            self.log(format!("The radio moved to {:.3} MHz, outside the amateur bands: stopped", dial as f64 / 1e6));
        }
        let b = self.band();
        if b == self.band_seen {
            return;
        }
        let was = std::mem::replace(&mut self.band_seen, b.clone());
        self.invalidate_receive();
        self.goals.reset_preference();
        // A Tune or the radio's tuner carrier is on the air too, and was matched to the old band.
        if b.is_empty() || was.is_empty() || !(self.running || self.tx_queued() || self.tuning || self.tuner_busy()) {
            return;
        }
        self.halt_tx();
        self.log(format!("The radio moved to {b}: stopped. Press Start to operate there"));
    }

    /// Connects again by itself after losing contact with the radio (powered off, USB reset, RF
    /// into the USB cable). Only after a loss: never after Disconnect or a connect that failed.
    /// Operating waits for Start again.
    fn watch_radio(&mut self) {
        let connected = self.radio_connected();
        let was = self.radio_was_connected;
        if !connected {
            self.goals.reset_preference();
        }
        self.radio_was_connected = connected;
        if was != connected {
            self.invalidate_receive();
        }
        let now = uptime();
        if connected {
            if !was {
                self.diagnostics.record(DiagnosticEvent::RadioConnected);
            }
            if let Some(lost) = self.radio_lost_at.take() {
                self.log(format!("The radio is back (after {} s)", (now - lost) as i64));
            }
            return;
        }
        if was && !self.disconnected_by_hand && !simulate() {
            if let RadioState::Failed(why) = self.radio.state() {
                self.radio_lost_at = Some(now);
                self.diagnostics.record(DiagnosticEvent::RadioInterrupted);
                self.radio_retry_at = now + 10.0;
                let was_operating = self.running || self.tuning;
                if was_operating || self.tx_queued() {
                    self.halt_tx();
                }
                self.log(format!("{why}{}. Connecting again every 10 s until it's back", if was_operating { ": stopped" } else { "" }));
                return;
            }
        }
        if self.radio_lost_at.is_none() {
            return;
        }
        if self.disconnected_by_hand {
            self.radio_lost_at = None;
            return;
        }
        if now < self.radio_retry_at {
            return;
        }
        self.radio_retry_at = now + 10.0;
        if !self.radio_reachable() || Radio::wsjtx_running() {
            return;
        }
        self.invalidate_receive();
        self.radio.connect(&self.s.rig_config());
    }

    /// Everything needed to try connecting is set, and the radio's serial port (if it has one)
    /// is plugged in.
    pub fn radio_reachable(&self) -> bool {
        if simulate() {
            return true;
        }
        let serial = |p: &str| !p.is_empty() && ports::port_exists(p);
        match self.s.rig_type {
            RigKind::Rigctld => true,
            RigKind::Hamlib => {
                self.s.hamlib_model > 0
                    && match qso_radio::rig::hamlib::port_type(self.s.hamlib_model) {
                        qso_radio::rig::hamlib::PortType::Serial => serial(&self.s.serial_port),
                        qso_radio::rig::hamlib::PortType::Network => !self.s.rig_address.trim().is_empty(),
                        qso_radio::rig::hamlib::PortType::Other => true,
                    }
            }
            _ => serial(&self.s.serial_port),
        }
    }

    fn shutdown(&mut self) -> Receiver<()> {
        self.shutting_down = true;
        self.log_views = None;
        self.invalidate_receive();
        self.halt_tx();
        if self.settings_dirty {
            self.save_station_settings();
        }
        self.wspr_decoder = None;
        self.sstv_send_cancel("SSTV transmission stopped: QSO Studio is shutting down.");
        self.sstv_finish("SSTV monitor stopped: QSO Studio is shutting down.");
        self.js8_finish("JS8 stopped: QSO Studio is shutting down.");
        self.scout_stop("Station shut down before the return was verified.", false);
        let closed = self.radio.disconnect_with_completion();
        self.rx.stop();
        self.tx.close();
        self.superfox_rx = None;
        closed
    }

    pub(crate) fn reset_listening(&mut self) {
        self.goals.reset_preference();
        self.rows.clear();
        self.roster.clear();
        self.last_decode_ms = 0;
        self.invalidate_receive();
    }

    pub(crate) fn receiver_busy(&self) -> bool {
        self.beacon.is_some() || self.sstv_tx.is_some() || self.js8_sending().is_some() || self.super_hound.is_some() || self.running || self.engine.running() || self.engine.target().is_some() || self.engine.plan().is_some()
            || self.tx_queued() || self.tx.is_playing() || self.radio.transmitting() || self.tuning || self.tuner_busy()
            || self.tuner_requested_at.is_some() || self.swr_alert.is_some() || self.wsjtx_running
    }

    /// Checks both the station thread and asynchronous jobs before a survey can acquire the radio.
    fn scout_issue(&self, require_audio: bool) -> Option<&'static str> {
        if !self.radio_connected() {
            Some("Connect the radio before scouting.")
        } else if !simulate() && (self.wsjtx_running || Radio::wsjtx_running()) {
            Some("WSJT-X owns the radio.")
        } else if !simulate() && (self.s.rig_type == RigKind::Rigctld ||
            (self.s.rig_type == RigKind::Hamlib &&
                qso_radio::rig::hamlib::port_type(self.s.hamlib_model) != qso_radio::rig::hamlib::PortType::Serial))
        {
            Some("Band Scout requires a directly controlled serial receiver.")
        } else if self.wspr_locked() {
            Some("Stop WSPR before starting a survey.")
        } else if self.sstv_active() {
            Some("Stop the SSTV monitor before starting a survey.")
        } else if self.js8.is_some() {
            Some("Stop JS8 before starting a survey.")
        } else if self.receiver_busy() {
            Some("Stop operation and resolve any pending transmission, tuning or SWR alert.")
        } else if require_audio && !simulate() &&
            (!matches!(self.rx.state(), RxState::Running(_)) || self.rx.status().all_zero)
        {
            Some("Start receiving radio audio before scouting.")
        } else {
            None
        }
    }

    pub(crate) fn scout_readiness(&self) -> Option<&'static str> {
        if self.scout.locked() {
            return Some("A survey or return verification is in progress.");
        }
        self.scout_issue(true).or_else(|| self.radio.receive_reading().is_none().then_some(
            "Waiting for a supported receiver to report a readable dial and idle transmit state."
        ))
    }

    pub(crate) fn scout_start(&mut self, input: &str) -> Result<(), &'static str> {
        if let Some(issue) = self.scout_readiness() {
            return Err(issue);
        }
        let Some(read) = self.radio.receive_reading() else { return Err("An idle receive dial could not be confirmed.") };
        let mode = self.mode();
        let goal = self.scout_goal();
        let options = crate::scout::Start { simulated: simulate(), fx4cr: self.fx4cr_profile(), now: Instant::now(), goal };
        self.scout.begin(input, mode, read, options, || self.radio.begin_receive_only())?;
        self.reset_listening();
        self.log("Band Scout started in receive-only mode");
        Ok(())
    }

    pub(crate) fn scout_stop(&mut self, reason: &str, try_return: bool) {
        let was_locked = self.scout.locked();
        let before = self.scout.capture_context();
        self.scout.stop(Instant::now(), reason, try_return);
        if was_locked && !self.scout.locked() {
            self.radio.end_receive_only();
        }
        if before != self.scout.capture_context() {
            self.invalidate_receive();
        }
    }

    fn scout_rig(&self) -> String {
        let cfg = self.s.rig_config();
        format!("{} / {} / {} / {} / {:?} / {}", self.radio.rig_id(), cfg.kind.name(), cfg.port,
            cfg.baud, cfg.civ_address, cfg.hamlib_model)
    }

    pub(crate) fn scout_verify(&mut self) -> Result<(), &'static str> {
        if let Some(issue) = self.scout_issue(false) {
            return Err(issue);
        }
        let Some(mut read) = self.radio.receive_reading() else { return Err("Wait for a fresh idle dial reading.") };
        if let Some(hz) = self.scout.simulated_return_target().filter(|hz| *hz != read.hz) {
            if !self.radio.scout_simulate_dial(read.generation, hz) {
                return Err("The simulated receiver could not return to its original dial.");
            }
            let Some(confirmed) = self.radio.receive_reading().filter(|r| r.hz == hz && r.generation == read.generation)
            else { return Err("Could not confirm the simulated receiver's return dial.") };
            read = confirmed;
        }
        let rig = self.scout_rig();
        let was_locked = self.scout.locked();
        self.scout.verify(Instant::now(), &rig, read)?;
        if was_locked && !self.scout.locked() {
            self.radio.end_receive_only();
            self.invalidate_receive();
        }
        Ok(())
    }

    fn scout_tick(&mut self, utc: f64) {
        if !self.scout.locked() {
            return;
        }
        let before = self.scout.capture_context();
        let read = self.radio.receive_reading();
        let rig = self.scout_rig();
        let safe = self.scout_issue(self.scout.active()).is_none();
        self.scout.tick(crate::scout::Tick { mono: Instant::now(), utc, read, safe, rig: &rig },
            |generation, hz| self.radio.scout_set_dial(generation, hz));
        if !self.scout.locked() {
            self.radio.end_receive_only();
            self.log("Band Scout ended. Operating remains stopped.");
        }
        if before != self.scout.capture_context() || !self.scout.locked() {
            self.invalidate_receive();
        }
    }

    pub(crate) fn scout_capturing(&self) -> bool {
        self.scout.locked()
    }

    pub(crate) fn scout_period_token(&self, slot: i64, mode: FtxMode) -> Option<(u64, usize)> {
        self.scout.token(slot, mode)
    }

    pub(crate) fn scout_goal(&self) -> Option<(String, u128)> {
        if self.s.privacy_mode {
            return None;
        }
        self.goals.scout_goal(qso_common::now() as i64)
    }

    pub(crate) fn scout_period(&mut self, token: (u64, usize), slot: i64, mode: FtxMode, decodes: Option<&[Decode]>) -> bool {
        if self.scout.token(slot, mode) != Some(token) {
            return false;
        }
        let context = decodes.filter(|ds| !ds.is_empty()).map(|_| self.context());
        let goal = self.scout_goal();
        let now = qso_common::now() as i64;
        let worked = &self.worked_entities;
        let settings = &self.engine.settings;
        let (cty, goals) = (&self.cty, &self.goals);
        self.scout.period(token, slot, mode, decodes, &goal, |d, call| {
            let entity = cty.entity(call).map(|e| e.name.clone());
            let new_entity = entity.as_ref().is_some_and(|e| !worked.contains(e));
            let eligible = context.as_ref().and_then(|ctx| qso_ftx::eligible_cq(d, settings, ctx));
            let goal_match = goal.is_some() && eligible.as_ref().is_some_and(|cq| {
                goals.scout_match(d, call, cq.grid.as_deref(), entity.as_deref(), now)
            });
            crate::scout::Heard { entity, eligible: eligible.is_some(), goal_match, new_entity }
        })
    }

    // MARK: Derived

    pub fn radio_connected(&self) -> bool {
        self.radio.state().is_connected()
    }

    pub fn dial_hz(&self) -> u64 {
        let r = self.radio.dial_hz();
        if self.radio_connected() && r > 0 {
            return r;
        }
        if self.wsjtx_dial_hz > 0 {
            return self.wsjtx_dial_hz;
        }
        self.s.dial(&self.s.manual_band, self.mode()).unwrap_or(14_074_000)
    }

    pub fn band(&self) -> String {
        Bands::name(self.dial_hz())
    }

    /// The tuner (or the radio by itself) is transmitting now.
    pub fn tuner_busy(&self) -> bool {
        self.radio.tuner_tuning() || self.radio.transmitting_on_its_own()
    }

    /// The last tune's result, for a while after it ended.
    pub fn recent_tuner_result(&self) -> Option<TunerResult> {
        let r = self.tuner_result?;
        if self.tuner_started.is_none() && qso_common::now() - r.at < 120.0 {
            Some(r)
        } else {
            None
        }
    }

    /// The median time offset (DT) of the latest period heard, from 3 decodes or more: how far
    /// this computer's clock is from everyone else's.
    pub fn clock_dt(&self) -> Option<(f64, usize)> {
        let m = self.mode();
        let b = self.band();
        let now = m.slot(qso_common::now());
        let last = self.rows.iter().rev().find(|r| r.mode == m && r.decode.is_some() && r.band == b)?.slot;
        if last < now - 2 {
            return None;
        }
        let mut v: Vec<f64> = self
            .rows
            .iter()
            .rev()
            .take(400)
            .filter(|r| r.slot == last && r.mode == m && r.decode.is_some())
            .filter_map(|r| r.dt)
            // An external decoder's "NaN" parses as a number: it has no place in a median.
            .filter(|dt| dt.is_finite())
            .collect();
        if v.len() < 3 {
            return None;
        }
        v.sort_by(f64::total_cmp);
        let mid = v.len() / 2;
        Some((if v.len() % 2 == 1 { v[mid] } else { (v[mid - 1] + v[mid]) / 2.0 }, v.len()))
    }

    /// Stations calling CQ in the latest period heard (this mode and band), best first.
    pub fn new_cqs(&self) -> Vec<DecodeRow> {
        let m = self.mode();
        let b = self.band();
        let now = m.slot(qso_common::now());
        let Some(heard) = self
            .rows
            .iter()
            .rev()
            .find(|r| r.mode == m && r.decode.is_some() && r.kind != Kind::Mine && r.band == b)
            .map(|r| r.slot)
        else {
            return vec![];
        };
        if heard < now - 3 {
            return vec![]; // a period's decodes can land just after the next starts
        }
        let mut v = self.recent_rows(Kind::Cq, heard, &self.s.my_call);
        v.sort_by_key(|r| std::cmp::Reverse(Self::cq_rank(r)));
        v
    }

    fn cq_rank(r: &DecodeRow) -> i32 {
        (if r.worked_band { 0 } else { 1 }) * 1000
            + (if r.new_country { 3 } else if r.new_country_band { 2 } else if r.new_grid { 1 } else { 0 }) * 100
            + r.snr.unwrap_or(-30)
    }

    /// Stations calling you (or answering your CQ) in the last two periods, other than the one
    /// you're working: the newest message from each, strongest first. Finished contacts and
    /// sign-offs are left out.
    pub fn calling_me(&self) -> Vec<DecodeRow> {
        let t = qso_common::now();
        let m = self.mode();
        let b = self.band();
        let now = m.slot(t);
        let me = self.s.my_call.clone();
        let finished: Vec<String> = self
            .qsos
            .iter()
            .take_while(|q| t - q.end < 600.0)
            .filter(|q| q.band == b && q.mode == m)
            .map(|q| q.call.clone())
            .collect();
        let mut v: Vec<DecodeRow> = self
            .recent_rows(Kind::ToMe, now - 3, &self.qso_call())
            .into_iter()
            .filter(|r| {
                !finished.iter().any(|c| Calls::same(c, &r.call))
                    && !QsoEngine::directed(&r.message).iter().any(|d| Calls::same(&d.to, &me) && d.is_signoff())
            })
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.snr.unwrap_or(-30)));
        v
    }

    /// The last `limit` lines between us and `call` (theirs to us, ours to them), oldest first.
    pub fn exchange(&self, call: &str, limit: usize) -> Vec<DecodeRow> {
        let me = self.s.my_call.to_uppercase();
        let mut out = Vec::new();
        for r in self.rows.iter().rev() {
            if out.len() == limit {
                break;
            }
            let first = r.tokens().into_iter().next();
            if r.kind == Kind::Mine {
                if first.is_some_and(|f| Calls::same(&f, call)) {
                    out.push(r.clone());
                }
            } else if Calls::same(&r.call, call) && first.is_some_and(|f| Calls::same(&f, &me)) {
                out.push(r.clone());
            }
        }
        out.reverse();
        out
    }

    /// The newest decoded line of `kind` from each station (other than `excluding`) since period
    /// `since`, in this mode and band.
    fn recent_rows(&self, kind: Kind, since: i64, excluding: &str) -> Vec<DecodeRow> {
        let m = self.mode();
        let b = self.band();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for r in self.rows.iter().rev().filter(|r| r.mode == m) {
            if r.slot < since {
                break;
            }
            if r.kind != kind || r.band != b || r.decode.is_none() || Calls::same(&r.call, excluding) || !seen.insert(r.call.clone()) {
                continue;
            }
            out.push(r.clone());
        }
        out
    }

    pub fn can_start(&self) -> bool {
        self.beacon.is_none() && self.super_hound.is_none() && !self.rx_locked() && !self.on_wspr_dial() && !self.scout.locked() && self.radio_connected() && !self.s.my_call.is_empty()
            && self.s.operating_grid().len() >= 4 && !self.tuning
            && (self.mode() != FtxMode::Ft2 || (self.ft2_tx_dial_ready() && self.ft2_tx_delay_ready()))
            && self.tx_hold().is_none()
    }

    /// Why nothing may be sent now, beyond the setup checks: an SWR alert not yet looked at, or a
    /// dial and Tx frequency that would put the signal outside an amateur band.
    pub(crate) fn tx_hold(&self) -> Option<String> {
        if self.swr_alert.is_some() {
            return Some("Dismiss the SWR alert first".into());
        }
        band_edge_issue(self.dial_hz(), self.s.tx_freq, self.mode())
    }

    pub(crate) fn ft2_tx_delay_ready(&self) -> bool {
        self.s.tx_delay <= FtxMode::Ft2.tx_start() - 0.05
    }

    pub(crate) fn ft2_tx_dial_ready(&self) -> bool {
        let hz = self.radio.dial_hz();
        crate::settings::valid_ft2_dial(hz).is_some_and(|band| {
            self.s.dial(band.name, FtxMode::Ft2) == Some(hz)
                && (!self.fx4cr_profile() || qso_radio::rig::fx4cr::supports_tx(hz))
        })
    }

    pub(crate) fn set_ft2_dial(&mut self, hz: u64) -> Result<(), &'static str> {
        let band = crate::settings::valid_ft2_dial(hz).ok_or("Enter a dial in Hz within a supported band.")?;
        if self.mode() != FtxMode::Ft2 || self.receiver_busy() || self.rx_locked() || self.scout.locked() {
            return Err("Select FT2 and stop operation before setting its dial.");
        }
        if self.fx4cr_profile() && !qso_radio::rig::fx4cr::supports_tx(hz) {
            return Err("That dial is outside the FX-4CR transmit range.");
        }
        if crate::wspr::wspr_band(hz).is_some() { return Err("Choose an FT2 frequency outside WSPR presets."); }
        self.s.ft2_dial_hz = Some(hz);
        self.s.manual_band = band.name.into();
        self.reset_listening();
        self.goals.reset_preference();
        self.save("ft2DialHz");
        if self.radio_connected() {
            self.radio.set_dial(hz);
        }
        Ok(())
    }

    pub fn home(&self) -> Option<Coord> {
        Geo::coordinate(self.s.operating_grid())
    }

    /// Where a station is: its grid if it's been heard sending one (or is in the log), else its
    /// country's location for small countries. `exact` is false for the country guess.
    pub fn location(&self, call: &str, roster_grid: Option<&str>) -> Option<(Coord, bool)> {
        let grid = roster_grid.filter(|g| !g.is_empty()).map(str::to_string).or_else(|| self.grid_cache.get(call).cloned());
        if let Some(g) = grid {
            if let Some(p) = Geo::place(call, &g) {
                return Some((p, true));
            }
        }
        self.cty.approximate_location(call).map(|c| (c, false))
    }

    /// The state, province or region a station is in, from its grid. None until looked up.
    pub fn region(&self, call: &str, urgent: bool) -> Option<String> {
        if let Some(state) = qso_data::country::state_suffix(&Calls::clean(call)) {
            return Some(state.into());
        }
        if simulate() {
            return None;
        }
        let from_target = self.engine.target().filter(|t| Calls::same(&t.call, call) && !t.grid.is_empty()).map(|t| t.grid.clone());
        let from_roster = self.roster.iter().find(|e| e.call == call).filter(|e| !e.grid.is_empty()).map(|e| e.grid.clone());
        let grid = from_target.or(from_roster).or_else(|| self.grid_cache.get(&Calls::clean(call)).cloned())?;
        let country = self.cty.entity(call)?.name.clone();
        self.regions.region(&grid, &country, urgent)
    }

    pub fn other_qsos(&self) -> Vec<OtherQso> {
        let me = self.s.my_call.clone();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut roster_grids: HashMap<&str, &str> = HashMap::new();
        for e in &self.roster {
            let g = roster_grids.entry(e.call.as_str()).or_insert("");
            if g.is_empty() {
                *g = e.grid.as_str();
            }
        }
        let mut sorted: Vec<&RosterEntry> = self.roster.iter().filter(|r| r.kind == Kind::Other).collect();
        sorted.sort_by(|a, b| b.last_heard.partial_cmp(&a.last_heard).unwrap());
        for r in sorted {
            let Some(m) = QsoEngine::directed(&r.message).into_iter().next() else { continue };
            if !Calls::is_callsign(&m.to) || !Calls::is_callsign(&m.from) || m.to.starts_with('<') || m.from.starts_with('<') {
                continue;
            }
            if Calls::same(&m.to, &me) || Calls::same(&m.from, &me) {
                continue;
            }
            let mut key = [Calls::clean(&m.to), Calls::clean(&m.from)];
            key.sort();
            let key = key.join("|");
            if seen.contains(&key) {
                continue;
            }
            let to = Calls::clean(&m.to);
            let Some((a, true)) = self.location(&r.call, roster_grids.get(r.call.as_str()).copied()) else { continue };
            let Some((b, b_exact)) = self.location(&to, roster_grids.get(to.as_str()).copied()) else { continue };
            // Same place (a local QSO, or both guessed to one spot): nothing to draw.
            if (a.lat - b.lat).abs() + (a.lon - b.lon).abs() <= 1.5 {
                continue;
            }
            seen.insert(key);
            out.push(OtherQso { a: r.call.clone(), b: to, a_at: a, b_at: b, b_exact, message: r.message.clone() });
        }
        out
    }

    pub fn shown_call(&self) -> String {
        if self.s.privacy_mode {
            "••••••".into()
        } else {
            self.s.my_call.clone()
        }
    }
    pub fn shown_grid(&self) -> String {
        if self.s.privacy_mode {
            "••••".into()
        } else {
            self.s.operating_grid().to_owned()
        }
    }
    pub fn qso_call(&self) -> String {
        self.super_hound.as_ref().and_then(|s| s.contact.as_ref()).map(|c| c.target.call.clone())
            .or_else(|| self.engine.target().map(|t| t.call.clone())).unwrap_or_default()
    }
    pub fn last_hour_qsos(&self) -> usize {
        let now = qso_common::now();
        self.session_qsos().filter(|q| now - q.end < 3600.0).count()
    }

    /// Every contact logged since the station started, JS8's included.
    pub(crate) fn session_qsos(&self) -> impl Iterator<Item = &QsoRecord> {
        self.qsos.iter().chain(&self.js8_qsos)
    }

    pub fn source_line(&self) -> String {
        if self.radio_connected() {
            return format!("{} on CAT", self.radio.rig_id());
        }
        if self.wsjtx_dial_hz > 0 {
            return "Listening alongside WSJT-X".into();
        }
        "Listening only (radio not connected)".into()
    }

    pub fn redact(&self, s: &str) -> String {
        if !self.s.privacy_mode {
            return s.to_string();
        }
        let mut out = s.to_string();
        if !self.s.my_call.is_empty() {
            out = out.replace(&self.s.my_call.to_uppercase(), "••••••");
        }
        // Our CQs and replies carry the grid: the 6-character form first, so no tail is left.
        let grids = [self.s.operating_grid(), self.s.my_grid.as_str()];
        for len in [6, 4] {
            for g in grids.iter().filter_map(|g| g.get(..len)).filter(|g| g.len() == len) {
                out = replace_ignoring_case(&out, g, if len == 6 { "••••••" } else { "••••" });
            }
        }
        out
    }

    pub fn log(&mut self, text: impl Into<String>) {
        let text = text.into();
        eprintln!("{}  {text}", chrono::Local::now().format("%H:%M:%S"));
        self.events.push_front(EventLine { id: next_id(), time: qso_common::now(), text });
        self.events.truncate(500);
    }

    // MARK: Clock

    pub fn tick(&mut self) {
        if let Some(receiver) = &mut self.external_rx {
            receiver.poll(self.s.privacy_mode);
        }
        let now = qso_common::now();
        if self.woke_from_sleep {
            self.beacon_stop();
            self.wspr_stop();
            self.sstv_send_cancel("SSTV transmission stopped: the computer was asleep.");
            self.sstv_finish("SSTV monitor stopped: the computer was asleep.");
            self.js8_finish("JS8 stopped: the computer was asleep.");
            self.invalidate_receive();
        }
        self.check_field_day(now);
        self.goals.expire(now as i64);
        if self.woke_from_sleep || self.wsjtx_running {
            self.goals.reset_preference();
        }
        // The computer slept (the clock jumped): what was scheduled is stale; never key late.
        if std::mem::take(&mut self.woke_from_sleep) && (self.running || self.tuning || self.radio.transmitting() || self.tx_queued() || self.scout.active()) {
            self.halt_tx();
            self.scout_stop("Computer slept before the return was verified.", false);
            self.log("The computer was asleep: stopped");
        }
        self.watch_swr();
        self.record_started_transmissions(now);
        self.expire_unsent_log(now);
        if !simulate() {
            self.check_tx_output();
        }
        if self.on_wspr_dial() && (self.running || self.tx_queued()) && self.beacon.is_none() {
            self.halt_tx();
            self.log("QSO stopped after the radio moved to a WSPR preset.");
        }
        self.beacon_tick(qso_common::now());
        self.scout_tick(now);
        self.wspr_tick(now);
        self.sstv_tick();
        // The clock read again, as for the beacon: what ran above may have taken a while, and a stale
        // time would read as a clock jump and stop the transmission.
        self.sstv_send_tick(qso_common::now());
        self.js8_tick(qso_common::now());
        if let Some(at) = self.auto_connect_at {
            if uptime() >= at {
                self.auto_connect_at = None;
                self.auto_connect();
            }
        }
        let m = self.mode();
        let slot = m.slot(now);
        let into = now - m.start_of_slot(slot);
        if self.late_notice.as_ref().is_some_and(|(planned, _)| slot >= *planned) {
            if let Some((_, text)) = self.late_notice.take() {
                if self.notice.as_deref() == Some(text.as_str()) {
                    self.notice = None;
                }
            }
        }
        // Rx follows the station being worked, as in WSJT-X: their reply shows up there.
        if let Some(f) = self.engine.target().map(|t| t.freq) {
            if Some(f) != self.followed_rx {
                self.followed_rx = Some(f);
                if self.s.rx_freq != f {
                    self.s.rx_freq = f;
                    self.save_later();
                }
            }
        } else {
            self.followed_rx = None;
        }
        self.save_when_idle(now);
        let t = self.radio.transmitting();
        if self.transmitting != t {
            self.transmitting = t;
        }
        let band = self.band();
        if self.rx.band() != band {
            self.rx.set_band(&band);
        }
        self.track_tuner();
        self.watch_audio();
        self.watch_radio();
        self.watch_band();
        let receiver = self.receive_identity();
        let interrupted = self.beacon.is_some() || self.tuning || self.tuner_busy() || t || self.radio.transmitting_on_its_own();
        self.reception.observe(receiver, now, interrupted);
        self.super_hound_tick(now);
        // Keep "running" in step with the sequencer (it can stop by itself).
        if self.super_hound.is_none() && self.running && !self.engine.running() && !self.tuning {
            self.goals.reset_preference();
            self.running = false;
            let op = self.op_mode();
            self.engine.set_mode(op); // after a one-shot CQ
            self.phase = if self.engine.phase().is_empty() { "Stopped".into() } else { self.engine.phase().to_string() };
            let p = self.phase.clone();
            self.log(format!("Automation stopped: {p}"));
        }
        // Decode (or account for our own transmission) once per period.
        // Wait briefly for the last audio callback, as WSJT-X decodes once the period's samples
        // have arrived (mainwindow.cpp dataSink, at m_hsymStop). Without them the period counts
        // as missing audio and gets no Deep pass. While operating, wait less to reply on time.
        // FT2 rejects partial capture and still has a separate deadline to reply.
        let wait = if self.running && self.super_hound.is_none() && m != FtxMode::Ft2 { OPERATING_AUDIO_WAIT } else { 0.2 };
        let awaiting_audio = !simulate() && into >= m.decode_at() && into < m.decode_at() + wait
            && self.rx.newest_time() < m.start_of_slot(slot) + m.decode_at();
        if into >= m.decode_at() && !awaiting_audio && !self.processed.contains(&slot) {
            self.processed.insert(slot);
            if self.processed.len() > 200 {
                self.processed.retain(|s| *s > slot - 100);
            }
            if self.beacon.is_none() && !self.rx_locked() {
                self.finish_slot(slot, m);
            }
        }
        self.early_slot_tick(slot, into, m, now);
        if now - self.last_follow > 3.0 {
            self.last_follow = now;
            self.follow_wsjtx();
            if self.beacon.is_none() && !self.sstv_sending() && self.js8_sending().is_none() && self.s.lotw_upload && !simulate() && !self.scout.locked() {
                self.lotw.pump(&self.s.lotw_location, false);
            }
            if let Some(t) = self.tune_started {
                if self.tuning && now - t > TUNE_LIMIT {
                    self.stop_tune();
                }
            }
            self.psk_context();
        }
    }

    /// Notices the radio's tuner (or the radio transmitting by itself) starting and finishing.
    fn track_tuner(&mut self) {
        let now = qso_common::now();
        let busy = self.tuner_busy();
        if busy {
            self.tuner_requested_at = None;
        } else if let Some(r) = self.tuner_requested_at {
            if now - r > 5.0 {
                self.tuner_requested_at = None;
                let text = "The radio didn't start tuning (no sign of it in 5 s). Look at its screen: is the tuner on (TUNER), and are you on HF or 6 m? The FT-991A has no tuner on 2 m and 70 cm.";
                self.log(text);
                self.notice = Some(text.into());
            }
        }
        if busy {
            if self.tuner_started.is_none() {
                self.tuner_started = Some(now);
                self.tuner_swr = None;
                self.tuner_result = None;
                self.tuner_was_atu = false;
                let t = if self.radio.tuner_tuning() {
                    "Antenna tuner tuning…"
                } else {
                    "The radio is transmitting by itself (its tuner, MOX or the mic): QSO Studio won't key over it"
                };
                self.log(t);
            }
            if self.radio.tuner_tuning() && !self.tuner_was_atu {
                if self.radio.transmitting_on_its_own() {
                    self.log("It's the antenna tuner, tuning");
                }
                self.tuner_was_atu = true;
            }
            if let Some(s) = self.radio.swr() {
                self.tuner_swr = Some(s);
            }
        } else if let Some(t) = self.tuner_started.take() {
            let r = TunerResult { at: now, seconds: now - t, swr: self.tuner_swr, atu: self.tuner_was_atu };
            self.tuner_result = Some(r);
            let high = r.swr.unwrap_or(0.0) > 2.0;
            self.log(tuner_text(&r) + if high { ": the SWR is still high" } else { "" });
        }
    }

    pub(crate) fn receive_epoch(&self) -> u64 {
        self.reception.epoch()
    }

    fn invalidate_receive(&mut self) {
        if self.super_hound.is_some() {
            self.halt_tx();
        }
        self.preview = None;
        self.early = None;
        self.reception.invalidate();
    }

    pub(crate) fn decoder_choice(&self, mode: FtxMode) -> DecoderChoice {
        if self.native_only || mode == FtxMode::Ft2 {
            DecoderChoice::Native
        } else {
            self.s.decoder_choice
        }
    }

    pub(crate) fn set_decoder_choice(&mut self, choice: DecoderChoice) {
        if self.s.decoder_choice != choice {
            self.s.decoder_choice = choice;
            self.decoder_in_use.clear();
            self.last_decode_ms = 0;
            self.invalidate_receive();
        }
    }

    pub(crate) fn receive_identity(&self) -> ReceiveIdentity {
        ReceiveIdentity {
            mode: self.mode(),
            dial: self.dial_hz(),
            connected: self.radio_connected() && self.radio.dial_hz() != 0,
            following: self.wsjtx_running,
        }
    }

    /// Both the early return and the final decoder response pass through this gate.
    /// A survey never enters the actionable roster, alerts or QSO sequencer.
    fn publish_period(&mut self, period: Period, rows: &[Decode], fallback: bool) -> bool {
        use crate::history::ReceiveSource;
        let current = self.receive_identity();
        if !self.reception.accept(&period, current) || self.scout_capturing() != period.scout.is_some() {
            return false;
        }
        let mut result = period.excluded.map_or(Ok(rows), Err);
        let source = if let Some(token) = period.scout {
            if self.scout_period_token(period.slot, current.mode) != Some(token) {
                return false;
            }
            if !self.radio.receive_reading().is_some_and(|r| self.scout.receiving(r)) {
                result = Err("Dial readback unavailable");
            }
            if !self.scout_period(token, period.slot, current.mode, result.ok()) && result.is_ok() {
                result = Err("Decode no longer belongs to this sample");
            }
            if result.is_ok() && !simulate() {
                Self::write_received(rows);
            }
            ReceiveSource::Scout
        } else {
            ReceiveSource::Operator
        };
        if !simulate() {
            self.observe_receive(current.mode, current.dial, period.slot, source, result, fallback);
        }
        period.scout.is_none()
    }

    fn finish_slot(&mut self, slot: i64, m: FtxMode) {
        let mut stamp = self.decode_stamp(slot, m);
        let mut period = stamp.period;
        let token = period.scout;
        if self.scout_capturing() && token.is_none() {
            return;
        }
        if token.is_some() && simulate() {
            // Explicit synthetic empty periods exercise survey timing with no capture device.
            self.publish_period(period, &[], false);
            return;
        }
        let super_hound = self.super_hound.is_some() && m == FtxMode::Ft8 && slot % 2 == 0;
        let heard = !self.tx_slots.contains(&slot) && !self.tuning;
        let audio_ok = (simulate() || matches!(self.rx.state(), RxState::Running(_)))
            && self.rx.newest_time() > m.start_of_slot(slot) + m.decode_at() - 0.3;
        if super_hound && (!heard || !audio_ok) {
            return;
        }
        if !heard || !audio_ok {
            period.excluded = Some(if heard { "Audio unavailable" } else { "Transmitting or tuning" });
            if !self.publish_period(period, &[], false) {
                return;
            }
            if !heard {
                self.add_own_row(slot);
            }
            self.run_engine(slot, Vec::new(), false);
            return;
        }
        let (samples, continuous) = self.rx.period_samples(m.start_of_slot(slot), (m.decode_at() * RxAudio::RATE) as usize);
        if !continuous {
            period.excluded = Some("Missing or silent audio");
        }
        if super_hound {
            if self.superfox_permitted(period) {
                if let Some(rx) = &mut self.sfrx {
                    rx.submit(period, self.sequence_epoch, samples);
                }
            }
            return;
        }
        if (token.is_some() || m == FtxMode::Ft2) && period.excluded.is_some() {
            if self.publish_period(period, &[], false) && m == FtxMode::Ft2 {
                self.run_engine(slot, Vec::new(), false);
            }
            return;
        }
        // Deep decoding of a busy band can take most of a second; while transmitting, keep the
        // answer in time for the next period.
        let depth = if m == FtxMode::Ft2 && self.running {
            self.s.depth.min(2)
        } else {
            self.operating_depth(m)
        };
        let target = self.engine.target().cloned();
        let ctx = Jt9Context {
            my_call: self.s.my_call.clone(),
            my_grid: self.s.operating_grid().to_owned(),
            dx_call: target.as_ref().map(|t| t.call.clone()).unwrap_or_default(),
            dx_grid: target.as_ref().map(|t| t.grid.clone()).unwrap_or_default(),
            rx_freq: target.as_ref().map(|t| t.freq).unwrap_or(self.s.tx_freq),
            progress: match target.as_ref().map(|t| t.step) {
                None => 0,
                Some(Step::Calling) => 1,
                Some(Step::Report) => 2,
                Some(Step::RogerReport) => 3,
                Some(Step::Rr73) => 4,
                Some(Step::SeventyThree) => 5,
            },
        };
        stamp.period = period;
        let job = DecodeJob {
            samples,
            stamp,
            depth,
            deep: self.s.depth >= 3 && m != FtxMode::Ft2 && period.scout.is_none() && period.excluded.is_none(),
            me: self.s.my_call.clone(),
            dx: target.as_ref().map(|t| t.call.clone()).unwrap_or_default(),
            dx_freq: target.as_ref().map(|t| t.freq),
            closing: self.expects_closing(slot),
            ctx,
            decoder: self.decoder_choice(m),
            sfrx_generation: self.sfrx.as_ref().filter(|_| self.superfox_permitted(period)).map(|rx| rx.generation),
        };
        if self.decode_tx.try_send(job).is_err() {
            self.diagnostics.skipped(m);
            period.excluded = Some("Decoder unavailable");
            if self.publish_period(period, &[], false) {
                self.run_engine(slot, Vec::new(), false);
            }
        }
    }

    fn expects_closing(&self, slot: i64) -> bool {
        let (Some(sent), Some(target)) = (&self.closing_tx, self.engine.target()) else {
            return false;
        };
        sent.sequence_epoch == self.sequence_epoch && sent.receiver == self.receive_identity()
            && sent.slot < slot && (sent.slot & 1) != (slot & 1)
            && sent.start == target.start && sent.step == target.step && sent.call == target.call
    }

    /// The decoding depth, less after a period whose decode threatened the reply time.
    fn operating_depth(&self, m: FtxMode) -> i32 {
        let (requested, last_ms) = (self.s.depth, self.last_decode_ms);
        match self.decoder_choice(m) {
            DecoderChoice::Native => deep::native_depth(requested, self.running, last_ms, m),
            _ => Jt9Decoder::period_depth(requested, self.running, last_ms),
        }
    }

    fn decode_stamp(&self, slot: i64, mode: FtxMode) -> DecodeStamp {
        let token = self.scout_period_token(slot, mode);
        let period = self.reception.period(self.receive_identity(), slot, token);
        DecodeStamp { period, sequence_epoch: self.sequence_epoch }
    }

    fn preview_allowed(&self, stamp: DecodeStamp, now: f64, late: bool) -> bool {
        let p = stamp.period;
        p.scout.is_none() && p.excluded.is_none() && p.receiver.mode != FtxMode::Ft2
            && !self.shutting_down && !self.s.privacy_mode && !self.scout_capturing() && self.wspr.is_none() && self.sstv.is_none() && self.js8.is_none()
            && stamp.sequence_epoch == self.sequence_epoch && stamp.can_sequence(now)
            && if late {
                self.reception.delivered(&p, self.receive_identity())
            } else {
                self.reception.pending(&p, self.receive_identity())
            }
    }

    pub(crate) fn preview_rows(&self, now: f64) -> &[DecodeRow] {
        match &self.preview {
            Some((stamp, rows, late)) if self.preview_allowed(*stamp, now, *late) => rows,
            _ => &[],
        }
    }

    pub(crate) fn clear_preview(&mut self) {
        self.preview = None;
        self.early = None;
    }

    fn preview_decodes(&mut self, stamp: DecodeStamp, mut decodes: Vec<Decode>, now: f64) {
        if !self.preview_allowed(stamp, now, false) || decodes.is_empty() {
            return;
        }
        decodes.sort_by_key(|d| d.freq);
        let rows = decodes.iter().map(|d| self.classify(d, true)).collect();
        self.preview = Some((stamp, rows, false));
        // The whole period's first pass supersedes the early one.
        self.drop_early_through(stamp.period);
    }

    fn drop_early_through(&mut self, period: Period) {
        if self.early.as_ref().is_some_and(|(s, _)| s.period.epoch == period.epoch && s.period.slot <= period.slot) {
            self.early = None;
        }
    }

    /// Starts the display-only early pass once per FT8 period, from the audio received so far,
    /// as WSJT-X decodes FT8 early (mainwindow.cpp dataSink, `m_earlyDecode`). The final decode
    /// at `decode_at` is unchanged and stays the only batch that can be acted on.
    fn early_slot_tick(&mut self, slot: i64, into: f64, m: FtxMode, now: f64) {
        let Some(at) = EarlyDecoder::at(m) else { return };
        if into < at || into >= m.decode_at() - EARLY_MARGIN || self.early_slot == slot {
            return;
        }
        if !matches!(self.rx.state(), RxState::Running(_)) || !self.early_allowed(slot, m) {
            self.early_slot = slot;
            return;
        }
        // Only audio that has arrived: never zero padding, or the ring's older contents.
        let start = m.start_of_slot(slot);
        let received = ((self.rx.newest_time() - start).min(m.decode_at()) * RxAudio::RATE) as usize;
        if received < (at * RxAudio::RATE) as usize {
            return; // the next audio callback is due within milliseconds
        }
        self.early_slot = slot;
        let stamp = self.decode_stamp(slot, m);
        let (samples, continuous) = self.rx.period_samples(start, received);
        if !continuous || !self.preview_allowed(stamp, now, false) {
            return;
        }
        if let Some(tx) = &self.early_tx {
            let _ = tx.try_send(EarlyJob { samples, stamp });
        }
    }

    /// The early pass is skipped whenever it could cost the reply time: while transmitting or
    /// tuning, at Fast depth (as WSJT-X does), after a final decode that used its whole reply
    /// budget or reduced the operating depth, and for a while after a slow early pass.
    fn early_allowed(&self, slot: i64, m: FtxMode) -> bool {
        let heard = !self.tx_slots.contains(&slot) && !self.tuning && !self.transmitting
            && !self.tuner_busy() && !self.radio.transmitting_on_its_own();
        let budget = (Jt9Decoder::period_timeout(m) * 1000.0) as i64;
        heard && slot >= self.early_resume && self.s.depth >= 2
            && self.last_decode_ms < budget
            && self.operating_depth(m) == self.s.depth
            && self.super_hound.is_none() && self.beacon.is_none() && !self.rx_locked() && !self.scout_capturing()
            && !self.s.privacy_mode && !self.shutting_down
    }

    fn early_decodes(&mut self, stamp: DecodeStamp, mut decodes: Vec<Decode>, ms: i64, now: f64) {
        if ms > EARLY_SLOW_MS {
            self.early_resume = stamp.period.slot + EARLY_BACKOFF_PERIODS;
            self.log(format!("Early decodes paused for {EARLY_BACKOFF_PERIODS} periods: the last one took {ms} ms"));
        }
        if decodes.is_empty() || !self.preview_allowed(stamp, now, false) {
            return;
        }
        // Never replace a preview from the final decode of this period.
        if self.preview.as_ref().is_some_and(|(s, _, late)| !late && s.period.epoch == stamp.period.epoch
            && s.period.slot >= stamp.period.slot) {
            return;
        }
        decodes.sort_by_key(|d| d.freq);
        let rows = decodes.iter().map(|d| self.classify(d, true)).collect();
        self.early = Some((stamp, rows));
    }

    /// Display-only rows from the period being received. Never callable, logged or reported.
    pub(crate) fn early_rows(&self, now: f64) -> &[DecodeRow] {
        match &self.early {
            Some((stamp, rows)) if self.preview_allowed(*stamp, now, false) => rows,
            _ => &[],
        }
    }

    pub(crate) fn preview_is_late(&self) -> bool {
        matches!(self.preview, Some((_, _, true)))
    }

    fn late_decodes(&mut self, stamp: DecodeStamp, source: deep::Source, raw: Vec<qso_ftx::Raw>, now: f64) {
        if !self.preview_allowed(stamp, now, true) {
            return;
        }
        // Native Deep and jt9 can finish in either order. A new preview, even
        // for a period with no final messages yet, must never be overwritten.
        let p = stamp.period;
        let mut rows = match &mut self.preview {
            Some((previous, rows, true)) if previous.period.epoch == p.epoch
                && previous.period.slot == p.slot && previous.sequence_epoch == stamp.sequence_epoch => std::mem::take(rows),
            Some(_) => return,
            None => Vec::new(),
        };
        // Never run the engine twice or submit late rows to the roster, log or reporters.
        for r in raw.iter().filter(|r| source.displayable(r)) {
            if rows.iter().chain(self.rows.iter().rev().take_while(|row| row.slot >= p.slot))
                .any(|row| row.slot == p.slot && row.mode == p.receiver.mode
                    && Jt9Decoder::same_signal(r, row.freq, &row.message)) {
                continue;
            }
            rows.push(self.classify(&stamp.to_decode(r), true));
        }
        if !rows.is_empty() {
            rows.sort_by_key(|r| r.freq);
            self.preview = Some((stamp, rows, true));
        }
    }

    fn decoded(&mut self, stamp: DecodeStamp, mut decodes: Vec<Decode>, ms: i64, by: &str, now: f64, samples: Option<(u64, Vec<f32>)>) {
        let period = stamp.period;
        if self.preview.as_ref().is_some_and(|(s, _, _)| s.period.epoch == period.epoch && s.period.slot <= period.slot) {
            self.preview = None;
        }
        self.drop_early_through(period);
        self.diagnostics.decoded(period.receiver.mode, ms.max(0) as u64, by == "own-late");
        let same_sequence = stamp.sequence_epoch == self.sequence_epoch;
        if !same_sequence {
            // Unaided messages still belong in Band Activity after an operator action.
            // Discard results based on assumptions about the previous contact.
            decodes.retain(|d| d.ap == 0);
        }
        if !self.publish_period(period, &decodes, by == "own-late") {
            return;
        }
        self.last_decode_ms = ms;
        let name = match by {
            "jt9" => "WSJT-X (jt9)",
            "jtdx" => "JTDX CE",
            "auto" => "WSJT-X + Native",
            "own-late" => "Native (external decoder unavailable or late)",
            _ => "QSO Studio",
        };
        if name != self.decoder_in_use {
            if by == "own-late" {
                self.diagnostics.record(DiagnosticEvent::DecoderFallback);
            }
            self.decoder_in_use = name.into();
        }
        self.ingest(&decodes);
        if same_sequence && stamp.can_sequence(now) {
            self.run_engine(period.slot, decodes, true);
        }
        if same_sequence && self.superfox_permitted(period) {
            if let (Some(rx), Some((generation, audio))) = (&mut self.sfrx, samples) {
                if rx.generation == generation {
                    rx.submit(period, self.sequence_epoch, audio);
                }
            }
        }
    }

    // MARK: Decodes, roster, alerts

    fn classify(&mut self, d: &Decode, preview: bool) -> DecodeRow {
        let t = d.tokens();
        let mut kind = Kind::Other;
        let mut call = String::new();
        let mut grid: Option<String> = None;
        if let Some(cq) = CqInfo::parse(&d.message) {
            kind = Kind::Cq;
            call = Calls::clean(&cq.call);
            grid = cq.grid;
        } else if let Some(m) = QsoEngine::directed(&d.message).into_iter().next() {
            call = m.from.clone();
            grid = m.grid();
            if Calls::same(&m.to, &self.s.my_call) {
                kind = Kind::ToMe;
            }
        } else if t.len() >= 2 {
            call = Calls::clean(&t[1]);
        }
        if !preview {
            if let Some(g) = grid {
                self.grid_cache.insert(call.clone(), g.chars().take(4).collect());
            }
        }
        let b = d.band();
        let mut r = DecodeRow {
            id: next_id(),
            decode: (!preview).then(|| d.clone()),
            slot: d.slot,
            mode: d.mode,
            utc: d.utc(),
            snr: Some(d.snr),
            dt: Some(d.dt),
            freq: d.freq,
            message: d.message.clone(),
            kind,
            call: call.clone(),
            band: b.clone(),
            country: String::new(),
            new_country: false,
            new_country_band: false,
            new_grid: false,
            worked_band: false,
            lotw: false,
        };
        if let Some(e) = self.cty.entity(&call) {
            r.country = e.name.clone();
            r.new_country = !self.worked_entities.contains(&e.name);
            r.new_country_band = !r.new_country && !self.worked_entity_band.contains(&format!("{}|{b}", e.name));
        }
        if let Some(g) = self.grid_cache.get(&call) {
            r.new_grid = !self.worked_grid_band.contains(&format!("{g}|{b}"));
        }
        r.worked_band = self.worked_call_band.contains(&format!("{call}|{b}|{}", files::utc_day(qso_common::now())));
        r.lotw = self.lotw_users.contains(&call);
        r
    }

    fn write_received(decodes: &[Decode]) {
        files::all_log(
            decodes
                .iter()
                .map(|d| {
                    format!(
                        "{} {:9.3} Rx {:<4} {:6} {:4.1} {:4} {}{}",
                        files::all_stamp(d.time()),
                        d.dial_hz as f64 / 1e6,
                        d.mode.name(),
                        d.snr,
                        d.dt,
                        d.freq,
                        d.message,
                        if d.ap > 0 { format!("  a{}", d.ap) } else { String::new() }
                    )
                })
                .collect(),
        );
    }

    fn ingest(&mut self, decodes: &[Decode]) {
        Self::write_received(decodes);
        let mut sorted: Vec<&Decode> = decodes.iter().collect();
        sorted.sort_by_key(|d| d.freq);
        let new: Vec<DecodeRow> = sorted.into_iter().map(|d| self.classify(d, false)).collect();
        self.rows.extend(new.iter().cloned());
        while self.rows.len() > 1500 {
            self.rows.pop_front();
        }

        let home = self.home();
        let now = qso_common::now();
        let mut dict: HashMap<String, RosterEntry> = self.roster.drain(..).map(|e| (e.call.clone(), e)).collect();
        let my_call = self.s.my_call.clone();
        for r in new.iter().filter(|r| !r.call.is_empty() && Calls::is_callsign(&r.call) && !Calls::same(&r.call, &my_call)) {
            let Some(d) = r.decode.clone() else { continue };
            let grid = self.grid_cache.get(&r.call).cloned().unwrap_or_default();
            let e = self.cty.entity(&r.call);
            let mut entry = RosterEntry {
                call: r.call.clone(),
                grid: grid.clone(),
                snr: d.snr,
                freq: d.freq,
                last_heard: now,
                message: d.message.clone(),
                kind: r.kind,
                country: e.as_ref().map(|e| e.name.clone()).unwrap_or_default(),
                continent: e.as_ref().map(|e| e.continent.clone()).unwrap_or_default(),
                km: None,
                bearing: None,
                new_country: r.new_country,
                new_country_band: r.new_country_band,
                new_grid: r.new_grid && !grid.is_empty(),
                worked_band: r.worked_band,
                worked_any: self.worked_calls.contains(&r.call),
                lotw: r.lotw,
                directed: CqInfo::parse(&d.message).and_then(|c| c.directed),
                decode: d.clone(),
            };
            if let (Some(h), Some(c)) = (home, Geo::coordinate(&grid)) {
                entry.km = Some(Geo::distance_km(h, c));
                entry.bearing = Some(Geo::bearing(h, c));
            }
            // A CQ (or a call to us) stays the headline for a minute even if their next message isn't one.
            if let Some(old) = dict.get(&r.call) {
                if old.kind < entry.kind && now - old.last_heard < 60.0 {
                    entry.kind = old.kind;
                    entry.message = old.message.clone();
                    entry.decode = old.decode.clone();
                    entry.directed = old.directed.clone();
                }
            }
            dict.insert(r.call.clone(), entry);
            if r.kind == Kind::Cq && !self.s.privacy_mode && d.band() == r.band && d.mode == self.mode() {
                self.goals.observe(&d, &r.call, &r.country, now);
            }

            if r.kind == Kind::Cq && r.new_country && self.s.alert_new_country && now - self.last_alert.get(&r.country).copied().unwrap_or(0.0) > 600.0 {
                self.last_alert.insert(r.country.clone(), now);
                self.log(format!("New country on {}: {} ({}) calling CQ at {} dB", r.band, r.call, r.country, d.snr));
                self.play_sound(sound::country_alert(&self.s.sound_output), None);
            }
        }
        let keep = self.s.roster_minutes.max(1) as f64 * 60.0;
        let mut roster: Vec<RosterEntry> = dict.into_values().filter(|e| now - e.last_heard < keep).collect();
        let tier = |e: &RosterEntry| if e.new_country { 3 } else if e.new_country_band { 2 } else if e.new_grid { 1 } else { 0 };
        roster.sort_by(|a, b| a.kind.cmp(&b.kind).then(tier(b).cmp(&tier(a))).then(b.snr.cmp(&a.snr)));
        self.roster = roster;
    }

    // MARK: Contact

    /// Where the station being worked is.
    pub fn target_coordinate(&self) -> Option<Coord> {
        let t = self.engine.target()?;
        if !t.grid.is_empty() {
            if let Some(p) = Geo::place(&t.call, &t.grid) {
                return Some(p);
            }
        }
        let rg = self.roster.iter().find(|e| e.call == t.call).map(|e| e.grid.as_str());
        self.location(&t.call, rg).map(|l| l.0)
    }

    /// "1,086 mi · 234° SW · EM20 · -12 dB" for the station being worked.
    pub fn target_path_line(&self) -> Option<String> {
        let t = self.engine.target()?;
        let g = if !t.grid.is_empty() {
            t.grid.clone()
        } else {
            self.roster
                .iter()
                .find(|e| e.call == t.call)
                .map(|e| e.grid.clone())
                .or_else(|| self.grid_cache.get(&t.call).cloned())
                .unwrap_or_default()
        };
        let mut bits = Vec::new();
        // Distance and bearing would place us: not in privacy mode.
        if let (Some(home), Some(dx), false) = (self.home(), Geo::coordinate(&g), self.s.privacy_mode) {
            bits.push(fmt::distance(Geo::distance_km(home, dx)));
            let b = Geo::bearing(home, dx);
            bits.push(format!("{}° {}", b.round() as i64, Geo::compass(b)));
        }
        if !g.is_empty() {
            bits.push(g);
        }
        bits.push(format!("{:+} dB", t.snr));
        Some(bits.join(" · "))
    }

    pub fn step_text(s: Step) -> &'static str {
        match s {
            Step::Calling => "calling",
            Step::Report => "sending report",
            Step::RogerReport => "sending R-report",
            Step::Rr73 => "sending RR73",
            Step::SeventyThree => "sending 73",
        }
    }

    /// Today's QSOs (UTC), newest first.
    pub fn todays_contact_list(&self) -> Vec<LogEntry> {
        let d0 = fmt::utc_midnight(qso_common::now());
        self.stats.entries.iter().take_while(|e| e.date >= d0).map(|entry| (**entry).clone()).collect()
    }

    pub fn todays_contacts(&self) -> Vec<ContactPin> {
        let home = self.home();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for e in self.todays_contact_list() {
            let g = if e.grid.is_empty() { self.grid_cache.get(&e.call).cloned().unwrap_or_default() } else { e.grid.clone() };
            if !seen.insert(format!("{}|{}", e.call, e.band)) {
                continue;
            }
            let Some(p) = Geo::place(&e.call, &g) else { continue };
            let center = Geo::coordinate(&g);
            out.push(ContactPin {
                call: e.call.clone(),
                band: e.band.clone(),
                time: e.date,
                country: self.cty.entity(&e.call).map(|x| x.name.clone()).unwrap_or_default(),
                sent: e.sent.clone(),
                rcvd: e.rcvd.clone(),
                km: e.km,
                bearing: home.and_then(|h| center.map(|c| Geo::bearing(h, c))),
                at: p,
            });
        }
        out
    }

    /// "Web page on the local network": on, the page is on every address of this computer; off,
    /// on this computer only (the window still needs it).
    pub fn apply_web_enabled(&mut self) {
        let enabled = self.s.web_enabled;
        let Some(w) = self.web_server.clone() else { return };
        w.set_local_only(!enabled);
        self.web_urls = if enabled { crate::web::addresses().into_iter().map(|a| format!("http://{a}:{}/", w.port())).collect() } else { vec![] };
    }

    /// A transmission that was scheduled for `slot` didn't go out: the period is an ordinary
    /// receive period again (decoded, and no "sent" row for a message nobody heard).
    fn not_sent(&mut self, slot: i64) {
        self.tx_slots.remove(&slot);
        self.sent_in_slot.remove(&slot);
    }

    /// The radio's meters over the last transmission, and the warnings that go with them.
    fn note_tx_meters(&mut self, freq: i32) {
        if simulate() {
            return;
        }
        let p = self.radio.tx_peaks();
        if p.readings == 0 {
            self.last_tx_report = "no meter readings".into();
            return;
        }
        self.last_tx_report = format!("PO {}% · ALC {}%", p.po, p.alc) + &p.swr.map(|s| format!(" · SWR {s:.1}")).unwrap_or_default();
        if p.po >= 3 {
            // Power, band (antenna, SWR foldback) or drive level changed: start over.
            let setup = format!("{}|{}|{}", self.radio.power_w().map(|w| w as i64).unwrap_or(-1), self.band(), self.s.attenuation);
            if self.best_po.as_ref().is_some_and(|b| b.2 != setup) {
                self.best_po = None;
                self.weak_high = 0;
            }
            if self.best_po.as_ref().map(|b| p.po > b.0).unwrap_or(true) {
                self.best_po = Some((p.po, freq, setup));
            }
            let b = self.best_po.clone().unwrap();
            if freq >= b.1 + 300 && p.po * 2 < b.0 {
                self.weak_high += 1;
                if self.weak_high == 2 {
                    let tail = if self.s.split_fake_it {
                        format!("Until then, turn off Split operation in Settings and set Highest Tx audio below {freq} Hz.")
                    } else {
                        format!("Or move your Tx frequency below {freq} Hz and set Settings › Highest Tx audio there.")
                    };
                    self.log(format!(
                        "Low power at {freq} Hz Tx audio: PO {}%, against {}% at {} Hz. The radio is cutting high Tx audio (its DATA mode filter: set WIDTH to 3000 Hz and DATA HCUT FREQ to OFF). {tail}",
                        p.po, b.0, b.1
                    ));
                }
            } else {
                self.weak_high = 0;
            }
        }
        if p.po < 3 {
            if !self.no_power_warned {
                self.no_power_warned = true;
                let r = self.last_tx_report.clone();
                let out = self.s.audio_out.clone();
                self.log(format!("The radio showed no power output on that transmission ({r}). Check the radio's power, its USB audio input level (DATA MOD source USB), and that the audio output is “{out}”."));
            }
        } else {
            self.no_power_warned = false;
        }
    }

    /// Adds the row for what we sent in `slot`, once (it's called when PTT goes off and again
    /// when the period is over), with the message actually sent then.
    fn add_own_row(&mut self, slot: i64) {
        if !self.tx_slots.contains(&slot) {
            return;
        }
        let (text, freq) = self.sent_in_slot.get(&slot).cloned().unwrap_or((self.tx_text.clone(), self.s.tx_freq));
        let m = self.mode();
        if text.is_empty() || self.rows.iter().rev().take(80).any(|r| r.kind == Kind::Mine && r.slot == slot && r.mode == m) {
            return;
        }
        let d = Decode::new(slot, m, 0, 0.0, freq, text.clone(), self.dial_hz());
        let row = DecodeRow {
            id: next_id(),
            decode: None,
            slot,
            mode: m,
            utc: d.utc(),
            snr: None,
            dt: None,
            freq,
            message: text,
            kind: Kind::Mine,
            call: self.s.my_call.clone(),
            band: self.band(),
            country: String::new(),
            new_country: false,
            new_country_band: false,
            new_grid: false,
            worked_band: false,
            lotw: false,
        };
        self.rows.push_back(row);
    }

    // MARK: Engine

    fn context(&self) -> EngineContext {
        let b = self.band();
        let today = files::utc_day(qso_common::now());
        let cb = self.worked_call_band.clone();
        let eb = self.worked_entity_band.clone();
        let ents = self.worked_entities.clone();
        let gb = self.worked_grid_band.clone();
        let me = self.s.my_call.clone();
        let cty = self.cty.clone();
        let cty2 = self.cty.clone();
        let (b1, b2) = (b.clone(), b.clone());
        let mut c = EngineContext::new(&b, self.dial_hz(), self.mode(), self.s.tx_freq);
        if self.op_mode() == OpMode::Hunt && !self.s.manual_control && !self.s.privacy_mode && !self.wsjtx_running && self.radio_connected() {
            c.goal_match = self.goals.hunt(self.cty.clone(), b, self.mode(), qso_common::now());
        }
        c.worked_on_band = Arc::new(move |call: &str| cb.contains(&format!("{call}|{b1}|{today}")));
        c.tier = Arc::new(move |call: &str, grid: Option<&str>| {
            if let Some(e) = cty.entity(call) {
                if !ents.contains(&e.name) {
                    return 3;
                }
                if !eb.contains(&format!("{}|{b2}", e.name)) {
                    return 2;
                }
            }
            if let Some(g) = grid {
                let g4: String = g.chars().take(4).collect();
                if !gb.contains(&format!("{g4}|{b2}")) {
                    return 1;
                }
            }
            0
        });
        c.directed_for_me = Arc::new(move |word: &str, caller: &str| qso_data::cq_is_for(&cty2, &me, word, caller));
        let (cty3, me2) = (self.cty.clone(), self.s.my_call.clone());
        c.is_dx = Arc::new(move |call: &str| dx(&cty3, &me2, call));
        c
    }

    /// Another country than ours: DX (see [`dx`]).
    pub fn is_dx(&self, call: &str) -> bool {
        dx(&self.cty, &self.s.my_call, call)
    }

    fn run_engine(&mut self, slot: i64, decodes: Vec<Decode>, heard: bool) {
        if self.super_hound.is_some() {
            return;
        }
        let now = qso_common::now();
        if self.mode() == FtxMode::Ft2 && now > self.ft2_tx_times(slot + 1).2 {
            self.diagnostics.skipped(FtxMode::Ft2);
            return;
        }
        let was_running = self.engine.running();
        self.log_on_signoff(&decodes, now);
        let ctx = self.context();
        let events = self.engine.process(slot, &decodes, heard, &ctx, now);
        self.handle(events);
        self.phase = self.engine.phase().to_string();
        if was_running && !self.engine.running() {
            self.running = false;
            self.halt_tx();
        }
        match self.engine.plan().cloned() {
            Some(plan) if self.running => self.schedule(plan),
            _ => self.cancel_pending_tx(false),
        }
    }

    /// As WSJT-X: a contact finished on their roger report is logged when our RR73 goes out. Until
    /// then they haven't had our roger, and a Halt, Stop or skipped transmission would leave a
    /// contact in the log that they never completed. One finished on their RR73, RRR or 73 is
    /// complete for both sides and is logged at once.
    fn hold_until_sent(&mut self, q: QsoRecord) {
        let now = qso_common::now();
        self.expire_unsent_log(now);
        let ours_to_finish = self.engine.target().is_some_and(|t| t.step == Step::Rr73 && Calls::same(&t.call, &q.call));
        if !ours_to_finish {
            self.log_qso(q);
            return;
        }
        // The engine deduplicates by band and mode. It can see the same call after switching bands.
        self.unsent_log.retain(|old| !(Calls::same(&old.call, &q.call) && old.band == q.band && old.mode == q.mode));
        self.unsent_log.push(q);
    }

    /// Planning a message advances the sequencer before PTT and audio can fail.
    /// Require both before enabling closing hints or releasing a held log entry.
    fn record_started_transmissions(&mut self, now: f64) {
        let radio = &self.radio;
        let simulated = simulate();
        let started = self.pending.iter_mut().find_map(|p| {
            let tx = p.tracked.as_ref()?;
            if !tx.keyed.load(Ordering::Acquire) {
                return None;
            }
            let at = if simulated {
                tx.play_at
            } else {
                tx.audio_start.at()?
            };
            if at <= now && at < p.off_at && tx.generation == radio.tx_generation() {
                p.tracked.take().map(|tx| (tx, at))
            } else {
                None
            }
        });
        if let Some((tx, at)) = started {
            self.closing_tx = tx.closing;
            if !tx.finish_log {
                return;
            }
            if let Some(i) = self.unsent_log.iter().position(|q| {
                Calls::same(&q.call, &tx.call) && q.band == tx.band && q.mode == tx.mode
                    && at >= q.end && at - q.end < 180.0
            }) {
                self.log_held(i, at);
            }
        }
    }

    /// Their RR73, RRR or 73 completes the held contact whether or not our RR73 went out.
    fn log_on_signoff(&mut self, decodes: &[Decode], now: f64) {
        self.expire_unsent_log(now);
        if self.unsent_log.is_empty() {
            return;
        }
        for d in decodes.iter().filter(|d| d.ap == 0) {
            let band = d.band();
            for m in QsoEngine::directed(&d.message) {
                if !m.is_signoff() || !Calls::same(&m.to, &self.s.my_call) {
                    continue;
                }
                if let Some(i) = self.unsent_log.iter().position(|q| band == q.band && d.mode == q.mode && Calls::same(&m.from, &q.call)) {
                    self.log_held(i, now);
                }
            }
        }
    }

    fn log_held(&mut self, i: usize, now: f64) {
        let mut q = self.unsent_log.remove(i);
        q.end = q.end.max(now);
        self.log_qso(q);
    }

    /// Match the engine's three-minute duplicate window.
    fn expire_unsent_log(&mut self, now: f64) {
        let mut i = 0;
        while i < self.unsent_log.len() {
            if now - self.unsent_log[i].end >= 180.0 {
                let q = self.unsent_log.remove(i);
                self.log(format!("{} not logged: our RR73 never went out", q.call));
            } else {
                i += 1;
            }
        }
    }

    fn handle(&mut self, events: Vec<Event>) {
        self.expire_unsent_log(qso_common::now());
        for e in events {
            match e {
                Event::Info(s) => self.log(s),
                Event::Started(c) => {
                    if self.engine.target().is_some_and(|t| t.answered_cq) {
                        self.answers_sent += 1;
                    }
                    let country = self.cty.entity(&c).map(|e| format!(" ({})", e.name)).unwrap_or_default();
                    self.log(format!("Working {c}{country}"));
                }
                Event::GaveUp(c) => self.log(format!("Moved on from {c}")),
                Event::Watchdog => {
                    let m = self.s.watchdog_minutes;
                    self.log(format!("Tx watchdog: no replies for {m} minutes, stopped"));
                    self.notice = Some(format!("Stopped after {m} minutes with no replies (Tx watchdog). Press Start to go again."));
                }
                Event::Logged(q) => self.hold_until_sent(q),
            }
        }
    }

    // MARK: Super Hound

    pub(crate) fn super_hound_available(&self) -> bool {
        !self.shutting_down && !self.s.privacy_mode && self.beacon.is_none() && !self.rx_locked() && !self.on_wspr_dial()
            && self.s.tx_delay <= FtxMode::TX_START && self.mode() == FtxMode::Ft8
            && !self.scout.locked() && !self.receiver_busy()
            && self.receive_identity().connected && !self.band().is_empty() && self.s.ptt_method != PttMethod::Vox
            && Calls::is_callsign(&self.s.my_call) && qso_common::Locator::is_grid(self.s.operating_grid())
            && (simulate() || (self.sfrx.is_some() && matches!(self.rx.state(), RxState::Running(_))))
    }

    pub(crate) fn super_hound_enable(&mut self, dial: Option<u64>) -> Result<(), &'static str> {
        if self.s.ptt_method == PttMethod::Vox {
            return Err("Use CAT, RTS or DTR for Super Hound PTT.");
        }
        if !self.super_hound_available() || (!simulate() && Radio::wsjtx_running()) {
            return Err("Super Hound needs an idle FT8 station with its own radio and receiver audio. Check the station call, grid and Privacy mode.");
        }
        let reading = self.radio.receive_reading().filter(|r| Some(r.hz) == dial)
            .ok_or("Confirm the DXpedition's current receive dial.")?;
        self.sequence_epoch += 1;
        self.super_hound = Some(superhound::Session::new(self.receive_identity(), self.receive_epoch()));
        self.radio.set_dial(reading.hz); // also sets DATA-USB, before any call can arm Tx
        self.phase = "Listening for SuperFox".into();
        self.notice = None;
        self.log("Super Hound enabled. Waiting for local SuperFox decodes. Callsigns are unverified.");
        Ok(())
    }

    fn super_hound_matches(&self, period: &Period) -> bool {
        period.receiver == self.receive_identity() && period.epoch == self.receive_epoch()
    }

    pub(crate) fn super_hound_candidates(&self, now: f64) -> Vec<(String, String, Option<&'static str>)> {
        self.super_hound.as_ref().filter(|s| s.contact.is_none()).into_iter()
            .flat_map(|s| s.candidates.iter())
            .filter(|c| c.fresh(now) && self.super_hound_matches(&c.period))
            .map(|c| (c.id.to_string(), c.call.clone(), c.verification.as_ref().map(|v| v.label()))).collect()
    }

    pub(crate) fn verify_fox(&self, id: Option<u64>) -> Result<(), &'static str> {
        if self.s.privacy_mode || self.shutting_down || simulate() {
            return Err("DXVerify requires a live station outside Privacy mode.");
        }
        let now = qso_common::now();
        self.super_hound.as_ref().filter(|s| s.contact.is_none())
            .and_then(|s| s.candidates.iter().find(|c| Some(c.id) == id && c.fresh(now) && self.super_hound_matches(&c.period)))
            .and_then(|c| c.verification.as_ref())
            .ok_or("Choose a current, locally decoded SuperFox frame with a verification code.")?
            .request()
    }

    pub(crate) fn super_hound_call(&mut self, id: Option<u64>, now: f64) -> Result<(), &'static str> {
        let Some(session) = self.super_hound.as_ref().filter(|s| s.contact.is_none()) else {
            return Err("Enable Super Hound first or finish the current contact.");
        };
        let Some(candidate) = session.candidates.iter().find(|c| Some(c.id) == id).cloned()
            .filter(|c| c.fresh(now) && self.super_hound_matches(&c.period)) else {
            return Err("Choose a fresh SuperFox decode from this station's radio on the current dial.");
        };
        if candidate.verification.as_ref().is_some_and(|v| matches!(v.label(), "invalid" | "checking")) {
            return Err("Select a fresh frame or wait for DXVerify to finish.");
        }
        if Calls::same(&self.s.my_call, &candidate.call)
            || !self.superfox_permitted(candidate.period)
            || !self.radio.receive_reading().is_some_and(|r| r.hz == candidate.period.receiver.dial)
            || (!simulate() && Radio::wsjtx_running())
        {
            return Err("Super Hound requires an idle radio on the decode's dial.");
        }
        let freq = self.s.tx_freq;
        // The low end of tx_range is for automatic clear-spot selection.
        // Super Hound uses the operator's explicit offset.
        let (_, hi) = self.tx_range(false);
        if !(200..=hi).contains(&freq) {
            return Err("Set a transmit offset inside the station's usable audio passband.");
        }
        let slot = candidate.period.slot + 1;
        let start = FtxMode::Ft8.start_of_slot(slot) + FtxMode::TX_START;
        let ready = now <= start - PTT_LEAD.max(self.s.tx_delay) - 0.2;
        let timeout = if self.s.watchdog_minutes > 0 {
            f64::from(self.s.watchdog_minutes) * 60.0
        } else {
            superhound::WATCHDOG
        };
        let contact = superhound::Contact::new(candidate, Calls::clean(&self.s.my_call), self.s.operating_grid().to_owned(),
            freq, now, timeout);
        let plan = contact.plan(slot);
        if !contact.can_send(slot, now) {
            return Err("Check the transmit watchdog duration.");
        }
        // Verify both forms up front. A packing failure must never turn into truncated free text.
        let probe = format!("{} {} R-10", contact.fox_word(), contact.call_sign);
        for message in [&plan.message, &probe] {
            let Some((_, packed)) = FtxEncoder::tones(message, FtxMode::Ft8) else {
                return Err("This callsign pair cannot send the required FT8 messages.");
            };
            let tokens = Calls::tokens(&packed);
            if !tokens.iter().map(|s| Calls::clean(s)).eq(Calls::tokens(message).iter().map(|s| Calls::clean(s))) {
                return Err("This callsign pair cannot send the required FT8 messages.");
            }
            if tokens.get(1) != Some(&contact.call_sign) || contact.call_sign.contains('/') {
                return Err("Super Hound needs a callsign that SuperFox can address without a hash.");
            }
        }
        if self.open_tx_audio().is_some() {
            return Err("Check the station's transmit audio device.");
        }
        self.notice = None;
        self.sequence_epoch += 1;
        self.phase = if ready {
            format!("Super Hound calling {}", contact.target.call)
        } else {
            format!("Waiting for the next local decode of {}", contact.target.call)
        };
        self.log(self.phase.clone());
        self.super_hound.as_mut().unwrap().contact = Some(contact);
        self.running = true;
        if ready {
            self.schedule_at(plan, now, Self::late_limit(self.mode()));
            if !self.tx_slots.contains(&slot) {
                self.halt_tx();
                return Err("The Super Hound transmission could not be scheduled.");
            }
        }
        Ok(())
    }

    fn super_hound_tick(&mut self, now: f64) {
        let Some(session) = &self.super_hound else { return };
        if session.receiver != self.receive_identity() || session.epoch != self.receive_epoch()
            || session.contact.as_ref().is_some_and(|c| !c.alive(now))
            || self.s.privacy_mode || self.tuner_busy() || self.swr_alert.is_some()
            || self.wsjtx_running || (!simulate() && !matches!(self.rx.state(), RxState::Running(_)))
        {
            self.halt_tx();
            self.log("Super Hound stopped. Listen for a fresh local decode before calling again.");
        }
    }

    fn super_hound_sent(&mut self, sequence: u64, slot: i64, kind: TxKind) {
        if sequence == self.sequence_epoch {
            if let Some(contact) = self.super_hound.as_mut().and_then(|s| s.contact.as_mut()) {
                contact.completed_tx(slot, kind);
            }
        }
    }

    fn superfox_permitted(&self, period: Period) -> bool {
        !self.s.privacy_mode && !self.shutting_down
            && !self.rx_locked() && !self.scout.locked() && crate::sfrx::eligible(&period)
            && (if self.super_hound.is_some() {
                !self.tuning && !self.tuner_busy() && !self.radio.transmitting() && !self.tx_queued()
                    && self.tuner_requested_at.is_none() && self.swr_alert.is_none() && !self.wsjtx_running
            } else {
                !self.receiver_busy()
            })
    }

    pub(crate) fn superfox_decoded(&mut self, period: Period, sequence: u64, generation: u64, native: bool, output: Option<Vec<qso_ftx::Raw>>, verification: Option<(String, u32)>) {
        let now = qso_common::now();
        if simulate() || sequence != self.sequence_epoch || !self.superfox_permitted(period)
            || !self.super_hound_matches(&period)
            || !(FtxMode::Ft8.decode_at()..=30.0).contains(&(now - FtxMode::Ft8.start_of_slot(period.slot)))
            || !self.radio.receive_reading().is_some_and(|r| r.hz == period.receiver.dial)
            || !self.sfrx.as_ref().is_some_and(|rx| rx.generation == generation)
        {
            return;
        }
        let failed = output.is_none();
        let rows: Vec<_> = output.into_iter().flatten()
            .filter(|row| row.ap == 0 && !row.text.contains("$VERIFY$") && !row.text.ends_with(" verified"))
            .collect();
        let candidates = if native { self.super_hound_receive(period, &rows, now) } else { vec![None; rows.len()] };
        if let (Some(session), Some((call, code))) = (&mut self.super_hound, verification.filter(|_| native)) {
            if let Some(candidate) = session.candidates.iter_mut().rev().find(|c| {
                candidates.contains(&Some(c.id)) && c.period.slot == period.slot && c.call == call
            }) {
                candidate.verification = crate::fox_verify::Verification::new(&call, period.slot, code);
            }
        }
        if let Some(rx) = &mut self.sfrx {
            let rows: Vec<_> = rows.into_iter().zip(candidates).collect();
            rx.install(period, native, &rows, failed);
        }
    }

    fn super_hound_receive(&mut self, period: Period, rows: &[qso_ftx::Raw], now: f64) -> Vec<Option<u64>> {
        let mut ids = vec![None; rows.len()];
        if !self.super_hound_matches(&period) || !crate::sfrx::eligible(&period) {
            return ids;
        }
        let Some(session) = &mut self.super_hound else { return ids };
        if let Some(contact) = session.contact.as_mut() {
            match contact.receive(period.slot, rows, now) {
                Some(superhound::Outcome::Complete(qso)) => {
                    self.halt_tx();
                    self.log_qso(qso);
                }
                Some(superhound::Outcome::Transmit(plan)) => {
                    self.phase = if plan.kind == TxKind::RogerReport {
                        format!("Super Hound acknowledging {}", contact.target.call)
                    } else {
                        format!("Super Hound calling {}", contact.target.call)
                    };
                    self.schedule_at(plan, now, Self::late_limit(self.mode()));
                }
                None => {}
            }
        } else {
            session.candidates.retain(|c| c.fresh(now));
            let mut listed = HashSet::new();
            for (row, id) in rows.iter().zip(&mut ids) {
                if let Some(c) = superhound::Candidate::new(next_id(), period, row)
                    .filter(|c| !Calls::same(&c.call, &self.s.my_call) && listed.insert(c.call.clone()))
                {
                    *id = Some(c.id);
                    session.candidates.push_back(c);
                    if session.candidates.len() > 120 {
                        session.candidates.pop_front();
                    }
                }
            }
        }
        ids
    }

    // MARK: Start / stop

    pub fn start(&mut self) {
        if !self.can_start() {
            return;
        }
        if let Some(err) = self.open_tx_audio() {
            self.notice = Some(err.clone());
            self.log(err);
            return;
        }
        self.notice = None;
        self.sync_engine();
        self.sequence_epoch += 1;
        self.engine.start(qso_common::now(), false);
        self.running = true;
        self.phase = self.engine.phase().to_string();
        self.ft2_active_dial = (self.mode() == FtxMode::Ft2).then(|| self.dial_hz());
        self.radio.set_dial(self.dial_hz()); // also puts the radio in DATA-USB
        let (op, band, mode) = (self.op_mode().label(), self.band(), self.mode());
        self.log(format!("Started · {op} on {band} {mode}"));
    }

    /// Manual: calls CQ until someone answers, works that one QSO, then stops.
    pub fn call_cq_once(&mut self) {
        if !self.can_start() || self.running {
            return;
        }
        if let Some(err) = self.open_tx_audio() {
            self.notice = Some(err.clone());
            self.log(err);
            return;
        }
        self.notice = None;
        self.sync_engine();
        self.engine.set_mode(OpMode::Run);
        self.sequence_epoch += 1;
        self.engine.start(qso_common::now(), true);
        self.running = true;
        self.phase = self.engine.phase().to_string();
        self.ft2_active_dial = (self.mode() == FtxMode::Ft2).then(|| self.dial_hz());
        self.radio.set_dial(self.dial_hz());
        self.log("Manual · calling CQ (stops after one QSO)");
    }

    /// Stops the automation. A transmission already on the air finishes (as in WSJT-X); one that
    /// hasn't started yet is cancelled. Halt Tx stops the current one too.
    pub fn stop(&mut self) {
        self.beacon_stop();
        if self.super_hound.is_some() {
            self.halt_tx();
            self.log("Super Hound stopped.");
            return;
        }
        self.sequence_epoch += 1;
        self.wspr_stop();
        self.sstv_stop();
        self.js8_finish("JS8 stopped.");
        self.ft2_active_dial = None;
        self.scout_stop("Survey stopped.", true);
        self.goals.reset_preference();
        self.engine.stop("Stopped");
        let op = self.op_mode();
        self.engine.set_mode(op);
        self.cancel_pending_tx(false);
        self.running = false;
        self.phase = "Stopped".into();
        self.log("Stopped");
    }

    /// A transmission is on the air or still to come.
    pub(crate) fn tx_queued(&self) -> bool {
        let now = qso_common::now();
        self.pending.iter().any(|p| !p.off.is_cancelled() && p.off_at > now)
    }

    /// Whether we transmit (or are scheduled to) in `slot` of the current mode.
    pub fn is_tx_slot(&self, slot: i64) -> bool {
        self.tx_slots.contains(&slot)
    }

    /// Cancels scheduled transmissions that haven't keyed the radio yet, so they neither key the
    /// radio nor count as sent periods. With `current`, also stops the one on the air now.
    fn cancel_pending_tx(&mut self, current: bool) {
        let now = qso_common::now();
        let mut cancelled = false;
        for p in &self.pending {
            if p.cancel(now, current) {
                self.radio.cancel_check(p.ticket);
                self.tx_slots.remove(&p.slot);
                self.sent_in_slot.remove(&p.slot);
                cancelled = true;
            }
        }
        if current {
            self.tx.stop();
            self.radio.ptt(false, 0.0, 0);
            let radio = self.radio.clone();
            timer::run_soon(move || radio.key_line(false, 0.0, 0)); // after any PTT-on already in flight
            self.tx_text.clear();
        } else if cancelled && !self.radio.transmitting() {
            self.tx.stop(); // the queued audio, too
            self.tx_text.clear();
        }
        self.record_started_transmissions(now);
        self.pending.retain(|p| !p.on.is_cancelled());
    }

    /// Stops transmitting now (and the automation).
    pub fn halt_tx(&mut self) {
        self.beacon_stop();
        if self.super_hound.take().is_some() {
            self.running = false;
            self.phase = "Stopped".into();
        }
        self.sequence_epoch += 1;
        self.wspr_stop();
        self.sstv_stop();
        self.js8_halt();
        self.ft2_active_dial = None;
        self.goals.reset_preference();
        self.cancel_pending_tx(true);
        self.pending.clear();
        if self.tuning {
            self.tuning = false;
            self.tune_started = None;
        }
        if self.engine.running() {
            self.engine.stop("Stopped (Halt Tx)");
            self.running = false;
            self.phase = "Stopped".into();
        }
        self.tx_text.clear();
        self.scout_stop("Survey stopped with Halt Tx.", true);
    }

    /// Drops the station being worked now: the transmission to them stops, even mid-period.
    pub fn skip(&mut self) {
        let call = self.qso_call();
        if let Some(e) = self.engine.skip(qso_common::now()) {
            self.sequence_epoch += 1;
            self.handle(vec![e]);
        }
        let to_them = !call.is_empty() && Calls::tokens(&self.tx_text).first().is_some_and(|f| Calls::same(f, &call));
        let cur = self.radio.transmitting() && to_them;
        self.cancel_pending_tx(cur);
        self.phase = self.engine.phase().to_string();
        if self.running {
            if let Some(p) = self.engine.plan().cloned() {
                self.schedule(p);
            }
        }
    }

    /// A click on a decode or a roster entry: call that station.
    pub fn call(&mut self, d: Decode) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        if !self.can_start() {
            self.notice = Some(if self.mode() == FtxMode::Ft2 && !self.ft2_tx_dial_ready() {
                "Select an FT2 preset or set a custom FT2 dial.".into()
            } else if self.mode() == FtxMode::Ft2 && !self.ft2_tx_delay_ready() {
                "Set Tx delay to 0.4 s or less for FT2.".into()
            } else if let Some(why) = self.tx_hold() {
                format!("{why}.")
            } else if self.super_hound.is_some() {
                "Choose a recent SuperFox decode in Band Activity to call the Fox.".into()
            } else if self.on_wspr_dial() {
                "Select a QSO frequency to leave the WSPR dial.".into()
            } else if self.tuning {
                "Wait for tuning to finish, then call.".into()
            } else if !self.radio_connected() {
                "Connect the radio (Settings › Radio) to call stations.".into()
            } else {
                "Set your callsign and grid in Settings first.".into()
            });
            return;
        }
        // A line from before a mode or band change: its period numbers and frequency don't apply.
        if d.mode != self.mode()
            || (d.mode == FtxMode::Ft2 && d.dial_hz != self.dial_hz())
            || (d.dial_hz != 0 && d.dial_hz.abs_diff(self.dial_hz()) >= 500_000)
        {
            self.notice = Some(format!("That line is from {} on another band or mode; pick one from now.", d.mode));
            return;
        }
        let was_running = self.running;
        if !was_running {
            if let Some(err) = self.open_tx_audio() {
                self.notice = Some(err.clone());
                self.log(err);
                return;
            }
            self.sync_engine();
        }
        let ctx = self.context();
        let earliest = self.earliest_tx_slot();
        let mut events = self.engine.call_manually(&d, &ctx, qso_common::now(), Some(earliest));
        // A QSO this finishes at once (a double-click on their R-report or RR73) was by hand.
        for e in events.iter_mut() {
            if let Event::Logged(q) = e {
                q.manual = true;
            }
        }
        let started = events.iter().any(|e| matches!(e, Event::Started(_)));
        if started {
            self.sequence_epoch += 1;
        }
        if !started || !self.engine.running() || self.engine.target().is_none() {
            // Nothing to answer in that message (or no sensible reply): stay as we were.
            self.handle(events);
            self.phase = self.engine.phase().to_string();
            if !was_running {
                self.running = false;
                self.phase = "Stopped".into();
            }
            self.notice = Some(format!("Nothing to answer in “{}”.", d.message));
            return;
        }
        self.notice = None;
        if !was_running {
            self.running = true;
            self.ft2_active_dial = (self.mode() == FtxMode::Ft2).then(|| self.dial_hz());
            self.radio.set_dial(self.dial_hz());
            let c = self.qso_call();
            self.log(format!("Manual · calling {c} (stops after this QSO)"));
        }
        self.handle(events);
        self.phase = self.engine.phase().to_string();
        self.schedule_manual(&d, &ctx);
    }

    fn schedule_manual(&mut self, d: &Decode, ctx: &EngineContext) {
        let Some(plan) = self.engine.plan().cloned() else { return };
        let m = self.mode();
        let Some((slot, cut)) = self.schedule_at(plan, qso_common::now(), Self::manual_late_limit(m)) else { return };
        // Use the final slot and cut: preparing the waveform can cross either late limit.
        if self.engine.manual_tx_scheduled(slot, cut > Self::late_limit(m), ctx) {
            self.phase = self.engine.phase().to_string();
            self.log(format!("Called {} late in the period: sending what's left, not counted as a try", self.qso_call()));
        }
        self.note_missed_period(d, slot);
    }

    /// Says so when a call came too late to start in the period it answers in, so the wait for
    /// the next one isn't mistaken for a skipped period. Cleared once that transmission starts.
    fn note_missed_period(&mut self, d: &Decode, planned: i64) {
        let m = self.mode();
        let now = qso_common::now();
        if m == FtxMode::Ft2 {
            return;
        }
        let Some(late) = missed_reply_period(m, d.slot, planned, now) else { return };
        let until = Self::manual_late_limit(m) + m.tx_start() - PTT_LEAD.max(self.s.tx_delay) - self.tx_handoff();
        let c = self.qso_call();
        let text = format!(
            "Too late to start this period ({late:.1} s in; a reply can start until {until:.1} s): calling {c} at {} UTC.",
            fmt::utc(m.start_of_slot(planned), "%H:%M:%S"),
        );
        self.log(text.trim_end_matches('.').to_string());
        self.notice = Some(text.clone());
        self.late_notice = Some((planned, text));
    }

    /// How much of a message's start the automation may cut when it starts late. A call made by
    /// hand may cut more (`manual_late_limit`). The rest still decodes: the station we
    /// answer has just called CQ, so WSJT-X decodes replies to its call with a-priori help, and
    /// cutting 4 s of FT8 costs it about 1 dB at the 50% decoding threshold (1.5 dB at 4.5 s;
    /// 3 dB for the built-in decoder at Normal, which has no such help). Measured with
    /// tests/late_start_measure.rs. 1 s of FT4 costs about 2 dB. WSJT-X starts until 75% of the
    /// period has gone (mainwindow.cpp guiUpdate: `fTR < 0.75`), which can leave too little of
    /// the message to decode.
    pub fn late_limit(m: FtxMode) -> f64 {
        match m {
            FtxMode::Ft8 => 4.0,
            FtxMode::Ft4 => 1.0,
            FtxMode::Ft2 => 0.0,
        }
    }

    /// How much may be cut when the operator calls by hand: as long as the reply still has a fair
    /// chance. Waiting instead means a whole cycle, and that call goes out either way. With 8 s of
    /// FT8 cut, WSJT-X still decodes about half the replies to its own call at -14 dB and up (all
    /// of them with 6 s cut); with 2.5 s of FT4 cut, most at -6 dB and up. Half a second more and
    /// almost nothing decodes, so a later call waits. Measured with tests/late_start_measure.rs.
    pub fn manual_late_limit(m: FtxMode) -> f64 {
        match m {
            FtxMode::Ft8 => 8.0,
            FtxMode::Ft4 => 2.5,
            FtxMode::Ft2 => 0.0,
        }
    }

    /// The first period a call made by hand can still start in.
    fn earliest_tx_slot(&self) -> i64 {
        let m = self.mode();
        let now = qso_common::now();
        let s = m.slot(now);
        if m == FtxMode::Ft2 {
            return self.earliest_ft2_slot(now);
        }
        if tx_cut(m, s, now, PTT_LEAD.max(self.s.tx_delay), self.tx_handoff()) > Self::manual_late_limit(m) {
            s + 1
        } else {
            s
        }
    }

    fn tx_handoff(&self) -> f64 {
        if self.radio.is_fx4cr() { FX4CR_HANDOFF } else { HANDOFF }
    }

    fn earliest_ft2_slot(&self, now: f64) -> i64 {
        let mode = FtxMode::Ft2;
        let slot = mode.slot(now);
        // The next slot's preflight deadline can precede the end of this slot.
        // Leave a little time for the manual sequence and waveform preparation.
        let missed = (now + 0.03 - self.ft2_tx_times(slot).2) / mode.period();
        slot + missed.ceil().max(0.0) as i64
    }

    /// Full FT2 waveform, PTT lead, and enough time to hand the audio and CAT checks off.
    fn ft2_tx_times(&self, slot: i64) -> (f64, f64, f64) {
        let m = FtxMode::Ft2;
        let start = m.start_of_slot(slot);
        let play_at = start + m.tx_start();
        let ptt_at = (play_at - PTT_LEAD.max(self.s.tx_delay)).max(start);
        let deadline = (ptt_at - 0.15).min(play_at - self.tx.latency() - 0.05);
        (play_at, ptt_at, deadline)
    }

    pub fn set_band(&mut self, b: &str) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        self.invalidate_receive();
        if self.radio_connected() {
            if let Some(hz) = self.s.dial(b, self.mode()) {
                // Never retune while keyed or with a transmission queued for the old band.
                if self.running || self.tuning || self.radio.transmitting() || self.tx_queued() {
                    self.halt_tx();
                }
                self.radio.set_dial(hz);
                self.log(format!("Band {b}"));
                return;
            }
        }
        self.s.manual_band = b.to_string();
        self.save("manualBand");
    }

    pub fn set_mode(&mut self, m: FtxMode) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        if m == self.mode() {
            return;
        }
        self.s.mode = m.name().into();
        // Its period number belongs to the old mode: FT8 counts half as many periods as FT4, so
        // "calling them at …" would stay up long after the call was halted here.
        if let Some((_, text)) = self.late_notice.take() {
            if self.notice.as_deref() == Some(text.as_str()) {
                self.notice = None;
            }
        }
        self.decoder_in_use.clear();
        self.invalidate_receive();
        self.goals.reset_preference();
        self.save("mode");
        self.processed.clear();
        if self.running || self.tuning || self.radio.transmitting() || self.tx_queued() {
            self.halt_tx();
        }
        self.tx_slots.clear();
        self.sent_in_slot.clear();
        if self.radio_connected() {
            if let Some(hz) = self.s.dial(&self.band(), m) {
                self.radio.set_dial(hz);
            }
        }
    }

    pub fn set_op_mode(&mut self, m: OpMode) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        if self.op_mode() != m {
            self.goals.reset_preference();
            self.sequence_epoch += 1;
        }
        self.s.op_mode = m.id().into();
        self.save("opMode");
        self.engine.set_mode(m);
        self.sync_engine();
    }

    /// Manual: nothing is called by itself; you pick a station (or Call CQ) and that one QSO is
    /// worked, then it waits for you again. Automatic: Start runs the strategy.
    pub fn set_manual_control(&mut self, on: bool) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        if self.s.manual_control != on {
            self.goals.reset_preference();
        }
        self.s.manual_control = on;
        self.save("manualControl");
        if on && self.running && !self.engine.is_one_shot() {
            self.engine.finish_then_stop("Stopped (Manual)");
            let c = self.qso_call();
            if self.engine.running() {
                self.log(format!("Manual: finishing the contact with {c}, then waiting for you"));
            } else {
                self.sequence_epoch += 1;
                self.log("Manual: automation stopped");
                self.cancel_pending_tx(false);
                self.running = false;
                self.phase = self.engine.phase().to_string();
            }
        }
    }

    // MARK: Transmit

    /// A stream may fail between preparing the waveform and the PTT deadline,
    /// or disappear during a transmission. Reopening it must not resume the plan.
    fn check_tx_output(&mut self) {
        let hound_armed = self.super_hound.as_ref().is_some_and(|s| s.contact.is_some());
        if (self.tuning || self.tx_queued() || hound_armed) && !self.tx.is_open() {
            self.halt_tx();
            let message = "Tx audio output stopped. Check the device before restarting.";
            self.notice = Some(message.into());
            self.log(message);
        }
    }

    pub(crate) fn open_tx_audio(&mut self) -> Option<String> {
        if simulate() {
            return None;
        }
        let out = self.s.audio_out.clone();
        // No output chosen: never fall back to the computer's default (its speakers) with the
        // radio keyed.
        if out.trim().is_empty() {
            return Some("Choose the radio's audio output in Settings › Audio".into());
        }
        if self.tx.is_open() && self.tx.device_name() == out {
            return None;
        }
        if self.tx.device_name() == out {
            let text = match self.tx.stray_device_name() {
                Some(s) => format!("Tx audio had moved off {out} (to {s}): opened {out} again"),
                None => format!("Tx audio to {out} had stopped (an audio device changed): opened it again"),
            };
            self.log(text);
        }
        self.tx.open(&out).err()
    }

    pub(crate) fn gain(&self) -> f32 {
        TxAudio::gain_for_attenuation(self.s.attenuation)
    }

    fn schedule(&mut self, plan: TxPlan) {
        self.schedule_at(plan, qso_common::now(), Self::late_limit(self.mode()));
    }

    /// `late_limit`: how much of the message's start may be cut to still send it in its period.
    /// Returns the queued slot and the number of seconds cut from the waveform.
    fn schedule_at(&mut self, plan: TxPlan, decision_at: f64, late_limit: f64) -> Option<(i64, f64)> {
        if self.on_wspr_dial() || self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return None;
        }
        let m = self.mode();
        if !self.radio_connected() {
            return None;
        }
        if m == FtxMode::Ft2 && (!self.ft2_tx_dial_ready() || !self.ft2_tx_delay_ready()) {
            self.halt_tx();
            self.log("FT2 stopped: check the dial and Tx delay before operating.");
            return None;
        }
        if !self.tx.is_open() {
            if let Some(err) = self.open_tx_audio() {
                // The output went away (radio power-cycled, device changed): don't let the
                // automation count calls that never went out.
                self.notice = Some(err.clone());
                self.log(format!("Can't transmit: {err}. Stopped."));
                self.stop();
                return None;
            }
        }
        let now = qso_common::now();
        let hound = self.super_hound.as_ref().and_then(|s| s.contact.as_ref());
        let hound_tx = hound.map(|c| (self.sequence_epoch, c.freq, c.target.period.receiver.dial));
        if self.super_hound.is_some()
            && !hound.is_some_and(|c| c.can_send(plan.slot, decision_at)
                && self.super_hound_matches(&c.target.period) && plan == c.plan(plan.slot))
        {
            return None;
        }
        let fox = hound_tx.is_none() && plan.call.as_deref().is_some_and(|c| self.engine.is_fox(c, now));
        if fox && plan.kind == TxKind::Grid && self.fox_noted != plan.call {
            self.fox_noted = plan.call.clone();
            let c = plan.call.clone().unwrap_or_default();
            self.log(format!("{c} is a DXpedition in Fox/Hound mode: calling it above 1000 Hz, as WSJT-X's Hound mode does"));
        }
        // Before a CQ or a call (Manual or Automatic), never mid-contact: once a station has
        // answered, it is listening for us where we were. Not while a transmission is on the air.
        let on_air = self.pending.iter().any(|p| p.ptt_at <= now && p.off_at > now);
        if hound_tx.is_none() && (plan.kind == TxKind::Cq || plan.kind == TxKind::Grid) && (self.s.auto_clear_freq || (fox && self.s.tx_freq < 1000)) && !on_air {
            let avoid = if plan.kind == TxKind::Grid {
                self.engine.target().filter(|t| Calls::same(&t.call, plan.call.as_deref().unwrap_or(""))).map(|t| t.freq)
            } else {
                None
            };
            if let Some(f) = self.clear_frequency(fox, Some((plan.slot & 1) as i32), avoid) {
                if f != self.s.tx_freq {
                    let (lo, hi) = self.tx_range(fox);
                    let tf = self.s.tx_freq;
                    let why = if tf > hi {
                        format!("is above {hi} Hz ({})", self.tx_limit_reason())
                    } else if tf < lo {
                        if fox {
                            "is below 1000 Hz, where a Fox doesn't listen".into()
                        } else {
                            format!("is below {lo} Hz")
                        }
                    } else {
                        "is busy".into()
                    };
                    let whom = plan.call.as_ref().map(|c| format!(" to call {c}")).unwrap_or(" for the CQ".into());
                    self.log(format!("Tx frequency {tf} Hz {why}, moved to {f} Hz{whom}"));
                    self.s.tx_freq = f;
                    self.save_later();
                }
            }
        }
        // Hound: the R+report goes out on the frequency the Fox called us on; if that try brings
        // no RR73, 300 Hz off it (kept under 900 Hz), as WSJT-X does.
        let mut freq = hound_tx.map_or(self.s.tx_freq, |(_, freq, _)| freq);
        if fox && plan.kind == TxKind::RogerReport {
            if let Some(t) = self.engine.target().filter(|t| Calls::same(&t.call, plan.call.as_deref().unwrap_or(""))) {
                freq = if t.tries <= 1 {
                    t.freq
                } else if t.freq > 600 {
                    t.freq - 300
                } else {
                    t.freq + 300
                };
            }
        }
        // The dial plus the audio is where the signal goes, split or not: never past a band edge.
        let dial = hound_tx.map_or_else(|| self.dial_hz(), |(_, _, dial)| dial);
        if let Some(why) = band_edge_issue(dial, freq, m) {
            self.halt_tx();
            self.log(format!("Tx stopped at the band edge: {why}"));
            self.notice = Some(format!("{why}."));
            return None;
        }
        let shift = if self.s.split_fake_it && self.radio.split_ready() { split_shift(freq) } else { 0 };
        let Some((tones, text)) = FtxEncoder::tones(&plan.message, m) else {
            self.log(format!("Can't send “{}” (not a valid {} message)", plan.message, m));
            return None;
        };
        let sr = self.tx.sample_rate();
        let mut samples = FtxEncoder::audio(&tones, m, (freq - shift) as f64, sr);
        // Query the radio before reading the clock because the I/O lock can take time.
        let handoff = if m != FtxMode::Ft2 && hound_tx.is_none() { self.tx_handoff() } else { HANDOFF };
        // Use the clock after making the waveform for both slot selection and audio trimming.
        let now = qso_common::now();
        let lead = PTT_LEAD.max(self.s.tx_delay);
        let mut slot = plan.slot;
        // FT2 needs the entire waveform and enough lead for CAT and the audio buffer.
        let (play_at, ptt_at, cut) = if hound_tx.is_some() {
            let play_at = m.start_of_slot(slot) + m.tx_start();
            let ptt_at = play_at - lead;
            if now > ptt_at - 0.15 || ptt_at < m.start_of_slot(slot) {
                self.log("Super Hound waiting for another complete receive period.");
                return None;
            }
            (play_at, ptt_at, 0.0)
        } else if m == FtxMode::Ft2 {
            let (play_at, ptt_at, deadline) = self.ft2_tx_times(slot);
            if qso_common::now() > deadline {
                self.engine.ft2_tx_missed(slot);
                self.log("FT2 transmission skipped: too late for a full frame.");
                return None;
            }
            (play_at, ptt_at, 0.0)
        } else {
            // Too late for this period: advance to the next eligible period of the same parity.
            slot = on_time_slot(m, slot, now, lead, handoff, late_limit);
            if slot - plan.slot > 4 {
                self.log("Transmission for an old period dropped");
                return None;
            }
            let cut = tx_cut(m, slot, now, lead, handoff).max(0.0);
            let play_at = m.start_of_slot(slot) + m.tx_start() + cut;
            let ptt_at = m.start_of_slot(slot).max(play_at - lead);
            let skip = ((cut * sr) as usize).min(samples.len());
            if skip == samples.len() {
                self.log("Transmission skipped because no waveform samples remained");
                return None;
            }
            if skip > 0 {
                samples.drain(..skip);
                // Over 1/8 symbol, as the waveform's own start ramps.
                let symbol = if m == FtxMode::Ft4 { 0.048 } else { 0.16 };
                fade_in(&mut samples, (symbol / 8.0 * sr) as usize);
                self.log(format!("Transmission started {:.1} s late (the start of the message is cut)", skip as f64 / sr));
            }
            (play_at, ptt_at, cut)
        };
        let duration = samples.len() as f64 / sr;
        let dry_run = simulate();
        let exact = (m == FtxMode::Ft2 || hound_tx.is_some()).then(|| Arc::new(ExactPlayback::default()));
        // On the air with an earlier period's message, or a different split move: end it now.
        if self.pending.iter().any(|p| (p.slot != slot || p.shift != shift) && p.ptt_at <= now && p.off_at > now) {
            self.cancel_pending_tx(true);
        }
        // A new plan replaces any transmission that hasn't started yet.
        self.cancel_pending_tx(false);
        // The timer thread may run immediately. Never arm it for a waveform
        // the output refused, or cancel its release after it has already keyed.
        let kind = plan.kind;
        let tracked = plan.call.filter(|_| hound_tx.is_none()).and_then(|call| {
            let band = Bands::name(dial);
            let finish_log = matches!(kind, TxKind::Rr73 | TxKind::SeventyThree)
                && self.unsent_log.iter().any(|q| Calls::same(&q.call, &call) && q.mode == m && q.band == band);
            let closing = self.engine.target().filter(|t| {
                m != FtxMode::Ft2 && t.call == call && matches!((t.step, kind),
                    (Step::RogerReport, TxKind::RogerReport) | (Step::Rr73, TxKind::Rr73))
            }).map(|t| ClosingTx {
                slot, sequence_epoch: self.sequence_epoch, receiver: self.receive_identity(),
                call: t.call.clone(), start: t.start, step: t.step,
            });
            (finish_log || closing.is_some()).then(|| TrackedTx {
                closing, finish_log,
                call, band, mode: m, generation: self.radio.tx_generation(), play_at,
                keyed: Arc::new(AtomicBool::new(false)), audio_start: Arc::new(PlaybackStart::default()),
            })
        });
        let queued = dry_run || match (&tracked, &exact) {
            (Some(tx), _) => self.tx.play_tracked(&samples, play_at, self.gain(), exact.clone(), tx.audio_start.clone()),
            (None, Some(exact)) => self.tx.play_exact(&samples, play_at, self.gain(), exact.clone()),
            (None, None) => self.tx.play(&samples, play_at, self.gain()),
        };
        if !queued {
            self.halt_tx();
            self.log("Couldn't play the Tx audio. Stopped.");
            return None;
        }
        self.tx_slots.insert(slot);
        self.sent_in_slot.insert(slot, (text.clone(), freq));
        if self.sent_in_slot.len() > 100 {
            self.sent_in_slot.retain(|k, _| *k > slot - 50);
        }
        if self.tx_slots.len() > 100 {
            self.tx_slots.retain(|k| *k > slot - 50);
        }

        // PTT runs on its own timing thread, so a busy station can't make it late; only the
        // display updates come back here.
        let radio = self.radio.clone();
        let tx_generation = radio.tx_generation();
        let until_key = Duration::from_secs_f64((ptt_at - qso_common::now()).max(0.0));
        let ticket = if exact.is_some() {
            radio.plan_exact_key(dial, shift as i64, until_key)
        } else {
            radio.plan_key(dial, shift as i64, until_key)
        };
        let audio_hz = freq - shift;
        let jobs = self.jobs.clone();
        let tx_delay = self.s.tx_delay;
        let all_line = format!(
            "{} {:9.3} Tx {:<4} {:6} {:4.1} {:4} {}",
            files::all_stamp(m.start_of_slot(slot)), dial as f64 / 1e6, m.name(), 0, 0.0, freq, text,
        );
        let off = {
            let radio = radio.clone();
            let jobs = jobs.clone();
            let exact = exact.clone();
            let all_line = all_line.clone();
            let tx = self.tx.clone();
            WorkItem::new(move || {
                let completed = hound_tx.is_some() && exact.as_ref().is_some_and(|s| dry_run || s.started())
                    && radio.transmitting() && (dry_run || tx.is_open());
                radio.key_line(false, 0.0, 0);
                let sent = dry_run || exact.as_ref().is_none_or(|state| state.started());
                if sent && exact.is_some() {
                    files::all_log(vec![all_line]);
                }
                let _ = jobs.send(Box::new(move |me: &mut Inner| {
                    me.record_started_transmissions(qso_common::now());
                    me.transmitting = false;
                    if me.radio.tx_generation() == tx_generation && me.mode() == m {
                        if sent {
                            me.add_own_row(slot);
                            me.note_tx_meters(audio_hz);
                            if let Some((epoch, _, _)) = hound_tx.filter(|_| completed) {
                                me.super_hound_sent(epoch, slot, kind);
                            }
                        } else {
                            me.not_sent(slot);
                            if m == FtxMode::Ft2 { me.engine.ft2_tx_missed(slot); }
                            me.log(format!("{} transmission skipped: the full frame missed the audio deadline.", m.name()));
                        }
                    }
                }));
            })
        };
        let on = {
            let off = off.clone();
            let tracked_key = tracked.as_ref().map(|tx| tx.keyed.clone());
            let text = text.clone();
            let tx = self.tx.clone();
            let exact = exact.clone();
            let latest = (ptt_at + 0.05).min(play_at - tx_delay);
            let key = if exact.is_some() {
                Box::new(radio.scheduled_exact_key(duration + 1.5, shift as i64, ticket, dial, latest))
                    as Box<dyn FnOnce() -> bool + Send>
            } else {
                Box::new(radio.scheduled_key_with_check(duration + 1.5, shift as i64, ticket))
            };
            WorkItem::new(move || {
                if !dry_run && !tx.is_open() {
                    radio.cancel_check(ticket);
                    off.cancel();
                    tx.stop();
                    let _ = jobs.send(Box::new(move |me: &mut Inner| {
                        me.not_sent(slot);
                        me.halt_tx();
                        me.log("Tx skipped because the audio output stopped");
                    }));
                    return;
                }
                // Late by more than a moment (the computer slept, say): the audio isn't there; don't key.
                let late = if let Some(state) = &exact {
                    state.missed() || qso_common::now() > latest
                } else {
                    qso_common::now() >= play_at + 0.5
                };
                if late {
                    radio.cancel_check(ticket);
                    off.cancel(); // nothing was sent
                    tx.stop();
                    let _ = jobs.send(Box::new(move |me: &mut Inner| {
                        me.not_sent(slot);
                        if m == FtxMode::Ft2 { me.engine.ft2_tx_missed(slot); }
                        me.log(format!("Tx skipped: too late to start “{text}” this period"))
                    }));
                    return;
                }
                // The radio is transmitting by itself (its tuner tuning): don't key over it, and
                // don't unkey it either. This period's message isn't sent.
                if radio.busy_on_its_own() {
                    radio.cancel_check(ticket);
                    off.cancel();
                    tx.stop();
                    let _ = jobs.send(Box::new(move |me: &mut Inner| {
                        me.not_sent(slot);
                        if m == FtxMode::Ft2 { me.engine.ft2_tx_missed(slot); }
                        me.log(format!("Tx held: the radio is transmitting by itself (antenna tuner). “{text}” wasn't sent this period"))
                    }));
                    return;
                }
                if let Some(state) = &exact {
                    if !state.claim_key() {
                        radio.cancel_check(ticket);
                        off.cancel();
                        if state.missed() {
                            tx.stop();
                            let _ = jobs.send(Box::new(move |me: &mut Inner| {
                                me.not_sent(slot);
                                if m == FtxMode::Ft2 { me.engine.ft2_tx_missed(slot); }
                            }));
                        }
                        return;
                    }
                }
                if !key() {
                    radio.cancel_check(ticket);
                    off.cancel();
                    tx.stop();
                    let _ = jobs.send(Box::new(move |me: &mut Inner| {
                        if me.mode() != m {
                            return;
                        }
                        me.not_sent(slot);
                        if m == FtxMode::Ft2 {
                            me.stop();
                            me.log("FT2 stopped: PTT deadline or radio dial verification failed.");
                        } else if ticket.is_some() {
                            me.stop();
                            me.tx_check_failed();
                        } else {
                            if hound_tx.is_some() {
                                me.halt_tx();
                            }
                            me.log("Tx skipped because the radio connection, dial or split setting changed");
                        }
                    }));
                    return;
                }
                if let Some(state) = &exact {
                    if qso_common::now() <= play_at - tx_delay {
                        state.authorize();
                    }
                    if state.missed() || qso_common::now() > play_at - tx_delay {
                        radio.key_line(false, 0.0, 0);
                        off.cancel();
                        tx.stop();
                        let _ = jobs.send(Box::new(move |me: &mut Inner| {
                            me.not_sent(slot);
                            if m == FtxMode::Ft2 { me.engine.ft2_tx_missed(slot); }
                            me.log(format!("{} transmission skipped: PTT preflight missed the audio deadline.", m.name()));
                        }));
                        return;
                    }
                } else {
                    files::all_log(vec![all_line]);
                }
                if let Some(keyed) = tracked_key {
                    keyed.store(true, Ordering::Release);
                }
                timer::log_timing("PTT on", ptt_at);
                let _ = jobs.send(Box::new(move |me: &mut Inner| {
                    if me.radio.tx_generation() == tx_generation {
                        me.last_tx_at = Some(qso_common::now());
                        me.tx_text = text;
                        me.transmitting = true;
                    }
                }));
            })
        };
        let off_at = play_at + duration + 0.12;
        self.pending.push(PendingTx { slot, ptt_at, off_at, shift, ticket, exact, tracked, on: on.clone(), off: off.clone() });
        if self.pending.len() > 20 {
            let n = self.pending.len() - 20;
            self.pending.drain(..n);
        }
        timer::run_at(ptt_at, on.clone());
        timer::run_at(off_at, off.clone());
        self.tx_text = text.clone();
        if simulate() {
            self.log(format!(
                "DRY RUN Tx slot {slot} ({}) “{text}” at {freq} Hz, PTT in {:.2} s{}",
                if slot & 1 == 0 { "even" } else { "odd" },
                ptt_at - now,
                if cut > 0.01 { format!(", late {cut:.2} s") } else { String::new() }
            ));
        }
        Some((slot, cut))
    }

    /// A quiet spot for our transmissions if the current one has signals on it. With `parity`,
    /// only signals sent in the same half of the cycle count. `avoid` (the station being called)
    /// counts as busy too: its other callers pile up there in our half.
    pub fn clear_frequency(&self, fox: bool, parity: Option<i32>, avoid: Option<i32>) -> Option<i32> {
        let mut recent = self.recent_signals(parity);
        recent.extend(avoid);
        let r = self.tx_range(fox);
        if !self.tx_spot_busy(&recent, r) {
            return None;
        }
        clear_spot(&recent, self.s.tx_freq, self.mode().bandwidth(), r)
    }

    /// Is the Tx frequency on top of someone heard lately, or outside where Tx may go?
    pub fn tx_freq_busy(&self) -> bool {
        self.tx_spot_busy(&self.recent_signals(None), self.tx_range(false))
    }

    fn tx_spot_busy(&self, signals: &[i32], r: (i32, i32)) -> bool {
        let f = self.s.tx_freq;
        signals.iter().any(|s| (s - f).abs() < self.mode().bandwidth() + 10) || f < r.0 || f > r.1
    }

    /// Others' audio frequencies in the last 8 slots on this band and mode.
    fn recent_signals(&self, parity: Option<i32>) -> Vec<i32> {
        let m = self.mode();
        let b = self.band();
        let since = m.slot(qso_common::now()) - 8;
        self.rows
            .iter()
            .filter(|r| r.kind != Kind::Mine && r.slot >= since && r.mode == m && r.band == b && parity.is_none_or(|p| (r.slot & 1) as i32 == p))
            .map(|r| r.freq)
            .collect()
    }

    /// Where an automatic move may put the Tx frequency. The top: Settings › Highest Tx audio
    /// (the radio's Tx audio falls off above it), or the band's top with split, as the dial then
    /// moves to keep the tones where the radio passes them; never above the receive passband's
    /// measured top less one signal, where other stations can't be heard and so can't be avoided.
    /// The bottom: 1000 Hz without split (lower tones' harmonics would land inside the band) and
    /// for Fox / Hound (Hounds call above 1000 Hz), else the lowest usable.
    pub fn tx_range(&self, fox: bool) -> (i32, i32) {
        let split = self.s.split_fake_it && self.radio.split_ready();
        let mut hi = if split { 2900 } else { self.s.tx_max_hz.min(2900) };
        if let Some(top) = self.rx.passband_top_hz(&self.band()) {
            hi = hi.min((top - self.mode().bandwidth()).max(1100));
        }
        // Near a band's top, a move mustn't take the signal past it (it would stop transmitting).
        let dial = self.dial_hz();
        if let Some(b) = Bands::band(dial) {
            let room = (b.hi * 1e6).round() as i64 - dial as i64 - self.mode().bandwidth() as i64;
            hi = hi.min(room.clamp(0, i32::MAX as i64) as i32);
        }
        let lo = if fox || !split { 1000 } else { LOWEST_TX_HZ };
        (lo, hi.max(lo + 100))
    }

    fn tx_limit_reason(&self) -> String {
        let split = self.s.split_fake_it && self.radio.split_ready();
        if let Some(top) = self.rx.passband_top_hz(&self.band()) {
            if top - self.mode().bandwidth() < if split { 2900 } else { self.s.tx_max_hz } {
                return format!("the radio's receive passband ends about {top} Hz, and signals it can't hear can't be avoided");
            }
        }
        if split {
            "the top of the band".into()
        } else {
            "Settings › Highest Tx audio".into()
        }
    }

    // MARK: Tune

    pub fn toggle_tune(&mut self) {
        if self.tuning {
            self.stop_tune()
        } else {
            self.start_tune()
        }
    }

    fn start_tune(&mut self) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        if !self.radio_connected() {
            return;
        }
        if self.running {
            self.stop();
        }
        self.cancel_pending_tx(false);
        if self.radio.transmitting() {
            self.notice = Some("Wait for the current transmission to end (or Halt Tx) before tuning.".into());
            return;
        }
        if self.tuner_busy() {
            self.notice = Some("The radio's antenna tuner is tuning: wait for it to finish.".into());
            return;
        }
        if let Some(why) = band_edge_issue(self.dial_hz(), self.s.tx_freq, self.mode()) {
            self.notice = Some(format!("{why}."));
            return;
        }
        if let Some(err) = self.open_tx_audio() {
            self.notice = Some(err);
            return;
        }
        let sr = self.tx.sample_rate();
        let n = (sr * TUNE_LIMIT) as usize;
        let shift = if self.s.split_fake_it && self.radio.split_ready() { split_shift(self.s.tx_freq) } else { 0 };
        let w = 2.0 * std::f64::consts::PI * (self.s.tx_freq - shift) as f64 / sr;
        let tone: Vec<f32> = (0..n).map(|i| (w * i as f64).sin() as f32).collect();
        self.tuning = true;
        self.tune_started = Some(qso_common::now());
        self.radio.poll_faster(TUNE_LIMIT + 2.0); // live SWR and power while tuning
        let key_at = qso_common::now() + 0.15;
        if let Some(ticket) = self.radio.plan_key(self.dial_hz(), shift as i64, Duration::from_millis(150)) {
            let radio = self.radio.clone();
            let jobs = self.jobs.clone();
            let started = self.tune_started;
            if !self.tx.play(&tone, key_at + self.s.tx_delay.max(0.25), self.gain()) {
                self.stop_tune();
                self.notice = Some("Couldn't play the Tune audio".into());
                return;
            }
            let key = radio.scheduled_key_with_check(TUNE_LIMIT + 2.0, shift as i64, Some(ticket));
            timer::run_at(key_at, WorkItem::new(move || {
                if !key() {
                    let _ = jobs.send(Box::new(move |me: &mut Inner| {
                        if me.tune_started == started {
                            me.stop_tune();
                            me.tx_check_failed();
                        }
                    }));
                }
            }));
        } else {
            self.radio.ptt(true, TUNE_LIMIT + 2.0, shift as i64);
            if !simulate() && !self.tx.play(&tone, qso_common::now() + self.s.tx_delay.max(0.05), self.gain()) {
                self.stop_tune();
                self.notice = Some("Couldn't play the tuning tone. Check the audio output.".into());
                return;
            }
        }
        let f = self.s.tx_freq;
        self.log(format!("Tune: steady tone at {f} Hz"));
    }

    fn tx_check_failed(&mut self) {
        let why = if self.radio.is_fx4cr() {
            "Tx skipped. Check the FX-4CR dial, DATA-U, VFO A, split off and RIT/XIT off."
        } else {
            "Tx skipped. Check the radio connection and dial."
        };
        self.log(why);
        self.notice = Some(why.into());
    }

    /// The radio's automatic antenna tuner.
    pub fn auto_tune(&mut self) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return;
        }
        if !self.radio_connected() || self.tuning || self.tuner_busy() || self.tuner_requested_at.is_some() {
            return;
        }
        if self.radio.transmitting() {
            self.notice = Some("Wait for the current transmission to end before starting the tuner.".into());
            return;
        }
        if self.running {
            self.stop();
        }
        self.cancel_pending_tx(false);
        self.tuner_result = None;
        self.tuner_requested_at = Some(qso_common::now());
        self.radio.auto_tune();
        self.log("Antenna tuner started from QSO Studio");
    }

    pub fn stop_tune(&mut self) {
        self.tx.stop();
        self.radio.ptt(false, 0.0, 0);
        self.tuning = false;
        self.tune_started = None;
    }

    /// Worked 4-character grids, on one band or all.
    pub fn worked_grids(&self, band: Option<&str>) -> Vec<String> {
        let mut set: HashSet<String> = HashSet::new();
        for k in &self.worked_grid_band {
            match band {
                Some(b) if !k.ends_with(&format!("|{b}")) => {}
                _ => {
                    set.insert(k.chars().take(4).collect());
                }
            }
        }
        let mut v: Vec<String> = set.into_iter().collect();
        v.sort();
        v
    }

    /// Copies station, radio and audio settings from WSJT-X again. The message says what was kept.
    pub fn import_wsjtx(&mut self) -> Result<String, &'static str> {
        if simulate() || self.beacon.is_some() || self.rx_locked() || self.scout.locked() {
            return Err("Couldn't read WSJT-X's settings");
        }
        let Some(w) = qso_common::WsjtxSettings::load() else {
            self.notice = Some("Couldn't read WSJT-X's settings.".into());
            return Err("Couldn't read WSJT-X's settings");
        };
        Ok(self.apply_imported(&w))
    }

    /// WSJT-X's settings through the same checks and ranges as the Settings page.
    fn apply_imported(&mut self, w: &qso_common::WsjtxSettings) -> String {
        let before = self.s.rig_config();
        let station = (self.s.my_call.clone(), self.s.my_grid.clone());
        self.goals.reset_preference();
        let mut kept = self.s.apply_wsjtx(w);
        // As on the Settings page: privacy mode keeps the call and grid as they are.
        if self.s.privacy_mode && station != (self.s.my_call.clone(), self.s.my_grid.clone()) {
            (self.s.my_call, self.s.my_grid) = station;
            kept = vec!["Kept your call and grid: privacy mode is on".into()];
        }
        self.s = std::mem::take(&mut self.s).clamped();
        self.save("import");
        self.sync_engine();
        self.restart_audio();
        // The output may have changed: open the new one at the next transmission.
        if self.tx.is_open() {
            self.tx.close();
        }
        // Connected with the old radio settings: connect with the new ones.
        if self.radio_connected() && self.s.rig_config() != before {
            self.radio.disconnect();
            if self.radio_reachable() {
                self.connect_radio();
            }
        }
        let text = std::iter::once("Imported settings from WSJT-X".to_string()).chain(kept).collect::<Vec<_>>().join(". ");
        self.log(text.clone());
        text
    }

    // MARK: Radio

    pub fn connect_radio(&mut self) {
        if self.beacon.is_some() || self.rx_locked() || self.scout.active() {
            return;
        }
        self.invalidate_receive();
        self.goals.reset_preference();
        self.disconnected_by_hand = false;
        self.radio.connect(&self.s.rig_config());
        if simulate() {
            if let Some(dial) = self.s.dial(&self.s.manual_band, self.mode()) {
                self.radio.set_dial(dial);
            }
        }
    }

    pub fn disconnect_radio(&mut self) {
        self.invalidate_receive();
        self.disconnected_by_hand = true;
        self.halt_tx();
        self.scout_stop("Disconnected before the return was verified.", false);
        self.radio.disconnect();
        self.tx.close();
        self.log("Radio disconnected");
    }

    /// WSJT-X (listen-only: follow its band and mode).
    fn follow_wsjtx(&mut self) {
        if simulate() {
            return;
        }
        let was = self.wsjtx_running;
        let now = Radio::wsjtx_running();
        self.wsjtx_running = now;
        if was && !now {
            // WSJT-X let go of the radio
            self.auto_connect_at = Some(uptime() + 2.0);
        }
        if self.radio_connected() || !self.wsjtx_running {
            self.wsjtx_dial_hz = 0;
            return;
        }
        match files::wsjtx_following() {
            Some((hz, mode)) => {
                self.wsjtx_dial_hz = hz;
                if let Ok(m) = mode.parse::<FtxMode>() {
                    if m != self.mode() && !self.running {
                        self.set_mode(m);
                    }
                }
            }
            None => self.wsjtx_dial_hz = 0,
        }
    }

    // MARK: Log

    /// Device enumeration and playback must not hold the station lock.
    fn play_sound(&self, name: &str, alarm: Option<u64>) {
        if alarm.is_none() && (self.beacon.is_some() || self.rx_locked() || self.scout.active()) {
            return;
        }
        if simulate() {
            return;
        }
        let jobs = self.jobs.clone();
        let name = name.to_string();
        let output = self.s.sound_output.clone();
        let radio = self.s.audio_out.clone();
        std::thread::spawn(move || {
            let played = sound::play(&name, &output, &radio);
            if alarm.is_some() || played.is_err() {
                let _ = jobs.send(Box::new(move |me| match played {
                    Ok(target) => {
                        if let Some(a) = me.swr_alert.as_mut().filter(|a| Some(a.id) == alarm) {
                            a.sounded_on = Some(target);
                        }
                    }
                    Err(reason) => me.log(format!("{name} not played: {reason}")),
                }));
            }
        });
    }

    pub(crate) fn pota_action(&mut self, action: &str, value: Option<&str>) -> crate::web::ActionResult {
        let jobs = self.jobs.clone();
        crate::pota::perform(self, action, value, &jobs)
    }

    fn start_local_log(&mut self) {
        let jobs = self.jobs.clone();
        match LocalLog::start(files::log_path(), move |update| {
            let _ = jobs.send(Box::new(move |me: &mut Inner| match update {
                LogUpdate::Saved { count, recovered, appends } => {
                    if recovered && count > 0 {
                        me.log(format!("Recovered and saved {count} pending QSO(s) to the local log"));
                    }
                    if count > 0 || appends.is_empty() {
                        if me.notice == me.local_log_warning {
                            me.notice = None;
                        }
                        me.local_log_warning = None;
                    }
                    if count > 0 || !appends.is_empty() {
                        me.refresh_log(appends, recovered);
                    }
                }
                LogUpdate::Warning(text) => {
                    me.log(text.clone());
                    me.notice = Some(text.clone());
                    me.local_log_warning = Some(text);
                }
            }));
        }) {
            Ok(log) => self.local_log = Some(log),
            Err(e) => {
                let text = format!("Couldn't start local QSO logging ({e}). Restart QSO Studio before operating.");
                self.log(text.clone());
                self.notice = Some(text);
            }
        }
    }

    fn log_qso(&mut self, rec: QsoRecord) {
        self.log_contact(rec, false);
    }

    /// A JS8 contact. The record's own mode (FT8, FT4 or FT2) doesn't apply.
    pub(crate) fn log_js8(&mut self, rec: QsoRecord) {
        self.log_contact(rec, true);
    }

    fn log_contact(&mut self, rec: QsoRecord, js8: bool) {
        // No grid in the QSO itself (they answered with a report): the one they sent earlier, if heard.
        let known = if rec.grid.is_empty() {
            self.grid_cache.get(&Calls::clean(&rec.call)).or_else(|| self.grid_cache.get(&rec.call)).cloned().unwrap_or_default()
        } else {
            rec.grid.clone()
        };
        let mut q = rec;
        q.grid = known;
        // Apart from the FT8, FT4 and FT2 contacts, which steer the automation.
        if js8 {
            self.js8_qsos.insert(0, q.clone());
        } else {
            self.qsos.insert(0, q.clone());
        }
        if self.s.sound_on_log {
            self.play_sound(&self.s.log_sound, None);
        }
        // How this QSO came about, as recorded when it finished (by the time this runs, the
        // engine may have moved on to the next station).
        if js8 {
            // Not one of the automation's.
        } else if q.manual {
            self.manual_qsos += 1;
        } else if !q.answered_cq {
            self.run_qsos += 1;
        } else {
            self.hunt_qsos += 1;
        }
        let freq = format!("{:.6}", (q.dial_hz + q.tx_freq.max(0) as u64) as f64 / 1e6);
        let mut fields: Vec<(&str, String)> = vec![("call", q.call.clone()), ("gridsquare", q.grid.clone())];
        let (parent, submode) = if js8 { ("MFSK", Some("JS8")) } else { q.mode.adif_parts() };
        fields.push(("mode", parent.into()));
        if let Some(submode) = submode {
            fields.push(("submode", submode.into()));
        }
        fields.extend([
            ("rst_sent", q.sent.clone()),
            ("rst_rcvd", q.rcvd.clone()),
            ("qso_date", fmt::utc(q.start, "%Y%m%d")),
            ("time_on", fmt::utc(q.start, "%H%M%S")),
            ("qso_date_off", fmt::utc(q.end, "%Y%m%d")),
            ("time_off", fmt::utc(q.end, "%H%M%S")),
            ("band", q.band.clone()),
            ("freq", freq),
            ("station_callsign", self.s.my_call.to_uppercase()),
            ("my_gridsquare", self.s.operating_grid().to_uppercase()),
        ]);
        if let Some(p) = self.radio.power_w() {
            fields.push(("tx_pwr", format!("{}", p as i64)));
        }
        let record = adif::record(&fields);
        // Keep park metadata in the station's own journal and log. Other configured
        // destinations continue to receive the ordinary QSO record.
        let attribution = self.pota.attribution(&self.s, &q);
        let wsjtx_log = paths::wsjtx_log();
        let mirror = (self.s.write_wsjtx_log && !simulate() && wsjtx_log.parent().is_some_and(|d| d.exists()))
            .then(|| (wsjtx_log, record.clone()));
        let queued = if let Some(log) = &self.local_log {
            log.append_with_mirror(attribution.log_record(&record, &fields), mirror)
        } else {
            if let Some((path, record)) = mirror {
                let _ = crate::local_log::append_mirror(&path, &record);
            }
            false
        };
        if queued {
            self.pota.queued(attribution);
            if !js8 {
                self.goals.pending(&q, &self.cty);
            }
        } else {
            let text = format!("Couldn't queue {} for the local log. Copy the contact from this session before closing QSO Studio.", q.call);
            self.log(text.clone());
            self.notice = Some(text);
        }
        if self.s.lotw_upload && !simulate() {
            if self.s.field_grid.is_none() {
                self.lotw.add(&q.call, &record);
            } else if let Some(location) =
                // TQSL signs with one location, so only QSO Studio's signer takes these.
                (self.lotw.signer() != "tqsl").then(|| self.lotw.field_location(&self.s.my_call, self.s.operating_grid())).flatten()
            {
                // Signed with the station location for the field grid, never the home one.
                self.lotw.add_at(&q.call, &record, Some(location));
            } else {
                // A saved TQSL station location can sign a field contact at the wrong QTH.
                let how = if self.lotw.signer() == "tqsl" {
                    "Choose Automatic or Built in under Signer in Settings › LoTW, and add a station location with exactly this grid"
                } else {
                    "Add one LoTW station location with exactly this grid in Settings › LoTW"
                };
                self.log(format!("Field grid in use, so this contact isn't queued for LoTW. {how}."));
            }
        }
        let country = self.cty.entity(&q.call).map(|e| e.name.clone());
        self.log(format!(
            "Completed {}{} on {} · sent {}, rcvd {}",
            q.call,
            country.as_ref().map(|c| format!(" ({c})")).unwrap_or_default(),
            q.band,
            q.sent,
            q.rcvd,
        ));
        self.worked_call_band.insert(format!("{}|{}|{}", q.call, q.band, files::utc_day(q.start)));
        self.worked_calls.insert(q.call.clone());
        if let Some(c) = country {
            self.worked_entity_band.insert(format!("{c}|{}", q.band));
            self.worked_entities.insert(c);
        }
        if q.grid.len() >= 4 {
            self.worked_grid_band.insert(format!("{}|{}", grid4(&q.grid), q.band));
        }
        if let Some(e) = self.roster.iter_mut().find(|e| e.call == q.call) {
            e.worked_band = true;
            e.worked_any = true;
            e.new_country = false;
            e.new_country_band = false;
            e.new_grid = false;
            if e.kind == Kind::ToMe {
                e.kind = Kind::Other;
            }
        }
    }

    /// Grids of every station heard before (in the background).
    fn load_grid_history(&self) {
        let jobs = self.jobs.clone();
        std::thread::spawn(move || {
            let grids = files::grid_history();
            let _ = jobs.send(Box::new(move |me: &mut Inner| {
                for (k, v) in grids {
                    me.grid_cache.entry(k).or_insert(v);
                }
            }));
        });
    }

    /// Explicit reloads cover station/ledger changes, imports and manual refresh.
    pub fn reload_log(&mut self) {
        self.refresh_log(Vec::new(), true);
    }

    pub(crate) fn refresh_changed_logs(&mut self) {
        self.refresh_log(Vec::new(), false);
    }

    fn refresh_log(&mut self, appends: Vec<files::LogAppend>, full: bool) {
        if self.shutting_down {
            return;
        }
        if self.log_views.is_none() {
            match log_views::Worker::start(self.jobs.clone(), files::logs_read()) {
                Ok(worker) => self.log_views = Some(worker),
                Err(error) => {
                    self.log(format!("Couldn't start log views ({error})"));
                    return;
                }
            }
        }
        self.awards.invalidate();
        self.awards.stamp = None;
        let station = self.goals.log_station();
        let load_goals = self.goals.log_loader(self.awards.ledger.clone());
        self.log_generation += 1;
        let gen = self.log_generation;
        let jobs = self.jobs.clone();
        let cty = self.cty.clone();
        self.log_views.as_ref().unwrap().refresh(appends, full, move |index, appends, full| {
            let next = index.refresh(appends, full, &cty, &station, qso_common::now());
            let progress = Arc::new(load_goals(next.goals));
            let (rebuild, entries) = match next.worked {
                log_views::Worked::Replace(entries) => (true, entries),
                log_views::Worked::Append(entries) => (false, entries),
            };
            let mut cb = HashSet::new();
            let mut calls = HashSet::new();
            let mut ents = HashSet::new();
            let mut eb = HashSet::new();
            let mut gb = HashSet::new();
            let mut grids: HashMap<String, String> = HashMap::new();
            for e in entries {
                cb.insert(format!("{}|{}|{}", e.call, e.band, files::utc_day(e.date)));
                calls.insert(e.call.clone());
                if let Some(entity) = &e.entity {
                    eb.insert(format!("{}|{}", entity.name, e.band));
                    ents.insert(entity.name.clone());
                }
                if e.grid.len() >= 4 {
                    gb.insert(format!("{}|{}", grid4(&e.grid), e.band));
                    grids.entry(e.call.clone()).or_insert_with(|| grid4(&e.grid));
                }
            }
            let _ = jobs.send(Box::new(move |me: &mut Inner| {
                // The worker posts ordered replacements and deltas. Keep every
                // worked-before delta even when a newer goal view was requested.
                if rebuild {
                    let old_worked = (
                        std::mem::replace(&mut me.worked_call_band, cb),
                        std::mem::replace(&mut me.worked_calls, calls),
                        std::mem::replace(&mut me.worked_entities, ents),
                        std::mem::replace(&mut me.worked_entity_band, eb),
                        std::mem::replace(&mut me.worked_grid_band, gb),
                    );
                    if let Some(worker) = &me.log_views {
                        worker.retire(old_worked);
                    }
                    // Retain this session's completed contacts, including pending writes.
                    for q in me.qsos.iter().chain(&me.js8_qsos) {
                        me.worked_call_band.insert(format!("{}|{}|{}", q.call, q.band, files::utc_day(q.start)));
                        me.worked_calls.insert(q.call.clone());
                        if let Some(entity) = me.cty.entity(&q.call) {
                            me.worked_entity_band.insert(format!("{}|{}", entity.name, q.band));
                            me.worked_entities.insert(entity.name);
                        }
                        if q.grid.len() >= 4 {
                            me.worked_grid_band.insert(format!("{}|{}", grid4(&q.grid), q.band));
                        }
                    }
                } else {
                    me.worked_call_band.extend(cb);
                    me.worked_calls.extend(calls);
                    me.worked_entities.extend(ents);
                    me.worked_entity_band.extend(eb);
                    me.worked_grid_band.extend(gb);
                }
                for (k, v) in grids {
                    me.grid_cache.entry(k).or_insert(v);
                }
                if gen != me.log_generation {
                    if let Some(worker) = &me.log_views {
                        worker.retire((next.stats, next.pota, progress));
                    }
                    return;
                }
                let old_stats = std::mem::replace(&mut me.stats, next.stats);
                let old_pota = me.pota.install_log(next.pota);
                let old_goals = match me.goals.install_log(progress) {
                    Ok(old) => {
                        me.awards.stamp = next.stamp.map(Arc::new);
                        me.awards.invalidate();
                        old
                    }
                    Err(stale) => {
                        me.refresh_changed_logs();
                        stale
                    }
                };
                if let Some(worker) = &me.log_views {
                    worker.retire((old_stats, old_pota, old_goals));
                }
            }));
        });
    }

    fn load_lotw(&self) {
        let jobs = self.jobs.clone();
        std::thread::spawn(move || {
            // The copy here at once, then a fresh one if it was over a week old.
            let users = files::lotw_users();
            let _ = jobs.send(Box::new(move |me: &mut Inner| me.lotw_users = users));
            if files::refresh_lotw_users() {
                let users = files::lotw_users();
                let _ = jobs.send(Box::new(move |me: &mut Inner| me.lotw_users = users));
            }
        });
    }

    pub fn log_entries(&self, scope: LogScope, search: &str) -> Vec<LogEntry> {
        let entries = &self.stats.entries;
        let all: Vec<LogEntry> = match scope {
            LogScope::All => entries.iter().map(|entry| (**entry).clone()).collect(),
            // Entries are newest first: read only as far back as the scope goes.
            LogScope::Today => {
                let d0 = fmt::utc_midnight(qso_common::now());
                entries.iter().take_while(|e| e.date >= d0).map(|entry| (**entry).clone()).collect()
            }
            LogScope::Session => {
                let calls: HashSet<String> = self.session_qsos().map(|q| format!("{}|{}", q.call, (q.start / 60.0) as i64)).collect();
                let since = self.session_start - 180.0;
                if calls.is_empty() {
                    vec![]
                } else {
                    entries
                        .iter()
                        .take_while(|e| e.date >= since)
                        .filter(|e| (-2..=2).any(|d| calls.contains(&format!("{}|{}", e.call, (e.date / 60.0) as i64 + d))))
                        .map(|entry| (**entry).clone())
                        .collect()
                }
            }
        };
        let q = search.trim().to_uppercase();
        if q.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|e| {
                e.call.contains(&q)
                    || e.grid.contains(&q)
                    || self.cty.entity(&e.call).is_some_and(|x| x.name.to_uppercase().contains(&q))
                    || e.band.to_uppercase() == q
            })
            .collect()
    }

    /// A report in the form the web page shows ("-07").
    pub fn report(snr: i32) -> String {
        Report::format(snr)
    }
}

/// WSJT-X's split offset: the dial moves by this so the audio (Tx frequency less it) is
/// 1500-1999 Hz.
pub fn split_shift(tx_hz: i32) -> i32 {
    (tx_hz as f64 / 500.0).floor() as i32 * 500 - 1500
}

/// The nearest gap with room for our signal. A wider gap counts for a little (up to 50 Hz of
/// extra room), so it doesn't run to the empty edges of the passband.
pub fn clear_spot(signals: &[i32], from: i32, bw: i32, range: (i32, i32)) -> Option<i32> {
    let mut best: Option<(i32, f64)> = None;
    let mut f = range.0;
    while f <= range.1 {
        let nearest = signals.iter().map(|s| (s - f).abs()).min().unwrap_or(1000);
        if nearest >= bw + 15 {
            let score = (nearest - bw).min(50) as f64 - (f - from).abs() as f64 * 0.1;
            if best.is_none_or(|b| score > b.1) {
                best = Some((f, score));
            }
        }
        f += 10;
    }
    best.map(|b| b.0)
}

// MARK: - The station's threads

/// The station: its state behind one lock, a main loop (50 ms tick and posted jobs), a decode
/// worker, and the web server.
pub struct Station {
    pub inner: Arc<Mutex<Inner>>,
    _awake: Option<keepawake::KeepAwake>,
    shutdown_lock: Mutex<()>,
    port: u16,
}

impl Station {
    pub fn launch(port: u16) -> std::io::Result<Arc<Station>> {
        let (settings, origin) = Settings::load();
        let local_only = !settings.web_enabled;
        // Own the port before opening audio, importing logs, or scheduling a radio connection.
        let listener = crate::web::bind(port, local_only)?;
        let port = listener.local_addr()?.port();
        let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
        let (dec_tx, dec_rx) = mpsc::sync_channel::<DecodeJob>(1);
        let superfox_rx = crate::superfox::SuperFoxRx::from_env(settings.privacy_mode);
        let mut state = Inner::new(settings, origin, jobs_tx.clone(), dec_tx);
        state.early_tx = Some(spawn_early_decoder(jobs_tx.clone()));
        state.catalog = Some(Arc::new(crate::catalog::Store::open(files::support_dir())));
        state.superfox_rx = superfox_rx;
        match crate::sfrx::AudioRx::from_env(jobs_tx.clone()) {
            Ok(rx) => state.sfrx = rx,
            Err(error) => state.log(error),
        }
        let inner = Arc::new(Mutex::new(state));
        let diagnostics = inner.lock().unwrap().diagnostics.clone();
        let handler = Arc::new(crate::api::Api { inner: inner.clone(), diagnostics });
        let web = crate::web::WebServer::new(port, local_only, handler);
        {
            let mut state = inner.lock().unwrap();
            state.web_server = Some(web.clone());
            state.apply_web_enabled();
        }
        // Keeps the computer awake while QSO Studio is open (the display may still turn off). Idle
        // sleep suspends USB: the radio's audio stops, and its USB sound device can stay stuck.
        let awake = keepawake::Builder::default()
            .idle(true)
            .reason("QSO Studio is listening and transmitting on schedule")
            .app_name("QSO Studio")
            .app_reverse_domain("local.nyanbook.qso-studio")
            .create()
            .ok();
        crate::platform::latency_critical();
        {
            // A failed PTT timing job leaves the transmitter in doubt: unkey and say so.
            let jobs = jobs_tx.clone();
            timer::on_panic(move |why| {
                let _ = jobs.send(Box::new(move |me: &mut Inner| {
                    me.halt_tx();
                    let text = format!("Internal error in PTT timing ({why}). Transmitting stopped.");
                    me.log(text.clone());
                    me.notice = Some(text);
                }));
            });
        }
        spawn_main_loop(inner.clone(), jobs_rx);
        crate::awards::sync::start(&inner);
        crate::qrz::start(&inner);
        spawn_decoder(jobs_tx, dec_rx);
        let st = Arc::new(Station { inner, _awake: awake, port, shutdown_lock: Mutex::new(()) });
        web.start(listener);
        {
            // Windows logging off or shutting down under the app: after the radio's raw unkey,
            // close everything properly.
            let weak = Arc::downgrade(&st);
            qso_radio::safety::on_session_end(move || {
                if let Some(s) = weak.upgrade() {
                    s.shutdown();
                }
            });
        }
        {
            // About to sleep: stop transmitting first (it waits for this).
            let weak = Arc::downgrade(&st);
            crate::platform::on_will_sleep(move || {
                if let Some(s) = weak.upgrade() {
                    let mut me = s.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if me.shutting_down {
                        return;
                    }
                    me.wspr_stop();
                    me.sstv_send_cancel("SSTV transmission stopped: the computer is going to sleep.");
                    me.sstv_finish("SSTV monitor stopped: the computer is going to sleep.");
                    me.js8_finish("JS8 stopped: the computer is going to sleep.");
                    if me.beacon.is_some() || me.running || me.tuning || me.radio.transmitting() || me.tx_queued() {
                        me.halt_tx();
                        me.log("The computer is going to sleep: stopped transmitting");
                    }
                }
            });
        }
        Ok(st)
    }

    pub fn web_port(&self) -> u16 {
        self.port
    }

    pub fn web_urls(&self) -> Vec<String> {
        self.inner.lock().unwrap().web_urls.clone()
    }

    /// Stops transmitting and lets go of the radio (closing the window, Ctrl-C, shutdown).
    pub fn shutdown(&self) {
        // Concurrent exit paths wait for the first caller to finish closing the radio.
        let _shutdown = self.shutdown_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (closed, local_log, history, sfrx) = {
            let mut me = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if me.shutting_down {
                return;
            }
            (me.shutdown(), me.local_log.clone(), me.history.clone(), me.sfrx.take())
        };
        // Wait outside the station lock. The status flag clears before the CAT worker closes.
        let _ = closed.recv_timeout(Duration::from_secs(1));
        if let Some(log) = local_log {
            log.flush();
        }
        history.flush();
        if let Some(rx) = sfrx {
            rx.shutdown();
        }
    }
}

fn spawn_main_loop(inner: Arc<Mutex<Inner>>, jobs: Receiver<Job>) {
    std::thread::Builder::new()
        .name("station".into())
        .spawn(move || {
            let mut next_tick = Instant::now();
            loop {
                let wait = next_tick.saturating_duration_since(Instant::now());
                // This wait is at most 50 ms. Far longer by the clock means the computer slept
                // (or the app was suspended). Measured here, outside the lock, so a slow call
                // that holds the station (opening an audio device) isn't taken for sleep.
                let idle_from = qso_common::now();
                let got = jobs.recv_timeout(wait);
                let slept = qso_common::now() - idle_from > 5.0;
                let mut me = inner.lock().unwrap_or_else(|e| e.into_inner());
                if me.shutting_down {
                    return;
                }
                me.woke_from_sleep |= slept;
                match got {
                    Ok(job) => {
                        if me.woke_from_sleep {
                            me.tick(); // stop a stale transmission before anything else runs
                        }
                        job(&mut me);
                        // Anything else already waiting, under the same lock.
                        while let Ok(j) = jobs.try_recv() {
                            j(&mut me);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        next_tick = Instant::now() + Duration::from_millis(50);
                        me.tick();
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .expect("station thread");
}

/// The band `hz` is in: the operating bands (160m to 2m) and ADIF's others (630m, 70cm…), which
/// a radio can be tuned to by hand. None off every band, where Bands::name gives the frequency.
fn ham_band(hz: u64) -> Option<String> {
    Some(Bands::name(hz)).filter(|name| hz > 0 && !name.ends_with(" MHz"))
}

/// Where a transmission would leave the amateur bands: the dial must be inside one, and the whole
/// signal (from the Tx audio frequency up through the mode's bandwidth) inside that band too.
pub(crate) fn band_edge_issue(dial: u64, tx_hz: i32, mode: FtxMode) -> Option<String> {
    let Some(band) = ham_band(dial) else {
        return Some(format!("Tune the radio into an amateur band to transmit ({:.3} MHz is outside them)", dial as f64 / 1e6));
    };
    let known = Bands::band(dial);
    let at = |mhz: Option<f64>| mhz.map(|m| format!(" ({m:.3} MHz)")).unwrap_or_default();
    // Bands are single ranges: with both ends of the signal in the dial's band, all of it is.
    let bottom = dial.saturating_add_signed(tx_hz as i64);
    if ham_band(bottom).as_ref() != Some(&band) && bottom < dial {
        return Some(format!("Raise the Tx frequency or the dial: the signal would be below {band}{}", at(known.map(|b| b.lo))));
    }
    if ham_band(bottom).as_ref() != Some(&band) || ham_band(bottom + mode.bandwidth().max(0) as u64).as_ref() != Some(&band) {
        return Some(format!("Lower the Tx frequency or the dial: the signal would go past the top of {band}{}", at(known.map(|b| b.hi))));
    }
    None
}

/// `s` with every ASCII-case-insensitive `from` replaced (grids are written "FN42ab" or "FN42AB").
fn replace_ignoring_case(s: &str, from: &str, to: &str) -> String {
    if from.is_empty() || !from.is_ascii() {
        return s.to_string();
    }
    // ASCII upper-casing keeps every byte where it was, so positions carry over.
    let (hay, needle) = (s.to_ascii_uppercase(), from.to_ascii_uppercase());
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (i, _) in hay.match_indices(&needle) {
        out.push_str(&s[last..i]);
        out.push_str(to);
        last = i + needle.len();
    }
    out.push_str(&s[last..]);
    out
}

/// Starts a waveform cut mid-symbol (a late start) with a raised-cosine ramp over `n` samples,
/// not at full amplitude: a step there is a key click heard far either side of the signal.
fn fade_in(samples: &mut [f32], n: usize) {
    for (i, s) in samples.iter_mut().take(n).enumerate() {
        *s *= (0.5 - 0.5 * (std::f64::consts::PI * i as f64 / n as f64).cos()) as f32;
    }
}

/// A grid's first four characters (by character: a log may hold anything in its grid field).
fn grid4(g: &str) -> String {
    g.chars().take(4).collect::<String>().to_uppercase()
}

/// Runs the early pass on its own thread, so it can never hold up the final decode's worker.
/// The channel is a rendezvous: a period that arrives while it is busy is skipped, not queued.
fn spawn_early_decoder(jobs: Sender<Job>) -> SyncSender<EarlyJob> {
    let (tx, rx) = mpsc::sync_channel::<EarlyJob>(0);
    std::thread::Builder::new()
        .name("early-decode".into())
        .spawn(move || {
            let mut decoders: HashMap<FtxMode, Option<EarlyDecoder>> = HashMap::new();
            for job in rx {
                let stamp = job.stamp;
                let m = stamp.period.receiver.mode;
                let Some(decoder) = decoders.entry(m).or_insert_with(|| EarlyDecoder::new(m)).as_mut() else { continue };
                let t0 = Instant::now();
                let decodes = stamp.to_decodes(&decoder.decode(&job.samples));
                let ms = t0.elapsed().as_millis() as i64;
                let _ = jobs.send(Box::new(move |me: &mut Inner| me.early_decodes(stamp, decodes, ms, qso_common::now())));
            }
        })
        .expect("early decode thread");
    tx
}

/// Hybrid runs the native pass alongside `jt9`. Explicit external choices only
/// run a native fallback on failure or when the reply deadline approaches.
fn spawn_decoder(jobs: Sender<Job>, rx: Receiver<DecodeJob>) {
    std::thread::Builder::new()
        .name("decode".into())
        .spawn(move || {
            let mut decoders: HashMap<FtxMode, FtxDecoder> = HashMap::new();
            let jt9 = std::sync::OnceLock::new();
            let jtdx = std::sync::OnceLock::new();
            let deep_worker = deep::spawn(jobs.clone());
            for job in rx {
                let stamp = job.stamp;
                let t0 = Instant::now();
                let period = stamp.period;
                let m = period.receiver.mode;
                let program = match job.decoder {
                    DecoderChoice::Native => None,
                    DecoderChoice::Hybrid | DecoderChoice::Wsjtx => jt9.get_or_init(|| Jt9Decoder::new().map(Arc::new))
                        .clone().map(deep::Program::Wsjtx),
                    DecoderChoice::Jtdx => jtdx.get_or_init(|| qso_ftx::JtdxDecoder::new().map(Arc::new))
                        .clone().map(deep::Program::Jtdx),
                };
                let external = program.is_some();
                let reply = program.and_then(|p| deep::start_external(p, &jobs, &job));
                let explicit = matches!(job.decoder, DecoderChoice::Wsjtx | DecoderChoice::Jtdx);
                let mut native = |depth| {
                    let dec = decoders.entry(m).or_insert_with(|| FtxDecoder::new(m));
                    dec.set_ap(&job.me, &job.dx, job.dx_freq);
                    dec.expect_closing(job.closing);
                    dec.decode(&job.samples, depth)
                };
                let mut history = Vec::new();
                let mut pending = None;
                let (raw, by) = if explicit && external {
                    let (rows, success) = deep::standalone(reply.as_ref(), m, t0, || native(job.depth.min(2)));
                    let name = if !success { "own-late" } else if job.decoder == DecoderChoice::Jtdx { "jtdx" } else { "jt9" };
                    (rows, name)
                } else {
                    let initial_depth = if external { job.depth.min(2) } else if job.deep { 2 } else { job.depth };
                    let mut raw = native(initial_depth);
                    // A direct Deep request (e.g. a scout capture) may include history.
                    // Never include those rows in previews, sequencing or reporting.
                    history = deep::take_history(&mut raw);
                    if (external || job.deep) && !raw.is_empty()
                        && period.scout.is_none() && period.excluded.is_none()
                    {
                        let early = stamp.to_decodes(&raw);
                        let _ = jobs.send(Box::new(move |me| me.preview_decodes(stamp, early, qso_common::now())));
                    }
                    if job.deep {
                        pending = deep::start(&deep_worker, &job, !external && job.depth >= 3);
                    }
                    let by = if let Some(rows) = reply.as_ref().and_then(|rx| deep::external_ready(rx, m, t0.elapsed())) {
                        raw = Jt9Decoder::merge(&rows, &raw);
                        "auto"
                    } else if external || explicit {
                        "own-late"
                    } else {
                        "own"
                    };
                    if let Some(mut extra) = pending.as_ref().and_then(|rx| deep::ready(rx, m, t0)) {
                        history.extend(deep::take_history(&mut extra));
                        raw = Jt9Decoder::merge(&raw, &extra);
                    }
                    (raw, by)
                };
                let ms = t0.elapsed().as_millis() as i64;
                let decodes = stamp.to_decodes(&raw);
                let audio = job.sfrx_generation.map(|generation| (generation, job.samples));
                let _ = jobs.send(Box::new(move |me: &mut Inner| {
                    let now = qso_common::now();
                    me.decoded(stamp, decodes, ms, by, now, audio);
                    if !history.is_empty() {
                        me.late_decodes(stamp, deep::Source::Native, history, now);
                    }
                }));
                drop(pending);
                drop(reply);
            }
        })
        .expect("decode thread");
}

#[cfg(test)]
mod tests {
    use super::*;
    fn in_simulated_child(test: &str) -> bool {
        // Run in a child so simulation and data overrides never affect concurrent tests.
        const CHILD: &str = "QSOSTUDIO_DRY_RUN_TEST";
        if std::env::var_os(CHILD).is_none() {
            let name = test.rsplit("::").next().unwrap();
            let dir = std::env::temp_dir().join(format!("qso-{name}-{}", std::process::id()));
            std::fs::create_dir(&dir).unwrap();
            let children = crate::TEST_CHILDREN.read().unwrap_or_else(|e| e.into_inner());
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--nocapture", "--include-ignored"])
                .env(CHILD, "1")
                .env("QSOSTUDIO_SIMULATE", "1")
                .env("QSO_STUDIO_DATA", &dir)
                .env_remove("QSOSTUDIO_SIM_LOG")
                .env_remove("QSOSTUDIO_SIM_ALL")
                .output()
                .unwrap();
            drop(children);
            std::fs::remove_dir_all(dir).unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return false;
        }
        true
    }

    #[test]
    fn decoder_selection_is_local_and_invalidates_pending_audio() {
        if !in_simulated_child("core::tests::decoder_selection_is_local_and_invalidates_pending_audio") {
            return;
        }
        let (jobs, _posted) = mpsc::channel();
        let (tx, _decode) = mpsc::sync_channel(1);
        let (settings, origin) = Settings::load();
        let mut station = Inner::new(settings, origin, jobs, tx);
        station.native_only = false;
        let stamp = station.decode_stamp(5, FtxMode::Ft8);
        assert!(!station.web_perform("set", Some("decoderChoice=unknown")).ok);
        assert_eq!(station.s.decoder_choice, DecoderChoice::Native);
        for (key, choice) in [
            ("jtdx", DecoderChoice::Jtdx), ("wsjtx", DecoderChoice::Wsjtx),
            ("native", DecoderChoice::Native), ("auto", DecoderChoice::Hybrid),
        ] {
            let kv = format!("decoderChoice={key}");
            assert!(station.web_perform("set", Some(&kv)).ok);
            assert_eq!(station.decoder_choice(FtxMode::Ft8), choice);
            assert_eq!(station.decoder_choice(FtxMode::Ft4), choice);
            assert_eq!(station.decoder_choice(FtxMode::Ft2), DecoderChoice::Native);
        }
        assert!(!station.reception.pending(&stamp.period, station.receive_identity()));
        station.native_only = true;
        assert_eq!(station.decoder_choice(FtxMode::Ft8), DecoderChoice::Native);
        station.running = true;
        assert!(!station.web_perform("set", Some("decoderChoice=jtdx")).ok);
        assert_eq!(station.s.decoder_choice, DecoderChoice::Hybrid);
    }

    #[test]
    fn dry_run_isolates_station_controls() {
        if !in_simulated_child("core::tests::dry_run_isolates_station_controls") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (settings, origin) = Settings::load();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        assert!(station.radio_connected());
        assert!(station.radio.simulated());
        assert!(matches!(station.rx.state(), RxState::Off));
        assert_eq!(files::logs_read(), vec![files::log_path()]);
        assert!(station.web_perform("disconnect", None).ok);
        assert!(!station.radio_connected());

        assert!(station.web_perform("set", Some("rigType=fx4cr")).ok);
        assert_eq!(station.s.rig_type, RigKind::Fx4cr);
        assert_eq!(station.s.baud, 115_200);
        assert!(!station.web_perform("band", Some("2m")).ok);
        assert!(!station.web_perform("band", Some("160m")).ok);
        assert!(station.web_perform("band", Some("20m")).ok);
        assert!(!station.web_perform("set", Some("pttMethod=dtr")).ok);
        assert!(!station.web_perform("set", Some("pttMethod=vox")).ok);
        assert!(station.web_perform("set", Some("pttMethod=rts")).ok);
        assert!(station.web_perform("set", Some("pttMethod=cat")).ok);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = format!("rigAddress={}", listener.local_addr().unwrap());
        assert!(station.web_perform("set", Some("rigType=rigctld")).ok);
        assert!(station.web_perform("set", Some(&address)).ok);
        assert!(station.web_perform("connect", None).ok);
        assert!(station.radio_connected());
        assert!(station.radio.simulated());

        assert!(station.web_perform("set", Some("audioIn=A simulated input")).ok);
        assert!(matches!(station.rx.state(), RxState::Off));
        assert!(station.web_perform("tune", Some("1")).ok);
        assert!(station.radio.transmitting());
        assert!(!station.tx.is_open());
        assert!(station.web_perform("tune", Some("0")).ok);
        assert!(!station.radio.transmitting());

        let mode = station.mode();
        let slot = mode.slot(qso_common::now()) + 2;
        station.schedule(TxPlan {
            slot,
            message: "CQ K1ABC FN42".into(),
            kind: TxKind::Cq,
            call: None,
        });
        assert!(station.tx_slots.contains(&slot));
        assert!(station.tx_queued());
        assert!(!station.tx.is_open());
        assert!(station.web_perform("disconnect", None).ok);
        assert!(!station.tx_queued());
        assert!(!station.radio.transmitting());
        assert!(station.import_wsjtx().is_err());
        for action in ["importWSJTX", "lotwRetry", "lotwUploadLog", "refreshPropagation"] {
            let result = station.web_perform(action, None);
            assert!(!result.ok, "{action}");
            assert!(result.message.contains("dry run"), "{action}: {}", result.message);
        }
        // Exercise the actual client permissions without opening a LAN listener.
        use crate::web::Handler;
        let diagnostics = station.diagnostics.clone();
        let api = crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics };
        assert!(!api.perform("set", Some("webEnabled=1"), false).ok);
        assert!(!api.perform("set", Some("depth=2"), false).ok);
        assert!(api.perform("set", Some("webEnabled=1"), true).ok);
        assert!(api.perform("set", Some("depth=2"), false).ok);
        assert!(!api.perform("set", Some("rigType=auto"), false).ok);
        assert!(!api.perform("set", Some("soundOutput=Simulated headphones"), false).ok);
        assert!(api.perform("set", Some("audioOut=Simulated speakers"), true).ok);
        let local = || -> serde_json::Value {
            serde_json::from_slice(&api.api("settings", &HashMap::new(), true).unwrap()).unwrap()
        };
        let audio = &local()["audio"];
        assert_eq!(audio["sounds"]["default"], "Simulated speakers");
        assert!(audio["sounds"]["problem"].as_str().unwrap().contains("radio"));
        assert_eq!(audio["sounds"]["options"].as_array().unwrap().len(), 1);
        assert!(!api.perform("set", Some("soundOutput=Simulated speakers"), true).ok);
        assert!(!api.perform("set", Some("soundOutput=missing"), true).ok);
        assert!(api.perform("set", Some("soundOutput=Simulated headphones"), true).ok);
        let saved = Settings::load().0;
        assert_eq!(saved.audio_out, "Simulated speakers");
        assert_eq!(saved.sound_output, "Simulated headphones");
        assert!(local()["audio"]["sounds"]["problem"].is_null());
        assert!(api.perform("testSound", None, true).message.contains("silent"));
        assert!(api.perform("set", Some("audioOut=Simulated headphones"), true).ok);
        assert!(local()["audio"]["sounds"]["problem"].is_string());
        assert!(api.perform("set", Some("soundOutput="), true).ok);
        assert_eq!(local()["audio"]["sounds"]["output"], "");
        assert!(local()["audio"]["sounds"]["problem"].is_null());
        assert!(api.perform("halt", None, false).ok);
        let phone: serde_json::Value = serde_json::from_slice(&api.api("settings", &HashMap::new(), false).unwrap()).unwrap();
        assert_eq!(phone["local"], false);
        assert!(phone["lotw"].is_null());
        // LoTW certificates and station locations: the station computer only (fictional K1ABC).
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../lotw/tests/fixtures");
        let p12 = qso_lotw::cert::pem_body(&std::fs::read(fixtures.join("modern.p12")).unwrap()).replace('\n', "");
        let import = serde_json::json!({"data": p12, "password": "test-pass", "keyPassword": ""}).to_string();
        assert!(api.perform("lotwImportP12", Some(&import), false).message.contains("station computer"));
        let imported = api.perform("lotwImportP12", Some(&import), true);
        assert!(imported.ok && imported.message.contains("added K1ABC (4242)"), "{}", imported.message);
        assert!(api.perform("lotwImportTqsl", None, true).message.contains("dry run") || std::env::var_os("TQSLDIR").is_some());
        assert!(api.perform("lotwRefreshTqsl", None, true).message.contains("dry run") || std::env::var_os("TQSLDIR").is_some());
        assert!(!api.perform("set", Some("lotwSigner=other"), true).ok);
        assert!(api.perform("set", Some("lotwSigner=builtin"), true).ok);
        assert_eq!(Settings::load().0.lotw_signer, "builtin");
        let home = serde_json::json!({"location": {"name": "Home", "fields": {"CALL": "K1ABC", "DXCC": "291", "GRIDSQUARE": "FN31pr",
            "CQZ": "5", "ITUZ": "8", "US_STATE": "CT", "US_COUNTY": "Hartford"}}}).to_string();
        assert!(!api.perform("lotwSaveLocation", Some(&home), false).ok);
        assert!(api.perform("lotwSaveLocation", Some(&home), true).ok);
        let lotw = local()["lotw"].clone();
        assert_eq!(lotw["signer"], "builtin");
        assert_eq!(lotw["route"], "builtin");
        assert_eq!(lotw["native"]["certificates"][0]["call"], "K1ABC");
        assert_eq!(lotw["native"]["certificates"][0]["key"], "ready");
        assert_eq!(lotw["native"]["certificates"][0]["source"], "p12");
        assert_eq!(lotw["native"]["certificates"][0]["protected"], false);
        assert_eq!(lotw["tqslFolder"], false);
        assert_eq!(lotw["locations"][0], serde_json::json!({"id": "Home", "label": "Home · K1ABC", "source": "qsoStudio"}));
        let query = HashMap::from([("location".to_string(), serde_json::json!({"name": "", "fields": {"CALL": "K1ABC", "DXCC": "291", "US_STATE": "CT"}}).to_string())]);
        assert!(api.api("lotwLocationForm", &query, false).is_none());
        let form: serde_json::Value = serde_json::from_slice(&api.api("lotwLocationForm", &query, true).unwrap()).unwrap();
        let county = form["fields"].as_array().unwrap().iter().find(|f| f["id"] == "US_COUNTY").unwrap();
        assert!(county["options"].as_array().unwrap().iter().any(|o| o["value"] == "Hartford"));
        assert!(api.perform("lotwRemoveLocation", Some("Home"), true).ok);
        assert!(api.perform("lotwRemoveCertificate", Some("4242"), true).ok);
        assert!(phone["audio"]["in"].is_null() && phone["audio"]["out"].is_null());
        assert!(phone["audio"]["sounds"].is_null());
        assert_eq!(phone["log"]["path"], "");
        exercise_external_rx(&api);
        exercise_scout(&api);
        exercise_retired_ft2_controls(&api);
        exercise_sstv(&api);
        exercise_sstv_send(&api);
        exercise_js8(&api);
        exercise_js8_automatic(&api);
        exercise_goals(&api, &jobs_rx);
        exercise_awards(&api, &jobs_rx);
        assert!(api.perform("set", Some("webEnabled=0"), true).ok);
        assert!(api.api("goals", &HashMap::new(), false).is_none());
        assert!(!api.perform("set", Some("depth=1"), false).ok);
        assert!(api.api("settings", &HashMap::new(), false).is_none());
        assert!(api.perform("connect", None, true).ok);
        let (jobs, jobs_rx) = mpsc::channel::<Job>();
        let (would_run, ran) = mpsc::channel();
        jobs.send(Box::new(move |_: &mut Inner| would_run.send(()).unwrap())).unwrap();
        let (on, off, closed) = {
            let mut station = api.inner.lock().unwrap();
            station.schedule(TxPlan { slot, message: "CQ K1ABC FN42".into(), kind: TxKind::Cq, call: None });
            let pending = station.pending.last().unwrap();
            let (on, off) = (pending.on.clone(), pending.off.clone());
            station.radio.ptt(true, 10.0, 0);
            assert!(station.radio.transmitting());
            (on, off, station.shutdown())
        };
        // The closing station must reject a request arriving before the caller has finished shutdown.
        assert!(!api.perform("connect", None, true).ok);
        assert!(!api.perform("tune", Some("1"), true).ok);
        for action in ["superHoundDisable", "scoutStop", "goalSave", "historyClear", "potaEnd", "awardPreview"] {
            let result = api.perform(action, None, true);
            assert!(!result.ok && result.message.contains("shutting down"), "{action}");
        }
        assert!(!api.perform("testSound", None, true).ok);
        assert!(!api.perform("set", Some("soundOutput=Simulated speakers"), true).ok);
        assert!(on.is_cancelled() && off.is_cancelled());
        on.perform();
        off.perform();
        closed.recv_timeout(Duration::from_secs(1)).unwrap();
        spawn_main_loop(api.inner.clone(), jobs_rx);
        assert_eq!(ran.recv_timeout(Duration::from_secs(1)), Err(mpsc::RecvTimeoutError::Disconnected));
        assert!(!api.inner.lock().unwrap().radio_connected());
        assert!(!api.inner.lock().unwrap().radio.transmitting());
        drop(api); // Join the radio worker before checking the listener.
        assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    fn exercise_scout(api: &crate::api::Api) {
        use crate::web::Handler;
        use serde_json::{json, Value};
        assert!(api.perform("disconnect", None, true).ok);
        assert!(api.perform("set", Some("rigType=fx4cr"), true).ok);
        assert!(api.perform("connect", None, true).ok);
        let initial: Value = serde_json::from_slice(&api.api("scout", &HashMap::new(), false).unwrap()).unwrap();
        let bands = initial["bands"].as_array().unwrap();
        assert!(bands.iter().any(|b| b["band"] == "40m"));
        assert!(!bands.iter().any(|b| b["band"] == "160m" || b["band"] == "2m"));
        assert!(initial["readiness"].is_null(), "{initial}");
        let request = json!({
            "mode": initial["mode"], "dialHz": initial["dialHz"], "bands": ["40m"], "preset": "quick",
        }).to_string();
        let bad_request = json!({"mode":"FT8", "dialHz":13900000, "bands":["20m","20m"], "preset":"quick"}).to_string();
        assert!(!api.perform("scoutStart", Some(&bad_request), true).ok);
        let unsupported = request.replace("40m", "160m");
        let result = api.perform("scoutStart", Some(&unsupported), true);
        assert!(!result.ok && result.message.contains("FX-4CR"));
        let stale_key = api.inner.lock().unwrap().radio.scheduled_key(1.0, 0);
        assert!(!api.perform("scoutStart", Some(&request), false).ok);
        assert!(api.perform("scoutStart", Some(&request), true).ok);
        assert!(!api.perform("scoutStart", Some(&request), true).ok);
        assert!(!api.perform("testSound", None, true).ok);
        assert!(!api.perform("set", Some("soundOutput="), true).ok);
        for (action, value) in [("start", None), ("call", Some("1")), ("callStation", Some("K1ABC")),
            ("callCQ", None), ("tune", Some("1")), ("autotune", None), ("band", Some("40m")),
            ("mode", Some("FT4")), ("set", Some("depth=2")), ("txFreq", Some("1500"))]
        {
            assert!(!api.perform(action, value, false).ok, "{action} bypassed the Scout lock");
        }
        {
            let station = api.inner.lock().unwrap();
            assert!(!station.radio.scheduled_key(1.0, 0)());
            station.radio.key_line(true, 1.0, 0);
            assert!(!station.radio.transmitting());
            assert!(!station.tx.is_playing());
            assert!(!station.tx_queued());
            assert!(!station.running && !station.tuning && station.qsos.is_empty());
            assert!(station.roster.is_empty() && station.rows.is_empty());
        }
        assert!(api.perform("scoutStop", None, false).ok);
        assert!(api.perform("scoutStop", None, false).ok);
        let scout: Value = serde_json::from_slice(&api.api("scout", &HashMap::new(), true).unwrap()).unwrap();
        assert_eq!(scout["survey"]["phase"], "stopped");
        assert_eq!(scout["dialHz"], initial["dialHz"]);
        assert!(scout["readiness"].is_null());
        {
            let station = api.inner.lock().unwrap();
            assert!(!stale_key());
            assert!(!station.radio.transmitting());
        }

        assert!(api.perform("scoutStart", Some(&request), true).ok);
        {
            let mut station = api.inner.lock().unwrap();
            for _ in 0..20 {
                station.scout_tick(qso_common::now());
                if station.radio.dial_hz() != initial["dialHz"].as_u64().unwrap() {
                    break;
                }
            }
            assert_ne!(station.radio.dial_hz(), initial["dialHz"].as_u64().unwrap());
        }
        assert!(api.perform("disconnect", None, true).ok);
        assert!(api.perform("connect", None, true).ok);
        assert!(!api.perform("scoutVerify", None, false).ok);
        assert!(api.perform("scoutVerify", None, true).ok);
        let scout: Value = serde_json::from_slice(&api.api("scout", &HashMap::new(), true).unwrap()).unwrap();
        assert_eq!(scout["dialHz"], initial["dialHz"]);
        assert!(scout["readiness"].is_null());
    }

    #[test]
    fn wspr_session_captures_exact_utc_periods_and_enforces_receiver_ownership() {
        const TEST: &str = "core::tests::wspr_session_captures_exact_utc_periods_and_enforces_receiver_ownership";
        if !in_simulated_child(TEST) {
            return;
        }
        use crate::web::Handler;
        use serde_json::{json, Value};

        let (jobs, _jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (settings, origin) = Settings::load();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        let dial = 14_095_600;
        let start = (qso_common::now() as i64 / 120 + 2) * 120;
        let end = start + 240;
        let request = json!({"dialHz": dial, "start": start, "end": end, "upload": false}).to_string();
        let expected = Arc::new(Mutex::new(None::<Vec<f32>>));
        let expected_at_rx = Arc::clone(&expected);
        station.wspr_decoder = Some(crate::wspr::Decoder::with_decode(&station.rx, move |samples| {
            assert_eq!(samples.len(), 120 * 12_000);
            if let Some(expected) = expected_at_rx.lock().unwrap().take() {
                assert!(samples == expected, "captured audio moved across a UTC boundary");
            }
            vec![qso_ftx::wspr::Spot {
                call: "K1ABC".into(), grid: "FN42".into(), dbm: 23, snr: -18, dt: 0.2, hz: 1500.5, drift: 0,
            }]
        }).unwrap());
        let diagnostics = station.diagnostics.clone();
        let api = crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics };
        let snapshot = || -> Value {
            serde_json::from_slice(&api.api("wspr", &HashMap::new(), true).unwrap()).unwrap()
        };
        assert!(api.perform("set", Some("webEnabled=1"), true).ok);
        let phone: Value = serde_json::from_slice(&api.api("wspr", &HashMap::new(), false).unwrap()).unwrap();
        assert_eq!(phone["local"], false);
        assert!(phone["call"].is_null() && phone["reports"].is_null());
        assert!(!api.perform("wsprStart", Some(&request), false).ok);
        assert!(!api.perform("wsprStart", Some(&request), true).ok);
        let from = api.inner.lock().unwrap().radio.dial_hz();
        let select = json!({"fromHz":from, "dialHz":dial}).to_string();
        assert!(!api.perform("wsprDial", Some(&select), false).ok);
        assert!(!api.perform("wsprDial", Some(&json!({"fromHz":from,"dialHz":1234}).to_string()), true).ok);
        assert!(api.perform("wsprDial", Some(&select), true).ok);
        assert!(!api.perform("wsprDial", Some(&select), true).ok, "stale readback");
        assert!(!api.perform("start", None, true).ok);
        assert!(!api.perform("wsprReports", Some("K1ABC"), true).ok);
        let too_short = json!({"dialHz": dial, "start": start, "end": start + 119, "upload": false}).to_string();
        assert!(!api.perform("wsprStart", Some(&too_short), true).ok);
        assert!(!api.perform("wsprStart", Some("[]"), true).ok);
        assert!(snapshot()["ready"].as_bool().unwrap());
        assert!(api.perform("wsprStart", Some(&request), true).ok);
        assert_eq!(snapshot()["active"]["phase"], "scheduled");
        assert_eq!(snapshot()["active"]["periodStart"], start);
        assert!(!api.perform("wsprStop", Some("unexpected"), true).ok);
        assert!(api.perform("wsprStop", None, false).ok);
        assert!(api.perform("wsprStart", Some(&request), true).ok);
        for cmd in ["start", "callCQ", "tune", "autotune", "band", "mode", "scoutStart", "testSound"] {
            assert!(!api.perform(cmd, None, true).ok, "{cmd}");
        }
        {
            let mut station = api.inner.lock().unwrap();
            assert!(!station.can_start());
            station.radio.ptt(true, 0.1, 0);
            assert!(!station.radio.transmitting());
            // Nonzero samples just before the slot and after the end distinguish exact cuts.
            station.rx.inject(12_000, (start - 1) as f64, &[0.25; 12_000]);
            station.rx.inject(12_000, start as f64, &vec![0.125; 120 * 12_000]);
            station.rx.inject(12_000, (start + 120) as f64, &[0.25; 12_000]);
            *expected.lock().unwrap() = Some(station.rx.samples(start as f64, 120 * 12_000));
            let mut now = qso_common::now();
            while now < (start + 120) as f64 {
                now = (now + 2.0).min((start + 120) as f64);
                station.wspr_tick(now);
            }
            assert_eq!(station.wspr_state(now, true)["phase"], "decoding");
            let deadline = Instant::now() + Duration::from_secs(5);
            while station.wspr_rows.is_empty() {
                assert!(Instant::now() < deadline, "decoder did not return a row");
                std::thread::sleep(Duration::from_millis(5));
                station.wspr_tick(now);
            }
            // The second slot resumes after a gap. It must never reach the decoder.
            station.rx.inject(12_000, (start + 122) as f64, &vec![0.125; 118 * 12_000]);
            while now < end as f64 + 0.6 {
                now = (now + 2.0).min(end as f64 + 0.6);
                station.wspr_tick(now);
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while station.wspr_locked() {
                assert!(Instant::now() < deadline, "schedule did not finish");
                std::thread::sleep(Duration::from_millis(5));
                station.wspr_tick(now);
            }
            assert_eq!(station.wspr_rows.len(), 1);
        }
        let rows = snapshot()["rows"].as_array().unwrap().clone();
        assert_eq!(rows[0]["utc"], start);
        assert_eq!(rows[0]["band"], "20m");
        assert_eq!(rows[0]["dialHz"], dial);
        assert_eq!(rows[0]["hz"], 14_097_100.5);
        assert_eq!(rows[0]["call"], "K1ABC");
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert!(snapshot()["rows"].as_array().unwrap().is_empty());
        assert!(!api.perform("wsprStart", Some(&request), true).ok);
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        assert!(api.perform("wsprStart", Some(&request), true).ok);
        assert!(api.perform("halt", None, false).ok);
        assert!(snapshot()["active"].is_null());
        assert!(api.perform("wsprStart", Some(&request), true).ok);
        {
            let mut station = api.inner.lock().unwrap();
            let read = station.radio.receive_reading().unwrap();
            assert!(station.radio.scout_simulate_dial(read.generation, dial + 20));
            station.wspr_tick(qso_common::now());
            assert!(!station.wspr_locked());
            station.radio.set_dial(dial);
        }
        assert!(api.perform("wsprStart", Some(&request), true).ok);
        {
            let mut station = api.inner.lock().unwrap();
            station.woke_from_sleep = true;
            station.tick();
            assert!(!station.wspr_locked());
        }
        assert!(api.perform("wsprStart", Some(&request), true).ok);
        assert!(api.perform("disconnect", None, true).ok);
        assert!(snapshot()["active"].is_null());
    }

    fn exercise_sstv(api: &crate::api::Api) {
        use crate::web::Handler;
        let dial = api.inner.lock().unwrap().radio.dial_hz();
        let sstv = || -> serde_json::Value { serde_json::from_slice(&api.api("sstv", &HashMap::new(), true).unwrap()).unwrap() };
        let tick = || {
            let mut station = api.inner.lock().unwrap();
            station.tick();
            (station.sstv.is_some(), station.radio.dial_hz())
        };
        assert!(sstv()["session"].is_null());
        assert_eq!(sstv()["ready"], true, "{}", sstv()["reason"]);
        assert!(!api.perform("sstvStart", Some("nope"), true).ok);
        assert!(!api.perform("sstvStart", Some("40m"), false).ok, "only from the station computer");
        assert!(api.perform("sstvStart", Some("40m"), true).ok);
        // Lower sideband is heard on a USB dial 3.5 kHz below.
        assert_eq!(tick(), (true, 7_167_500));
        assert_eq!(sstv()["session"]["phase"], "listening");
        {
            let station = api.inner.lock().unwrap();
            assert!(station.rx_locked() && !station.can_start());
            station.radio.ptt(true, 0.1, 0);
            assert!(!station.radio.transmitting());
            station.radio.set_dial(14_074_000);
            assert_eq!(station.radio.dial_hz(), 7_167_500, "the lease holds the dial");
        }
        for cmd in ["start", "callCQ", "tune", "autotune", "band", "mode", "scoutStart", "wsprStart", "testSound", "connect"] {
            assert!(!api.perform(cmd, Some("20m"), true).ok, "{cmd}");
        }
        // Another frequency, under the same lease.
        assert!(api.perform("sstvStart", Some("20m"), true).ok);
        assert_eq!(tick(), (true, 14_230_000));
        // A phone may stop it; stopping returns the radio to where it was.
        assert!(api.perform("sstvStop", None, false).ok);
        assert_eq!(tick(), (false, dial));
        assert!(!api.inner.lock().unwrap().rx_locked());
        // Privacy mode, Halt, sleep and a disconnect each end it.
        assert!(api.perform("sstvStart", Some("15m"), true).ok);
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert_eq!(tick(), (false, dial));
        assert!(!api.perform("sstvStart", Some("15m"), true).ok);
        assert!(api.sstv_image(&HashMap::from([("name".to_string(), "x.png".to_string())]), true).is_none());
        assert!(api.api("sstv", &HashMap::new(), true).is_some_and(|b| b.windows(14).any(|w| w == b"\"privacy\":true")));
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        assert!(api.perform("sstvStart", Some("15m"), true).ok);
        assert!(api.perform("halt", None, false).ok);
        assert_eq!(tick(), (false, dial));
        assert!(api.perform("sstvStart", Some("10m"), true).ok);
        api.inner.lock().unwrap().woke_from_sleep = true;
        assert_eq!(tick(), (false, dial));
        assert!(api.perform("sstvStart", Some("10m"), true).ok);
        assert!(api.perform("disconnect", None, true).ok);
        assert!(!tick().0);
        assert!(!api.perform("sstvStart", Some("10m"), true).ok, "needs a radio");
        assert!(api.perform("connect", None, true).ok);
        let mut station = api.inner.lock().unwrap();
        station.tick();
        if station.radio.dial_hz() != dial {
            station.radio.set_dial(dial);
        }
    }

    fn exercise_sstv_send(api: &crate::api::Api) {
        use crate::web::Handler;
        use qso_sstv::{test_card, Mode, Picture};
        let (dial, call) = {
            let station = api.inner.lock().unwrap();
            (station.radio.dial_hz(), station.s.my_call.clone())
        };
        assert!(api.perform("set", Some("myCall=K1ABC"), true).ok);
        let mode = Mode::Robot36;
        let card = Picture { mode, width: 320, height: 240, rgb: test_card(mode), rows: 240, complete: true, offset_hz: 0.0, slant_ppm: 0.0 };
        let png = card.png();
        let query = |mode: &str| HashMap::from([("mode".to_string(), mode.to_string())]);
        assert!(!api.sstv_picture(&query("MartinM1"), &png).ok, "the picture must be the mode's size");
        assert!(!api.sstv_picture(&query("Robot36"), b"not a png").ok);
        let uploaded = api.sstv_picture(&query("Robot36"), &png);
        assert!(uploaded.ok, "{}", uploaded.message);
        let request = |preset: &str, picture: &str| serde_json::json!({"preset": preset, "mode": "Robot36", "picture": picture.parse::<u64>().unwrap()}).to_string();
        let send = request("20m", &uploaded.message);
        assert!(!api.perform("sstvSend", Some(&send), false).ok, "only from the station computer");
        assert!(!api.perform("sstvSend", Some(&request("20m", "999")), true).ok, "a picture not confirmed");
        assert!(!api.perform("sstvSend", Some(&request("nope", &uploaded.message)), true).ok);
        // Highest Tx audio limits only where FT8 moves its audio: SSTV's tones are fixed (up to
        // 2400 Hz on lower sideband, where the VIS code's 1100 Hz is mirrored).
        for split in ["splitFakeIt=1", "splitFakeIt=0"] {
            assert!(api.perform("set", Some(split), true).ok);
            assert!(api.perform("set", Some("txMaxHz=1800"), true).ok);
            let sent = api.perform("sstvSend", Some(&request("40m", &uploaded.message)), true);
            assert!(sent.ok, "{split}: {}", sent.message);
            assert!(api.perform("sstvStop", None, true).ok);
            let station = api.inner.lock().unwrap();
            assert!(!station.sstv_sending() && !station.radio.transmitting());
            station.radio.set_dial(dial);
        }
        assert!(api.perform("set", Some("splitFakeIt=1"), true).ok);
        assert!(api.perform("set", Some("txMaxHz=2600"), true).ok);
        let tick = |shorten: bool| {
            let mut station = api.inner.lock().unwrap();
            if shorten {
                station.sstv_send_shorten();
            }
            station.tick();
            (station.sstv_sending(), station.radio.transmitting(), station.radio.dial_hz())
        };
        let wait = |what: &str, until: &dyn Fn((bool, bool, u64)) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let state = tick(false);
                if until(state) {
                    return state;
                }
                assert!(Instant::now() < deadline, "{what}: {state:?}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        // Listening first: the monitor pauses for the transmission, which keys on the dial.
        assert!(api.perform("sstvStart", Some("20m"), true).ok);
        tick(false);
        let sent = api.perform("sstvSend", Some(&send), true);
        assert!(sent.ok, "{}", sent.message);
        {
            let station = api.inner.lock().unwrap();
            assert!(station.sstv.is_none() && station.sstv_sending() && station.rx_locked() && !station.can_start());
        }
        for cmd in ["start", "callCQ", "tune", "band", "sstvStart", "wsprStart", "beaconStart"] {
            assert!(!api.perform(cmd, Some("20m"), true).ok, "{cmd}");
        }
        assert!(!api.perform("sstvSend", Some(&send), true).ok, "one at a time");
        let (_, _, keyed_on) = wait("keyed", &|(_, transmitting, _)| transmitting);
        assert_eq!(keyed_on, 14_230_000);
        let state: serde_json::Value = serde_json::from_slice(&api.api("state", &HashMap::new(), true).unwrap()).unwrap();
        assert_eq!(state["sstv"]["sending"]["phase"], "transmitting");
        assert_eq!(state["startWhy"], "Stop sending the SSTV picture before operating");
        // Halt Tx unkeys at once and returns the radio to where the monitor started.
        assert!(api.perform("halt", None, false).ok);
        let (sending, transmitting, back) = tick(false);
        assert!(!sending);
        wait("unkeyed", &|(_, transmitting, _)| !transmitting);
        assert!(!transmitting || back == dial || back == 14_230_000);
        assert_eq!(api.inner.lock().unwrap().radio.dial_hz(), dial);

        // Privacy mode stops a transmission too.
        assert!(api.perform("sstvSend", Some(&send), true).ok);
        wait("keyed", &|(_, transmitting, _)| transmitting);
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert!(!tick(false).0);
        let (_, _, left_on) = wait("unkeyed", &|(_, transmitting, _)| !transmitting);
        assert_eq!(left_on, 14_230_000, "a send without the monitor leaves the radio on the SSTV frequency");
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        api.inner.lock().unwrap().radio.set_dial(dial);

        // A whole transmission: saved as sent, then listening again.
        let sent_before = sent_pictures(api);
        assert!(api.perform("sstvStart", Some("20m"), true).ok);
        tick(false);
        assert!(api.perform("sstvSend", Some(&send), true).ok);
        tick(true);
        wait("sent", &|(sending, transmitting, _)| !sending && !transmitting);
        wait("listening again", &|_| api.inner.lock().unwrap().sstv.is_some());
        // The record is written in the background.
        let deadline = Instant::now() + Duration::from_secs(5);
        while sent_pictures(api) == sent_before && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(sent_pictures(api), sent_before + 1);
        assert!(api.perform("sstvStop", None, false).ok);
        assert_eq!(tick(false).2, dial, "back where the monitor first started");
        let mut station = api.inner.lock().unwrap();
        station.s.my_call = call;
        station.settings_dirty = true;
    }

    fn exercise_js8(api: &crate::api::Api) {
        use crate::web::Handler;
        let (dial, call) = {
            let station = api.inner.lock().unwrap();
            (station.radio.dial_hz(), station.s.my_call.clone())
        };
        assert!(api.perform("set", Some("myCall=K1ABC"), true).ok);
        let js8 = || -> serde_json::Value { serde_json::from_slice(&api.api("js8", &HashMap::new(), true).unwrap()).unwrap() };
        let tick = || {
            let mut station = api.inner.lock().unwrap();
            station.tick();
            (station.js8.is_some(), station.radio.transmitting(), station.radio.dial_hz())
        };
        let wait = |what: &str, seconds: u64, until: &dyn Fn((bool, bool, u64)) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(seconds);
            loop {
                let state = tick();
                if until(state) {
                    return;
                }
                assert!(Instant::now() < deadline, "{what}: {state:?} {}", js8()["sending"]);
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let send = |preset: &str, hz: i64, text: &str| {
            serde_json::json!({"preset": preset, "speed": "Turbo", "hz": hz, "to": "W9XYZ", "text": text}).to_string()
        };
        let auto = |preset: &str, reply: bool, heartbeat: u32| {
            serde_json::json!({"preset": preset, "speed": "Turbo", "hz": 1500, "reply": reply, "ack": false, "heartbeat": heartbeat, "info": "", "status": ""})
                .to_string()
        };
        assert!(js8()["session"].is_null());
        assert_eq!(js8()["ready"], true, "{}", js8()["reason"]);
        assert!(crate::awards::sync::idle(&api.inner.lock().unwrap()));
        assert!(!api.perform("js8Send", Some(&send("40m", 1500, "SNR?")), true).ok, "not listening");
        assert!(!api.perform("js8Start", Some("nope"), true).ok);
        assert!(!api.perform("js8Start", Some("40m"), false).ok, "only from the station computer");
        assert!(api.perform("js8Start", Some("40m"), true).ok);
        assert_eq!(tick(), (true, false, 7_078_000));
        assert_eq!(js8()["session"]["phase"], "listening");
        assert_eq!(js8()["session"]["auto"]["reply"], false, "nothing is sent by itself to begin with");
        {
            let station = api.inner.lock().unwrap();
            assert!(station.rx_locked() && !station.can_start() && !station.receiver_busy());
            assert!(!crate::awards::sync::idle(&station), "LoTW sync waits, as it does for WSPR and SSTV");
            station.radio.ptt(true, 0.1, 0);
            assert!(!station.radio.transmitting());
        }
        let state: serde_json::Value = serde_json::from_slice(&api.api("state", &HashMap::new(), true).unwrap()).unwrap();
        assert_eq!(state["startWhy"], "Stop JS8 before operating");
        for cmd in ["start", "callCQ", "tune", "autotune", "band", "mode", "scoutStart", "wsprStart", "sstvStart", "sstvSend", "testSound", "connect"] {
            assert!(!api.perform(cmd, Some("20m"), true).ok, "{cmd}");
        }
        // As it will go out.
        let q = |text: &str| HashMap::from([("text", text), ("to", "W9XYZ"), ("speed", "Turbo")].map(|(k, v)| (k.to_string(), v.to_string())));
        let preview: serde_json::Value = serde_json::from_slice(&api.api("js8-preview", &q("snr?"), true).unwrap()).unwrap();
        assert_eq!((preview["text"].as_str(), preview["frames"].as_u64()), (Some("K1ABC: W9XYZ SNR?"), Some(1)));
        assert!(api.api("js8-preview", &q("snr?"), false).is_none());

        // Refused: elsewhere, out of range, empty, too long, from the phone.
        for bad in [send("20m", 1500, "SNR?"), send("40m", 100, "SNR?"), send("40m", 3950, "SNR?"), send("40m", 1500, " "), send("40m", 1500, &"ABC ".repeat(400))] {
            assert!(!api.perform("js8Send", Some(&bad), true).ok, "{bad:.90}");
        }
        assert!(!api.perform("js8Send", Some(&send("40m", 1500, "SNR?")), false).ok);

        // A whole transmission, keyed on the dial, and listening again after it.
        let sent = api.perform("js8Send", Some(&send("40m", 1500, "SNR?")), true);
        assert!(sent.ok, "{}", sent.message);
        assert!(!api.perform("js8Send", Some(&send("40m", 1500, "SNR?")), true).ok, "one at a time");
        assert!(!api.perform("js8Start", Some("20m"), true).ok, "not while sending");
        api.inner.lock().unwrap().js8_send_shorten();
        wait("keyed", 10, &|(_, transmitting, hz)| transmitting && hz == 7_078_000);
        assert_eq!(js8()["sending"]["phase"], "transmitting");
        wait("listening again", 10, &|(on, transmitting, _)| on && !transmitting && js8()["session"]["phase"] == "listening" && js8()["send"]["ready"] == true);
        assert_eq!((js8()["messages"][0]["mine"].as_bool(), js8()["messages"][0]["state"].as_str()), (Some(true), Some("complete")));
        assert_eq!(js8()["messages"][0]["text"], "W9XYZ SNR?");
        api.inner.lock().unwrap().radio.ptt(true, 0.1, 0);
        assert!(!api.inner.lock().unwrap().radio.transmitting(), "the lease is held again");

        // Halt Tx from a phone unkeys, ends automatic sending and leaves JS8 listening.
        assert!(!api.perform("js8Auto", Some(&auto("40m", true, 5)), true).ok);
        assert!(!api.perform("js8Auto", Some(&auto("40m", true, 10)), false).ok);
        assert!(api.perform("js8Auto", Some(&auto("40m", true, 10)), true).ok);
        wait("a heartbeat", 3, &|_| js8()["sending"]["automatic"] == true);
        assert!(js8()["sending"]["text"].as_str().unwrap().starts_with("K1ABC: @HB HEARTBEAT"));
        api.inner.lock().unwrap().js8_send_shorten();
        wait("keyed", 10, &|(_, transmitting, _)| transmitting);
        assert!(api.perform("halt", None, false).ok);
        wait("unkeyed", 5, &|(on, transmitting, _)| on && !transmitting);
        assert!(js8()["sending"].is_null());
        assert_eq!((js8()["session"]["auto"]["reply"].as_bool(), js8()["session"]["auto"]["heartbeat"].as_u64()), (Some(false), Some(0)));
        wait("listening again", 5, &|_| js8()["send"]["ready"] == true);

        // An hour without anyone at the page.
        assert!(api.perform("js8Auto", Some(&auto("40m", true, 0)), true).ok);
        api.inner.lock().unwrap().js8_unattended();
        tick();
        assert_eq!(js8()["session"]["auto"]["reply"], false);
        assert!(api.inner.lock().unwrap().js8_waiting().is_empty());

        // Another frequency under the same lease, then back where the radio was.
        assert!(api.perform("js8Start", Some("20m"), true).ok);
        assert_eq!(tick(), (true, false, 14_078_000));
        let log = |call: &str, sent: &str| serde_json::json!({"call": call, "grid": "EN61", "sent": sent, "rcvd": "-12"}).to_string();
        assert!(!api.perform("js8Log", Some(&log("K1ABC", "-7")), true).ok, "ourselves");
        assert!(!api.perform("js8Log", Some(&log("W9XYZ", "599")), true).ok);
        let contacts = api.inner.lock().unwrap().qsos.len();
        assert!(api.perform("js8Log", Some(&log("W9XYZ", "-7")), true).ok);
        {
            let station = api.inner.lock().unwrap();
            assert_eq!(station.qsos.len(), contacts, "not among the FT8 and FT4 contacts");
            assert_eq!(station.session_qsos().count(), contacts + 1, "but in this session's");
        }
        assert!(api.perform("js8Stop", None, false).ok);
        assert_eq!(tick(), (false, false, dial));
        assert!(!api.inner.lock().unwrap().rx_locked());

        // Privacy mode, sleep and a disconnect each end it, sending or not.
        assert!(api.perform("js8Start", Some("30m"), true).ok);
        tick();
        assert!(api.perform("js8Send", Some(&send("30m", 1500, "HELLO")), true).ok);
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert_eq!(tick(), (false, false, dial));
        assert_eq!(js8()["privacy"], true);
        assert!(!api.perform("js8Start", Some("30m"), true).ok);
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        wait("ready", 5, &|_| js8()["ready"] == true);
        assert!(api.perform("js8Start", Some("30m"), true).ok);
        api.inner.lock().unwrap().woke_from_sleep = true;
        assert_eq!(tick(), (false, false, dial));
        assert!(api.perform("js8Start", Some("30m"), true).ok);
        assert!(api.perform("disconnect", None, true).ok);
        assert!(!tick().0);
        assert!(!api.perform("js8Start", Some("30m"), true).ok, "needs a radio");
        assert!(api.perform("connect", None, true).ok);
        let mut station = api.inner.lock().unwrap();
        station.tick();
        if station.radio.dial_hz() != dial {
            station.radio.set_dial(dial);
        }
        station.s.my_call = call;
        station.settings_dirty = true;
    }

    /// Switching automatic sending off, and what is still answered.
    fn exercise_js8_automatic(api: &crate::api::Api) {
        use crate::web::Handler;
        use qso_js8::Speed;
        let call = std::mem::replace(&mut api.inner.lock().unwrap().s.my_call, "K1ABC".into());
        let js8 = || -> serde_json::Value { serde_json::from_slice(&api.api("js8", &HashMap::new(), true).unwrap()).unwrap() };
        let tick = || api.inner.lock().unwrap().tick();
        let ready = || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while js8()["send"]["ready"] != true {
                assert!(Instant::now() < deadline, "{}", js8()["send"]);
                std::thread::sleep(Duration::from_millis(20));
                tick();
            }
        };
        let auto = |hz: i64, speed: &str, reply: bool, ack: bool| {
            let request = serde_json::json!({"preset": "40m", "speed": speed, "hz": hz, "reply": reply, "ack": ack, "heartbeat": 0, "info": "", "status": ""});
            api.perform("js8Auto", Some(&request.to_string()), true).ok
        };
        let now = || qso_common::now() as i64;
        let hear = |from: &str, text: &str, speed: Speed, start: i64| {
            crate::js8::hear(&api.inner.lock().unwrap().js8_monitor, "K1ABC", from, text, speed, start);
        };
        let switches = || (js8()["session"]["auto"]["reply"] == true, js8()["session"]["auto"]["ack"] == true);
        assert!(api.perform("js8Start", Some("40m"), true).ok);
        ready();

        // Off works whatever the page's offset is; switching on needs a good one.
        assert!(auto(1500, "Normal", true, true));
        assert!(!auto(2500, "Turbo", true, true));
        assert!(auto(2500, "Turbo", true, false) && switches() == (true, false));
        assert!(!auto(2500, "Turbo", true, true));
        assert!(auto(2500, "Turbo", false, false) && switches() == (false, false));

        // A Turbo question to a station too high for Turbo: answered as high as fits.
        assert!(auto(2500, "Normal", true, true));
        hear("W9XYZ", "K1ABC SNR?", Speed::Turbo, now());
        tick();
        assert_eq!((js8()["sending"]["speed"].as_str(), js8()["sending"]["hz"].as_i64()), (Some("Turbo"), Some(2440)));
        assert_eq!(switches(), (true, true));

        // Answers off drops the one waiting for its period.
        assert!(auto(2500, "Normal", false, true));
        assert!(js8()["sending"].is_null());
        ready();
        for from in ["W9XYZ", "KD0TST", "N1TST"] {
            hear(from, "HB EN61", Speed::Normal, now());
        }
        tick();
        assert_eq!(js8()["sending"]["automatic"], true);
        assert_eq!(api.inner.lock().unwrap().js8_waiting().len(), 2);
        assert!(auto(1500, "Normal", true, false));
        assert!(js8()["sending"].is_null() && api.inner.lock().unwrap().js8_waiting().is_empty());
        ready();

        // Off just after an answer went out whole: it's still among the messages sent.
        hear("W9XYZ", "K1ABC SNR?", Speed::Turbo, now());
        tick();
        assert_eq!(js8()["sending"]["automatic"], true);
        api.inner.lock().unwrap().js8_send_shorten();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !api.inner.lock().unwrap().js8_went_out() {
            assert!(Instant::now() < deadline, "{}", js8()["sending"]);
            std::thread::sleep(Duration::from_millis(20));
            // The radio is unkeyed 0.35 s after the audio, between two ticks.
            if js8()["sending"]["ends"].as_f64().is_none_or(|ends| qso_common::now() < ends + 0.1) {
                tick();
            }
        }
        let mine = || js8()["messages"].as_array().unwrap().iter().filter(|m| m["mine"] == true && m["state"] == "complete").count();
        let before = mine();
        assert!(auto(1500, "Normal", false, false));
        tick();
        assert_eq!(mine(), before + 1);
        ready();
        assert!(auto(1500, "Normal", true, false));

        // Too old to answer.
        hear("W9XYZ", "K1ABC SNR?", Speed::Turbo, now() - 280);
        tick();
        assert!(js8()["sending"].is_null());
        assert!(api.perform("js8Stop", None, true).ok);
        tick();
        api.inner.lock().unwrap().s.my_call = call;
    }

    /// Between a picture sent and listening again, a real radio needs a moment to report its dial.
    #[test]
    fn the_wait_to_listen_again_after_a_picture_keeps_the_radio() {
        use crate::web::Handler;
        if !in_simulated_child("core::tests::the_wait_to_listen_again_after_a_picture_keeps_the_radio") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let preset = crate::sstv::Preset::find("20m").unwrap();
        let pend = |from: u64| {
            let mut station = api.inner.lock().unwrap();
            station.radio.set_dial(preset.dial());
            station.sstv_resume = Some(crate::sstv::Resume { preset, sent_on: preset.dial(), from_hz: from, until: Instant::now() + Duration::from_secs(10) });
        };
        let dial = || api.inner.lock().unwrap().radio.dial_hz();
        pend(7_074_000);
        for cmd in ["start", "callCQ", "tune", "band", "wsprStart", "js8Start"] {
            assert!(!api.perform(cmd, Some("40m"), true).ok, "{cmd}");
        }
        assert_eq!((dial(), api_json(&api, "sstv")["session"]["phase"].as_str()), (preset.dial(), Some("moving")));
        // Stop, and sleeping, go back to the first dial and don't listen again.
        assert!(api.perform("sstvStop", None, true).ok);
        assert_eq!(dial(), 7_074_000);
        pend(7_074_000);
        {
            let mut station = api.inner.lock().unwrap();
            station.woke_from_sleep = true;
            station.tick();
            station.tick();
            assert!(!station.sstv_active());
        }
        assert_eq!(dial(), 7_074_000);
        // Another frequency chosen meanwhile: the dial is still where the picture was sent.
        let forty = crate::sstv::Preset::find("40m").unwrap();
        for from in [7_074_000, forty.dial()] {
            pend(from);
            assert!(api.perform("sstvStart", Some("40m"), true).ok);
            assert_eq!(dial(), preset.dial());
            assert!(api.perform("sstvStop", None, true).ok);
            assert_eq!(dial(), from);
        }
        // Another picture keeps the way back.
        pend(7_074_000);
        let mode = qso_sstv::Mode::Robot36;
        let png = qso_sstv::Picture { mode, width: 320, height: 240, rgb: qso_sstv::test_card(mode), rows: 240, complete: true, offset_hz: 0.0, slant_ppm: 0.0 }.png();
        let sent = api.sstv_picture(&HashMap::from([("mode".to_string(), "Robot36".to_string())]), &png);
        let request = serde_json::json!({"preset": "20m", "mode": "Robot36", "picture": sent.message.parse::<u64>().unwrap()}).to_string();
        let sent = api.perform("sstvSend", Some(&request), true);
        assert!(sent.ok, "{}", sent.message);
        assert!(api.perform("sstvStop", None, true).ok);
        assert_eq!(dial(), 7_074_000);
    }

    fn sent_pictures(api: &crate::api::Api) -> usize {
        use crate::web::Handler;
        let sstv: serde_json::Value = serde_json::from_slice(&api.api("sstv", &HashMap::new(), true).unwrap()).unwrap();
        sstv["pictures"].as_array().unwrap().iter().filter(|p| p["sent"] == true).count()
    }

    fn exercise_retired_ft2_controls(api: &crate::api::Api) {
        use crate::web::Handler;
        let dial = api.inner.lock().unwrap().radio.dial_hz();
        let hz = dial.to_string();
        // A stale browser must not create a hidden session or change the active mode.
        for local in [true, false] {
            assert!(!api.perform("ft2Start", Some(&hz), local).ok);
            assert!(!api.perform("ft2Stop", None, local).ok);
            assert!(!api.perform("mode", Some("ft2rx"), local).ok);
        }
        let station = api.inner.lock().unwrap();
        assert_eq!(station.radio.dial_hz(), dial);
        assert!(!station.running && !station.tx_queued() && !station.radio.transmitting());
    }

    fn exercise_external_rx(api: &crate::api::Api) {
        use crate::external_rx::{tests::FT2_DECODE, ExternalRx};
        use crate::web::Handler;
        use std::net::{Ipv4Addr, UdpSocket};

        let get = |name| -> serde_json::Value {
            serde_json::from_slice(&api.api(name, &HashMap::new(), true).unwrap()).unwrap()
        };
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        let original_mode = get("state")["mode"].clone();
        let receiver = ExternalRx::bind(0).unwrap();
        let port = receiver.port;
        api.inner.lock().unwrap().external_rx = Some(receiver);
        let sender = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        sender.send_to(FT2_DECODE, (Ipv4Addr::LOCALHOST, port)).unwrap();
        let until = Instant::now() + Duration::from_secs(1);
        loop {
            api.inner.lock().unwrap().tick();
            if get("state")["versions"]["externalDecodes"] == 1 || Instant::now() >= until {
                break;
            }
            std::thread::yield_now();
        }
        let snapshot = get("externalDecodes");
        assert_eq!(snapshot["port"], port);
        assert_eq!(snapshot["rows"][0]["mode"], "FT2");
        assert_eq!(snapshot["rows"][0]["offAir"], true);
        assert_eq!(snapshot["rows"][0]["message"], "CQ K1ABC FN42");
        assert!(get("decodes")["rows"].as_array().unwrap().is_empty());
        let state = get("state");
        assert_eq!(state["mode"], original_mode);
        assert_eq!(state["running"], false);
        assert_eq!(state["transmitting"], false);

        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert!(get("externalDecodes")["rows"].as_array().unwrap().is_empty());
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        assert!(get("externalDecodes")["rows"].as_array().unwrap().is_empty());
    }

    // Run inside the existing isolated child, using its real logger, simulated rig and API.
    fn exercise_goals(api: &crate::api::Api, jobs: &Receiver<Job>) {
        use crate::web::Handler;
        use serde_json::{json, Value};
        let get = |name: &str| -> Value {
            serde_json::from_slice(&api.api(name, &HashMap::new(), true).unwrap()).unwrap()
        };
        let post = |name: &str, payload: &Value, local| api.perform(name, Some(&payload.to_string()), local);
        for setting in ["privacyMode=0", "myCall=K1ABC", "myGrid=FN42"] {
            assert!(api.perform("set", Some(setting), true).ok);
        }
        assert!(api.perform("connect", None, true).ok);
        let d = {
            let mut me = api.inner.lock().unwrap();
            me.set_manual_control(false);
            me.set_op_mode(OpMode::Hunt);
            let mode = me.mode();
            let d = Decode::new(mode.slot(qso_common::now()), mode, -17, 0., 1234, "CQ JA1ABC PM95", me.dial_hz());
            me.ingest(std::slice::from_ref(&d));
            d
        };
        let mut draft = json!({
            "expectedRevision": get("goals")["revision"], "id": null, "label":"Tokyo test", "kind":"grid",
            "targets":["pm95aa"], "count":1, "bands":[d.band()], "modes":[d.mode.name()],
            "completion":"watch", "notify":true, "expiresUtc": null
        });
        let preview = post("goalPreview", &draft, true);
        assert!(preview.ok && preview.message.contains("1 matching"), "{}", preview.message);
        assert!(get("goals")["items"].as_array().unwrap().is_empty());
        assert!(!post("goalSave", &draft, false).ok);
        assert!(post("goalSave", &draft, true).ok);
        assert!(!post("goalSave", &draft, true).ok);
        assert_eq!(get("state")["cqs"][0]["goalReason"], "Watching · PM95");
        assert_eq!(get("roster")["entries"][0]["goalGrid"], "PM95");
        assert_eq!(get("map")["heard"][0]["goalReason"], "Watching · PM95");
        let choice = || json!({"id": "g1", "expectedRevision": get("goals")["revision"]});
        let prefer = || {
            let mut p = choice();
            p["enabled"] = true.into();
            assert!(!post("goalPreference", &p, false).ok);
            let result = post("goalPreference", &p, true);
            assert!(result.ok, "{}", result.message);
        };
        assert!(api.inner.lock().unwrap().context().goal_match.is_none());
        prefer();
        {
            let mut me = api.inner.lock().unwrap();
            assert!(!me.running && !me.tx_queued() && !me.radio.transmitting());
            let matches = me.context().goal_match.unwrap();
            assert!(matches(&d, "JA1ABC", Some("PM95")));
            assert!(!matches(&Decode { ap: 1, ..d.clone() }, "JA1ABC", Some("PM95")));
            me.stop();
            assert!(me.context().goal_match.is_none());
        }
        prefer();
        assert!(post("goalPause", &choice(), false).ok);
        assert!(get("state")["goal"].is_null());
        assert!(post("goalActivate", &choice(), false).ok);
        assert_eq!(get("goals")["prefer"], false);
        prefer();
        {
            let mut me = api.inner.lock().unwrap();
            me.goals = crate::goals::Goals::open(&files::support_dir(), &me.s, &me.cty);
        }
        assert_eq!(get("goals")["prefer"], false);
        assert_eq!(get("goals")["selectedId"], "g1");
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert!(get("goals")["items"].as_array().unwrap().is_empty());
        assert!(get("state")["goal"].is_null());
        assert_eq!(get("roster")["entries"][0]["goalReason"], "");
        assert!(!post("goalDelete", &choice(), true).ok);
        assert!(api.perform("set", Some("privacyMode=0"), true).ok);
        let stale = choice();
        assert!(api.perform("set", Some("myGrid=FN43"), true).ok);
        assert!(!post("goalActivate", &stale, true).ok);
        assert_eq!(get("state")["goal"]["available"], false);
        assert!(api.perform("set", Some("myGrid=FN42"), true).ok);
        draft["expectedRevision"] = get("goals")["revision"].clone();
        draft["id"] = "g1".into();
        draft["completion"] = "worked".into();
        assert!(post("goalSave", &draft, true).ok);
        let wait_for = |key: &str| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while get("state")["goal"][key] != true {
                let job = jobs.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).unwrap();
                job(&mut api.inner.lock().unwrap());
            }
        };
        wait_for("available");
        prefer();
        let now = qso_common::now();
        api.inner.lock().unwrap().log_qso(QsoRecord {
            call: "JA1ABC".into(), grid: "PM95".into(), sent: "-17".into(), rcvd: "-10".into(),
            start: now - 60., end: now, band: d.band(), mode: d.mode, dial_hz: d.dial_hz,
            tx_freq: 1000, manual: true, answered_cq: false,
        });
        assert_eq!(get("state")["goal"]["status"], "Logged · Saving");
        wait_for("complete");
        assert_eq!(get("goals")["prefer"], false);
        assert_eq!(get("state")["goal"]["notice"], "Goal complete");
        assert_eq!(get("roster")["entries"][0]["goalReason"], "");
        assert!(!post("goalDelete", &choice(), false).ok);
        assert!(post("goalDelete", &choice(), true).ok);
        assert!(get("goals")["items"].as_array().unwrap().is_empty());
    }

    fn exercise_awards(api: &crate::api::Api, jobs: &Receiver<Job>) {
        use crate::web::Handler;
        use qso_common::adif;
        use serde_json::{json, Value};
        let get = |name: &str, pairs: &[(&str, &str)], local| -> Value {
            let q = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            serde_json::from_slice(&api.api(name, &q, local).unwrap()).unwrap()
        };
        let awards = || get("awards", &[], true);
        let wait = |check: &dyn Fn() -> bool| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(8);
            while !check() {
                let job = jobs.recv_timeout(until.saturating_duration_since(std::time::Instant::now())).unwrap();
                job(&mut api.inner.lock().unwrap());
            }
        };

        let local_log = files::log_path();
        let bits = std::fs::read(&local_log).unwrap();
        let upload_queue = files::support_dir().join("lotw_queue.json");
        std::fs::write(&upload_queue, b"[]").unwrap();
        let upload_bits = std::fs::read(&upload_queue).unwrap();
        let imports = files::support_dir().join("imports");
        std::fs::create_dir_all(&imports).unwrap();
        let path = imports.join("lotw.adi");
        let qso = adif::parse_strict(&bits).pop().unwrap();
        let mut fields: Vec<_> = qso.iter().map(|(key, value)| (key.as_str(), value.clone())).collect();
        fields.retain(|(key, _)| *key != "lotw_qsl_rcvd" && *key != "qsl_rcvd");
        fields.push(("qsl_rcvd", "Y".into()));
        let report = format!("<programid:4>LoTW <app_lotw_numrec:1>1 <eoh>\n{}", adif::record(&fields));
        std::fs::write(&path, &report).unwrap();
        assert!(!api.perform("awardPreviewImport", None, false).ok);
        assert!(!api.perform("awardDownload", Some("{}"), true).ok);
        assert_eq!(awards()["downloadEnabled"], false);

        let preview = || {
            let result = api.perform("awardPreviewImport", None, true);
            assert!(result.ok, "{}", result.message);
            let p = awards()["preview"].clone();
            assert!(p["id"].is_string());
            assert!(get("awards", &[], false)["preview"].is_null());
            p
        };
        let apply = |p: &Value, local| {
            api.perform("awardApplyImport", Some(&json!({"id": p["id"], "revision": p["revision"]}).to_string()), local)
        };
        assert!(get("awards", &[], false)["sync"].is_null());
        assert!(!api.perform("awardSync", Some("{}"), true).ok);
        for action in ["awardSync", "awardAuto", "awardForget"] {
            assert!(!api.perform(action, Some("{}"), false).ok);
        }
        let excluded = HashMap::from([("exclusions".to_owned(), "1".to_owned())]);
        assert!(api.api("awards", &excluded, false).is_none());
        assert!(get("awards", &[("exclusions", "1")], true)["entries"].is_array());
        let stale = preview();
        assert_eq!(stale["matched"], 1);
        assert!(!apply(&stale, false).ok);
        std::fs::write(&path, format!("{report}\n")).unwrap();
        assert!(!apply(&stale, true).ok, "a changed import file invalidates the preview");
        assert!(!files::support_dir().join("confirmations-v1.json").exists());

        let current = preview();
        let draft = json!({
            "expectedRevision":get("goals", &[], true)["revision"], "id":null, "label":"Tokyo confirmations",
            "kind":"grid", "targets":["PM95"], "count":1, "bands":[qso["band"]], "modes":[qso["mode"]],
            "completion":"confirmed", "notify":true, "expiresUtc":null,
        });
        let saved = api.perform("goalSave", Some(&draft.to_string()), true);
        assert!(saved.ok, "{}", saved.message);
        let applied = apply(&current, true);
        assert!(applied.ok, "{}", applied.message);
        assert!(!apply(&current, true).ok);
        wait(&|| awards()["hasConfirmations"] == true && get("state", &[], true)["goal"]["complete"] == true);
        let details = get("awards", &[("program", "grid"), ("unit", "PM95")], true);
        assert_eq!(details["contacts"][0]["confirmed"], true);
        assert_eq!(details["contacts"][0]["confirmationSources"], json!(["LoTW report"]));
        let log = get("log", &[("scope", "all")], true);
        let entry = |call: &str| log["entries"].as_array().unwrap().iter().find(|e| e["call"] == call).unwrap_or_else(|| panic!("{call}: {log}"));
        assert_eq!(entry("JA1ABC")["confirmed"], true);
        assert_eq!(entry("W9XYZ")["mode"], "JS8", "logged by exercise_js8");
        assert_eq!(get("state", &[], true)["lotwNotice"]["confirmations"], 1);
        assert!(get("state", &[], false)["lotwNotice"].is_null());
        assert_eq!(awards()["totals"]["confirmed"], 1);
        assert_eq!(preview()["unchanged"], 1);
        assert_eq!(std::fs::read(&local_log).unwrap(), bits);
        assert_eq!(std::fs::read(&upload_queue).unwrap(), upload_bits);

        {
            let mut me = api.inner.lock().unwrap();
            me.awards = crate::awards::Awards::open(&files::support_dir());
            me.reload_log();
        }
        wait(&|| api.inner.lock().unwrap().awards.stamp.is_some());
        assert_eq!(get("awards", &[("program", "grid"), ("unit", "PM95")], true)["contacts"][0]["confirmed"], true);
        crate::awards::sync::tests::exercise(&api.inner, &report, jobs);
        assert_eq!(std::fs::read(&local_log).unwrap(), bits);
        assert_eq!(std::fs::read(&upload_queue).unwrap(), upload_bits);
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert!(api.api("awards", &excluded, true).is_none());
        assert!(get("state", &[], true)["lotwNotice"].is_null());
        assert_eq!(awards()["hidden"], true);
        assert!(get("awards", &[("program", "grid"), ("unit", "PM95")], false)["contacts"].as_array().unwrap().is_empty());
        assert!(get("log", &[("scope", "all")], true)["entries"][0]["confirmed"].is_null());
        assert!(!api.perform("awardPreviewImport", None, true).ok);
    }
    #[test]
    fn catalog_actions_and_results_are_local_and_respect_privacy() {
        if !in_simulated_child("core::tests::catalog_actions_and_results_are_local_and_respect_privacy") {
            return;
        }
        use crate::web::Handler;
        let (jobs, _jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.web_enabled = true;
        settings.privacy_mode = false;
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        station.catalog = Some(Arc::new(crate::catalog::Store::open(files::support_dir())));
        let connected = station.radio_connected();
        let diagnostics = station.diagnostics.clone();
        let api = crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics };
        let query = HashMap::new();
        let input = r#"{"program":"sota","reference":"W1/HA-001","latitude":45.5,"longitude":-70.0}"#;
        assert!(api.api("catalog", &query, false).is_none());
        assert!(!api.perform("catalogSave", Some(input), false).ok);
        assert!(api.perform("catalogSave", Some(input), true).ok);
        let view: serde_json::Value = serde_json::from_slice(&api.api("catalog", &query, true).unwrap()).unwrap();
        assert_eq!(view["items"][0]["reference"], "W1/HA-001");
        assert!(api.perform("set", Some("privacyMode=1"), true).ok);
        assert!(api.api("catalog", &query, true).is_none());
        assert!(!api.perform("catalogSave", Some(input), true).ok);
        let station = api.inner.lock().unwrap();
        assert_eq!(station.radio_connected(), connected);
        assert!(!station.tx_queued());
    }

    #[test]
    fn pending_key_cannot_cross_a_radio_reconnect() {
        if !in_simulated_child("core::tests::pending_key_cannot_cross_a_radio_reconnect") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (settings, origin) = Settings::load();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        let slot = station.mode().slot(qso_common::now()) + 2;
        station.schedule(TxPlan { slot, message: "CQ K1ABC FN42".into(), kind: TxKind::Cq, call: None });
        let pending = station.pending.last().unwrap();
        let (on, off) = (pending.on.clone(), pending.off.clone());
        // The CAT worker can change the link before the station's next tick.
        station.radio.disconnect();
        station.radio.connect(&station.s.rig_config());
        assert!(station.radio_connected());
        on.perform();
        assert!(!station.radio.transmitting());
        assert!(off.is_cancelled());
        while let Ok(job) = jobs_rx.try_recv() {
            job(&mut station);
        }
        assert!(!station.is_tx_slot(slot));
        assert!(station.last_tx_at.is_none());
    }

    #[test]
    fn beacon_requires_local_confirmation_and_halts_on_station_interlocks() {
        if !in_simulated_child("core::tests::beacon_requires_local_confirmation_and_halts_on_station_interlocks") {
            return;
        }
        use crate::web::Handler;
        let (jobs, _jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42ab".into();
        settings.web_enabled = true;
        settings.privacy_mode = false;
        let station = Inner::new(settings, origin, jobs, decode_tx);
        let dial = 14_095_600;
        station.radio.set_dial(dial);
        let diagnostics = station.diagnostics.clone();
        let api = crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics };
        let request = r#"{"dialHz":14095600,"call":"K1ABC","grid":"FN42","hz":1500,"dbm":20,"percent":25,"periods":2}"#;
        assert!(!api.perform("beaconStart", Some(request), false).ok);
        let wrong_dial = request.replace("14095600", "14095601");
        assert!(!api.perform("beaconStart", Some(&wrong_dial), true).ok);
        let wrong_call = request.replace("K1ABC", "K9ABC");
        assert!(!api.perform("beaconStart", Some(&wrong_call), true).ok);
        let wrong_grid = request.replace("FN42", "FN43");
        assert!(!api.perform("beaconStart", Some(&wrong_grid), true).ok);
        let start = || {
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                let result = api.perform("beaconStart", Some(request), true);
                if result.ok || !result.message.contains("completing earlier work") || Instant::now() >= until {
                    assert!(result.ok, "{}", result.message);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        start();
        assert!(!api.perform("beaconStart", Some(request), true).ok);
        for action in ["start", "callCQ", "callStation", "tune", "autotune", "mode", "scoutStart", "band", "testSound", "connect"] {
            assert!(!api.perform(action, None, true).ok, "{action}");
        }
        assert!(!api.perform("set", Some("txDelay=0.1"), true).ok);
        assert!(api.perform("halt", None, false).ok);
        assert!(api.inner.lock().unwrap().beacon.is_none());

        start();
        assert!(!api.perform("beaconStop", Some("bad value"), false).ok);
        assert!(api.perform("beaconStop", None, false).ok);

        // Drive only the receive side with synthetic UTC. Never arm a PTT timer.
        start();
        {
            let mut station = api.inner.lock().unwrap();
            let start = station.beacon_state()["start"].as_i64().unwrap();
            let mut now = qso_common::now();
            let wave = qso_ftx::wspr::encode("W9XYZ", "EN50", 23, 1490.0, 12_000.0).unwrap();
            let mut samples = vec![0.0; 120 * 12_000];
            samples[12_000..12_000 + wave.len()].copy_from_slice(&wave);
            for utc in [start, start + 120] {
                station.rx.inject(12_000, utc as f64, &samples);
                while now < (utc + 120) as f64 {
                    now = (now + 2.0).min((utc + 120) as f64);
                    station.wspr_tick(now);
                }
                if utc == start {
                    assert!(station.wspr_rows.is_empty());
                    assert!(station.beacon.is_some());
                }
            }
            // Flush the resampler past the last slot and advance through the input grace period.
            station.rx.inject(12_000, (start + 240) as f64, &[0.001; 12_000]);
            now += 0.6;
            let deadline = Instant::now() + Duration::from_secs(15);
            while station.beacon.is_some() {
                assert!(Instant::now() < deadline, "last receive period did not finish");
                std::thread::sleep(Duration::from_millis(5));
                station.wspr_tick(now);
            }
            assert!(station.wspr.is_none());
            assert_eq!(station.wspr_rows.len(), 1);
            assert_eq!(station.wspr_rows[0].utc, start + 120);
            assert_eq!(station.wspr_rows[0].call, "W9XYZ");
            assert!(station.qsos.is_empty());
        }

        for interlock in ["dial", "reconnect", "sleep", "swr", "disconnect", "stop", "privacy"] {
            start();
            match interlock {
                "dial" => {
                    let mut station = api.inner.lock().unwrap();
                    station.radio.set_dial(dial + 1);
                    station.beacon_tick(qso_common::now());
                    station.radio.set_dial(dial);
                }
                "reconnect" => {
                    let mut station = api.inner.lock().unwrap();
                    station.radio.disconnect();
                    station.radio.connect(&station.s.rig_config());
                    station.radio.set_dial(dial);
                    station.beacon_tick(qso_common::now());
                }
                "sleep" => {
                    let mut station = api.inner.lock().unwrap();
                    station.woke_from_sleep = true;
                    station.tick();
                }
                "swr" => {
                    let mut station = api.inner.lock().unwrap();
                    station.trip_swr(6.0, 3.0);
                    station.swr_alert = None;
                }
                "disconnect" => {
                    assert!(api.perform("disconnect", None, true).ok);
                    let mut station = api.inner.lock().unwrap();
                    station.connect_radio();
                    station.radio.set_dial(dial);
                }
                "stop" => assert!(api.perform("beaconStop", None, true).ok),
                "privacy" => assert!(api.perform("set", Some("privacyMode=1"), true).ok),
                _ => unreachable!(),
            }
            let station = api.inner.lock().unwrap();
            assert!(station.beacon.is_none());
            assert!(!station.radio.transmitting() && !station.tx_queued());
            assert!(station.rows.is_empty() && station.qsos.is_empty());
        }
    }

    #[test]
    fn output_loss_and_sleep_cancel_pending_transmissions() {
        if !in_simulated_child("core::tests::output_loss_and_sleep_cancel_pending_transmissions") {
            return;
        }
        let (jobs, _jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (settings, origin) = Settings::load();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        for slept in [false, true] {
            let slot = station.mode().slot(qso_common::now()) + 2;
            station.schedule(TxPlan { slot, message: "CQ K1ABC FN42".into(), kind: TxKind::Cq, call: None });
            let pending = station.pending.last().unwrap();
            let (on, off) = (pending.on.clone(), pending.off.clone());
            if slept {
                station.woke_from_sleep = true;
                station.tick();
            } else {
                // The dry run's closed output stands in for a removed USB device.
                station.check_tx_output();
            }
            assert!(on.is_cancelled() && off.is_cancelled());
            on.perform();
            assert!(!station.radio.transmitting());
            assert!(!station.tx_queued());
            assert!(!station.is_tx_slot(slot));
        }
        // Wait for both queued releases before starting the next simulated operation.
        let (done, released) = mpsc::channel();
        timer::run_soon(move || done.send(()).unwrap());
        released.recv_timeout(Duration::from_secs(2)).unwrap();
        station.start_tune();
        assert!(station.radio.transmitting());
        station.check_tx_output();
        assert!(!station.tuning && !station.radio.transmitting());
        assert!(station.notice.as_deref().unwrap().contains("Tx audio output"));
    }

    #[test]
    fn super_hound_completes_one_ft8_contact_on_the_original_offset() {
        if !in_simulated_child("core::tests::super_hound_completes_one_ft8_contact_on_the_original_offset") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.mode = "FT8".into();
        settings.tx_freq = 700;
        settings.auto_clear_freq = true;
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        let dial = station.dial_hz();
        assert!(station.super_hound_enable(Some(dial + 1)).is_err());
        assert!(station.super_hound_enable(Some(dial)).is_ok());
        assert!(!station.web_perform("start", None).ok);
        assert!(!station.web_perform("callCQ", None).ok);
        assert!(!station.web_perform("txFreq", Some("1600")).ok);
        assert!(station.super_hound_call(Some(12345), qso_common::now()).is_err());

        let mode = FtxMode::Ft8;
        // Put the slots ahead of wall clock time. Drive the existing timing work items
        // explicitly on the simulated radio and use a slot-relative receive clock.
        let base = (mode.slot(qso_common::now()) + 4) & !1;
        let period = |slot| Period {
            receiver: station.receive_identity(), epoch: station.receive_epoch(),
            slot, excluded: None, scout: None,
        };
        let (cq, unrelated, report, early, wrong, ack) = (
            period(base), period(base + 2), period(base + 4), period(base + 6),
            period(base + 8), period(base + 10),
        );
        let at = |slot| mode.start_of_slot(slot) + 14.0;
        let raw = |text: &str| qso_ftx::Raw { text: text.into(), snr: -11, dt: 0.1, freq: 750, ap: 0 };
        assert_eq!(station.super_hound_receive(cq, &[raw("TXT CQ K8R AP09")], at(cq.slot)), vec![None]);
        assert_eq!(station.super_hound_receive(cq, &[raw("<...> K8R -05")], at(cq.slot)), vec![None]);
        let wrong_dial = Period { receiver: ReceiveIdentity { dial: dial + 1, ..cq.receiver }, ..cq };
        assert_eq!(station.super_hound_receive(wrong_dial, &[raw("CQ K8R AP09")], at(cq.slot)), vec![None]);
        let id = station.super_hound_receive(cq, &[raw("CQ K8R AP09")], at(cq.slot))[0].unwrap();
        assert!(station.super_hound_call(Some(id), at(cq.slot) + 50.0).is_err());
        // A late click is deliberate but cannot start a transmission from the old slot.
        assert!(station.super_hound_call(Some(id), at(cq.slot) + 9.0).is_ok());
        assert!(station.pending.is_empty());

        let run_tx = |me: &mut Inner, slot, message| {
            assert_eq!(me.sent_in_slot.get(&slot), Some(&(String::from(message), 700)));
            assert_eq!(slot % 2, 1);
            let pending = me.pending.last().unwrap();
            let (on, off) = (pending.on.clone(), pending.off.clone());
            on.perform();
            assert!(me.radio.transmitting());
            off.perform();
            assert!(!me.radio.transmitting());
            while let Ok(job) = jobs_rx.try_recv() {
                job(me);
            }
        };

        station.super_hound_receive(unrelated, &[raw("K1ABC K9ABC -04")], at(unrelated.slot));
        assert!(station.pending.is_empty());
        station.super_hound_receive(report, &[raw("CQ K8R AP09")], at(report.slot));
        run_tx(&mut station, report.slot + 1, "K8R K1ABC FN42");

        // Ordinary FT8, ALL.TXT and UDP activity do not enter the local SuperFox decoder path.
        // Even a matching ordinary FT8 report must not advance this contact.
        let forged = Decode::new(early.slot, mode, -10, 0.1, 750, "K1ABC K8R -06", dial);
        station.run_engine(early.slot, vec![forged], true);
        assert!(!station.sent_in_slot.contains_key(&(early.slot + 1)));
        station.super_hound_receive(early, &[
            raw("K1ABC K8R RR73"), raw("K2ABC K8R -07"), raw("K1ABC K8R -05"),
        ], at(early.slot));
        assert!(station.qsos.is_empty());
        run_tx(&mut station, early.slot + 1, "K8R K1ABC R-11");

        station.super_hound_receive(wrong, &[
            raw("K1ABC K8R/P RR73"), raw("K2ABC K8R RR73"),
        ], at(wrong.slot));
        assert!(station.qsos.is_empty());
        station.super_hound_receive(ack, &[raw("K1ABC K8R RR73")], at(ack.slot));
        station.super_hound_receive(ack, &[raw("K1ABC K8R RR73")], at(ack.slot));
        assert!(!station.running && station.super_hound.is_none());
        assert_eq!(station.qsos.len(), 1);
        let q = &station.qsos[0];
        assert_eq!((q.call.as_str(), q.grid.as_str(), q.sent.as_str(), q.rcvd.as_str()), ("K8R", "AP09", "-11", "-05"));
        assert_eq!((q.mode, q.dial_hz, q.tx_freq), (mode, dial, 700));
        assert!(q.manual && q.answered_cq);
        station.local_log.as_ref().unwrap().flush();
        let records = adif::parse(&std::fs::read(files::log_path()).unwrap());
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!((&record["call"][..], &record["mode"][..], &record["rst_sent"][..],
            &record["rst_rcvd"][..]), ("K8R", "FT8", "-11", "-05"));
        assert_eq!(record["freq"], format!("{:.6}", (dial + 700) as f64 / 1e6));
    }

    #[test]
    fn super_hound_halts_on_a_dial_change_before_keying() {
        if !in_simulated_child("core::tests::super_hound_halts_on_a_dial_change_before_keying") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.mode = "FT8".into();
        settings.tx_freq = 1_300;
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        let dial = station.dial_hz();
        assert!(station.super_hound_enable(Some(dial)).is_ok());
        let mode = FtxMode::Ft8;
        let slot = (mode.slot(qso_common::now()) + 4) & !1;
        let period = Period { receiver: station.receive_identity(), epoch: station.receive_epoch(),
            slot, excluded: None, scout: None };
        let now = mode.start_of_slot(slot) + 14.0;
        let row = qso_ftx::Raw { text: "CQ K8R AP09".into(), snr: -12, dt: 0.1, freq: 750, ap: 0 };
        let id = station.super_hound_receive(period, &[row], now)[0].unwrap();
        assert!(station.super_hound_call(Some(id), now).is_ok());
        let pending = station.pending.last().unwrap();
        let (on, off) = (pending.on.clone(), pending.off.clone());
        station.radio.set_dial(dial + 100);
        on.perform();
        assert!(!station.radio.transmitting());
        assert!(off.is_cancelled());
        while let Ok(job) = jobs_rx.try_recv() {
            job(&mut station);
        }
        assert!(station.super_hound.is_none());
        assert!(!station.is_tx_slot(slot + 1));
        assert!(station.super_hound_call(Some(id), now).is_err());
    }

    #[test]
    fn native_preview_is_read_only_and_replaced_by_one_final_batch() {
        if !in_simulated_child("core::tests::native_preview_is_read_only_and_replaced_by_one_final_batch") {
            return;
        }
        use crate::web::Handler;
        let (jobs, _rx) = mpsc::channel();
        let (tx, _jobs) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.privacy_mode = false;
        let mut station = Inner::new(settings, origin, jobs, tx);
        let mode = station.mode();
        let now = qso_common::now();
        let slot = mode.slot(now);
        station.reception.observe(station.receive_identity(), mode.start_of_slot(slot), false);
        let stamp = station.decode_stamp(slot, mode);
        let local = Decode::new(slot, mode, -18, 0.1, 1200, "CQ KD0TST DM79", stamp.period.receiver.dial);
        let diagnostics = station.diagnostics.clone();
        let api = crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics };
        let get = |path| serde_json::from_slice::<serde_json::Value>(&api.api(path, &HashMap::new(), true).unwrap()).unwrap();
        let before = get("state")["versions"].clone();
        {
            let mut me = api.inner.lock().unwrap();
            me.preview_decodes(stamp, vec![local.clone()], now);
            assert!(me.rows.is_empty() && me.roster.is_empty() && me.qsos.is_empty());
            assert!(!me.grid_cache.contains_key("KD0TST"));
            assert!(me.engine.plan().is_none() && me.engine.target().is_none());
        }
        let rows = get("decodes");
        let row = &rows["rows"][0];
        let during = get("state")["versions"].clone();
        assert_eq!(during["rows"], before["rows"]);
        assert_eq!(during["preview"], row["id"]);
        assert_eq!(row["message"], "CQ KD0TST DM79");
        assert_eq!(row["preview"], true);
        assert_eq!(row["canCall"], false);
        assert!(!api.perform("call", row["id"].as_str(), true).ok);
        {
            let mut me = api.inner.lock().unwrap();
            let mut final_row = local.clone();
            final_row.snr = -16;
            let other = Decode::new(slot, mode, -12, 0.0, 1400, "CQ DX KD0TST DM79", stamp.period.receiver.dial);
            me.decoded(stamp, vec![final_row, other], 850, "jt9", now, None);
            me.preview_decodes(stamp, vec![local.clone()], now);
            me.decoded(stamp, vec![local], 900, "own-late", now, None);
            assert_eq!(me.rows.len(), 2);
            assert_eq!(me.last_decode_ms, 850);
            assert_eq!(me.grid_cache["KD0TST"], "DM79");
        }
        let after = get("state")["versions"].clone();
        assert_eq!(after["preview"], "");
        assert_ne!(after["rows"], before["rows"]);
        let rows = get("decodes");
        let final_rows = rows["rows"].as_array().unwrap();
        assert_eq!(final_rows.len(), 2);
        assert_eq!(final_rows[0]["snr"], -16);
        assert!(final_rows.iter().all(|r| r["preview"] == false && r["canCall"] == true));
    }

    #[test]
    fn native_preview_checks_receiver_contact_and_privacy_before_display() {
        if !in_simulated_child("core::tests::native_preview_checks_receiver_contact_and_privacy_before_display") {
            return;
        }
        let (jobs, _rx) = mpsc::channel();
        let (tx, _jobs) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.privacy_mode = false;
        let mut me = Inner::new(settings, origin, jobs, tx);
        me.set_mode(FtxMode::Ft4);
        let mode = me.mode();
        let slot = 1200;
        let now = mode.start_of_slot(slot) + mode.decode_at();
        me.reception.observe(me.receive_identity(), mode.start_of_slot(slot), false);
        let stamp = me.decode_stamp(slot, mode);
        let local = Decode::new(slot, mode, -13, 0.0, 1250, "CQ KD0TST DM79", stamp.period.receiver.dial);
        let mut scout = stamp;
        scout.period.scout = Some((3, 0));
        me.preview_decodes(scout, vec![local.clone()], now);
        assert!(me.preview_rows(now).is_empty());
        me.preview_decodes(stamp, vec![local.clone()], now);
        assert_eq!(me.preview_rows(now).len(), 1);
        assert!(me.preview_rows(now + mode.period()).is_empty());
        me.halt_tx();
        me.preview_decodes(stamp, vec![local.clone()], now);
        assert!(me.preview_rows(now).is_empty());
        let stamp = me.decode_stamp(slot, mode);
        me.preview_decodes(stamp, vec![local.clone()], now);
        assert_eq!(me.preview_rows(now).len(), 1);
        assert!(me.web_perform("set", Some("privacyMode=1")).ok);
        me.preview_decodes(stamp, vec![local.clone()], now);
        assert!(me.preview_rows(now).is_empty());
        assert!(me.web_perform("set", Some("privacyMode=0")).ok);
        assert!(me.preview_rows(now).is_empty());
        me.preview_decodes(stamp, vec![local.clone()], now);
        me.set_band("40m");
        me.set_band("20m");
        me.preview_decodes(stamp, vec![local.clone()], now);
        me.decoded(stamp, vec![local], 800, "own-late", now, None);
        assert!(me.rows.is_empty() && me.preview_rows(now).is_empty());
    }

    #[test]
    fn early_rows_are_read_only_and_replaced_by_the_final_batch() {
        if !in_simulated_child("core::tests::early_rows_are_read_only_and_replaced_by_the_final_batch") {
            return;
        }
        // Everything below reads the clock: start well inside a period so it can't cross into the next.
        let into = qso_common::now().rem_euclid(FtxMode::Ft8.period());
        if !(0.5..=10.0).contains(&into) {
            std::thread::sleep(Duration::from_secs_f64((FtxMode::Ft8.period() - into + 0.5) % FtxMode::Ft8.period()));
        }
        use crate::web::Handler;
        let (jobs, _rx) = mpsc::channel();
        let (tx, _jobs) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.privacy_mode = false;
        let mut station = Inner::new(settings, origin, jobs, tx);
        let mode = FtxMode::Ft8;
        let now = qso_common::now();
        let slot = mode.slot(now);
        station.reception.observe(station.receive_identity(), mode.start_of_slot(slot - 1), false);
        // The previous period was delivered and has a late, read-only row.
        let last = station.decode_stamp(slot - 1, mode);
        station.decoded(last, vec![], 70, "own", now, None);
        let late = qso_ftx::Raw { text: "CQ W9XYZ EN52".into(), freq: 900, dt: 0.1, snr: -22, ap: 0 };
        station.late_decodes(last, deep::Source::Native, vec![late], now);
        assert_eq!(station.preview_rows(now).len(), 1);
        let stamp = station.decode_stamp(slot, mode);
        let early = Decode::new(slot, mode, -8, 0.1, 1200, "CQ KD0TST DM79", stamp.period.receiver.dial);
        let reply = Decode::new(slot, mode, -9, 0.2, 1500, "K1ABC N0CALL FN31", stamp.period.receiver.dial);
        let diagnostics = station.diagnostics.clone();
        let api = crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics };
        let get = |path| serde_json::from_slice::<serde_json::Value>(&api.api(path, &HashMap::new(), true).unwrap()).unwrap();
        let before = get("state")["versions"].clone();
        {
            let mut me = api.inner.lock().unwrap();
            me.early_decodes(stamp, vec![early.clone(), reply.clone()], 5, now);
            assert_eq!(me.early_rows(now).len(), 2);
            assert!(me.rows.is_empty() && me.roster.is_empty() && me.qsos.is_empty());
            assert!(!me.grid_cache.contains_key("KD0TST") && !me.grid_cache.contains_key("N0CALL"));
            assert!(me.engine.plan().is_none() && me.engine.target().is_none());
            assert!(me.calling_me().is_empty() && me.new_cqs().is_empty());
            // The previous period's late rows stay until this period's own decode.
            assert_eq!(me.preview_rows(now).len(), 1);
        }
        let state = get("state");
        assert_eq!(state["versions"]["rows"], before["rows"]);
        assert_eq!(state["mode"]["earlyAt"], 41.0 * 0.288);
        // CQs Now waits for the final decode: an early row would only show for a second or two.
        assert!(state.get("earlyCqs").is_none());
        assert!(state["cqs"].as_array().unwrap().is_empty() && state["callers"].as_array().unwrap().is_empty());
        let rows = get("decodes");
        let rows = rows["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0]["late"].as_bool(), rows[0]["early"].as_bool()), (Some(true), Some(false)));
        for row in &rows[1..] {
            assert_eq!(row["slot"], slot);
            assert_eq!((row["preview"].as_bool(), row["early"].as_bool(), row["late"].as_bool()), (Some(true), Some(true), Some(false)));
            assert_eq!(row["canCall"], false);
            assert!(!api.perform("call", row["id"].as_str(), true).ok);
        }
        let newest = rows.iter().map(|r| r["id"].as_str().unwrap().parse::<u64>().unwrap()).max().unwrap();
        assert_eq!(state["versions"]["preview"], newest.to_string());
        {
            let mut me = api.inner.lock().unwrap();
            // The whole period's first pass replaces the early rows, and a late early pass
            // never replaces it back.
            me.preview_decodes(stamp, vec![early.clone()], now);
            assert!(me.early_rows(now).is_empty());
            me.early_decodes(stamp, vec![reply.clone()], 5, now);
            assert!(me.early_rows(now).is_empty());
            me.early_decodes(stamp, vec![reply.clone()], 5, now);
            me.decoded(stamp, vec![early.clone()], 90, "own", now, None);
            assert!(me.early.is_none() && me.early_rows(now).is_empty());
            assert_eq!(me.rows.len(), 1);
            // Once delivered, an early result for the period is ignored.
            me.early_decodes(stamp, vec![reply], 5, now);
            assert!(me.early_rows(now).is_empty());
        }
        let state = get("state");
        assert_eq!(state["cqs"][0]["call"], "KD0TST");
        let rows = get("decodes");
        assert!(rows["rows"].as_array().unwrap().iter().all(|r| r["early"] == false));
    }

    #[test]
    fn early_pass_steps_aside_for_reply_timing_privacy_and_slow_computers() {
        if !in_simulated_child("core::tests::early_pass_steps_aside_for_reply_timing_privacy_and_slow_computers") {
            return;
        }
        let (jobs, _rx) = mpsc::channel();
        let (tx, _jobs) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.privacy_mode = false;
        settings.depth = 3;
        let mut me = Inner::new(settings, origin, jobs, tx);
        let mode = FtxMode::Ft8;
        let slot = 4000;
        let now = mode.start_of_slot(slot) + 12.0;
        me.reception.observe(me.receive_identity(), mode.start_of_slot(slot), false);
        let stamp = me.decode_stamp(slot, mode);
        let early = Decode::new(slot, mode, -5, 0.1, 1200, "CQ KD0TST DM79", stamp.period.receiver.dial);
        assert!(me.early_allowed(slot, mode));
        // SSTV still owns the receiver while waiting to resume after a picture.
        let preset = crate::sstv::Preset::find("20m").unwrap();
        me.sstv_resume = Some(crate::sstv::Resume {
            preset,
            sent_on: preset.dial(),
            from_hz: stamp.period.receiver.dial,
            until: Instant::now() + Duration::from_secs(10),
        });
        assert!(!me.early_allowed(slot, mode));
        me.sstv_resume = None;
        assert!(me.early_allowed(slot, mode));
        me.tx_slots.insert(slot);
        assert!(!me.early_allowed(slot, mode));
        me.tx_slots.clear();
        // WSJT-X skips its early decodes at Fast depth.
        me.s.depth = 1;
        assert!(!me.early_allowed(slot, mode));
        me.s.depth = 3;
        // A final decode that reached the reply deadline, or that cut the operating depth.
        me.last_decode_ms = 1100;
        assert!(!me.early_allowed(slot, mode));
        me.last_decode_ms = 1080;
        assert!(me.early_allowed(slot, mode));
        me.running = true;
        assert!(!me.early_allowed(slot, mode));
        // Waiting for native Deep is bounded, so it doesn't count against the next period.
        me.last_decode_ms = 1010;
        assert!(me.early_allowed(slot, mode));
        // A shared WSJT-X/JTDX decode still backs off sooner.
        me.native_only = false;
        me.s.decoder_choice = DecoderChoice::Hybrid;
        assert!(!me.early_allowed(slot, mode));
        me.s.decoder_choice = DecoderChoice::Native;
        me.running = false;
        me.last_decode_ms = 0;
        me.s.privacy_mode = true;
        assert!(!me.early_allowed(slot, mode));
        me.early_decodes(stamp, vec![early.clone()], 5, now);
        assert!(me.early.is_none());
        me.s.privacy_mode = false;
        // A slow pass still shows its rows, then pauses the early pass for a while.
        me.early_decodes(stamp, vec![early.clone()], EARLY_SLOW_MS + 1, now);
        assert_eq!(me.early_rows(now).len(), 1);
        assert!(!me.early_allowed(slot + 1, mode) && !me.early_allowed(slot + EARLY_BACKOFF_PERIODS - 1, mode));
        assert!(me.early_allowed(slot + EARLY_BACKOFF_PERIODS, mode));
        // A retune or an operator action hides the rows, and the next period never shows them.
        assert!(me.early_rows(now + mode.period() + 2.0).is_empty());
        me.sequence_epoch += 1;
        assert!(me.early_rows(now).is_empty());
        me.sequence_epoch -= 1;
        assert_eq!(me.early_rows(now).len(), 1);
        me.invalidate_receive();
        assert!(me.early.is_none());
        // No early pass for FT4: WSJT-X has none, and its period leaves no time for one.
        me.early_slot_tick(slot, 6.0, FtxMode::Ft4, now);
        assert_eq!(me.early_slot, i64::MIN);
        // Silent dry-run audio is never decoded early.
        me.early_slot_tick(slot, 12.0, mode, now);
        assert_eq!(me.early_slot, slot);
    }

    #[test]
    fn early_worker_decodes_partial_audio_into_display_rows() {
        if !in_simulated_child("core::tests::early_worker_decodes_partial_audio_into_display_rows") {
            return;
        }
        let (jobs, _rx) = mpsc::channel();
        let (tx, _jobs) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.privacy_mode = false;
        let mut me = Inner::new(settings, origin, jobs, tx);
        let (early_jobs, posted) = mpsc::channel::<Job>();
        let worker = spawn_early_decoder(early_jobs);
        let mode = FtxMode::Ft8;
        let slot = mode.slot(qso_common::now());
        me.reception.observe(me.receive_identity(), mode.start_of_slot(slot), false);
        let stamp = me.decode_stamp(slot, mode);
        let (tones, _) = FtxEncoder::tones("CQ K1ABC FN42", mode).unwrap();
        let wave = FtxEncoder::audio(&tones, mode, 1200.0, 12_000.0);
        let at = (EarlyDecoder::at(mode).unwrap() * 12_000.0) as usize;
        // Noise, then a strong signal from 0.5 s, cut where the early pass runs: its last
        // sync block has not arrived yet.
        let mut seed = 7u32;
        let mut samples: Vec<f32> = (0..at).map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            0.05 * ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5)
        }).collect();
        for (i, x) in wave.iter().enumerate().take(at - 6000) {
            samples[6000 + i] += 0.1 * x;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut job = Some(EarlyJob { samples, stamp });
        while let Some(j) = job.take() {
            // A rendezvous: only a worker waiting for work accepts a period.
            if let Err(mpsc::TrySendError::Full(j)) = worker.try_send(j) {
                assert!(Instant::now() < deadline, "the early worker never became ready");
                std::thread::sleep(Duration::from_millis(5));
                job = Some(j);
            }
        }
        let result = posted.recv_timeout(Duration::from_secs(5)).unwrap();
        result(&mut me);
        let rows = me.early_rows(qso_common::now());
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].message.as_str(), rows[0].freq), ("CQ K1ABC FN42", 1200));
        assert!(rows[0].decode.is_none() && me.rows.is_empty() && me.roster.is_empty());
    }

    #[test]
    fn deep_supplements_are_unique_read_only_and_bound_to_the_delivered_period() {
        if !in_simulated_child("core::tests::deep_supplements_are_unique_read_only_and_bound_to_the_delivered_period") {
            return;
        }
        let (jobs, _rx) = mpsc::channel();
        let (tx, _jobs) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.privacy_mode = false;
        let mut me = Inner::new(settings, origin, jobs, tx);
        let mode = me.mode();
        let now = qso_common::now();
        let slot = mode.slot(now);
        me.reception.observe(me.receive_identity(), mode.start_of_slot(slot), false);
        let stamp = me.decode_stamp(slot, mode);
        let row = |text: &str, freq, ap| qso_ftx::Raw { text: text.to_owned(), freq, snr: -21, dt: 0.1, ap };
        let first = row("CQ KD0TST", 1200, 0);
        let extra = row("CQ KD0TST DM79", 1300, 0);
        me.late_decodes(stamp, deep::Source::Native, vec![extra.clone()], now);
        assert!(me.preview.is_none());
        me.decoded(stamp, stamp.to_decodes(&[first]), 65, "own", now, None);
        let counts = (me.rows.len(), me.roster.len(), me.qsos.len());
        me.late_decodes(stamp, deep::Source::Native, vec![
            row("CQ KD0TST", 1202, 0), row("K1ABC KD0TST -14", 1400, 2), extra.clone()
        ], now);
        let preview = me.preview_rows(now);
        assert_eq!(preview.len(), 1);
        assert!(preview[0].decode.is_none());
        assert_eq!(preview[0].message, extra.text);
        let first_id = preview[0].id;
        let lower = row("CQ DX KD0TST DM79", 900, 0);
        me.late_decodes(stamp, deep::Source::Native, vec![extra.clone(), lower.clone(), lower.clone(), row("CQ TEST KD0TST DM79", 800, 1)], now);
        let preview = me.preview_rows(now);
        assert_eq!(preview.len(), 2);
        assert_eq!(preview[0].message, lower.text);
        assert!(preview[0].id > first_id && preview[1].id == first_id);
        me.late_decodes(stamp, deep::Source::Jt9, vec![
            row("CQ TEST KD0TST DM79", 800, 1), row("K1ABC KD0TST -09", 700, 1),
            row("CQ POTA KD0TST DM79", 600, 2), lower,
        ], now);
        let preview = me.preview_rows(now);
        assert_eq!(preview.len(), 3);
        assert_eq!(preview[0].message, "CQ TEST KD0TST DM79");
        // A history match returned before the deadline must still take
        // exactly the same read-only path as a late match.
        let guided = row("K1ABC KD0TST R-08", 1460, qso_ftx::Raw::NATIVE_HISTORY);
        let mut batch = vec![extra.clone(), guided.clone()];
        let display = deep::take_history(&mut batch);
        assert_eq!(batch, vec![extra.clone()]);
        assert_eq!(display, vec![guided.clone()]);
        me.late_decodes(stamp, deep::Source::Jt9, display.clone(), now);
        assert_eq!(me.preview_rows(now).len(), 3);
        me.late_decodes(stamp, deep::Source::Native, display, now);
        let preview = me.preview_rows(now);
        assert_eq!(preview.len(), 4);
        assert!(preview.iter().any(|row| row.message == guided.text));
        assert!(preview.iter().all(|row| row.decode.is_none()));
        assert!(me.preview_is_late());
        assert!(!me.grid_cache.contains_key("KD0TST"));
        assert_eq!((me.rows.len(), me.roster.len(), me.qsos.len()), counts);
        assert_eq!(me.last_decode_ms, 65);
        assert!(me.engine.plan().is_none() && me.engine.target().is_none());
        assert!(me.preview_rows(now + 2.0 * mode.period()).is_empty());
        me.s.privacy_mode = true;
        assert!(me.preview_rows(now).is_empty());
        me.s.privacy_mode = false;
        me.sequence_epoch += 1;
        assert!(me.preview_rows(now).is_empty());
        me.clear_preview();
        me.late_decodes(stamp, deep::Source::Native, vec![extra.clone()], now);
        assert!(me.preview.is_none());
        let next = me.decode_stamp(slot, mode);
        me.invalidate_receive();
        me.late_decodes(next, deep::Source::Native, vec![extra], now);
        assert!(me.preview.is_none());
    }

    #[test]
    fn stale_decoder_batches_leave_the_current_sequence_alone() {
        if !in_simulated_child("core::tests::stale_decoder_batches_leave_the_current_sequence_alone") {
            return;
        }
        let (jobs, _jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        let mode = station.mode();
        let slot = 1200;
        let at = mode.start_of_slot(slot) + mode.decode_at();
        let add_cq = |stamp: DecodeStamp, message: &str| {
            Decode::new(stamp.period.slot, stamp.period.receiver.mode, -10, 0.1, 1200, message, stamp.period.receiver.dial)
        };

        let stamp = station.decode_stamp(slot, mode);
        station.set_band("40m");
        assert_eq!(station.band(), "40m");
        station.decoded(stamp, Vec::new(), 1, "own", at, None);
        assert_eq!(station.last_decode_ms, 0);
        station.set_band("20m");
        station.decoded(stamp, vec![add_cq(stamp, "CQ W1AAA FN31")], 1, "own", at, None);
        assert!(station.rows.is_empty());

        let stamp = station.decode_stamp(slot, mode);
        station.set_mode(FtxMode::Ft4);
        station.set_mode(mode);
        station.decoded(stamp, Vec::new(), 1, "own", at, None);
        assert_eq!(station.last_decode_ms, 0);

        let stamp = station.decode_stamp(slot, mode);
        station.disconnect_radio();
        station.connect_radio();
        station.decoded(stamp, Vec::new(), 1, "own", at, None);
        assert_eq!(station.last_decode_ms, 0);

        station.set_op_mode(OpMode::Hunt);
        let stamp = station.decode_stamp(slot, mode);
        station.halt_tx();
        station.start();
        let cq = add_cq(stamp, "CQ W1AAA FN31");
        let mut ap = add_cq(stamp, "K1ABC W1BBB -08");
        ap.ap = 1;
        station.decoded(stamp, vec![cq.clone(), ap], 1, "own", at, None);
        assert_eq!(station.rows.len(), 1);
        assert_eq!(station.rows[0].message, cq.message);
        assert!(station.engine.target().is_none());
        assert!(station.engine.plan().is_none());

        // A duplicate completion from the same period cannot re-enter the engine.
        station.decoded(stamp, vec![cq], 2, "own", at, None);
        assert_eq!(station.rows.len(), 1);
        assert!(station.engine.target().is_none());
        let stamp = station.decode_stamp(slot + 1, mode);
        let late = mode.start_of_slot(slot + 2) + mode.decode_at();
        station.decoded(stamp, vec![add_cq(stamp, "CQ W1AAA FN31")], 2, "own", late, None);
        assert_eq!(station.rows.len(), 2);
        assert!(station.engine.target().is_none());

        // A fresh callback can still reach the sequencer. Keep the station out of the
        // scheduling branch because this synthetic period is unrelated to the wall clock.
        station.running = false;
        let stamp = station.decode_stamp(slot + 2, mode);
        station.decoded(stamp, vec![add_cq(stamp, "CQ W1AAA FN31")], 3, "own", late, None);
        assert_eq!(station.qso_call(), "W1AAA");

        let stamp = station.decode_stamp(slot + 3, mode);
        station.skip();
        let cq = add_cq(stamp, "CQ W1BBB FN32");
        station.decoded(stamp, vec![cq], 4, "own", late + mode.period(), None);
        assert!(station.engine.target().is_none());
        assert!(station.engine.plan().is_none());
    }

    #[test]
    fn ft2_decodes_native_audio_while_stopped_and_waits_for_a_call() {
        if !in_simulated_child("core::tests::ft2_decodes_native_audio_while_stopped_and_waits_for_a_call") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, decode_rx) = mpsc::sync_channel(1);
        spawn_decoder(jobs.clone(), decode_rx);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        assert!(station.web_perform("mode", Some("FT2")).ok);
        let mode = FtxMode::Ft2;
        let preset = 14_084_000;
        assert_eq!(station.dial_hz(), preset);
        assert!(!station.web_perform("ft2Dial", Some("5357000")).ok);
        let custom = 14_085_000;
        assert!(station.web_perform("ft2Dial", Some("14085000")).ok);
        assert_eq!(station.dial_hz(), custom);
        assert!(station.can_start());
        let slot = mode.slot(qso_common::now()) - 2;
        let at = mode.start_of_slot(slot);
        let (tones, message) = FtxEncoder::tones("CQ DL1XYZ JO31", mode).unwrap();
        let waveform = FtxEncoder::audio(&tones, mode, 1234.0, RxAudio::RATE);
        let mut audio = vec![0.; ((mode.decode_at() + 0.1) * RxAudio::RATE) as usize];
        let offset = (mode.tx_start() * RxAudio::RATE).round() as usize;
        audio[offset..offset + waveform.len()].copy_from_slice(&waveform);
        station.rx.inject(12_000, at, &audio);
        station.reception.observe(station.receive_identity(), at, false);
        station.finish_slot(slot, mode);
        let end = Instant::now() + Duration::from_secs(5);
        while !station.rows.iter().any(|r| r.message == message) {
            let job = jobs_rx.recv_timeout(end.saturating_duration_since(Instant::now())).unwrap();
            job(&mut station);
        }
        assert_eq!(station.decoder_in_use, "QSO Studio");
        let row = station.rows.iter().find(|r| r.message == message).unwrap();
        let heard = row.decode.clone().unwrap();
        assert_eq!(heard.mode, mode);
        assert_eq!(heard.dial_hz, custom);
        assert!((heard.freq - 1234).abs() <= 5);
        assert!(station.engine.plan().is_none(), "the stale slot cannot plan a transmission");

        assert!(station.can_start());
        assert!(!station.running && !station.tx_queued() && !station.radio.transmitting());

        // Preflight for the upcoming slot closes before the preceding slot ends.
        let upcoming = slot + 1;
        let cutoff = station.ft2_tx_times(upcoming).2;
        assert_eq!(station.earliest_ft2_slot(cutoff - 0.1), upcoming);
        assert_eq!(station.earliest_ft2_slot(cutoff + 0.01), upcoming + 1);

        // An operator click on the CQ schedules a future slot of the opposite parity.
        station.call(heard);
        let pending = station.pending.last().unwrap();
        assert_eq!(pending.slot & 1, (slot + 1) & 1);
        assert_eq!(pending.ptt_at, station.ft2_tx_times(pending.slot).1);
        assert!(pending.off_at < mode.start_of_slot(pending.slot + 1));
        let (on, off) = (pending.on.clone(), pending.off.clone());
        station.halt_tx();
        assert!(on.is_cancelled() && off.is_cancelled());
        assert!(!station.tx_queued() && !station.radio.transmitting());

        let late = mode.slot(qso_common::now()) - 1;
        station.schedule(TxPlan { slot: late, message: "CQ K1ABC FN42".into(), kind: TxKind::Cq, call: None });
        assert!(!station.tx_queued() && !station.is_tx_slot(late));
        assert!(station.events.iter().any(|e| e.text.contains("too late for a full frame")));

        station.radio.set_dial(14_074_000);
        assert!(!station.can_start());
        station.start();
        assert!(!station.running);
    }

    #[test]
    #[ignore = "uses timed 3.75-second slots through the dry-run station"]
    fn ft2_timed_station_contact_with_native_peer() {
        const NAME: &str = "core::tests::ft2_timed_station_contact_with_native_peer";
        if !in_simulated_child(NAME) {
            return;
        }
        let mode = FtxMode::Ft2;
        let dial = 14_084_000;
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, decode_rx) = mpsc::sync_channel(1);
        spawn_decoder(jobs.clone(), decode_rx);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.op_mode = OpMode::Hunt.id().into();
        settings.manual_control = false;
        settings.mode = mode.name().into();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        station.start();

        let now = qso_common::now();
        let first = mode.slot(now) + 1;
        let mut peer = QsoEngine::new(now);
        peer.settings.my_call = "DL1XYZ".into();
        peer.settings.my_grid = "JO31".into();
        peer.settings.mode = OpMode::Run;
        peer.settings.cq_parity = (first + 1) & 1;
        peer.start(now, false);
        let ctx = EngineContext::new("20m", dial, mode, 1700);
        let mut peer_decoder = FtxDecoder::new(mode);
        let mut peer_log = Vec::new();
        let mut capture_slot = first - 1;
        let mut peer_slot = first - 1;

        let audio = |message: Option<(&str, i32)>| {
            let mut samples = vec![0.00001; (mode.period() * RxAudio::RATE) as usize];
            if let Some((message, hz)) = message {
                let (tones, _) = FtxEncoder::tones(message, mode).unwrap();
                let offset = (mode.tx_start() * RxAudio::RATE).round() as usize;
                let frame = FtxEncoder::audio(&tones, mode, f64::from(hz), RxAudio::RATE);
                samples[offset..offset + frame.len()].copy_from_slice(&frame);
            }
            samples
        };

        let deadline = mode.start_of_slot(first + 14);
        while qso_common::now() < deadline && (peer_log.is_empty() || station.qsos.is_empty()) {
            let now = qso_common::now();
            let slot = mode.slot(now);
            let start = mode.start_of_slot(slot);
            let peer_plan = peer.plan().filter(|plan| plan.slot == slot);
            if slot > capture_slot {
                let remote = peer_plan.map(|plan| (plan.message.as_str(), ctx.tx_freq));
                station.rx.inject(12_000, start, &audio(remote));
                capture_slot = slot;
            }
            while let Ok(job) = jobs_rx.try_recv() {
                job(&mut station);
            }
            station.tick();
            if slot > peer_slot && now >= start + mode.decode_at() {
                let heard = peer_plan.is_none();
                let mut rows = Vec::new();
                // Only feed transmissions that went through the timing thread and
                // completed on the simulated radio. No plan text goes directly to the peer.
                if heard {
                    let sent = station.rows.iter().find(|r| r.kind == Kind::Mine && r.slot == slot);
                    if let Some(row) = sent {
                        let capture = audio(Some((&row.message, row.freq)));
                        for raw in peer_decoder.decode(&capture[..38_400], 2) {
                            let mut row = Decode::new(slot, mode, raw.snr, raw.dt, raw.freq, raw.text, dial);
                            row.ap = raw.ap;
                            rows.push(row);
                        }
                    }
                }
                peer_log.extend(peer.process(slot, &rows, heard, &ctx, now).into_iter().filter_map(|e| match e {
                    Event::Logged(qso) => Some(qso),
                    _ => None,
                }));
                peer_slot = slot;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        station.halt_tx();
        assert_eq!(station.qsos.len(), 1);
        assert_eq!(peer_log.len(), 1);
        let worked = &station.qsos[0];
        let remote = &peer_log[0];
        assert_eq!(worked.call, "DL1XYZ");
        assert_eq!(remote.call, "K1ABC");
        assert_eq!(worked.sent, remote.rcvd);
        assert_eq!(worked.rcvd, remote.sent);
        assert_eq!(worked.mode, mode);
        assert_eq!(remote.mode, mode);
        station.local_log.as_ref().unwrap().flush();
    }

    #[test]
    fn portable_site_controls_only_the_confirmed_day_and_local_log() {
        use serde_json::json;
        if !in_simulated_child("core::tests::portable_site_controls_only_the_confirmed_day_and_local_log") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.lotw_upload = false;
        let mut me = Inner::new(settings, origin, jobs, decode_tx);
        let day = files::utc_day(qso_common::now());
        let form = json!({
            "station":{"call":"K1ABC","grid":"FN42"}, "date":day, "grid":"CN89AB",
            "parks":[{"park":"CA-1234","location":"CA-BC"},{"park":"CA-1235","location":"CA-BC"}],
            "summit":"VE7/SL-001"
        }).to_string();
        assert!(me.pota_action("potaStart", Some(&form)).ok);
        assert!(!me.pota_action("potaStart", Some(&form)).ok);
        let until = Instant::now() + Duration::from_secs(10);
        let step = |me: &mut Inner| jobs_rx.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap()(me);
        while me.s.field_grid.is_none() {
            step(&mut me);
        }
        assert!(!me.running && !me.tx_queued() && !me.radio.transmitting());
        assert_eq!(me.engine.settings.my_grid, "CN89AB");
        assert_eq!(me.shown_grid(), "CN89AB");
        let saved = serde_json::to_value(&me.s).unwrap();
        assert_eq!(saved["myGrid"], "FN42");
        assert!(saved.get("fieldGrid").is_none());
        assert!(me.pota.state(&me.s, qso_common::now(), false).is_null());
        me.running = true;
        assert!(!me.pota_action("potaEnd", None).ok);
        me.running = false;
        let partner = json!({
            "station":{"call":"K1ABC","grid":"CN89AB"}, "call":"DL1XYZ",
            "band":me.band(), "mode":me.mode().name(), "summit":"DM/BM-001","parks":["DE-1234"]
        }).to_string();
        assert!(me.pota_action("potaConfirmPartner", Some(&partner)).ok);
        let now = qso_common::now();
        me.log_qso(QsoRecord {
            call: "DL1XYZ".into(), grid: "JO31".into(), sent: "-09".into(), rcvd: "+02".into(),
            start: now, end: now, band: me.band().to_string(), mode: me.mode(), dial_hz: me.dial_hz(),
            tx_freq: 1500, manual: true, answered_cq: true,
        });
        loop {
            let records = adif::records(&files::log_path());
            if let Some(record) = records.first() {
                assert_eq!(records.len(), 1);
                assert_eq!(record["my_gridsquare"], "CN89AB");
                assert_eq!(record["my_sota_ref"], "VE7/SL-001");
                assert!(record["my_pota_ref"].contains("CA-1234") && record["my_pota_ref"].contains("CA-1235"));
                assert_eq!(record["sota_ref"], "DM/BM-001");
                assert!(record["pota_ref"].contains("DE-1234"));
                break;
            }
            step(&mut me);
        }
        // Exercise state serialization without opening a listener.
        assert!(!me.pota_action("potaShareProgress", Some("1")).ok);
        me.s.web_enabled = true;
        assert!(!me.pota_action("potaShareProgress", Some("yes")).ok);
        assert!(me.pota_action("potaShareProgress", Some("1")).ok);
        let shared = me.pota.state(&me.s, now, false);
        assert_eq!(shared["countsOnly"], true);
        assert_eq!(shared["parks"].as_array().unwrap().len(), 2);
        assert_eq!(shared["summit"]["target"], 4);
        for private in ["CN89", "K1ABC", "DL1XYZ", "CA-", "VE7", "DM/", "DE-", "draft", "lastQso"] {
            assert!(!shared.to_string().contains(private));
        }
        me.s.privacy_mode = true;
        assert!(me.pota.state(&me.s, now, false).is_null());
        me.s.privacy_mode = false;
        me.check_field_day(now + 86_400.);
        assert!(me.pota.state(&me.s, now + 86_400., false).is_null());
        assert_eq!(me.engine.settings.my_grid, "FN42");
        assert!(!me.tx_queued());
        let recovered = crate::pota::Pota::recover_draft();
        assert_eq!(recovered.effective_grid(&me.s, now), "FN42");
        assert!(recovered.state(&me.s, now, true)["draft"].is_object());
        if let Some(log) = &me.local_log {
            log.flush();
        }
    }

    #[test]
    fn ft2_contact_round_trips_through_the_local_adif_log() {
        if !in_simulated_child("core::tests::ft2_contact_round_trips_through_the_local_adif_log") {
            return;
        }
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        let mut station = Inner::new(settings, origin, jobs, decode_tx);
        let now = qso_common::now();
        station.log_qso(QsoRecord {
            call: "DL1XYZ".into(), grid: "JO31".into(), sent: "-09".into(), rcvd: "+02".into(),
            start: now - 15., end: now, band: "20m".into(), mode: FtxMode::Ft2, dial_hz: 14_084_000,
            tx_freq: 1500, manual: true, answered_cq: true,
        });
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let records = adif::records(&files::log_path());
            if let Some(record) = records.first() {
                assert_eq!(records.len(), 1);
                assert_eq!(record["mode"], "MFSK");
                assert_eq!(record["submode"], "FT2");
                assert_eq!(adif::mode(record), "FT2");
                assert_eq!(record["freq"], "14.085500");
                assert_eq!(record["call"], "DL1XYZ");
                break;
            }
            let job = jobs_rx.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap();
            job(&mut station);
        }
        if let Some(log) = &station.local_log {
            log.flush();
        }
    }

    /// Their message to us (K1ABC), as decoded in the current period, so a reply goes out next.
    fn heard(me: &Inner, message: &str) -> Decode {
        let m = me.mode();
        Decode::new(m.slot(qso_common::now()), m, -5, 0.1, 1200, message, me.dial_hz())
    }

    /// Answers `d` as a double-click does, through the station's event handling.
    fn answer(me: &mut Inner, d: &Decode) {
        let ctx = me.context();
        let events = me.engine.call_manually(d, &ctx, qso_common::now(), None);
        me.handle(events);
    }

    #[test]
    fn closing_hint_requires_a_transmitted_report_for_this_contact() {
        if !in_simulated_child("core::tests::closing_hint_requires_a_transmitted_report_for_this_contact") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let mut me = api.inner.lock().unwrap();
        let d = heard(&me, "K1ABC KD0TST -05");
        answer(&mut me, &d);
        let mut plan = me.engine.plan().cloned().unwrap();
        assert_eq!(plan.kind, TxKind::RogerReport);
        plan.slot += 2;
        let reply = plan.slot + 1;
        assert!(!me.expects_closing(reply), "only planned");
        me.schedule(plan.clone());
        me.cancel_pending_tx(false);
        assert!(!me.expects_closing(reply), "cancelled before PTT");

        me.schedule(plan);
        let pending = me.pending.last().unwrap();
        let play_at = pending.tracked.as_ref().unwrap().play_at;
        pending.on.perform();
        me.record_started_transmissions(play_at - 0.01);
        assert!(!me.expects_closing(reply), "keyed without audio");
        me.record_started_transmissions(play_at);
        assert!(me.expects_closing(reply));
        assert!(!me.expects_closing(reply - 2), "older audio");
        assert!(!me.expects_closing(reply + 1), "our transmit parity");
        assert!(me.qsos.is_empty());
        me.sequence_epoch += 1;
        assert!(!me.expects_closing(reply), "new sequence");
        me.sequence_epoch -= 1;
        answer(&mut me, &d);
        assert!(!me.expects_closing(reply), "new contact with the same station");
        me.halt_tx();
    }

    #[test]
    fn a_contact_finished_on_their_roger_is_logged_when_our_rr73_goes_out() {
        if !in_simulated_child("core::tests::a_contact_finished_on_their_roger_is_logged_when_our_rr73_goes_out") {
            return;
        }
        let (api, jobs) = simulated_station(|s| s.mode = "FT4".into());
        let run_jobs = |until: f64| {
            while qso_common::now() < until {
                let job = jobs.recv_timeout(Duration::from_millis(20));
                let mut me = api.inner.lock().unwrap();
                if let Ok(job) = job {
                    job(&mut me);
                }
                me.record_started_transmissions(qso_common::now());
            }
        };
        // Their R-report: we have everything, but they don't have our roger until RR73 goes out.
        {
            let mut me = api.inner.lock().unwrap();
            let d = heard(&me, "K1ABC KD0TST R-05");
            answer(&mut me, &d);
            assert!(me.qsos.is_empty(), "logged before our RR73 was sent");
            assert_eq!(me.unsent_log.len(), 1);
            let mut plan = me.engine.plan().cloned().unwrap();
            assert!(plan.message.ends_with("RR73"), "{}", plan.message);
            plan.slot += 2;
            me.schedule(plan);
            // Trigger PTT independently while the later audio is still pending.
            let pending = me.pending.last().unwrap();
            pending.on.perform();
            assert!(pending.tracked.as_ref().unwrap().keyed.load(Ordering::Acquire));
            assert!(!me.expects_closing(pending.slot + 1));
            while let Ok(job) = jobs.try_recv() {
                job(&mut me);
            }
            assert!(me.qsos.is_empty(), "PTT alone logged a contact before audio");
            me.halt_tx();
            assert!(me.qsos.is_empty(), "a halted RR73 was logged");
            assert_eq!(me.unsent_log.len(), 1, "a retry must still be able to log it");
        }

        // They send R-report again. This time the waveform starts and we log once.
        let until = {
            let mut me = api.inner.lock().unwrap();
            let d = heard(&me, "K1ABC KD0TST R-05");
            answer(&mut me, &d);
            let plan = me.engine.plan().cloned().unwrap();
            me.schedule(plan);
            me.pending.last().unwrap().tracked.as_ref().unwrap().play_at + 0.25
        };
        run_jobs(until);
        let mut me = api.inner.lock().unwrap();
        assert_eq!(me.qsos.len(), 1, "{:?}", me.events.iter().map(|e| &e.text).collect::<Vec<_>>());
        assert_eq!((me.qsos[0].call.as_str(), me.qsos[0].rcvd.as_str()), ("KD0TST", "-05"));
        assert!(me.unsent_log.is_empty());
        // A repeated RR73 (they asked again) logs nothing more.
        me.record_started_transmissions(qso_common::now());
        assert!(me.expects_closing(me.pending.last().unwrap().slot + 1));
        assert_eq!(me.qsos.len(), 1);
        me.halt_tx();
    }

    #[test]
    fn a_held_contact_completes_on_their_signoff_and_expires_unsent() {
        if !in_simulated_child("core::tests::a_held_contact_completes_on_their_signoff_and_expires_unsent") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let mut me = api.inner.lock().unwrap();

        let d = heard(&me, "K1ABC KD0TST R-05");
        answer(&mut me, &d);
        let signoff = heard(&me, "K1ABC KD0TST 73");

        // Exercise a second hold directly. Calling the same station again here would
        // ask the engine to resend the first sign-off instead of emitting a new QSO.
        let mut other = me.unsent_log[0].clone();
        other.mode = FtxMode::Ft4;
        other.rcvd = "-11".into();
        me.hold_until_sent(other);
        me.set_mode(FtxMode::Ft4);
        assert_eq!(me.unsent_log.len(), 2);
        assert!(me.qsos.is_empty());

        // Their 73 closes the matching FT8 contact without an outgoing RR73.
        me.log_on_signoff(&[signoff], qso_common::now());
        assert_eq!(me.qsos.len(), 1);
        assert_eq!(me.qsos[0].mode, FtxMode::Ft8);
        assert_eq!(me.qsos[0].rcvd, "-05");
        assert_eq!(me.unsent_log.len(), 1);
        me.halt_tx();

        // A sign-off after the duplicate window can't revive the held FT4 contact.
        let signoff = heard(&me, "K1ABC KD0TST 73");
        me.log_on_signoff(&[signoff], qso_common::now() + 181.0);
        assert!(me.unsent_log.is_empty());
        assert_eq!(me.qsos.len(), 1);
        assert!(me.events.front().is_some_and(|e| e.text == "KD0TST not logged: our RR73 never went out"));

        // Their RR73 after our R-report can still be logged immediately.
        me.s.my_call = "KD0TST".into();
        me.s.my_grid = "DM79".into();
        me.sync_engine();
        let d = heard(&me, "KD0TST K1ABC RR73");
        answer(&mut me, &d);
        assert_eq!(me.qsos.len(), 2);
        assert_eq!(me.qsos[0].call, "K1ABC");
        assert!(me.unsent_log.is_empty());

    }

    #[test]
    fn halt_cancels_both_timer_jobs_even_near_the_ptt_deadline() {
        let now = 100.0;
        for ptt_at in [now - 1.0, now + 0.01, now + 1.0] {
            let p = PendingTx {
                slot: 0,
                ptt_at,
                off_at: now + 2.0,
                shift: 0,
                ticket: None,
                exact: None,
                tracked: None,
                on: WorkItem::new(|| panic!("cancelled key job ran")),
                off: WorkItem::new(|| panic!("cancelled unkey job ran")),
            };
            let future = ptt_at > now + 0.02;
            assert_eq!(p.cancel(now, false), future);
            assert_eq!(p.on.is_cancelled(), future);
            assert_eq!(p.off.is_cancelled(), future);
            assert_eq!(p.cancel(now, true), future);
            p.on.perform();
            p.off.perform();
        }
    }

    #[test]
    fn clock_offset_ignores_a_dt_that_is_not_a_number() {
        if !in_simulated_child("core::tests::clock_offset_ignores_a_dt_that_is_not_a_number") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let mut me = api.inner.lock().unwrap();
        let m = me.mode();
        let slot = m.slot(qso_common::now()) - 1;
        let lines = [(0.3, "CQ N0CALL FN42"), (f64::NAN, "CQ W9XYZ EN61"), (0.1, "CQ KD0TST EN61"), (0.2, "N0CALL W9XYZ -10")];
        for (i, (dt, text)) in lines.into_iter().enumerate() {
            let d = Decode::new(slot, m, -10, dt, 1000 + 200 * i as i32, text, me.dial_hz());
            let row = me.classify(&d, false);
            me.rows.push_back(row);
        }
        assert_eq!(me.clock_dt(), Some((0.2, 3)));
    }

    #[test]
    fn a_mode_change_clears_the_late_call_notice() {
        if !in_simulated_child("core::tests::a_mode_change_clears_the_late_call_notice") {
            return;
        }
        let (api, _jobs) = simulated_station(|s| s.mode = "FT4".into());
        let mut me = api.inner.lock().unwrap();
        let m = me.mode();
        let current = m.slot(qso_common::now());
        let d = Decode::new(current - 1, m, -10, 0.1, 1200, "CQ N0CALL FN42", me.dial_hz());
        me.note_missed_period(&d, current + 2);
        assert!(me.late_notice.is_some() && me.notice.as_deref().is_some_and(|n| n.starts_with("Too late")));
        // FT8 period numbers are half FT4's: the tick would never reach the planned one.
        me.set_mode(FtxMode::Ft8);
        me.tick();
        assert!(me.late_notice.is_none());
        assert!(me.notice.as_deref().is_none_or(|n| !n.starts_with("Too late")), "{:?}", me.notice);
    }

    #[test]
    fn split_and_clear_spot() {
        assert_eq!(split_shift(1500), 0);
        assert_eq!(split_shift(2700), 1000);
        assert_eq!(split_shift(600), -1000);
        assert_eq!(clear_spot(&[1500, 1560], 1500, 50, (1000, 2600)).map(|f| f >= 1625 || f <= 1435), Some(true));
        assert_eq!(clear_spot(&[], 1500, 50, (1000, 2600)), Some(1500));
    }

    #[test]
    fn band_edges_follow_the_signal_not_just_the_dial() {
        assert!(band_edge_issue(14_074_000, 1500, FtxMode::Ft8).is_none());
        assert!(band_edge_issue(13_074_000, 1500, FtxMode::Ft8).unwrap().contains("amateur band"));
        // 14.348 MHz + 2900 Hz is past 14.350 MHz; 1500 Hz plus 50 Hz of FT8 still fits.
        assert!(band_edge_issue(14_348_000, 2900, FtxMode::Ft8).unwrap().contains("top of 20m"));
        assert!(band_edge_issue(14_348_000, 1500, FtxMode::Ft8).is_none());
        assert!(band_edge_issue(14_348_000, 1960, FtxMode::Ft8).is_some());
        // FT2's wider signal: a custom dial valid_ft2_dial accepts always passes.
        for hz in [14_084_000, 14_346_900] {
            assert!(crate::settings::valid_ft2_dial(hz).is_some());
            assert!(band_edge_issue(hz, 2900, FtxMode::Ft2).is_none(), "{hz}");
        }
        // A band outside the operating list, tuned by hand, keeps working, with its edges.
        assert!(band_edge_issue(432_174_000, 1500, FtxMode::Ft8).is_none());
        assert!(band_edge_issue(449_999_000, 1500, FtxMode::Ft8).unwrap().contains("top of 70cm"));
        assert!(band_edge_issue(0, 1500, FtxMode::Ft8).is_some());
    }

    #[test]
    fn late_start_ramps_in_instead_of_clicking() {
        let mut v = vec![1.0f32; 100];
        fade_in(&mut v, 40);
        assert_eq!(v[0], 0.0);
        assert!(v[..40].windows(2).all(|w| w[0] < w[1]));
        assert!((v[20] - 0.5).abs() < 1e-6);
        assert!(v[40..].iter().all(|s| *s == 1.0));
        let mut short = vec![1.0f32; 3];
        fade_in(&mut short, 40);
        assert_eq!(short[0], 0.0);
    }

    #[test]
    fn late_starts_never_cut_more_than_the_late_limit() {
        for m in [FtxMode::Ft8, FtxMode::Ft4] {
            let slot = 2_000_000;
            let start = m.start_of_slot(slot);
            let wave = start + m.tx_start();
            for (lead, handoff) in [(PTT_LEAD, HANDOFF), (0.5, HANDOFF), (0.5, FX4CR_HANDOFF)] {
                // A 0.5 s lead skips FT4's ramp instead of keying in the previous period.
                let early = start - handoff - 0.01;
                assert_eq!(on_time_slot(m, slot, early, lead, handoff, Inner::late_limit(m)), slot);
                assert!((tx_cut(m, slot, early, lead, handoff) - (lead - m.tx_start())).abs() < 1e-8);
                for limit in [Inner::late_limit(m), Inner::manual_late_limit(m)] {
                    // Late, but within the limit, counting both the PTT lead and handoff.
                    let latest = wave + limit - lead - handoff;
                    assert_eq!(on_time_slot(m, slot, latest - 0.001, lead, handoff, limit), slot, "{m}");
                    assert!(tx_cut(m, slot, latest - 0.001, lead, handoff) <= limit);
                    // Any later: the next period of the same parity, never the other one.
                    assert_eq!(on_time_slot(m, slot, latest + 0.001, lead, handoff, limit), slot + 2, "{m}");
                    assert_eq!(on_time_slot(m, slot, start + m.period() + 0.1, lead, handoff, limit), slot + 2);
                    assert_eq!(on_time_slot(m, slot, latest + 2.0 * m.period() + 0.001, lead, handoff, limit), slot + 4);
                }
            }
        }
    }

    #[test]
    fn a_click_too_late_for_its_reply_period_is_explained() {
        let m = FtxMode::Ft8;
        let heard = 2_000_000; // their CQ; the reply goes out in heard + 1
        let reply = m.start_of_slot(heard + 1);
        let (lead, handoff) = (PTT_LEAD.max(0.2), HANDOFF);
        let limit = Inner::manual_late_limit(m);
        // Picked 7.5 s into the reply period: still sent in it, about 7.5 s cut.
        let at = reply + 7.5;
        assert_eq!(on_time_slot(m, heard + 1, at, lead, handoff, limit), heard + 1);
        assert_eq!(missed_reply_period(m, heard, heard + 1, at), None);
        // The window closes 8 s of the message in: sent in the next period of that parity, said so.
        let until = limit + m.tx_start() - lead - handoff;
        assert!(until > 8.0 && until < 8.1, "{until}");
        let at = reply + until + 0.1;
        let planned = on_time_slot(m, heard + 1, at, lead, handoff, limit);
        assert_eq!(planned, heard + 3);
        let late = missed_reply_period(m, heard, planned, at).unwrap();
        assert!((late - (until + 0.1)).abs() < 1e-6);
        // Picked before the reply period, or during their next transmission (an older line):
        // the next period is the right one, nothing was missed.
        assert_eq!(missed_reply_period(m, heard, heard + 1, m.start_of_slot(heard) + 14.5), None);
        assert_eq!(missed_reply_period(m, heard, heard + 3, m.start_of_slot(heard + 2) + 5.0), None);
    }

    #[test]
    fn a_manual_call_deferred_during_scheduling_keeps_its_try_and_waits() {
        if !in_simulated_child("core::tests::a_manual_call_deferred_during_scheduling_keeps_its_try_and_waits") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let mut me = api.inner.lock().unwrap();
        me.watch_band();
        let m = me.mode();
        // The initial decision fit, but by the time the waveform is queued the slot has passed.
        let planned = m.slot(qso_common::now()) - 1;
        let d = Decode::new(planned - 1, m, -5, 0.1, 1200, "CQ KD0TST DM79", me.dial_hz());
        let ctx = me.context();
        me.engine.call_manually(&d, &ctx, m.start_of_slot(planned) + 7.9, Some(planned));
        me.schedule_manual(&d, &ctx);
        let queued = me.pending[0].slot;
        assert!(queued > planned);
        assert_eq!(me.engine.plan().unwrap().slot, queued);
        assert_eq!(me.engine.target().unwrap().hold_until, queued);
        assert_eq!(me.engine.target().unwrap().tries, 1);
        assert!(!me.events.iter().any(|e| e.text.contains("not counted as a try")));
        me.halt_tx();
    }

    /// FT4 keeps the wait for the next late-start window short.
    #[test]
    fn a_late_call_goes_out_in_the_current_period_without_using_a_try() {
        if !in_simulated_child("core::tests::a_late_call_goes_out_in_the_current_period_without_using_a_try") {
            return;
        }
        let m = FtxMode::Ft4;
        let (api, _jobs) = simulated_station(|s| s.mode = "FT4".into());
        let mut me = api.inner.lock().unwrap();
        me.radio.set_dial(14_080_000);
        me.watch_band();
        // Past the automation's limit (1.0 s into the period), well before the manual one (2.5 s).
        let into = |t: f64| t - m.start_of_slot(m.slot(t));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !(1.2..1.5).contains(&into(qso_common::now())) {
            assert!(std::time::Instant::now() < deadline, "missed the FT4 test window");
            std::thread::sleep(Duration::from_millis(20));
        }
        let slot = m.slot(qso_common::now());
        let d = Decode::new(slot - 1, m, -5, 0.1, 1200, "CQ KD0TST DM79", 14_080_000);
        let row = me.classify(&d, false);
        let id = row.id.to_string();
        me.rows.push_back(row);
        assert!(me.web_perform("call", Some(&id)).ok);
        assert!(me.running && me.notice.is_none(), "{:?}", me.notice);
        assert_eq!(me.pending.iter().map(|p| p.slot).collect::<Vec<_>>(), [slot]);
        // It ends when a whole message would.
        let end = m.start_of_slot(slot) + m.tx_start() + m.tx_duration() + 0.12;
        assert!((me.pending[0].off_at - end).abs() < 0.01, "{} {end}", me.pending[0].off_at);
        assert_eq!(me.engine.target().unwrap().tries, 0);
        assert!(me.events.iter().any(|e| e.text.contains("not counted as a try")));

        // The automation still leaves a period this far gone.
        me.halt_tx();
        assert!(me.pending.is_empty() && !me.running);
        me.schedule(TxPlan { slot, message: "CQ K1ABC FN42".into(), kind: TxKind::Cq, call: None });
        assert_eq!(me.pending.iter().map(|p| p.slot).collect::<Vec<_>>(), [slot + 2]);
        me.halt_tx();
    }

    #[test]
    fn replies_are_decided_in_time_to_key_the_next_period() {
        for m in [FtxMode::Ft8, FtxMode::Ft4] {
            // The decoded audio holds a whole frame sent at DT 0, with room for a late clock.
            assert!(m.decode_at() >= m.tx_start() + m.tx_duration() + 0.5, "{m}");
            // The external decoder's deadline still keys the radio on time for the next period.
            let decided = m.start_of_slot(0) + m.decode_at() + Jt9Decoder::period_timeout(m);
            assert!(tx_cut(m, 1, decided, PTT_LEAD, HANDOFF) <= 0.0, "{m}");
            // With the longest Tx delay, FT4 can cut its ramp.
            assert!(tx_cut(m, 1, decided, 0.5, HANDOFF) <= 0.05 + 1e-9, "{m}");
            // The additional wait stays within both modes' late-start limits.
            let late = decided + OPERATING_AUDIO_WAIT;
            assert!(tx_cut(m, 1, late, 0.5, HANDOFF) <= 0.16, "{m}");
            assert!(tx_cut(m, 1, late, 0.5, FX4CR_HANDOFF) <= Inner::late_limit(m), "{m}");
            // A whole FT8 or FT4 frame fits a period with the radio keyed before it.
            assert!(m.tx_start() - PTT_LEAD >= 0.0 && m.tx_start() + m.tx_duration() < m.period());
        }
    }

    #[test]
    fn redaction_masks_the_grid_case_insensitively() {
        assert_eq!(replace_ignoring_case("CQ K1ABC FN42 fn42ab", "fn42", "••••"), "CQ K1ABC •••• ••••ab");
        assert_eq!(replace_ignoring_case("é FN42", "FN42", "••••"), "é ••••");
        assert_eq!(replace_ignoring_case("FN42", "", "x"), "FN42");
    }

    fn simulated_station(configure: impl FnOnce(&mut Settings)) -> (crate::api::Api, Receiver<Job>) {
        let (jobs, jobs_rx) = mpsc::channel();
        let (decode_tx, _decode_rx) = mpsc::sync_channel(1);
        let (mut settings, origin) = Settings::load();
        settings.my_call = "K1ABC".into();
        settings.my_grid = "FN42".into();
        settings.mode = "FT8".into();
        settings.tx_freq = 1500;
        settings.auto_clear_freq = false;
        configure(&mut settings);
        let station = Inner::new(settings, origin, jobs, decode_tx);
        assert!(station.radio_connected());
        let diagnostics = station.diagnostics.clone();
        (crate::api::Api { inner: Arc::new(Mutex::new(station)), diagnostics }, jobs_rx)
    }

    fn api_json(api: &crate::api::Api, name: &str) -> serde_json::Value {
        use crate::web::Handler;
        serde_json::from_slice(&api.api(name, &HashMap::new(), true).unwrap()).unwrap()
    }

    #[test]
    fn nothing_is_sent_outside_a_band_or_over_an_swr_alert() {
        if !in_simulated_child("core::tests::nothing_is_sent_outside_a_band_or_over_an_swr_alert") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let start_why = || api_json(&api, "state")["startWhy"].as_str().unwrap().to_string();
        let mut me = api.inner.lock().unwrap();
        me.watch_band();
        assert!(me.can_start());

        // Off every band, or the signal past the band's top.
        me.radio.set_dial(13_074_000);
        assert!(!me.can_start());
        let result = me.web_perform("start", None);
        assert!(!result.ok && result.message.contains("amateur band"), "{}", result.message);
        me.radio.set_dial(14_348_000);
        me.s.tx_freq = 2900;
        assert!(!me.can_start());
        drop(me);
        assert!(start_why().contains("top of 20m"), "{}", start_why());
        let mut me = api.inner.lock().unwrap();
        let slot = me.mode().slot(qso_common::now()) + 2;
        let d = Decode::new(slot - 2, FtxMode::Ft8, -5, 0.1, 1200, "CQ KD0TST DM79", 14_348_000);
        me.call(d);
        assert!(!me.running && me.notice.as_deref().unwrap().contains("top of 20m"));

        // A transmission already decided on is refused at the edge, and the automation stops.
        let cq = TxPlan { slot, message: "CQ K1ABC FN42".into(), kind: TxKind::Cq, call: None };
        me.schedule(cq.clone());
        assert!(me.pending.is_empty() && !me.tx_queued());
        assert!(me.notice.as_deref().unwrap().contains("top of 20m"));
        // A clear-spot move stays inside the band, and its save waits until nothing is about to key.
        me.s.auto_clear_freq = true;
        me.schedule(cq);
        assert!(me.tx_queued());
        assert!(me.s.tx_freq + FtxMode::Ft8.bandwidth() <= 2000, "{}", me.s.tx_freq);
        assert!(me.settings_dirty);
        let ptt_at = me.pending[0].ptt_at;
        me.save_when_idle(ptt_at - 1.0);
        assert!(me.settings_dirty);
        me.save_when_idle(qso_common::now());
        assert!(!me.settings_dirty);
        assert_eq!(Settings::load().0.tx_freq, me.s.tx_freq);
        me.halt_tx();

        // Operating, then the dial leaves every band: stopped.
        me.s.tx_freq = 1500;
        me.radio.set_dial(14_074_000);
        me.watch_band();
        me.start();
        assert!(me.running);
        me.radio.set_dial(13_074_000);
        me.watch_band();
        assert!(!me.running);
        assert!(me.events.iter().any(|e| e.text.contains("outside the amateur bands")));

        // A Tune is stopped by a band change too.
        me.radio.set_dial(14_074_000);
        me.watch_band();
        me.start_tune();
        assert!(me.tuning && me.radio.transmitting());
        me.radio.set_dial(7_074_000);
        me.watch_band();
        assert!(!me.tuning && !me.radio.transmitting());
        me.radio.set_dial(13_074_000);
        me.notice = None;
        me.start_tune();
        assert!(!me.tuning && me.notice.as_deref().unwrap().contains("amateur band"));

        // An SWR alert holds Start, Call CQ and Call until it is dismissed.
        me.radio.set_dial(14_074_000);
        me.watch_band();
        me.trip_swr(4.0, 3.0);
        assert!(!me.can_start());
        assert_eq!(me.web_perform("start", None).message, "Dismiss the SWR alert first");
        me.s.manual_control = true;
        assert_eq!(me.web_perform("callCQ", None).message, "Dismiss the SWR alert first");
        me.call_cq_once();
        assert!(!me.running);
        let d = Decode::new(slot - 2, FtxMode::Ft8, -5, 0.1, 1200, "CQ KD0TST DM79", 14_074_000);
        me.call(d);
        assert!(!me.running && me.notice.as_deref() == Some("Dismiss the SWR alert first."));
        drop(me);
        assert_eq!(start_why(), "Dismiss the SWR alert first");
        let mut me = api.inner.lock().unwrap();
        assert!(me.web_perform("dismissSwr", None).ok);
        assert!(me.can_start());
        me.call_cq_once();
        assert!(me.running);
        me.halt_tx();
    }

    #[test]
    fn wsjtx_import_checks_like_the_settings_page() {
        if !in_simulated_child("core::tests::wsjtx_import_checks_like_the_settings_page") {
            return;
        }
        let (api, _jobs) = simulated_station(|_| {});
        let mut me = api.inner.lock().unwrap();
        let mut w = qso_common::WsjtxSettings {
            call: "NOT A CALL".into(), grid: "ZZ99".into(), baud: 38_400,
            tx_freq: 5000, tx_delay: 3.0, out_attenuation: -4.0, ..Default::default()
        };
        let text = me.apply_imported(&w);
        assert!(text.contains("Kept your call") && text.contains("Kept your grid"), "{text}");
        assert_eq!((me.s.my_call.as_str(), me.s.my_grid.as_str()), ("K1ABC", "FN42"));
        assert_eq!((me.s.tx_freq, me.s.tx_delay, me.s.attenuation), (2900, 0.5, 0.0));
        let saved = Settings::load().0;
        assert_eq!((saved.my_call.as_str(), saved.tx_freq, saved.tx_delay), ("K1ABC", 2900, 0.5));

        (w.call, w.grid) = (" kd0tst ".into(), "dm79AB".into());
        assert_eq!(me.apply_imported(&w), "Imported settings from WSJT-X");
        assert_eq!((me.s.my_call.as_str(), me.s.my_grid.as_str()), ("KD0TST", "DM79ab"));
        assert_eq!(me.engine.settings.my_call, "KD0TST");

        me.s.privacy_mode = true;
        (w.call, w.grid) = ("K1ABC".into(), "FN42".into());
        assert!(me.apply_imported(&w).contains("privacy mode"));
        assert_eq!((me.s.my_call.as_str(), me.s.my_grid.as_str()), ("KD0TST", "DM79ab"));
    }

    #[test]
    fn privacy_mode_hides_the_grid_and_home_position() {
        if !in_simulated_child("core::tests::privacy_mode_hides_the_grid_and_home_position") {
            return;
        }
        let (api, _jobs) = simulated_station(|s| s.my_grid = "FN42ab".into());
        {
            let mut me = api.inner.lock().unwrap();
            let now = qso_common::now();
            let slot = me.mode().slot(now);
            let d = Decode::new(slot, FtxMode::Ft8, -5, 0.1, 1200, "CQ KD0TST DM79", me.dial_hz());
            me.roster.push(RosterEntry {
                call: "KD0TST".into(), grid: "DM79".into(), snr: -5, freq: 1200, last_heard: now,
                message: d.message.clone(), kind: Kind::Cq, country: String::new(), continent: String::new(),
                km: Some(2500.0), bearing: Some(270.0), new_country: false, new_country_band: false,
                new_grid: false, worked_band: false, worked_any: false, lotw: false, directed: None, decode: d,
            });
            me.tx_text = "CQ K1ABC FN42".into();
            let dial = me.dial_hz();
            let mut mine = me.classify(&Decode::new(slot, FtxMode::Ft8, 0, 0.0, 1500, "KD0TST K1ABC FN42", dial), false);
            mine.kind = Kind::Mine;
            me.rows.push_back(mine);
            me.log("Home grid FN42ab is K1ABC's");
        }
        let open = api_json(&api, "map");
        assert_eq!(open["home"]["at"].as_array().unwrap().len(), 2);
        assert!(api_json(&api, "roster")["entries"][0]["dist"].as_str().is_some_and(|d| !d.is_empty()));

        api.inner.lock().unwrap().s.privacy_mode = true;
        let state = api_json(&api, "state");
        assert_eq!(state["txText"], "CQ •••••• ••••");
        assert!(state["events"].as_array().unwrap().iter().any(|e| e["text"] == "Home grid •••••• is ••••••'s"));
        let decodes = api_json(&api, "decodes").to_string();
        assert!(decodes.contains("KD0TST •••••• ••••") && !decodes.contains("FN42"), "{decodes}");
        let map = api_json(&api, "map");
        assert!(map["home"].is_null());
        let info = map["heard"][0]["info"].as_str().unwrap();
        assert!(!info.contains(&fmt::distance(2500.0)), "{info}");
        let roster = &api_json(&api, "roster")["entries"][0];
        assert!(roster["dist"].is_null() && roster["heading"].is_null());
        assert!(api_json(&api, "psk")["home"].is_null());
        for leak in ["FN42", "K1ABC"] {
            for name in ["state", "decodes", "roster", "map"] {
                assert!(!api_json(&api, name).to_string().to_uppercase().contains(leak), "{name}: {leak}");
            }
        }
    }

    #[test]
    fn portable_site_ends_at_midnight_even_on_the_home_grid() {
        use serde_json::json;
        if !in_simulated_child("core::tests::portable_site_ends_at_midnight_even_on_the_home_grid") {
            return;
        }
        let (api, jobs_rx) = simulated_station(|s| s.lotw_upload = false);
        let mut me = api.inner.lock().unwrap();
        let now = qso_common::now();
        let form = json!({
            "station":{"call":"K1ABC","grid":"FN42"}, "date":files::utc_day(now), "grid":"",
            "parks":[{"park":"US-0123","location":"US-MA"}],
        }).to_string();
        assert!(me.pota_action("potaStart", Some(&form)).ok);
        let until = Instant::now() + Duration::from_secs(10);
        while me.pota.state(&me.s, qso_common::now(), true)["activePark"].is_null() {
            jobs_rx.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap()(&mut me);
        }
        assert!(me.s.field_grid.is_none());
        me.check_field_day(now);
        assert!(me.notice.is_none());
        let tomorrow = now + 86_400.0;
        me.check_field_day(tomorrow);
        assert!(me.notice.as_deref().unwrap().starts_with("Field day ended"));
        assert!(me.pota.state(&me.s, tomorrow, true)["activePark"].is_null());
        let next = QsoRecord {
            call: "KD0TST".into(), grid: "DM79".into(), sent: "-09".into(), rcvd: "+02".into(),
            start: tomorrow, end: tomorrow + 30.0, band: me.band(), mode: me.mode(), dial_hz: me.dial_hz(),
            tx_freq: 1500, manual: true, answered_cq: true,
        };
        let attribution = me.pota.attribution(&me.s, &next);
        assert_eq!(attribution.log_record("plain", &Vec::new()), "plain");
        me.pota.queued(attribution);
        assert!(me.pota.state(&me.s, tomorrow, true)["lastIssue"].as_str().unwrap().contains("00:00 UTC"));
    }
}
