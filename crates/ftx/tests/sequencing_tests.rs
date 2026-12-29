//! Sequencing scenarios from the December 2026 review: false AP calls, pileups, give-ups and
//! resumes, repeats after a finished QSO, late manual calls.

use std::sync::Arc;

use qso_common::Calls;
use qso_ftx::{Decode, EngineContext, Event, FtxEncoder, FtxMode, OpMode, QSOEngine, QSORecord, TxKind};

fn d(slot: i64, msg: &str, snr: i32) -> Decode {
    Decode::new(slot, FtxMode::Ft8, snr, 0.1, 1200, msg, 7_074_000)
}
fn ctx() -> EngineContext {
    EngineContext::new("40m", 7_074_000, FtxMode::Ft8, 1500)
}
const T0: f64 = 1_800_000_000.0;
fn at(slot: i64) -> f64 {
    T0 + slot as f64 * 15.0
}
fn engine(m: OpMode) -> QSOEngine {
    let mut e = manual_engine(m);
    e.start(at(0), false);
    e
}
fn manual_engine(m: OpMode) -> QSOEngine {
    let mut e = QSOEngine::new(qso_common::now());
    e.settings.my_call = "KD0TST".into();
    e.settings.my_grid = "DM79lv".into();
    e.settings.mode = m;
    e.settings.watchdog_minutes = 0;
    e
}
fn msg(e: &QSOEngine) -> String {
    e.plan()
        .map(|p| p.message.clone())
        .unwrap_or_else(|| "-".into())
}
fn plan_starts(e: &QSOEngine, prefix: &str) -> bool {
    e.plan().map(|p| p.message.starts_with(prefix)) == Some(true)
}

/// Runs one period: heard = not transmitting in it (we tx'd if the previous plan was for this slot).
fn p_full(
    e: &mut QSOEngine,
    s: i64,
    msgs: &[&str],
    heard: Option<bool>,
    c: &EngineContext,
    snr: i32,
) -> Vec<Event> {
    let h = heard.unwrap_or_else(|| e.plan().map(|p| p.slot) != Some(s));
    let decodes: Vec<Decode> = if h {
        msgs.iter().map(|m| d(s, m, snr)).collect()
    } else {
        vec![]
    };
    e.process(s, &decodes, h, c, at(s))
}
fn p(e: &mut QSOEngine, s: i64, msgs: &[&str]) -> Vec<Event> {
    p_full(e, s, msgs, None, &ctx(), -10)
}
fn pc(e: &mut QSOEngine, s: i64, msgs: &[&str], c: &EngineContext) -> Vec<Event> {
    p_full(e, s, msgs, None, c, -10)
}
fn ph(e: &mut QSOEngine, s: i64, msgs: &[&str], heard: bool) -> Vec<Event> {
    p_full(e, s, msgs, Some(heard), &ctx(), -10)
}
fn pa(e: &mut QSOEngine, s: i64, ds: &[Decode]) -> Vec<Event> {
    e.process(s, ds, true, &ctx(), at(s))
}
fn logs(ev: &[Event]) -> Vec<QSORecord> {
    ev.iter()
        .filter_map(|x| {
            if let Event::Logged(r) = x {
                Some(r.clone())
            } else {
                None
            }
        })
        .collect()
}

// MARK: T3

#[test]
fn t3_ap_ghost_hunt() {
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ K0DLX EN31"]);
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["CQ K0DLX EN31"]);
    p(&mut e, 103, &[]);
    let mut ghost = d(104, "KD0TST OG2VPW R FJ84", -15);
    ghost.ap = 2;
    pa(&mut e, 104, &[ghost, d(104, "CQ K0DLX EN31", -10)]);
    let mut n = if plan_starts(&e, "OG2VPW") { 1 } else { 0 };
    for s in (106..116).step_by(2) {
        p(&mut e, s - 1, &[]);
        p(&mut e, s, &["CQ K0DLX EN31"]);
        if plan_starts(&e, "OG2VPW") {
            n += 1;
        }
    }
    assert_eq!(n, 0, "an a2 AP decode from a never-heard call shouldn't start a QSO (sent {n} reports to the ghost)");
}

#[test]
fn t3_ap_ghost_run() {
    let mut e = engine(OpMode::Run);
    p(&mut e, 99, &[]);
    p(&mut e, 100, &[]);
    let mut ghost = d(101, "KD0TST PK2ROR NG12", -22);
    ghost.ap = 2;
    pa(&mut e, 101, &[ghost]);
    assert!(
        e.plan().map(|p| p.kind) == Some(TxKind::Cq),
        "Run: ghost answered instead of CQ: {}",
        msg(&e)
    );
}

#[test]
fn t3_rr73_again_after_other_qso() {
    let mut e = engine(OpMode::Run);
    p(&mut e, 99, &[]);
    p(&mut e, 100, &[]);
    p(&mut e, 101, &["KD0TST W1AW FN31", "KD0TST JA1XX PM95"]);
    p(&mut e, 102, &[]);
    p(&mut e, 103, &["KD0TST W1AW R-11", "KD0TST JA1XX PM95"]);
    p(&mut e, 104, &[]);
    p(&mut e, 105, &["KD0TST JA1XX PM95"]); // A silent (we missed it): B picked
    p(&mut e, 106, &[]);
    p(&mut e, 107, &["KD0TST JA1XX R-09"]); // B logged, RR73
    p(&mut e, 108, &[]);
    p(&mut e, 109, &["KD0TST W1AW R-11"]); // A again (within 90 s of our RR73)
    assert_eq!(msg(&e), "W1AW KD0TST RR73", "A gets RR73 again");
}

/// These two scenarios run without checks (traces only).
#[test]
fn t3_unchecked_scenarios() {
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ KJ6LRN CM87"]);
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["KD0TST KJ6LRN -18"]);
    p(&mut e, 103, &[]);
    let mut _wasted = 0;
    for s in (104..112).step_by(2) {
        p(&mut e, s, &["CQ KJ6LRN CM87"]);
        if plan_starts(&e, "KJ6LRN") {
            _wasted += 1;
        }
        p(&mut e, s + 1, &[]);
    }

    let mut e = engine(OpMode::Run);
    p(&mut e, 99, &[]);
    p(&mut e, 100, &[]);
    p(&mut e, 101, &["KD0TST W1AW FN31"]);
    for s in (102..110).step_by(2) {
        p(&mut e, s, &[]);
        p(&mut e, s + 1, &[]);
    }
    p(&mut e, 110, &[]);
    p(&mut e, 111, &["KD0TST W1AW FN31"]);
}

#[test]
fn t3_logged_on_their_73() {
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ W9XYZ EN52"]);
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["KD0TST W9XYZ -08"]);
    p(&mut e, 103, &[]);
    let ev = p(&mut e, 104, &["KD0TST W9XYZ 73"]);
    assert_eq!(logs(&ev).len(), 1, "logged on their 73");
}

#[test]
fn t3_late_answer_taken() {
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ W9XYZ EN52"]);
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["CQ W9XYZ EN52"]);
    p(&mut e, 103, &[]);
    p(&mut e, 104, &["CQ W9XYZ EN52", "CQ K1ABC FN42"]);
    p(&mut e, 105, &[]);
    let ev = p(&mut e, 106, &["KD0TST W9XYZ -08"]);
    assert_eq!(msg(&e), "W9XYZ KD0TST R-10", "late answer taken: {ev:?}");
}

// MARK: T5

#[test]
fn t5_call_again_when_dx_free() {
    let mut c = ctx();
    c.tier = Arc::new(|call, _| if call == "YT5A" { 3 } else { 0 });
    let mut e = engine(OpMode::Hunt);
    let theirs = [
        "CQ YT5A KN03",
        "CQ YT5A KN03",
        "DL1LQZ YT5A -17",
        "KE9CPW YT5A -19",
        "KE9CPW YT5A -19",
        "KE9CPW YT5A -16",
        "KE9CPW YT5A -16",
        "CQ YT5A KN03",
        "CQ YT5A KN03",
    ];
    let mut s = 100;
    let mut calls_after_cq = 0;
    let mut seen_free_cq = false;
    for (i, m) in theirs.iter().enumerate() {
        pc(&mut e, s, &[m], &c);
        if i == 7 {
            seen_free_cq = true;
        }
        if seen_free_cq && msg(&e) == "YT5A KD0TST DM79" {
            calls_after_cq += 1;
        }
        pc(&mut e, s + 1, &[], &c);
        s += 2;
    }
    assert!(
        calls_after_cq >= 1,
        "at least one call once the DX is free and calling CQ again (got {calls_after_cq})"
    );
}

// MARK: T6

#[test]
fn t6_fox_missed_period() {
    let mut c = ctx();
    c.tier = Arc::new(|call, _| if call == "VP8DX" { 3 } else { 0 });
    let mut e = engine(OpMode::Hunt);
    pc(&mut e, 100, &["CQ VP8DX GD18"], &c);
    pc(&mut e, 101, &[], &c);
    pc(&mut e, 102, &["N0AA RR73; W1BB <VP8DX> -05"], &c);
    pc(&mut e, 103, &[], &c);
    pc(&mut e, 104, &["W1BB RR73; K2CC <VP8DX> -07"], &c);
    pc(&mut e, 105, &[], &c);
    pc(&mut e, 106, &["K2CC RR73; KD0TST <VP8DX> -12"], &c); // they answer us
    pc(&mut e, 107, &[], &c);
    pc(&mut e, 108, &["K3DD <VP8DX> -09"], &c); // one period we don't hear our stream
    assert!(
        e.target().map(|t| t.call.as_str()) == Some("VP8DX") && msg(&e) == "VP8DX KD0TST R-10",
        "keep sending R-report after one missed period: plan {}",
        msg(&e)
    );
}

#[test]
fn t6_manual_one_busy_period() {
    let mut e = engine(OpMode::Hunt);
    e.call_manually(&d(200, "CQ K1ABC FN42", -10), &ctx(), at(200), None);
    p(&mut e, 201, &[]);
    p(&mut e, 202, &["N0AA K1ABC -05"]);
    p(&mut e, 203, &[]);
    p(&mut e, 204, &["N0AA K1ABC RR73"]);
    p(&mut e, 205, &[]);
    p(&mut e, 206, &["KD0TST K1ABC -12"]);
    p(&mut e, 207, &[]);
    p(&mut e, 208, &["W2XX K1ABC -03"]);
    assert!(
        e.target().map(|t| t.call.as_str()) == Some("K1ABC"),
        "manual: one period of them working someone else after answering us shouldn't end the QSO: target {:?}",
        e.target().map(|t| &t.call)
    );
}

// MARK: T7

#[test]
fn t7_grid_and_start_kept() {
    let mut e = engine(OpMode::Hunt);
    p_full(&mut e, 100, &["CQ WY0V EN12"], None, &ctx(), -5);
    p(&mut e, 101, &[]);
    let mut s = 102;
    for i in 0..5 {
        p_full(
            &mut e,
            s,
            &["KD0TST WY0V -16"],
            None,
            &ctx(),
            if i < 4 { -14 } else { -1 },
        );
        p(&mut e, s + 1, &[]);
        s += 2;
    }
    let ev = p(&mut e, s, &["KD0TST WY0V RR73"]);
    let l = logs(&ev);
    let r = l.first();
    assert_eq!(
        r.map(|r| r.grid.as_str()),
        Some("EN12"),
        "grid from their CQ kept"
    );
    assert_eq!(r.map(|r| r.start), Some(at(100)), "start = first pick");
}

// MARK: T8

#[test]
fn t8_late_manual_rr73() {
    let mut e = manual_engine(OpMode::Hunt);
    let ev = e.call_manually(
        &d(200, "KD0TST K1ABC R-09", -10),
        &ctx(),
        at(201) + 5.0,
        Some(202),
    );
    assert!(
        e.plan().map(|p| p.slot) == Some(203) && msg(&e) == "K1ABC KD0TST RR73",
        "first plan for 203: {:?}",
        e.plan()
    );
    assert_eq!(logs(&ev).len(), 1, "logged once");
    ph(&mut e, 201, &[], true);
    assert!(
        e.running() && e.plan().map(|p| p.slot) == Some(203),
        "still held for 203 after 201: {:?}",
        e.plan()
    );
    ph(&mut e, 202, &[], true);
    assert!(
        e.running() && e.plan().map(|p| p.slot) == Some(203) && msg(&e) == "K1ABC KD0TST RR73",
        "RR73 planned for 203 after 202"
    );
    ph(&mut e, 203, &[], false);
    ph(&mut e, 204, &[], true);
    assert!(
        !e.running(),
        "done after RR73 went out and silence: running={}",
        e.running()
    );
}

#[test]
fn t8_late_manual_calls_counted() {
    let mut e = manual_engine(OpMode::Hunt);
    e.call_manually(
        &d(300, "CQ K1ABC FN42", -10),
        &ctx(),
        at(301) + 5.0,
        Some(302),
    );
    let mut sent = if e.plan().map(|p| p.slot) == Some(303) {
        1
    } else {
        0
    };
    ph(&mut e, 301, &[], true);
    p(&mut e, 302, &["CQ K1ABC FN42"]);
    for s in (303..318).step_by(2) {
        p(&mut e, s, &[]);
        p(&mut e, s + 1, &["CQ K1ABC FN42"]);
        if e.plan().map(|p| p.slot > s + 1) == Some(true) {
            sent += 1;
        }
    }
    assert_eq!(sent, 4, "calls sent");
}

/// A call so late that much of it is cut comes on top of the full-length calls. A reply that
/// isn't an opening call still counts, so a late 73 isn't sent twice.
#[test]
fn t8_very_late_manual_call_is_extra() {
    let calls = |extra: bool| {
        let mut e = manual_engine(OpMode::Hunt);
        let d = d(300, "CQ K1ABC FN42", -10);
        e.call_manually(&d, &ctx(), at(301) + 7.0, Some(301));
        assert_eq!(e.plan().map(|p| p.slot), Some(301));
        if extra {
            assert!(e.manual_tx_scheduled(301, true, &ctx()));
            assert!(e.phase().contains("(0/"), "{}", e.phase());
        }
        let mut sent = 1;
        for s in (301..325).step_by(2) {
            ph(&mut e, s, &[], false);
            p(&mut e, s + 1, &["CQ K1ABC FN42"]);
            sent += usize::from(e.plan().is_some());
        }
        assert!(!e.running());
        sent
    };
    assert_eq!(calls(true), calls(false) + 1);

    let mut e = manual_engine(OpMode::Hunt);
    e.call_manually(&d(400, "KD0TST K1ABC RR73", -10), &ctx(), at(401) + 7.0, Some(401));
    assert!(!e.manual_tx_scheduled(401, true, &ctx()));
    assert_eq!(e.target().map(|t| t.tries), Some(1));
    ph(&mut e, 401, &[], false);
    ph(&mut e, 402, &[], true);
    assert!(!e.running() && e.plan().is_none());
}

#[test]
fn t8_manual_in_time() {
    let mut e = manual_engine(OpMode::Hunt);
    e.call_manually(
        &d(400, "CQ K1ABC FN42", -10),
        &ctx(),
        at(401) + 1.0,
        Some(401),
    );
    assert_eq!(e.plan().map(|p| p.slot), Some(401), "plan 401");
    p(&mut e, 401, &[]);
    p(&mut e, 402, &["KD0TST K1ABC -05"]);
    assert!(
        msg(&e) == "K1ABC KD0TST R-10" || plan_starts(&e, "K1ABC KD0TST R"),
        "R-report next: {}",
        msg(&e)
    );
}

// MARK: T9 Hound: a Fox (multi-answer messages) is called, reports us in a multi-answer message,
// gets our R+report, and its RR73 logs the QSO with no 73 from us (as WSJT-X's Hound mode).

#[test]
fn t9_hound() {
    let mut e = manual_engine(OpMode::Hunt);
    p(
        &mut e,
        500,
        &["CQ KH1/KH7Z AH48", "W9XYZ RR73; K1ABC <KH1/KH7Z> -08"],
    );
    p(&mut e, 501, &[]);
    assert!(
        e.is_fox("KH1/KH7Z", at(501)),
        "multi-answer sender seen as a Fox"
    );
    e.call_manually(
        &d(502, "CQ KH1/KH7Z AH48", -10),
        &ctx(),
        at(502) + 14.0,
        Some(503),
    );
    assert!(
        msg(&e) == "<KH1/KH7Z> KD0TST DM79" || e.plan().map(|p| p.kind) == Some(TxKind::Grid),
        "calls the Fox: {}",
        msg(&e)
    );
    p(&mut e, 503, &[]);
    p(&mut e, 504, &["K1ABC RR73; KD0TST <KH1/KH7Z> -12"]);
    assert!(
        e.plan().map(|p| p.kind) == Some(TxKind::RogerReport),
        "R+report to the Fox: {}",
        msg(&e)
    );
    // The Fox works others for two periods (didn't copy our R+report): we keep sending it.
    p(&mut e, 505, &[]);
    p(&mut e, 506, &["W2AA RR73; N0XX <KH1/KH7Z> -11"]);
    assert!(
        e.plan().map(|p| p.kind) == Some(TxKind::RogerReport),
        "still R+report after a Fox period for others: {}",
        msg(&e)
    );
    p(&mut e, 507, &[]);
    p(&mut e, 508, &["N0XX RR73; W3BB <KH1/KH7Z> -07"]);
    assert!(
        e.plan().map(|p| p.kind) == Some(TxKind::RogerReport),
        "still R+report after two Fox periods for others: {}",
        msg(&e)
    );
    p(&mut e, 509, &[]);
    let ev = p(&mut e, 510, &["KD0TST RR73; W2AA <KH1/KH7Z> -03"]);
    assert_eq!(logs(&ev).len(), 1, "logged on the Fox's RR73");
    assert!(
        e.plan().is_none() || e.plan().map(|p| p.kind) != Some(TxKind::SeventyThree),
        "no 73 to a Fox: {}",
        msg(&e)
    );
}

/// A Fox busy with others: keep calling (not 'moving on'), and stop after 5 minutes.
#[test]
fn t9_busy_fox() {
    let mut e = engine(OpMode::Hunt);
    p(
        &mut e,
        600,
        &["CQ KH1/KH7Z AH48", "W9XYZ RR73; K1ABC <KH1/KH7Z> -08"],
    );
    p(&mut e, 601, &[]);
    let mut calls = 0;
    for s in (602..640).step_by(2) {
        p(&mut e, s, &["A1AA RR73; B2BB <KH1/KH7Z> -05"]);
        // A nonstandard call is hashed in a call with our grid (type 1), as WSJT-X sends it.
        if plan_starts(&e, "<KH1/KH7Z> KD0TST") {
            calls += 1;
        }
        p(&mut e, s + 1, &[]);
    }
    assert!(
        (9..=11).contains(&calls),
        "kept calling the busy Fox about 5 minutes (10 calls in our periods): {calls} calls"
    );
    assert!(
        e.target()
            .map(|t| !Calls::same(&t.call, "KH1/KH7Z"))
            .unwrap_or(true),
        "stopped after 5 minutes"
    );
}

#[test]
fn hunt_goal_changes_leave_active_exchange_alone() {
    for mode in FtxMode::ALL {
        let mut e = engine(OpMode::Hunt);
        let mut c = EngineContext::new("40m", 7_074_000, mode, 1500);
        c.goal_match = Some(Arc::new(|_, call, _| call == "K1ABC"));
        let period = |e: &mut QSOEngine, slot, msgs: &[&str], c: &EngineContext| {
            let heard = e.plan().map(|p| p.slot) != Some(slot);
            let decodes: Vec<_> = msgs
                .iter()
                .map(|m| Decode::new(slot, mode, -10, 0.1, 1200, *m, c.dial_hz))
                .collect();
            e.process(slot, &decodes, heard, c, T0 + mode.start_of_slot(slot))
        };

        period(&mut e, 100, &["CQ K1ABC FN42"], &c);
        assert_eq!(msg(&e), "K1ABC KD0TST DM79");
        period(&mut e, 101, &[], &c);
        c.goal_match = Some(Arc::new(|_, call, _| call == "W9XYZ"));
        let ev = period(&mut e, 102, &["CQ W9XYZ EN52", "CQ K1ABC FN42"], &c);
        assert_eq!(msg(&e), "K1ABC KD0TST DM79");
        assert!(!ev.iter().any(|ev| matches!(ev, Event::Started(_))));
        period(&mut e, 103, &[], &c);
        let ev = period(&mut e, 104, &["CQ W9XYZ EN52", "KD0TST K1ABC -08"], &c);
        assert_eq!(msg(&e), "K1ABC KD0TST R-10");
        assert!(logs(&ev).is_empty());

        c.goal_match = None;
        period(&mut e, 105, &[], &c);
        let ev = period(&mut e, 106, &["KD0TST K1ABC RR73"], &c);
        assert_eq!(msg(&e), "K1ABC KD0TST 73");
        let records = logs(&ev);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].call, "K1ABC");
        period(&mut e, 107, &[], &c);
        let ev = period(&mut e, 108, &["CQ W9XYZ EN52"], &c);
        assert!(logs(&ev).is_empty());
        assert_eq!(msg(&e), "W9XYZ KD0TST DM79");
        assert!(e.running());
    }
}

#[test]
fn hunt_goal_does_not_extend_pileup_patience_or_override_cooldown_and_ignore() {
    let mut e = engine(OpMode::Hunt);
    let mut c = ctx();
    c.goal_match = Some(Arc::new(|_, call, _| call == "K1ABC"));
    pc(&mut e, 100, &["CQ K1ABC FN42"], &c);
    assert_eq!(msg(&e), "K1ABC KD0TST DM79");
    pc(&mut e, 101, &[], &c);
    let ev = pc(&mut e, 102, &["N0ABC K1ABC -10", "CQ W9XYZ EN52"], &c);
    assert!(ev.contains(&Event::GaveUp("K1ABC".into())));
    assert_eq!(msg(&e), "W9XYZ KD0TST DM79");
    assert_eq!(e.skip(at(103)), Some(Event::GaveUp("W9XYZ".into())));
    c.goal_match = Some(Arc::new(|_, call, _| panic!("{call} is in cooldown or ignored")));
    pc(&mut e, 104, &["CQ K1ABC FN42", "CQ W9XYZ EN52"], &c);
    assert!(e.plan().is_none());
}

// MARK: Nonstandard calls

/// The planned message goes on the air as planned: it encodes, and reads back the same.
fn sendable(e: &QSOEngine) -> String {
    let m = msg(e);
    let (_, norm) = FtxEncoder::tones(&m, FtxMode::Ft8).unwrap_or_else(|| panic!("{m} can't be sent"));
    assert_eq!(norm, m, "sent as");
    m
}

/// Our call nonstandard (KD0TST/4), running: WSJT-X's sequence, the call in full where only a type 4
/// message can carry it (CQ, RR73), hashed in the reports. Replies to <KD0TST/4> or KD0TST/4 are ours.
#[test]
fn nonstandard_own_call_runs_like_wsjtx() {
    for call in ["K1ABC", "KD0TST/4"] {
        FtxEncoder::remember(call);
    }
    let mut e = engine(OpMode::Run);
    e.settings.my_call = "KD0TST/4".into();
    p(&mut e, 99, &[]);
    assert_eq!(sendable(&e), "CQ KD0TST/4", "type 4 CQ: no grid");
    e.settings.cq_word = "DX".into();
    assert_eq!(e.cq_text(), "CQ KD0TST/4", "type 4 has no room for a CQ word");
    p(&mut e, 100, &[]);
    p(&mut e, 101, &["<KD0TST/4> K1ABC FN42"]);
    assert_eq!(sendable(&e), "K1ABC <KD0TST/4> -10", "Tx2");
    p(&mut e, 102, &[]);
    let ev = p(&mut e, 103, &["<KD0TST/4> K1ABC R-12"]);
    assert_eq!(sendable(&e), "<K1ABC> KD0TST/4 RR73", "Tx4");
    let records = logs(&ev);
    assert!(
        records.len() == 1 && records[0].call == "K1ABC" && records[0].rcvd == "-12" && records[0].grid == "FN42",
        "{records:?}"
    );
    p(&mut e, 104, &[]);
    // Addressed in full (type 4), they repeat their R-report: RR73 again, no second log.
    let ev = p(&mut e, 105, &["KD0TST/4 <K1ABC> R-12"]);
    assert_eq!(sendable(&e), "<K1ABC> KD0TST/4 RR73");
    assert!(logs(&ev).is_empty());
}

/// Our call nonstandard, hunting: Tx1 is type 4 (our call in full, no grid), the reports type 1.
#[test]
fn nonstandard_own_call_hunts_like_wsjtx() {
    for call in ["K1ABC", "KD0TST/4"] {
        FtxEncoder::remember(call);
    }
    let mut e = engine(OpMode::Hunt);
    e.settings.my_call = "KD0TST/4".into();
    p(&mut e, 100, &["CQ K1ABC FN42"]);
    assert_eq!(sendable(&e), "<K1ABC> KD0TST/4", "Tx1");
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["<KD0TST/4> K1ABC -07"]);
    assert_eq!(sendable(&e), "K1ABC <KD0TST/4> R-10", "Tx3");
    p(&mut e, 103, &[]);
    // A type 1 message with the compound part dropped (KD0TST) is ours too.
    let ev = p(&mut e, 104, &["KD0TST K1ABC RR73"]);
    assert_eq!(sendable(&e), "<K1ABC> KD0TST/4 73", "Tx5");
    assert_eq!(logs(&ev).len(), 1);
}

/// Their call nonstandard (VP2V/WE9G), ours standard: reports type 1 with theirs hashed, the
/// sign-offs type 4 with theirs in full and ours hashed.
#[test]
fn nonstandard_dx_call_is_worked_like_wsjtx() {
    for call in ["KD0TST", "VP2V/WE9G"] {
        FtxEncoder::remember(call);
    }
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ VP2V/WE9G"]);
    assert_eq!(sendable(&e), "<VP2V/WE9G> KD0TST DM79", "Tx1");
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["KD0TST <VP2V/WE9G> -05"]);
    assert_eq!(sendable(&e), "<VP2V/WE9G> KD0TST R-10", "Tx3");
    p(&mut e, 103, &[]);
    let ev = p(&mut e, 104, &["<KD0TST> VP2V/WE9G RR73"]);
    assert_eq!(sendable(&e), "VP2V/WE9G <KD0TST> 73", "Tx5");
    assert_eq!(logs(&ev).len(), 1);

    // Running: they answer our CQ with their call in full.
    let mut e = engine(OpMode::Run);
    p(&mut e, 99, &[]);
    p(&mut e, 100, &[]);
    p(&mut e, 101, &["<KD0TST> VP2V/WE9G"]);
    assert_eq!(sendable(&e), "<VP2V/WE9G> KD0TST -10", "Tx2");
    p(&mut e, 102, &[]);
    p(&mut e, 103, &["KD0TST <VP2V/WE9G> R-08"]);
    assert_eq!(sendable(&e), "VP2V/WE9G <KD0TST> RR73", "Tx4");
}

/// An AP CQ ("CQ" assumed by the decoder) is answered only from a call heard without AP lately.
#[test]
fn ap_cqs_need_a_call_heard_unaided() {
    let mut e = engine(OpMode::Hunt);
    let mut ghost = d(100, "CQ K1ABC FN42", -20);
    ghost.ap = 1;
    assert!(qso_ftx::eligible_cq(&ghost, &e.settings, &ctx()).is_none(), "never eligible for the scout");
    pa(&mut e, 100, &[ghost]);
    assert_eq!(msg(&e), "-", "never heard unaided: not answered");
    p(&mut e, 101, &[]);
    // Heard unaided (working someone else), then its AP CQ is answered.
    p(&mut e, 102, &["VP2V/WE9G K1ABC -11"]);
    p(&mut e, 103, &[]);
    let mut cq = d(104, "CQ K1ABC FN42", -20);
    cq.ap = 1;
    pa(&mut e, 104, &[cq]);
    assert_eq!(msg(&e), "K1ABC KD0TST DM79");
}

// MARK: the same call from several places (W1AW/4NC and W1AW/7UT)

/// Works `call` from its CQ in period `s` and returns everything that happened.
fn work(e: &mut QSOEngine, s: i64, call: &str) -> Vec<Event> {
    let mut ev = p(e, s, &[&format!("CQ {call}")]);
    ev.extend(p(e, s + 1, &[]));
    ev.extend(p(e, s + 2, &[&format!("KD0TST <{call}> -05")]));
    ev.extend(p(e, s + 3, &[]));
    ev.extend(p(e, s + 4, &[&format!("<KD0TST> {call} RR73")]));
    ev.extend(p(e, s + 5, &[]));
    ev
}

#[test]
fn two_state_stations_within_three_minutes_are_both_logged() {
    let mut e = engine(OpMode::Hunt);
    let mut ev = work(&mut e, 100, "W1AW/7UT");
    ev.extend(work(&mut e, 106, "W1AW/4NC"));
    let calls: Vec<String> = logs(&ev).into_iter().map(|q| q.call).collect();
    assert_eq!(calls, ["W1AW/7UT", "W1AW/4NC"]);
}

#[test]
fn another_state_station_working_someone_is_not_ours_being_busy() {
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ W1AW/4NC"]);
    assert!(plan_starts(&e, "<W1AW/4NC> KD0TST"), "{}", msg(&e));
    p(&mut e, 101, &[]);
    let ev = p(&mut e, 102, &["K1ABC <W1AW/7UT> -05"]);
    assert!(!ev.iter().any(|x| matches!(x, Event::GaveUp(_))), "{ev:?}");
    assert!(plan_starts(&e, "<W1AW/4NC> KD0TST"), "{}", msg(&e));
}

#[test]
fn another_state_stations_rr73_does_not_finish_this_contact() {
    let mut e = engine(OpMode::Hunt);
    p(&mut e, 100, &["CQ W1AW/4NC"]);
    p(&mut e, 101, &[]);
    p(&mut e, 102, &["KD0TST <W1AW/4NC> -05"]);
    p(&mut e, 103, &[]);
    let ev = p(&mut e, 104, &["<KD0TST> W1AW/7UT RR73"]);
    assert!(logs(&ev).is_empty(), "{ev:?}");
    p(&mut e, 105, &[]);
    let ev = p(&mut e, 106, &["<KD0TST> W1AW/4NC RR73"]);
    assert_eq!(logs(&ev).len(), 1);
}
