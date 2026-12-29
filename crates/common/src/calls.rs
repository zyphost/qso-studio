//! Call signs, locators, signal reports and CQ messages.

pub struct Calls;

/// Suffixes that say how, not where: K1ABC/P, K1ABC/QRP…
const HOW: [&str; 9] = ["P", "M", "MM", "AM", "QRP", "R", "A", "LH", "B"];

impl Calls {
    /// The call sign filter as typed: upper case, letters, digits and "/" only.
    pub fn filter_key(typed: &str) -> String {
        typed
            .to_uppercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '/')
            .collect()
    }

    /// A station matches the filter when any part of its call, or of a call in its message,
    /// contains it (K1, VK, /P). Grids and reports in the message don't count.
    pub fn matches(key: &str, call: &str, message: &str) -> bool {
        if key.is_empty() || call.to_uppercase().contains(key) {
            return true;
        }
        message.to_uppercase().split(' ').filter(|t| !t.is_empty()).any(|t| {
            t.chars().count() >= 3
                && t.contains(key)
                && t.chars().any(|c| c.is_numeric())
                && t.chars().any(|c| c.is_alphabetic())
                && !Self::is_grid4_upper(t)
                && !t.starts_with('+')
                && !t.starts_with('-')
                && !t.starts_with("R+")
                && !t.starts_with("R-")
                && t != "RR73"
        })
    }

    fn is_grid4_upper(t: &str) -> bool {
        let c = t.as_bytes();
        c.len() == 4
            && (65..=82).contains(&c[0])
            && (65..=82).contains(&c[1])
            && c[2].is_ascii_digit()
            && c[3].is_ascii_digit()
    }

    /// Upper case, without the "<>" of a hashed call.
    pub fn clean(s: &str) -> String {
        if s.bytes().all(|b| b < 0x80 && b != b'<' && b != b'>' && !b.is_ascii_lowercase()) {
            return s.to_string();
        }
        s.to_uppercase().trim_matches(|c| c == '<' || c == '>').to_string()
    }

    /// Base callsign (drops /P, VE3/ etc.): the longest "/"-separated part.
    pub fn base(s: &str) -> String {
        Self::base_of_clean(&Self::clean(s))
    }

    /// The call that tells stations apart: the base with its place, W1AW/4NC or VE3/K1ABC, but
    /// K1ABC for K1ABC/P. The same call can be on the air from several places at once.
    pub fn station(s: &str) -> String {
        let c = Self::clean(s);
        if Self::place(&c).is_empty() {
            return Self::base_of_clean(&c);
        }
        c.split('/').filter(|p| !p.is_empty() && !HOW.contains(p)).collect::<Vec<_>>().join("/")
    }

    /// What a call says about where it is: "4NC" in W1AW/4NC, "VE3" in VE3/K1ABC, nothing in K1ABC/P.
    fn place(c: &str) -> Vec<&str> {
        if !c.contains('/') {
            return Vec::new();
        }
        let base = Self::base_of_clean(c);
        c.split('/').filter(|p| !p.is_empty() && *p != base && !HOW.contains(p)).collect()
    }

    fn base_of_clean(c: &str) -> String {
        if !c.contains('/') {
            return c.to_string();
        }
        // The longest part; the last of equal lengths wins.
        let mut best = "";
        for p in c.split('/') {
            if p.chars().count() >= best.chars().count() {
                best = p;
            }
        }
        best.to_string()
    }

    pub fn same(a: &str, b: &str) -> bool {
        let x = Self::clean(a);
        let y = Self::clean(b);
        if x.is_empty() || y.is_empty() {
            return false;
        }
        // An unresolved hashed call ("<...>") names no one: two of them are not the same station.
        if !x.bytes().any(|b| b.is_ascii_alphanumeric()) || !y.bytes().any(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        if x == y {
            return true;
        }
        if !x.contains('/') && !y.contains('/') {
            return false;
        }
        if Self::base_of_clean(&x) != Self::base_of_clean(&y) {
            return false;
        }
        // W1AW/7UT and W1AW/4NC are two stations. Plain W1AW may be either.
        let (a, b) = (Self::place(&x), Self::place(&y));
        a.is_empty() || b.is_empty() || a == b
    }

    pub fn is_callsign(s: &str) -> bool {
        let u = s.as_bytes();
        if !(3..=12).contains(&u.len()) {
            return false;
        }
        let (mut digit, mut letter) = (false, false);
        for &b in u {
            match b {
                b'0'..=b'9' => digit = true,
                b'A'..=b'Z' => letter = true,
                b'/' => {}
                _ => return false, // only A-Z, 0-9 and "/"
            }
        }
        digit && letter && s != "RR73" && !Locator::is_grid(s)
    }

    pub fn tokens(message: &str) -> Vec<String> {
        message
            .to_uppercase()
            .split(' ')
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect()
    }
}

pub struct Locator;

impl Locator {
    /// A 4- or 6-character Maidenhead locator (either case); "RR73" is a sign-off, not a grid.
    pub fn is_grid(s: &str) -> bool {
        let a = s.as_bytes();
        if a.len() != 4 && a.len() != 6 {
            return false;
        }
        let letter = |b: u8, last: u8| (0x41..=last).contains(&(b & 0xDF));
        if !(letter(a[0], 0x52)
            && letter(a[1], 0x52)
            && a[2].is_ascii_digit()
            && a[3].is_ascii_digit()
            && !(a.len() == 4 && a[0] & 0xDF == b'R' && a[1] & 0xDF == b'R' && a[2] == b'7' && a[3] == b'3'))
        {
            return false;
        }
        a.len() == 4 || (letter(a[4], 0x58) && letter(a[5], 0x58))
    }
}

/// A signal report: "-07", "+05", or "R-07" (acknowledging ours).
pub struct Report;

impl Report {
    pub fn parse(w: &str) -> Option<(i32, bool)> {
        let u = w.to_uppercase();
        let mut s = u.as_str();
        let roger = s.starts_with('R') && s.chars().count() >= 3;
        if roger {
            s = &s[1..];
        }
        let first = s.chars().next()?;
        let n = s.chars().count();
        if !(first == '+' || first == '-') || !(2..=3).contains(&n) {
            return None;
        }
        let v: i32 = s.parse().ok()?;
        Some((v, roger))
    }

    pub fn format(snr: i32) -> String {
        Self::received(snr.max(-30))
    }

    /// Keep the full on-air range in the log even when we limit our own reports to -30.
    pub fn received(snr: i32) -> String {
        let v = snr.clamp(-50, 49);
        format!("{}{:02}", if v < 0 { "-" } else { "+" }, v.abs())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CqInfo {
    pub call: String,
    /// "DX", "POTA", "NA", "TEST"...
    pub directed: Option<String>,
    pub grid: Option<String>,
}

impl CqInfo {
    /// Contest CQs need a contest exchange; never answered automatically.
    pub const CONTEST_WORDS: [&'static str; 9] = ["TEST", "WW", "FD", "RU", "BU", "FT", "PDC", "ARRL", "WPX"];

    pub fn is_contest_word(w: &str) -> bool {
        Self::CONTEST_WORDS.contains(&w)
    }

    pub fn parse(message: &str) -> Option<CqInfo> {
        let t = Calls::tokens(message);
        if t.first().map(String::as_str) != Some("CQ") || t.len() < 2 {
            return None;
        }
        let mut i = 1;
        let mut dir = None;
        if t.len() >= 3 && Self::is_modifier(&t[1]) && !Calls::is_callsign(&t[1]) {
            dir = Some(t[1].clone());
            i = 2;
        }
        let raw = &t[i];
        if raw.starts_with('<') || !Calls::is_callsign(raw) {
            return None; // skip hashed calls
        }
        let grid = if t.len() > i + 1 && Locator::is_grid(&t[i + 1]) { Some(t[i + 1].clone()) } else { None };
        Some(CqInfo { call: raw.clone(), directed: dir, grid })
    }

    fn is_modifier(s: &str) -> bool {
        let n = s.chars().count();
        (n <= 4 && s.chars().all(|c| c.is_alphabetic())) || (n == 3 && s.chars().all(|c| c.is_numeric()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls() {
        assert_eq!(Calls::clean("<k1abc>"), "K1ABC");
        assert_eq!(Calls::base("VE3/K1ABC/P"), "K1ABC");
        assert!(Calls::same("K1ABC/P", "k1abc"));
        assert!(!Calls::same("K1ABC", "K1ABD"));
        assert!(!Calls::same("<...>", "<...>"));
        assert!(!Calls::same("<...>", "K1ABC"));
        // The same call from two places is two stations; without a place it is either of them.
        assert!(!Calls::same("W1AW/7UT", "<W1AW/4NC>"));
        assert!(!Calls::same("W1AW/KH6", "W1AW/4NC"));
        assert!(!Calls::same("W1AW/1", "W1AW/4"));
        assert!(!Calls::same("VE3/K1ABC", "VP9/K1ABC"));
        assert!(Calls::same("W1AW/4NC", "<w1aw/4nc>"));
        assert!(Calls::same("W1AW/4NC", "W1AW"));
        assert!(Calls::same("VE3/K1ABC/P", "VE3/K1ABC"));
        assert_eq!(Calls::station("<W1AW/4NC>"), "W1AW/4NC");
        assert_eq!(Calls::station("VE3/K1ABC/P"), "VE3/K1ABC");
        assert_eq!(Calls::station("K1ABC/P"), "K1ABC");
        assert_eq!(Calls::station("K1ABC/QRP"), "K1ABC");
        assert_eq!(Calls::station("K1ABC"), "K1ABC");
        assert_ne!(Calls::station("W1AW/7UT"), Calls::station("W1AW/4NC"));
        assert!(Calls::same("<K1ABC>", "K1ABC"));
        assert!(Calls::is_callsign("K1ABC"));
        assert!(!Calls::is_callsign("FN42"));
        assert!(!Calls::is_callsign("RR73"));
        assert_eq!(Calls::filter_key("k1-a/b c"), "K1A/BC");
        assert!(Calls::matches("VK", "K1ABC", "K1ABC VK2XYZ -05"));
        assert!(!Calls::matches("FN", "K1ABC", "CQ K1ABC FN42"));
    }

    #[test]
    fn locators_reports() {
        assert!(Locator::is_grid("FN42"));
        assert!(Locator::is_grid("fn42ab"));
        assert!(!Locator::is_grid("RR73"));
        assert!(!Locator::is_grid("FN42AZ"));
        assert_eq!(Report::parse("R-07"), Some((-7, true)));
        assert_eq!(Report::parse("+05"), Some((5, false)));
        assert_eq!(Report::parse("RR73"), None);
        assert_eq!(Report::format(-7), "-07");
        assert_eq!(Report::format(3), "+03");
        assert_eq!(Report::format(-40), "-30");
        assert_eq!(Report::received(-50), "-50");
        assert_eq!(Report::received(-31), "-31");
    }

    #[test]
    fn cq() {
        let c = CqInfo::parse("CQ DX K1ABC FN42").unwrap();
        assert_eq!(c.call, "K1ABC");
        assert_eq!(c.directed.as_deref(), Some("DX"));
        assert_eq!(c.grid.as_deref(), Some("FN42"));
        assert_eq!(CqInfo::parse("CQ K1ABC").unwrap().grid, None);
        assert!(CqInfo::parse("CQ <K1ABC> FN42").is_none());
        assert!(CqInfo::parse("K1ABC W9XYZ -10").is_none());
    }
}
