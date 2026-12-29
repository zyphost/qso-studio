//! The QSO sequencer.
//!
//! Times are seconds since 1970 (`f64`); functions that need the clock take it as `now` (pass
//! `qso_common::now()`).

use std::collections::HashMap;
use std::sync::Arc;

use qso_common::{Calls, CqInfo, FtxMode, Locator, Report};
use serde::{Deserialize, Serialize};

use crate::ftx::{trim_ws, Decode, FtxEncoder};

/// Long ago: 0001-01-01, in seconds since 1970.
const DISTANT_PAST: f64 = -62_135_596_800.0;

/// How QSO Studio operates (the same choices as QSO Pilot).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpMode {
    Run,
    #[default]
    Hunt,
    Auto,
}

impl OpMode {
    pub const ALL: [OpMode; 3] = [OpMode::Run, OpMode::Hunt, OpMode::Auto];

    /// The raw value ("run", "hunt", "auto").
    pub fn id(self) -> &'static str {
        match self {
            OpMode::Run => "run",
            OpMode::Hunt => "hunt",
            OpMode::Auto => "auto",
        }
    }
    pub fn from_id(s: &str) -> Option<OpMode> {
        OpMode::ALL.into_iter().find(|m| m.id() == s)
    }
    pub fn label(self) -> &'static str {
        match self {
            OpMode::Run => "CQ",
            OpMode::Hunt => "Answer",
            OpMode::Auto => "Adaptive",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            OpMode::Run => "Call CQ and work whoever answers.",
            OpMode::Hunt => "Answer other stations' CQs, new countries first, then the best signal.",
            OpMode::Auto => "Answer CQs first. When the band is quiet, call CQ for a few cycles, then go back to answering.",
        }
    }
}

/// The standard FT8/FT4 messages (WSJT-X's Tx1-Tx6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum TxKind {
    Grid = 1,
    Report,
    RogerReport,
    Rr73,
    SeventyThree,
    Cq,
}

impl TxKind {
    pub fn raw_value(self) -> i32 {
        self as i32
    }
    pub fn from_raw(v: i32) -> Option<TxKind> {
        match v {
            1 => Some(TxKind::Grid),
            2 => Some(TxKind::Report),
            3 => Some(TxKind::RogerReport),
            4 => Some(TxKind::Rr73),
            5 => Some(TxKind::SeventyThree),
            6 => Some(TxKind::Cq),
            _ => None,
        }
    }
    pub fn label(self) -> String {
        format!("Tx{}", self as i32)
    }
}

/// One transmission: `slot` is the period it goes out in.
#[derive(Debug, Clone, PartialEq)]
pub struct TxPlan {
    pub slot: i64,
    pub message: String,
    pub kind: TxKind,
    /// Who it's for (None for CQ).
    pub call: Option<String>,
}

/// A finished QSO, ready to log.
#[derive(Debug, Clone, PartialEq)]
pub struct QSORecord {
    pub call: String,
    pub grid: String,
    pub sent: String,
    pub rcvd: String,
    pub start: f64,
    pub end: f64,
    pub band: String,
    pub mode: FtxMode,
    pub dial_hz: u64,
    pub tx_freq: i32,
    /// Picked by hand (a click, or a one-shot call), not by the automation.
    pub manual: bool,
    /// We answered their CQ (hunting) rather than they answering ours (running).
    pub answered_cq: bool,
}

pub type WorkedOnBandFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;
pub type TierFn = Arc<dyn Fn(&str, Option<&str>) -> i32 + Send + Sync>;
pub type GoalMatchFn = Arc<dyn Fn(&Decode, &str, Option<&str>) -> bool + Send + Sync>;
pub type DirectedForMeFn = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;
pub type IsDxFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// A directed CQ word FT8 and FT4 can send ("CQ DX", "CQ POTA", "CQ 290"): empty, 1 to 4
/// letters A–Z, or 3 digits.
pub fn cq_word_ok(w: &str) -> bool {
    let n = w.len();
    n == 0 || (n <= 4 && w.bytes().all(|b| b.is_ascii_uppercase())) || (n == 3 && w.bytes().all(|b| b.is_ascii_digit()))
}

/// What the station knows that the sequencer needs (the log, country lookups and settings).
#[derive(Clone)]
pub struct EngineContext {
    pub band: String,
    pub dial_hz: u64,
    pub mode: FtxMode,
    pub tx_freq: i32,
    /// Worked on this band (and digital mode) before.
    pub worked_on_band: WorkedOnBandFn,
    /// Hunting priority: 3 new country, 2 new country on this band, 1 new grid on this band, 0 other.
    /// Arguments: call, grid.
    pub tier: TierFn,
    /// An explicitly enabled Hunt preference. Arguments: decode, cleaned call, grid.
    pub goal_match: Option<GoalMatchFn>,
    /// Whether a directed CQ ("CQ DX", "CQ EU", "CQ POTA"...) is for us. Arguments: word, caller.
    pub directed_for_me: DirectedForMeFn,
    /// A call in another country than ours (DX only). Argument: call.
    pub is_dx: IsDxFn,
}

impl Default for EngineContext {
    fn default() -> Self {
        EngineContext {
            band: String::new(),
            dial_hz: 0,
            mode: FtxMode::Ft8,
            tx_freq: 1500,
            worked_on_band: Arc::new(|_| false),
            tier: Arc::new(|_, _| 0),
            goal_match: None,
            directed_for_me: Arc::new(|_, _| false),
            is_dx: Arc::new(|_| true),
        }
    }
}

/// Classify a CQ against the station's Hunt rules. Live sequencing also
/// considers the period and temporarily skipped or ignored calls.
///
/// An AP decode (`d.ap != 0`) is never eligible here: the decoder assumed the "CQ", and such a
/// decode of a call never heard without that help is often false. The sequencer, which knows the
/// calls heard unaided lately, answers those it trusts.
pub fn eligible_cq(d: &Decode, settings: &EngineSettings, ctx: &EngineContext) -> Option<CqInfo> {
    if d.ap != 0 {
        return None;
    }
    cq_rules(d, settings, ctx)
}

/// The Hunt rules for a CQ, however it was decoded.
fn cq_rules(d: &Decode, settings: &EngineSettings, ctx: &EngineContext) -> Option<CqInfo> {
    let cq = CqInfo::parse(&d.message)?;
    let call = Calls::clean(&cq.call);
    if Calls::same(&call, &settings.my_call) || d.snr < settings.min_snr {
        return None;
    }
    if cq.directed.as_ref().is_some_and(|word| CqInfo::is_contest_word(word) || !(ctx.directed_for_me)(word, &call)) {
        return None;
    }
    if (settings.dx_only && !(ctx.is_dx)(&call)) || (settings.skip_worked && (ctx.worked_on_band)(&call)) {
        return None;
    }
    Some(cq)
}

impl EngineContext {
    pub fn new(band: &str, dial_hz: u64, mode: FtxMode, tx_freq: i32) -> EngineContext {
        EngineContext {
            band: band.to_string(),
            dial_hz,
            mode,
            tx_freq,
            ..Default::default()
        }
    }
}

impl std::fmt::Debug for EngineContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineContext")
            .field("band", &self.band)
            .field("dial_hz", &self.dial_hz)
            .field("mode", &self.mode)
            .field("tx_freq", &self.tx_freq)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSettings {
    pub my_call: String,
    pub my_grid: String,
    pub mode: OpMode,
    /// 0: even (first), 1: odd
    pub cq_parity: i64,
    /// "" or a directed CQ word, e.g. "DX", "POTA"
    pub cq_word: String,
    /// Tx1 calls / repeats before giving up (FT8): a 3rd call rarely gets an answer
    pub max_calls: i64,
    pub max_calls_ft4: i64,
    pub max_calls_ft2: i64,
    /// No repeat QSOs: skip stations already worked on this band today (UTC)
    pub skip_worked: bool,
    /// Auto: periods with nothing to answer before calling CQ
    pub auto_quiet_slots: i64,
    /// Auto: CQs before going back to hunting
    pub auto_cq_cycles: i64,
    /// Don't answer CQs weaker than this
    pub min_snr: i32,
    /// Stop after this long transmitting with no replies (0: off)
    pub watchdog_minutes: i64,
    /// Hunt and Auto answer only CQs from other countries (stations calling us are still answered)
    pub dx_only: bool,
}

impl Default for EngineSettings {
    fn default() -> Self {
        EngineSettings {
            my_call: String::new(),
            my_grid: String::new(),
            mode: OpMode::Hunt,
            cq_parity: 0,
            cq_word: String::new(),
            max_calls: 2,
            max_calls_ft4: 2,
            max_calls_ft2: 2,
            skip_worked: true,
            auto_quiet_slots: 4,
            auto_cq_cycles: 3,
            min_snr: -24,
            watchdog_minutes: 20,
            dx_only: false,
        }
    }
}

impl EngineSettings {
    pub fn grid4(&self) -> String {
        self.my_grid.chars().take(4).collect()
    }
    pub fn limit(&self, m: FtxMode) -> i64 {
        match m {
            FtxMode::Ft8 => self.max_calls,
            FtxMode::Ft4 => self.max_calls_ft4,
            FtxMode::Ft2 => self.max_calls_ft2,
        }
    }
}

/// Where a QSO is (QSOEngine.Step).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    Calling,
    Report,
    RogerReport,
    Rr73,
    SeventyThree,
}

impl Step {
    pub fn raw_value(self) -> &'static str {
        match self {
            Step::Calling => "calling",
            Step::Report => "report",
            Step::RogerReport => "rogerReport",
            Step::Rr73 => "rr73",
            Step::SeventyThree => "seventyThree",
        }
    }
}

/// The station being worked (QSOEngine.Target).
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub call: String,
    pub grid: String,
    /// The period parity they transmit on
    pub parity: i64,
    pub freq: i32,
    pub snr: i32,
    /// Report we sent ("-07")
    pub sent: String,
    /// Report they sent us
    pub rcvd: String,
    pub start: f64,
    pub step: Step,
    /// Transmissions of the current message
    pub tries: i64,
    /// Periods they spent answering someone else while we called
    pub busy: i64,
    /// Picked by the operator (a double-click): the automation leaves it alone
    pub manual: bool,
    /// A manual call too late for its first period: the period it goes out in
    pub hold_until: i64,
    /// A busy station we kept calling is free again: one more call was granted
    pub freed: bool,
    /// We answered their CQ (vs. they answered ours)
    pub answered_cq: bool,
}

impl Target {
    /// A new target, nothing exchanged yet (sent, rcvd "", tries, busy, hold_until 0, flags off).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        call: &str,
        grid: &str,
        parity: i64,
        freq: i32,
        snr: i32,
        start: f64,
        step: Step,
        answered_cq: bool,
    ) -> Target {
        Target {
            call: call.to_string(),
            grid: grid.to_string(),
            parity,
            freq,
            snr,
            sent: String::new(),
            rcvd: String::new(),
            start,
            step,
            tries: 0,
            busy: 0,
            manual: false,
            hold_until: 0,
            freed: false,
            answered_cq,
        }
    }
}

/// What the engine reports (QSOEngine.Event).
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Info(String),
    Logged(QSORecord),
    Started(String),
    GaveUp(String),
    Watchdog,
}

/// A message addressed to someone: "TO FROM payload".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directed {
    pub to: String,
    pub from: String,
    /// grid, report, R-report, RR73, RRR, 73 or ""
    pub payload: String,
}

impl Directed {
    pub fn grid(&self) -> Option<String> {
        if Locator::is_grid(&self.payload) {
            Some(self.payload.clone())
        } else {
            None
        }
    }
    pub fn report(&self) -> Option<i32> {
        Report::parse(&self.payload).and_then(|(v, roger)| if roger { None } else { Some(v) })
    }
    pub fn roger_report(&self) -> Option<i32> {
        Report::parse(&self.payload).and_then(|(v, roger)| if roger { Some(v) } else { None })
    }
    pub fn is_signoff(&self) -> bool {
        ["RR73", "RRR", "73"].contains(&self.payload.as_str())
    }
}

#[derive(Debug, Clone)]
struct Caller {
    decode: Decode,
    msg: Directed,
    seen: i64,
}

#[derive(Debug, Clone)]
struct Abandoned {
    t: Target,
    at: f64,
    rounds: i64,
}

/// The QSO sequencer: decides, once a period, what (if anything) to transmit in the next one.
/// Pure logic (no clock, audio or radio), so it can be tested by feeding it decodes.
#[derive(Debug, Clone)]
pub struct QSOEngine {
    pub settings: EngineSettings,
    running: bool,
    target: Option<Target>,
    plan: Option<TxPlan>,
    phase: String,
    /// Auto: CQ cycles still to call
    cq_left: i64,
    last_qso: Option<QSORecord>,

    quiet_slots: i64,
    /// Stations the automation won't pick (call) for a while: it gave up on them, or just logged
    /// them. Their replies to us are still answered.
    skip_until: HashMap<String, f64>,
    /// Stations the operator skipped: ignored completely for a while, replies included.
    ignore_until: HashMap<String, f64>,
    /// Started by a double-click while stopped: one QSO, then stop (as in WSJT-X).
    one_shot: bool,
    /// A one-shot run has had a QSO going (a one-shot CQ stops only once one is over).
    one_shot_had_target: bool,
    /// Stop as soon as no QSO is in progress (switching from automatic to manual).
    stop_when_idle: bool,
    last_plan_at: f64,
    busy_count: HashMap<String, i64>,
    /// (call, at, record)
    last_finished: Option<(String, f64, QSORecord)>,
    last_reply_at: f64,
    callers: Vec<Caller>,
    dupe_noted: HashMap<String, f64>,
    rr73_repeats: i64,
    /// When each call was last decoded without a-priori help: an AP decode "MYCALL X …" from a
    /// call never heard that way is usually false (the decoder assumed our call).
    heard_at: HashMap<String, f64>,
    /// Stations heard sending several answers in one message (`"A RR73; B <C> -05"`): an FT8
    /// DXpedition Fox (or MSHV multi-stream). Worked as WSJT-X's Hound mode does.
    foxes: HashMap<String, f64>,
    /// QSOs finished in the last 3 minutes, by base call: repeats get RR73 again, never a 2nd log.
    /// (at, record)
    recent: HashMap<String, (f64, QSORecord)>,
    /// Mid-QSO give-ups: their repeats within 5 minutes resume the same QSO (grid, start, report
    /// kept), for one more round; after a second give-up they're left alone for 5 minutes.
    abandoned: HashMap<String, Abandoned>,
}

impl QSOEngine {
    /// Periods to keep calling a new country that's working someone else (a pileup).
    pub const MAX_BUSY_NEW_COUNTRY: i64 = 8;

    /// A stopped engine. `now`: the clock (the last reply time starts there).
    pub fn new(now: f64) -> QSOEngine {
        QSOEngine {
            settings: EngineSettings::default(),
            running: false,
            target: None,
            plan: None,
            phase: "Stopped".to_string(),
            cq_left: 0,
            last_qso: None,
            quiet_slots: 0,
            skip_until: HashMap::new(),
            ignore_until: HashMap::new(),
            one_shot: false,
            one_shot_had_target: false,
            stop_when_idle: false,
            last_plan_at: DISTANT_PAST,
            busy_count: HashMap::new(),
            last_finished: None,
            last_reply_at: now,
            callers: Vec::new(),
            dupe_noted: HashMap::new(),
            rr73_repeats: 0,
            heard_at: HashMap::new(),
            foxes: HashMap::new(),
            recent: HashMap::new(),
            abandoned: HashMap::new(),
        }
    }

    pub fn running(&self) -> bool {
        self.running
    }
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }
    pub fn plan(&self) -> Option<&TxPlan> {
        self.plan.as_ref()
    }

    /// An FT2 frame was rejected before transmission, so it didn't use a retry.
    pub fn ft2_tx_missed(&mut self, slot: i64) {
        let Some(plan) = self.plan.take_if(|p| p.slot == slot) else { return };
        if let Some(target) = &mut self.target {
            if plan.call.as_deref().is_some_and(|c| Calls::same(c, &target.call)) {
                target.tries = (target.tries - 1).max(0);
            }
        } else if plan.kind == TxKind::Cq && self.settings.mode == OpMode::Auto {
            self.cq_left += 1;
        }
    }

    /// Waveform preparation can move the first manual transmission to a later period.
    /// Hold the sequence until then. Only a truncated opening call can earn an extra try.
    pub fn manual_tx_scheduled(&mut self, slot: i64, very_late: bool, ctx: &EngineContext) -> bool {
        let (Some(t), Some(plan)) = (&mut self.target, &mut self.plan) else {
            return false;
        };
        if !t.manual || plan.slot != t.hold_until {
            return false;
        }
        plan.slot = slot;
        t.hold_until = slot;
        if !very_late || t.step != Step::Calling {
            return false;
        }
        t.tries = 0;
        self.phase = self.describe(ctx, &[]);
        true
    }
    pub fn phase(&self) -> &str {
        &self.phase
    }
    /// Auto: CQ cycles still to call (i64::MAX in Run).
    pub fn cq_left(&self) -> i64 {
        self.cq_left
    }
    pub fn last_qso(&self) -> Option<&QSORecord> {
        self.last_qso.as_ref()
    }

    /// Decoded without a-priori help in the last 30 minutes (an AP decode of a call never heard
    /// that way is usually false: the decoder assumed part of it).
    fn heard_unaided(&self, call: &str, now: f64) -> bool {
        self.heard_at.get(&Calls::station(call)).is_some_and(|t| now - t <= 1800.0)
    }

    pub fn is_fox(&self, call: &str, now: f64) -> bool {
        self.foxes
            .get(&Calls::station(call))
            .map(|t| now - t < 3600.0)
            .unwrap_or(false)
    }

    /// Splits a decoded message into directed parts (two for `"A RR73; B <C> -05"`).
    pub fn directed(message: &str) -> Vec<Directed> {
        let t = Calls::tokens(message);
        if let Some(first) = t.first() {
            if first == "CQ" || first == "QRZ" || first == "DE" {
                return vec![];
            }
        }
        if let Some(semi) = t.iter().position(|x| x.ends_with(';')) {
            if semi == 1 && t.len() >= 5 {
                // Fox/Hound and MSHV multi-answer: "A RR73; B <C> -05" -> C sends RR73 to A and -05 to B.
                let fox = Calls::clean(&t[3]);
                return vec![
                    Directed {
                        to: Calls::clean(&t[0]),
                        from: fox.clone(),
                        payload: "RR73".to_string(),
                    },
                    Directed {
                        to: Calls::clean(&t[2]),
                        from: fox,
                        payload: if t.len() > 4 {
                            t[4].clone()
                        } else {
                            String::new()
                        },
                    },
                ];
            }
        }
        if !(t.len() >= 2
            && Calls::is_callsign(&Calls::clean(&t[0]))
            && Calls::is_callsign(&Calls::clean(&t[1])))
        {
            return vec![];
        }
        let mut payload = if t.len() >= 3 {
            t[2].clone()
        } else {
            String::new()
        };
        if payload == "R" && t.len() >= 4 {
            payload = t[3].clone(); // "A B R FN42": roger + grid
        }
        vec![Directed {
            to: Calls::clean(&t[0]),
            from: Calls::clean(&t[1]),
            payload,
        }]
    }

    // MARK: Control

    /// Starts automation. `one_shot`: a single QSO started by hand (usually false).
    pub fn start(&mut self, now: f64, one_shot: bool) {
        self.running = true;
        self.one_shot = one_shot;
        self.one_shot_had_target = false;
        self.stop_when_idle = false;
        self.last_reply_at = now;
        self.quiet_slots = 0;
        self.cq_left = if self.settings.mode == OpMode::Run {
            i64::MAX
        } else {
            0
        };
        self.phase = "Starting at the next period".to_string();
    }

    /// Stops automation. The current transmission (if any) is the station's to halt.
    /// `why` becomes the phase shown (usually "Stopped").
    pub fn stop(&mut self, why: &str) {
        self.running = false;
        self.one_shot = false;
        self.one_shot_had_target = false;
        self.stop_when_idle = false;
        self.target = None;
        self.plan = None;
        self.callers.clear();
        self.skip_until.clear(); // the automation's give-ups; the operator's skips stay
        self.busy_count.clear();
        self.phase = why.to_string();
    }

    /// Whether the current run is a single QSO started by hand.
    pub fn is_one_shot(&self) -> bool {
        self.running && self.one_shot
    }

    /// Lets the QSO in progress finish, then stops (nothing in progress: stops now).
    /// `why` as for `stop` (usually "Stopped").
    pub fn finish_then_stop(&mut self, why: &str) {
        if !self.running {
            return;
        }
        if self.target.is_none() {
            self.stop(why);
        } else {
            self.stop_when_idle = true;
            self.one_shot = true;
        }
    }

    pub fn set_mode(&mut self, m: OpMode) {
        self.settings.mode = m;
        self.cq_left = if m == OpMode::Run { i64::MAX } else { 0 };
        self.quiet_slots = 0;
    }

    /// Abandons the current QSO (and skips that station for 10 minutes).
    pub fn skip(&mut self, now: f64) -> Option<Event> {
        let t = self.target.take()?;
        self.ignore_until.insert(t.call.clone(), now + 10.0 * 60.0);
        self.plan = None;
        Some(Event::GaveUp(t.call))
    }

    /// Starts a QSO by hand (a double-click on a decode), like WSJT-X. Returns no `Started`
    /// event when there's nothing to answer in that message. Started while stopped, it's one QSO:
    /// the engine stops when it's over.
    /// `earliest`: the first period a transmission can still start in (a double-click late in a
    /// period misses the next one); the call goes out in the first one of the right parity.
    pub fn call_manually(
        &mut self,
        d: &Decode,
        ctx: &EngineContext,
        now: f64,
        earliest: Option<i64>,
    ) -> Vec<Event> {
        let mut events: Vec<Event> = Vec::new();
        let me = self.settings.my_call.clone();
        let mut t: Option<Target> = None;
        let parts = Self::directed(&d.message);
        if let Some(cq) =
            CqInfo::parse(&d.message).filter(|cq| !Calls::same(&Calls::clean(&cq.call), &me))
        {
            t = Some(Target::new(
                &Calls::clean(&cq.call),
                cq.grid.as_deref().unwrap_or(""),
                d.parity(),
                d.freq,
                d.snr,
                now,
                Step::Calling,
                true,
            ));
        } else if let Some(m) = parts
            .iter()
            .find(|m| Calls::same(&m.to, &me))
            .filter(|m| !Calls::same(&m.from, &me))
        {
            t = self.reply(m, d, now);
            if t.is_none() {
                t = self.finishing(m, d, ctx, now, &mut events);
            }
        } else if let Some(m) = parts.first().filter(|m| {
            Calls::is_callsign(&m.from) && !m.from.starts_with('<') && !Calls::same(&m.from, &me)
        }) {
            t = Some(Target::new(
                &m.from,
                &m.grid().unwrap_or_default(),
                d.parity(),
                d.freq,
                d.snr,
                now,
                Step::Calling,
                true,
            ));
        }
        let Some(mut t) = t else { return events };
        // Transmit in the next period of the opposite parity (a later one if that's too late).
        let mut next = d.slot + 1;
        if let Some(e) = earliest {
            if e > next {
                next += (e - next) + ((e - next) & 1);
            }
        }
        t.manual = true;
        t.hold_until = next;
        self.skip_until.remove(&t.call);
        self.ignore_until.remove(&t.call);
        events.push(Event::Started(t.call.clone()));
        self.plan = self.message_for(&t).map(|m| TxPlan {
            slot: next,
            message: m,
            kind: Self::kind_for(t.step),
            call: Some(t.call.clone()),
        });
        if self.plan.is_some() {
            self.last_plan_at = now;
        }
        t.tries = 1;
        self.target = Some(t);
        self.last_reply_at = now;
        if !self.running {
            self.start(now, true);
        }
        self.phase = self.describe(ctx, &[]);
        events
    }

    /// A double-click on their R-report, RR73 or RRR: finish the QSO as WSJT-X does (RR73 or 73),
    /// logging it, with what we know of it (the QSO in progress, or the one just finished).
    fn finishing(
        &mut self,
        m: &Directed,
        d: &Decode,
        ctx: &EngineContext,
        now: f64,
        events: &mut Vec<Event>,
    ) -> Option<Target> {
        let known: Option<Target> = self
            .target
            .clone()
            .filter(|t| Calls::same(&t.call, &m.from))
            .or_else(|| {
                self.last_finished.as_ref().and_then(|(call, _, record)| {
                    if Calls::same(call, &m.from) {
                        let mut t = Target::new(
                            call,
                            &record.grid,
                            d.parity(),
                            d.freq,
                            d.snr,
                            record.start,
                            Step::Rr73,
                            false,
                        );
                        t.sent = record.sent.clone();
                        t.rcvd = record.rcvd.clone();
                        Some(t)
                    } else {
                        None
                    }
                })
            });
        let mut t = known.unwrap_or_else(|| {
            Target::new(
                &m.from,
                &m.grid().unwrap_or_default(),
                d.parity(),
                d.freq,
                d.snr,
                now,
                Step::Calling,
                true,
            )
        });
        t.parity = d.parity();
        t.freq = d.freq;
        if t.sent.is_empty() {
            t.sent = Report::format(d.snr);
        }
        if let Some(r) = m.roger_report() {
            t.rcvd = Report::received(r);
            t.step = Step::Rr73;
        } else if m.payload == "RR73" || m.payload == "RRR" {
            t.step = Step::SeventyThree;
        } else {
            return None; // 73: nothing to send
        }
        if let Some(rec) = self.log_record(&t, ctx, now) {
            events.push(Event::Logged(rec));
        }
        Some(t)
    }

    // MARK: Each period

    /// Called after period `slot` is over (decoded, or transmitted in). Sets `plan` for `slot + 1`.
    /// `heard` is false when we couldn't listen in that period (we were transmitting, or no audio).
    pub fn process(
        &mut self,
        slot: i64,
        decodes: &[Decode],
        heard: bool,
        ctx: &EngineContext,
        now: f64,
    ) -> Vec<Event> {
        let mut events: Vec<Event> = Vec::new();
        let me = self.settings.my_call.clone();
        let next = slot + 1;
        self.plan = None;
        for d in decodes.iter().filter(|d| d.ap == 0) {
            if let Some(cq) = CqInfo::parse(&d.message) {
                self.heard_at.insert(Calls::station(&cq.call), now);
            }
            let parts = Self::directed(&d.message);
            for m in &parts {
                self.heard_at.insert(Calls::station(&m.from), now);
            }
            if parts.len() == 2 {
                self.foxes.insert(Calls::station(&parts[0].from), now);
            }
        }
        if self.foxes.len() > 200 {
            self.foxes.retain(|_, t| now - *t < 3600.0);
        }
        if self.heard_at.len() > 2000 {
            self.heard_at.retain(|_, t| now - *t < 1800.0);
        }
        if !(self.running && !me.is_empty()) {
            if self.running {
                self.phase = "Set your callsign in Settings".to_string();
            }
            return vec![];
        }
        self.skip_until.retain(|_, t| *t > now);
        if self.target.is_some() {
            self.one_shot_had_target = true;
        }
        self.ignore_until.retain(|_, t| *t > now);
        // Notes older than 10 minutes count as none: drop them, or a days-long run keeps them all.
        if self.dupe_noted.len() > 100 {
            self.dupe_noted.retain(|_, t| now - *t <= 600.0);
        }

        // A manual call made too late for its first period: nothing is decided until it's gone out
        // (silence before then isn't an answer missed). The plan is the deferred transmission.
        if let Some(t) = self.target.clone() {
            if t.hold_until >= next {
                if let Some(text) = self.message_for(&t) {
                    self.plan = Some(TxPlan {
                        slot: t.hold_until,
                        message: text,
                        kind: Self::kind_for(t.step),
                        call: Some(t.call.clone()),
                    });
                    self.phase = self.describe(ctx, &[]);
                    return events;
                }
            }
        }

        // Everything addressed to us this period.
        let mut to_me: Vec<(Decode, Directed)> = Vec::new();
        for d in decodes {
            for m in Self::directed(&d.message) {
                if !(Calls::same(&m.to, &me)
                    && !Calls::same(&m.from, &me)
                    && !self.ignore_until.contains_key(&m.from))
                {
                    continue;
                }
                // An AP decode from a station we're not working, not heard unaided lately: likely false.
                let target_call = self
                    .target
                    .as_ref()
                    .map(|t| t.call.clone())
                    .unwrap_or_default();
                if d.ap != 0 && !Calls::same(&m.from, &target_call) && !self.heard_unaided(&m.from, now) {
                    continue;
                }
                FtxEncoder::remember(&m.from);
                to_me.push((d.clone(), m));
            }
        }
        if !to_me.is_empty() {
            self.last_reply_at = now;
        }

        // 1. The QSO in progress.
        if let Some(mut t) = self.target.clone() {
            if heard && slot & 1 == t.parity {
                let mine = to_me
                    .iter()
                    .find(|(_, m)| Calls::same(&m.from, &t.call))
                    .cloned();
                let busy_before = t.busy;
                let works_other = |call: &str, signoff_too: bool| {
                    decodes.iter().any(|d| {
                        Self::directed(&d.message).iter().any(|m| {
                            Calls::same(&m.from, call)
                                && !Calls::same(&m.to, &me)
                                && (signoff_too || !m.is_signoff())
                        })
                    })
                };
                let grid_opt = |t: &Target| {
                    if t.grid.is_empty() {
                        None
                    } else {
                        Some(t.grid.clone())
                    }
                };
                if let Some((d, m)) = &mine {
                    t.snr = d.snr;
                    t.freq = d.freq;
                    if let Some(g) = m.grid() {
                        t.grid = g;
                    }
                    self.advance(&mut t, m, ctx, now, &mut events);
                } else if t.step == Step::Calling && self.is_fox(&t.call, now) {
                    // A Fox works several Hounds at once, so it always looks busy: keep calling, as
                    // WSJT-X's Hound mode does, for up to 5 minutes (its Hound watchdog). Those periods
                    // don't count as tries.
                    if now - t.start > 300.0 {
                        events.push(Event::Info(format!(
                            "No answer from {} (Fox) in 5 minutes; stopped calling",
                            t.call
                        )));
                        events.push(Event::GaveUp(t.call.clone()));
                        self.target = None;
                        return self.finish_period(slot, heard, &to_me, decodes, ctx, now, events);
                    }
                    t.tries = (t.tries - 1).max(0);
                    self.target = Some(t.clone());
                } else if t.step == Step::Calling
                    && (t.manual
                        || ((ctx.tier)(&t.call, grid_opt(&t).as_deref()) >= 3
                            && t.busy < Self::MAX_BUSY_NEW_COUNTRY))
                    && works_other(&t.call, true)
                {
                    // A station you picked by hand, or a new country, is working someone else: keep
                    // calling (they pick their next caller from those still calling). Those periods
                    // don't count as tries. A new country busy for too long is left like any other.
                    t.busy += 1;
                    t.tries = (t.tries - 1).max(0);
                    self.target = Some(t.clone());
                    if t.busy == 1 {
                        events.push(Event::Info(format!(
                            "{} is working someone else; still calling ({})",
                            t.call,
                            if t.manual {
                                "you picked them"
                            } else {
                                "new country"
                            }
                        )));
                    }
                } else if t.step == Step::Calling && works_other(&t.call, true) {
                    // They're working someone else: don't wait for them, go after another station now.
                    // Left alone for 2 minutes (10 if it keeps happening); a later answer is still taken.
                    let n = self.busy_count.get(&t.call).copied().unwrap_or(0) + 1;
                    self.busy_count.insert(t.call.clone(), n);
                    self.skip_until.insert(
                        t.call.clone(),
                        now + if n > 1 { 10.0 * 60.0 } else { 2.0 * 60.0 },
                    );
                    events.push(Event::Info(format!(
                        "{} is working someone else, moving on",
                        t.call
                    )));
                    events.push(Event::GaveUp(t.call.clone()));
                    self.target = None;
                    return self.finish_period(slot, heard, &to_me, decodes, ctx, now, events);
                } else if (t.step == Step::Report || t.step == Step::RogerReport)
                    && !self.is_fox(&t.call, now)
                    && works_other(&t.call, false)
                {
                    // Mid-QSO they went on to work someone else: after a second time, let them go.
                    t.busy += 1;
                    if t.busy >= 2 {
                        events.push(Event::Info(format!(
                            "{} went on to work someone else; QSO not completed",
                            t.call
                        )));
                        events.push(Event::GaveUp(t.call.clone()));
                        self.target = None;
                        return self.finish_period(slot, heard, &to_me, decodes, ctx, now, events);
                    }
                    self.target = Some(t.clone());
                } else if t.step == Step::Rr73 {
                    // RR73 sent and logged; silence means they have it.
                    self.target = None;
                    return self.finish_period(slot, heard, &to_me, decodes, ctx, now, events);
                }
                // A station we kept calling while it worked others is free again (calling CQ, say):
                // at least one more call before giving up, or we'd quit just as our chance comes.
                if self.target.is_some()
                    && mine.is_none()
                    && t.step == Step::Calling
                    && busy_before > 0
                    && t.busy == busy_before
                    && !t.freed
                {
                    t.freed = true;
                    t.tries = t.tries.min(self.limit_for(&t, ctx.mode) - 1);
                }
                if self.target.is_some() {
                    self.target = Some(t);
                }
                if let Some(tt) = &self.target {
                    if tt.step == Step::SeventyThree && tt.tries >= 1 && mine.is_none() {
                        self.target = None; // 73 sent: done
                    }
                }
            }
        }

        // Still waiting for a first answer and a new country calls CQ: go for that instead.
        if let Some(t) = self.target.clone() {
            let grid = if t.grid.is_empty() {
                None
            } else {
                Some(t.grid.as_str())
            };
            if t.step == Step::Calling
                && !t.manual
                && heard
                && self.settings.mode != OpMode::Run
                && (ctx.tier)(&t.call, grid) < 3
            {
                let dx = decodes
                    .iter()
                    .filter_map(|d| {
                        if d.slot != slot {
                            return None;
                        }
                        let (cq, call) = self.answerable_cq(d, ctx, now)?;
                        if Calls::same(&call, &t.call) || (ctx.tier)(&call, cq.grid.as_deref()) < 3 {
                            return None;
                        }
                        Some((d, cq))
                    })
                    // The strongest; the last of equal maxima (as max_by_key returns).
                    .max_by_key(|(d, _)| d.snr);
                if let Some((_, cq)) = dx {
                    self.skip_until.insert(t.call.clone(), now + 2.0 * 60.0);
                    events.push(Event::Info(format!(
                        "New country {} is calling CQ: leaving {} for it",
                        Calls::clean(&cq.call),
                        t.call
                    )));
                    events.push(Event::GaveUp(t.call.clone()));
                    self.target = None;
                }
            }
        }

        // Too many tries without progress. Once they've answered, the QSO is worth twice the
        // patience (WSJT-X never gives up on its own): repeats often get through.
        if let Some(t) = self.target.clone() {
            if next & 1 != t.parity && t.tries >= self.limit_for(&t, ctx.mode) {
                if t.step == Step::Report || t.step == Step::RogerReport {
                    let k = Calls::station(&t.call);
                    let prev = self
                        .abandoned
                        .get(&k)
                        .and_then(|a| {
                            if now - a.at < 300.0 {
                                Some(a.rounds)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    self.abandoned.insert(
                        k,
                        Abandoned {
                            t: t.clone(),
                            at: now,
                            rounds: prev + 1,
                        },
                    );
                    if self.abandoned.len() > 50 {
                        self.abandoned.retain(|_, a| now - a.at < 300.0);
                    }
                }
                if t.step != Step::Rr73 && t.step != Step::SeventyThree {
                    events.push(Event::Info(format!(
                        "No reply from {} after {} tries",
                        t.call, t.tries
                    )));
                    events.push(Event::GaveUp(t.call.clone()));
                    self.skip_until.insert(t.call.clone(), now + 10.0 * 60.0);
                }
                self.target = None;
            }
        }

        self.finish_period(slot, heard, &to_me, decodes, ctx, now, events)
    }

    /// Picks the next transmission once the QSO in progress (if any) has been handled.
    #[allow(clippy::too_many_arguments)]
    fn finish_period(
        &mut self,
        slot: i64,
        heard: bool,
        to_me: &[(Decode, Directed)],
        decodes: &[Decode],
        ctx: &EngineContext,
        now: f64,
        events: Vec<Event>,
    ) -> Vec<Event> {
        let mut events = events;
        let next = slot + 1;
        let next_parity = next & 1;

        // Callers (answering our CQ, or calling us out of the blue), kept for two of their periods.
        let target_call = self
            .target
            .as_ref()
            .map(|t| t.call.clone())
            .unwrap_or_default();
        self.callers
            .retain(|c| slot - c.seen <= 2 && !Calls::same(&c.msg.from, &target_call));
        for (d, m) in to_me {
            if Calls::same(&m.from, &target_call) {
                continue;
            }
            self.callers.retain(|c| !Calls::same(&c.msg.from, &m.from));
            self.callers.push(Caller {
                decode: d.clone(),
                msg: m.clone(),
                seen: slot,
            });
        }
        // Someone is answering us while we're still calling a station that hasn't: take the
        // station that answered (unless the operator picked the one we're calling). Only one we'd
        // answer: a sign-off or a repeat caller already worked would drop them for nothing.
        if let Some(t) = self.target.clone() {
            if t.step == Step::Calling && !t.manual && self.settings.mode != OpMode::Run {
                let found = self.callers.iter().find(|c| {
                    if c.seen != slot {
                        return false;
                    }
                    let Some(r) = self.reply(&c.msg, &c.decode, now) else {
                        return false;
                    };
                    if self
                        .abandoned
                        .get(&Calls::station(&r.call))
                        .map(|a| now - a.at < 300.0)
                        == Some(true)
                        && r.step != Step::Rr73
                    {
                        return false; // not over a fresh pick
                    }
                    r.step == Step::Rr73
                        || !(self.settings.skip_worked && (ctx.worked_on_band)(&r.call))
                });
                if let Some(c) = found {
                    events.push(Event::Info(format!(
                        "{} is answering you: leaving {} for them",
                        c.msg.from, t.call
                    )));
                    events.push(Event::GaveUp(t.call.clone()));
                    self.target = None;
                }
            }
        }

        // Watchdog: transmitting for a long time and nobody answers. Time spent only listening
        // (nothing sent for two periods) doesn't count.
        if now - self.last_plan_at > 2.5 * ctx.mode.period() {
            self.last_reply_at = now;
        }
        if self.settings.watchdog_minutes > 0
            && now - self.last_reply_at > self.settings.watchdog_minutes as f64 * 60.0
        {
            let why = format!(
                "Stopped: no replies for {} minutes (Tx watchdog)",
                self.settings.watchdog_minutes
            );
            self.stop(&why);
            events.push(Event::Watchdog);
            return events;
        }

        if self.target.is_some() {
            self.one_shot_had_target = true;
        }
        // A one-shot QSO ends when its station is done; a one-shot CQ (Run) once a caller's QSO is.
        if self.target.is_none()
            && (self.stop_when_idle
                || (self.one_shot
                    && (self.settings.mode != OpMode::Run || self.one_shot_had_target)))
        {
            let (lf_call, lf_at) = self
                .last_finished
                .as_ref()
                .map(|(c, at, _)| (c.clone(), *at))
                .unwrap_or((String::new(), DISTANT_PAST));
            let done = self
                .last_qso
                .as_ref()
                .map(|q| Calls::same(&q.call, &lf_call) && now - lf_at < 120.0)
                == Some(true);
            let why = if done {
                format!("Done: {} logged", lf_call)
            } else {
                "Stopped".to_string()
            };
            self.stop(&why);
            return events;
        }
        if self.target.is_none() {
            self.pick_next(slot, heard, decodes, ctx, now, &mut events);
        }

        if let Some(mut t) = self.target.clone() {
            if next_parity != t.parity {
                if let Some(text) = self.message_for(&t) {
                    self.plan = Some(TxPlan {
                        slot: next,
                        message: text,
                        kind: Self::kind_for(t.step),
                        call: Some(t.call.clone()),
                    });
                    self.last_plan_at = now;
                    t.tries = t.tries.saturating_add(1);
                    self.target = Some(t);
                }
            }
        } else if self.wants_cq() && next_parity == self.settings.cq_parity {
            self.plan = Some(TxPlan {
                slot: next,
                message: self.cq_text(),
                kind: TxKind::Cq,
                call: None,
            });
            self.last_plan_at = now;
            if self.settings.mode == OpMode::Auto {
                self.cq_left -= 1;
            }
        }
        self.phase = self.describe(ctx, decodes);
        events
    }

    /// Transmissions of one message before giving up: calls, or (mid-QSO) twice as many.
    pub fn limit_for(&self, t: &Target, mode: FtxMode) -> i64 {
        if t.step == Step::Calling && !t.manual {
            self.settings.limit(mode)
        } else {
            2 * self.settings.limit(mode)
        }
    }

    fn wants_cq(&self) -> bool {
        self.settings.mode == OpMode::Run
            || (self.settings.mode == OpMode::Auto && self.cq_left > 0)
    }

    pub fn cq_text(&self) -> String {
        let mut w = trim_ws(&self.settings.cq_word).to_uppercase();
        // One FT8 can't send (from a hand-edited settings file) would make every CQ fail to encode.
        if !cq_word_ok(&w) {
            w.clear();
        }
        // DX only: "CQ DX", unless a directed CQ of its own is set.
        if w.is_empty() && self.settings.dx_only {
            w = "DX".into();
        }
        // A nonstandard call (PJ4/K1ABC) goes in full only in a type 4 CQ, which has room for
        // neither a directed word nor a grid: "CQ PJ4/K1ABC", as WSJT-X sends it.
        if !self.my_call_standard() {
            return format!("CQ {}", self.settings.my_call);
        }
        let mut parts: Vec<String> = vec!["CQ".to_string()];
        if !w.is_empty() {
            parts.push(w);
        }
        parts.push(self.settings.my_call.clone());
        parts.push(self.settings.grid4());
        parts.join(" ")
    }

    /// Our call fits standard messages (no call set counts as standard).
    fn my_call_standard(&self) -> bool {
        let me = trim_ws(&self.settings.my_call);
        me.is_empty() || FtxEncoder::is_standard_call(me)
    }

    // Never leave an unanswered call for a CQ that pick_next would reject.
    fn answerable_cq(&self, d: &Decode, ctx: &EngineContext, now: f64) -> Option<(CqInfo, String)> {
        let cq = cq_rules(d, &self.settings, ctx)?;
        let call = Calls::clean(&cq.call);
        if self.skip_until.contains_key(&call) || self.ignore_until.contains_key(&call) {
            return None;
        }
        // An AP CQ ("CQ" assumed) from a call not heard unaided lately: likely false.
        if d.ap != 0 && !self.heard_unaided(&call, now) {
            return None;
        }
        Some((cq, call))
    }

    fn pick_next(
        &mut self,
        slot: i64,
        heard: bool,
        decodes: &[Decode],
        ctx: &EngineContext,
        now: f64,
        events: &mut Vec<Event>,
    ) {
        // Callers first (including a station repeating its R-report after we finished: RR73 again): the best of those answering us (new countries, then signal).
        let callers = self.callers.clone();
        let mut ranked: Vec<(Target, i32)> = Vec::new();
        for c in &callers {
            if (slot - c.seen) % 2 != 0 {
                continue;
            }
            let Some(t) = self.reply(&c.msg, &c.decode, now) else {
                continue;
            };
            // Already worked on this band today: don't start a repeat QSO (finishing one is fine).
            if self.settings.skip_worked && t.step != Step::Rr73 && (ctx.worked_on_band)(&t.call) {
                if self
                    .dupe_noted
                    .get(&t.call)
                    .map(|at| now - at > 600.0)
                    .unwrap_or(true)
                {
                    self.dupe_noted.insert(t.call.clone(), now);
                    events.push(Event::Info(format!(
                        "{} is calling again, but was already worked on this band today: not answering",
                        t.call
                    )));
                }
                continue;
            }
            let grid = if t.grid.is_empty() {
                None
            } else {
                Some(t.grid.clone())
            };
            let score = (ctx.tier)(&t.call, grid.as_deref()) * 100 + c.decode.snr;
            ranked.push((t, score));
        }
        ranked.sort_by_key(|x| std::cmp::Reverse(x.1)); // stable: equal scores keep their order
        if let Some((t, _)) = ranked.into_iter().next() {
            self.callers.retain(|c| !Calls::same(&c.msg.from, &t.call));
            self.target = Some(t.clone());
            events.push(Event::Started(t.call.clone()));
            if t.step == Step::Rr73 {
                if let Some(rec) = self.log_record(&t, ctx, now) {
                    events.push(Event::Logged(rec));
                }
            }
            return;
        }

        // Hunting: answer the best CQ heard this period.
        if self.settings.mode == OpMode::Run {
            return;
        }
        let goal_match = ctx
            .goal_match
            .as_ref()
            .filter(|_| self.settings.mode == OpMode::Hunt);
        let mut cqs: Vec<_> = decodes
            .iter()
            .filter_map(|d| {
                if d.slot != slot {
                    return None;
                }
                let (cq, call) = self.answerable_cq(d, ctx, now)?;
                let tier = (ctx.tier)(&call, cq.grid.as_deref());
                let matched =
                    goal_match.is_some_and(|matches| matches(d, &call, cq.grid.as_deref()));
                Some((d, cq, tier, matched))
            })
            .collect();
        // Keep the original score as the only sort key when the preference is disabled.
        cqs.sort_by_key(|(d, _, tier, matched)| {
            std::cmp::Reverse((
                goal_match.is_some() && *tier >= 3,
                *matched,
                tier * 100 + d.snr,
            ))
        });

        if self.settings.mode == OpMode::Auto {
            if cqs.is_empty() {
                if self.cq_left <= 0 && heard {
                    self.quiet_slots += 1;
                }
                if self.cq_left <= 0 && self.quiet_slots >= self.settings.auto_quiet_slots {
                    self.cq_left = self.settings.auto_cq_cycles;
                    self.quiet_slots = 0;
                    events.push(Event::Info(format!(
                        "Nothing new to answer, calling CQ for {} cycles",
                        self.settings.auto_cq_cycles
                    )));
                }
                return;
            }
            // While calling CQ, only a new country interrupts.
            if self.cq_left > 0 && cqs[0].2 < 2 {
                return;
            }
            self.quiet_slots = 0;
        }
        let Some((d, cq, tier, matched)) = cqs.into_iter().next() else {
            return;
        };
        let t = Target::new(
            &Calls::clean(&cq.call),
            cq.grid.as_deref().unwrap_or(""),
            d.parity(),
            d.freq,
            d.snr,
            now,
            Step::Calling,
            true,
        );
        let call = t.call.clone();
        self.target = Some(t);
        if self.settings.mode == OpMode::Auto {
            self.cq_left = 0;
        }
        events.push(Event::Started(call.clone()));
        if tier >= 2 {
            events.push(Event::Info(format!("New country: calling {}", call)));
        }
        if matched {
            events.push(Event::Info(format!("Goal match: calling {}", call)));
        }
    }

    /// A first answer to someone calling us.
    fn reply(&self, m: &Directed, d: &Decode, now: f64) -> Option<Target> {
        let mut t = Target::new(
            &m.from,
            &m.grid().unwrap_or_default(),
            d.parity(),
            d.freq,
            d.snr,
            now,
            Step::Report,
            false,
        );
        t.sent = Report::format(d.snr);
        if m.grid().is_some() || m.payload.is_empty() {
            t.step = Step::Report; // they sent their grid: send a report (Tx2)
        } else if let Some(r) = m.report() {
            t.rcvd = Report::received(r);
            t.step = Step::RogerReport; // they sent a report: R + ours (Tx3)
        } else if let (Some(r), Some((at, record))) =
            (m.roger_report(), self.recent.get(&Calls::station(&m.from)))
        {
            if now - at < 180.0 {
                t = Target::new(
                    &m.from,
                    &record.grid,
                    d.parity(),
                    d.freq,
                    d.snr,
                    record.start,
                    Step::Rr73,
                    false,
                );
                t.sent = record.sent.clone();
                t.rcvd = Report::received(r);
            } else {
                return None;
            }
        } else {
            return None; // sign-offs and R-reports from nowhere
        }
        if let Some(a) = self.abandoned.get(&Calls::station(&m.from)) {
            if now - a.at < 300.0 && t.step != Step::Rr73 {
                // same QSO, resumed
                if a.rounds >= 2 {
                    return None; // given up on twice: let them go
                }
                if t.grid.is_empty() {
                    t.grid = a.t.grid.clone();
                }
                t.start = a.t.start;
                if !a.t.sent.is_empty() {
                    t.sent = a.t.sent.clone();
                }
            }
        }
        Some(t)
    }

    /// Their next message in the QSO.
    fn advance(
        &mut self,
        t: &mut Target,
        m: &Directed,
        ctx: &EngineContext,
        now: f64,
        events: &mut Vec<Event>,
    ) {
        let before = t.step;
        match t.step {
            Step::Calling => {
                if let Some(r) = m.report() {
                    t.rcvd = Report::received(r);
                    t.sent = Report::format(t.snr);
                    t.step = Step::RogerReport;
                } else if let Some(r) = m.roger_report() {
                    // They skipped ahead (they have a report from us from earlier).
                    t.rcvd = Report::received(r);
                    if t.sent.is_empty() {
                        t.sent = Report::format(t.snr);
                    }
                    t.step = Step::Rr73;
                } else if m.grid().is_some() || m.payload.is_empty() {
                    t.sent = Report::format(t.snr);
                    t.step = Step::Report;
                } else if m.is_signoff() && !t.rcvd.is_empty() {
                    t.step = Step::SeventyThree;
                }
            }
            Step::Report => {
                if let Some(r) = m.roger_report() {
                    t.rcvd = Report::received(r);
                    t.step = Step::Rr73;
                } else if let Some(r) = m.report() {
                    t.rcvd = Report::received(r);
                    t.step = Step::RogerReport;
                } else if m.is_signoff() && !t.rcvd.is_empty() {
                    t.step = Step::SeventyThree;
                }
            }
            Step::RogerReport => {
                if m.payload == "RR73" || m.payload == "RRR" || m.payload == "73" {
                    t.step = Step::SeventyThree;
                } else if let Some(r) = m.roger_report() {
                    t.rcvd = Report::received(r);
                    t.step = Step::Rr73;
                }
            }
            Step::Rr73 => {
                if m.roger_report().is_some() && self.rr73_repeats < 2 {
                    // didn't copy RR73: once more
                    self.rr73_repeats += 1;
                    t.tries = 0;
                } else if m.is_signoff() {
                    self.target = None;
                    t.tries = i64::MAX;
                    return;
                }
            }
            Step::SeventyThree => {
                // They didn't copy our RR73 and sent RRR again: our 73 once more. Their 73/RR73: done.
                if m.payload != "RRR" {
                    self.target = None;
                    t.tries = i64::MAX;
                    return;
                }
            }
        }
        if t.step != before {
            t.tries = 0;
            t.busy = 0; // busy periods while calling don't count against the QSO
            if t.step == Step::Rr73 {
                self.rr73_repeats = 0;
            }
            // Log when we send RR73 (we have their roger), or when they sign off after our roger.
            if t.step == Step::Rr73 || (t.step == Step::SeventyThree && before != Step::Rr73) {
                if let Some(rec) = self.log_record(t, ctx, now) {
                    events.push(Event::Logged(rec));
                }
            }
            if t.step == Step::SeventyThree
                && ((m.payload == "73" && before != Step::RogerReport) || self.is_fox(&t.call, now))
            {
                // They sent 73 after our RR73: nothing more to send. A Fox's RR73 ends it too: a
                // Hound sends no 73 (as in WSJT-X).
                self.target = None;
                t.tries = i64::MAX;
            }
        }
    }

    fn log_record(&mut self, t: &Target, ctx: &EngineContext, now: f64) -> Option<QSORecord> {
        if let Some((at, record)) = self.recent.get(&Calls::station(&t.call)) {
            if record.band == ctx.band && record.mode == ctx.mode && now - at < 180.0 {
                return None; // already logged
            }
        }
        let rec = QSORecord {
            call: t.call.clone(),
            grid: t.grid.clone(),
            sent: t.sent.clone(),
            rcvd: t.rcvd.clone(),
            start: t.start,
            end: now,
            band: ctx.band.clone(),
            mode: ctx.mode,
            dial_hz: ctx.dial_hz,
            tx_freq: ctx.tx_freq,
            manual: t.manual || self.one_shot,
            answered_cq: t.answered_cq,
        };
        self.last_finished = Some((t.call.clone(), now, rec.clone()));
        self.recent.retain(|_, (at, _)| now - *at < 180.0);
        self.recent.insert(Calls::station(&t.call), (now, rec.clone()));
        self.last_qso = Some(rec.clone());
        self.skip_until.insert(t.call.clone(), now + 10.0 * 60.0);
        Some(rec)
    }

    /// The message for the target's step: WSJT-X's Tx1–Tx5.
    ///
    /// With a nonstandard call on either side (PJ4/K1ABC, YW18FIFA), as WSJT-X's genStdMsgs: each
    /// message carries one call in full and the other hashed (`<...>`). A type 4 message carries a
    /// nonstandard call in full but no grid or report; type 1 carries the reports with it hashed.
    /// Ours nonstandard (KD0TST/4 working K1ABC):
    ///   `<K1ABC> KD0TST/4`, `K1ABC <KD0TST/4> -05`, `K1ABC <KD0TST/4> R-05`,
    ///   `<K1ABC> KD0TST/4 RR73`, `<K1ABC> KD0TST/4 73`.
    /// Theirs (KD0TST working VP2V/WE9G):
    ///   `<VP2V/WE9G> KD0TST FN42`, `<VP2V/WE9G> KD0TST -05`, `<VP2V/WE9G> KD0TST R-05`,
    ///   `VP2V/WE9G <KD0TST> RR73`, `VP2V/WE9G <KD0TST> 73`.
    /// Both nonstandard: our call in full where a type 4 message can go, both hashed in reports.
    pub fn message_for(&self, t: &Target) -> Option<String> {
        let me = &self.settings.my_call;
        let them = &t.call;
        let mine_std = self.my_call_standard();
        let theirs_std = FtxEncoder::is_standard_call(them);
        if mine_std && theirs_std {
            return Some(match t.step {
                Step::Calling => format!("{} {} {}", them, me, self.settings.grid4()),
                Step::Report => format!("{} {} {}", them, me, t.sent),
                Step::RogerReport => format!("{} {} R{}", them, me, t.sent),
                Step::Rr73 => format!("{} {} RR73", them, me),
                Step::SeventyThree => format!("{} {} 73", them, me),
            });
        }
        // WSJT-X's t0a (their call hashed, ours in full) and t0b (theirs in full, ours hashed).
        let t0a = format!("<{them}> {me}");
        let t0b = format!("{them} <{me}>");
        // A report goes in a type 1 message: each nonstandard call hashed.
        let reports = match (mine_std, theirs_std) {
            (false, true) => t0b.clone(),
            (true, false) => t0a.clone(),
            _ => format!("<{them}> <{me}>"),
        };
        // A sign-off goes in a type 4 message, the nonstandard call in full (ours, if both are).
        let signoff = if mine_std { &t0b } else { &t0a };
        Some(match t.step {
            Step::Calling if mine_std => format!("{} {}", t0a, self.settings.grid4()),
            Step::Calling => t0a,
            Step::Report => format!("{} {}", reports, t.sent),
            Step::RogerReport => format!("{} R{}", reports, t.sent),
            Step::Rr73 => format!("{} RR73", signoff),
            Step::SeventyThree => format!("{} 73", signoff),
        })
    }

    fn kind_for(s: Step) -> TxKind {
        match s {
            Step::Calling => TxKind::Grid,
            Step::Report => TxKind::Report,
            Step::RogerReport => TxKind::RogerReport,
            Step::Rr73 => TxKind::Rr73,
            Step::SeventyThree => TxKind::SeventyThree,
        }
    }

    fn describe(&self, ctx: &EngineContext, decodes: &[Decode]) -> String {
        if !self.running {
            return self.phase.clone();
        }
        if let Some(t) = &self.target {
            let lim = self.limit_for(t, ctx.mode);
            let n = format!("{}/{}", t.tries.min(lim), lim);
            return match t.step {
                Step::Calling => format!("Calling {} ({})", t.call, n),
                Step::Report => format!("Sending {} a report ({})", t.call, n),
                Step::RogerReport => format!("Sending {} R{} ({})", t.call, t.sent, n),
                // The contact is logged once this RR73 actually goes out (or their sign-off arrives).
                Step::Rr73 => format!("Sending {} RR73", t.call),
                Step::SeventyThree => format!("Sending {} 73: logged", t.call),
            };
        }
        if self.plan.as_ref().map(|p| p.kind) == Some(TxKind::Cq) {
            return if self.settings.mode == OpMode::Auto {
                format!("Calling CQ ({} more)", self.cq_left.max(0))
            } else {
                "Calling CQ".to_string()
            };
        }
        if self.wants_cq() {
            return "Calling CQ".to_string();
        }
        let cqs = decodes
            .iter()
            .filter(|d| CqInfo::parse(&d.message).is_some())
            .count();
        if cqs == 0 {
            "Listening for CQs".to_string()
        } else {
            format!("Listening for CQs: {} heard, none new to answer", cqs)
        }
    }
}
