//! Callsign -> DXCC entity and continent: `Entity`, `CountryFile` (cty.dat), and `cq_is_for`
//! (whether a directed CQ is meant for us) with its word lists.

use qso_common::{paths, Calls, Coord, CqInfo};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Callsign -> DXCC entity and continent, from the cty.dat file WSJT-X ships
/// (Big CTY format: an entity line, then its prefixes, `=CALL` for exact calls).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entity {
    pub name: String,
    /// NA, SA, EU, AF, AS, OC, AN
    pub continent: String,
}

/// Loaded once, then read-only, except the lookup cache (locked): shared between threads.
#[derive(Default)]
pub struct CountryFile {
    /// ADIF code to this file's entity spelling. Never resolve a deleted code by a live prefix.
    pub(crate) dxcc_names: HashMap<u16, String>,
    exact: HashMap<String, Entity>,
    /// Each entity's location in cty.dat (latitude, longitude east), by name.
    centers: HashMap<String, Coord>,
    prefixes: HashMap<String, Entity>,
    max_prefix: usize,
    loaded_from: Option<PathBuf>,
    /// call -> entity: the roster asks every tick
    cache: Mutex<HashMap<String, Option<Entity>>>,
}

/// Where a station probably is when only its country is known: not for countries too big for
/// their location to mean something.
const TOO_BIG: [&str; 60] = [
    "United States", "Canada", "Alaska", "European Russia", "Asiatic Russia", "Brazil", "Australia",
    "China", "Argentina", "Kazakhstan", "India", "Mexico", "Indonesia", "Chile", "Greenland",
    "Antarctica", "South Africa", "Peru", "Colombia", "Bolivia", "Venezuela", "Algeria",
    "Saudi Arabia", "Iran", "Mongolia", "Libya", "Egypt", "Sudan", "Dem. Rep. of the Congo",
    "Japan", "Norway", "Sweden", "Ukraine", "Asiatic Turkey", "Philippines", "Niger", "Mali", "Chad",
    "Angola", "Ethiopia", "Mauritania", "Namibia", "Tanzania", "Nigeria", "Pakistan", "Afghanistan",
    "Myanmar", "Thailand", "Zambia", "Somalia", "Madagascar", "Kenya", "Botswana", "Mozambique",
    "Turkmenistan", "Uzbekistan", "Papua New Guinea", "New Zealand", "Finland", "Vietnam",
];

/// The states ARRL's activations name after the call area: W1AW/4SC. Alaska and Hawaii are
/// countries of their own and sign W1AW/KL7 and W1AW/KH6.
const STATES: [(&str, &str); 48] = [
    ("AL", "Alabama"), ("AZ", "Arizona"), ("AR", "Arkansas"), ("CA", "California"),
    ("CO", "Colorado"), ("CT", "Connecticut"), ("DE", "Delaware"), ("FL", "Florida"),
    ("GA", "Georgia"), ("ID", "Idaho"), ("IL", "Illinois"), ("IN", "Indiana"),
    ("IA", "Iowa"), ("KS", "Kansas"), ("KY", "Kentucky"), ("LA", "Louisiana"),
    ("ME", "Maine"), ("MD", "Maryland"), ("MA", "Massachusetts"), ("MI", "Michigan"),
    ("MN", "Minnesota"), ("MS", "Mississippi"), ("MO", "Missouri"), ("MT", "Montana"),
    ("NE", "Nebraska"), ("NV", "Nevada"), ("NH", "New Hampshire"), ("NJ", "New Jersey"),
    ("NM", "New Mexico"), ("NY", "New York"), ("NC", "North Carolina"), ("ND", "North Dakota"),
    ("OH", "Ohio"), ("OK", "Oklahoma"), ("OR", "Oregon"), ("PA", "Pennsylvania"),
    ("RI", "Rhode Island"), ("SC", "South Carolina"), ("SD", "South Dakota"), ("TN", "Tennessee"),
    ("TX", "Texas"), ("UT", "Utah"), ("VT", "Vermont"), ("VA", "Virginia"),
    ("WA", "Washington"), ("WV", "West Virginia"), ("WI", "Wisconsin"), ("WY", "Wyoming"),
];

/// The state in a US call such as W1AW/2NJ: a digit and the state's letters after the slash.
pub fn state_suffix(call: &str) -> Option<&'static str> {
    let (home, suffix) = call.split_once('/')?;
    if !home.starts_with(['A', 'K', 'N', 'W']) || home.starts_with('A') && !matches!(home.as_bytes().get(1), Some(b'A'..=b'L')) {
        return None;
    }
    let state = suffix.strip_prefix(|c: char| c.is_ascii_digit())?;
    STATES.iter().find(|(code, _)| *code == state).map(|&(_, name)| name)
}

/// Suffixes that say how, not where: K1ABC/P, K1ABC/QRP…
const IGNORED: [&str; 7] = ["P", "M", "QRP", "R", "A", "LH", "B"];

fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

fn trim_ws(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() && !is_newline(c))
}

fn upper_to_override(s: &str) -> String {
    let end = s.find(|c| "([{<~".contains(c)).unwrap_or(s.len());
    s[..end].to_uppercase()
}

impl CountryFile {
    /// Where cty.dat may be, most wanted first: a newer copy dropped into QSO Studio's data
    /// folder, the one shipped with the app (`resources`, next to the executable, or the repo's
    /// Resources/ in development), then WSJT-X's.
    pub fn candidates(resources: Option<&Path>) -> Vec<PathBuf> {
        let mut v = vec![paths::data_dir().join("cty.dat")]; // a newer copy, if you drop one in
        if let Some(r) = resources {
            v.push(r.join("cty.dat")); // shipped with the app
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                v.push(dir.join("cty.dat"));
                v.push(dir.join("resources").join("cty.dat"));
                v.push(dir.join("Resources").join("cty.dat"));
                v.push(dir.join("../Resources/cty.dat")); // a macOS app bundle
                v.push(dir.join("../share/qso-studio/cty.dat")); // a Linux install
            }
        }
        // Development: the repository's copy.
        v.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Resources/cty.dat"));
        v.push(paths::wsjtx_data().join("cty.dat"));
        if cfg!(target_os = "macos") {
            v.push(PathBuf::from("/Applications/wsjtx.app/Contents/Resources/wsjtx/cty.dat"));
            v.push(util_home().join("Applications/wsjtx.app/Contents/Resources/wsjtx/cty.dat"));
        } else if cfg!(windows) {
            for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
                if let Some(pf) = std::env::var_os(var) {
                    let pf = PathBuf::from(pf);
                    v.push(pf.join(r"wsjtx\share\wsjtx\cty.dat"));
                    v.push(pf.join(r"Programs\wsjtx\share\wsjtx\cty.dat"));
                }
            }
            v.push(PathBuf::from(r"C:\WSJT\wsjtx\share\wsjtx\cty.dat"));
        } else {
            v.push(PathBuf::from("/usr/share/wsjtx/cty.dat"));
            v.push(PathBuf::from("/usr/local/share/wsjtx/cty.dat"));
        }
        v
    }

    /// The first of `candidates` that exists and parses. Empty (every lookup nil) if none does.
    pub fn open(candidates: &[PathBuf]) -> CountryFile {
        let mut f = CountryFile::default();
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                // cty.dat is ISO Latin-1.
                let text: String = bytes.iter().map(|&b| b as char).collect();
                if f.load(&text) {
                    f.loaded_from = Some(path.clone());
                    break;
                }
            }
        }
        f
    }

    /// From cty.dat's bytes (ISO Latin-1), e.g. a copy built into the program.
    pub fn from_bytes(bytes: &[u8]) -> CountryFile {
        Self::from_text(&bytes.iter().map(|&b| b as char).collect::<String>())
    }

    /// `open(&candidates(resources))`.
    pub fn open_default(resources: Option<&Path>) -> CountryFile {
        Self::open(&Self::candidates(resources))
    }

    pub fn from_text(text: &str) -> CountryFile {
        let mut f = CountryFile::default();
        f.load(text);
        f
    }

    /// The file it was read from.
    pub fn loaded_from(&self) -> Option<&Path> {
        self.loaded_from.as_deref()
    }

    /// Whether anything was loaded.
    pub fn is_loaded(&self) -> bool {
        !self.prefixes.is_empty()
    }

    /// Where a station probably is when only its country is known: the country's location, for
    /// countries small enough that it means something (not the US, Russia, Brazil and the like).
    pub fn approximate_location(&self, call: &str) -> Option<Coord> {
        let e = self.entity(call)?;
        if TOO_BIG.contains(&e.name.as_str()) {
            return None;
        }
        self.centers.get(&e.name).copied()
    }

    pub fn load(&mut self, text: &str) -> bool {
        self.cache.lock().unwrap().clear();
        self.dxcc_names.clear();
        let by_prefix: HashMap<_, _> = crate::dxcc::CURRENT.iter().map(|&(code, prefix)| (prefix, code)).collect();
        let mut current: Option<(String, String)> = None;
        let mut wae_only = false;
        let mut wae_prefix = String::new();
        let mut wae_exact: Vec<(String, String)> = Vec::new(); // exact calls listed under a WAE-only entity
        let mut pending = String::new();
        for line in text.split(is_newline).filter(|l| !l.is_empty()) {
            if !line.starts_with(' ') && !line.starts_with('\t') {
                let f: Vec<&str> = line.split(':').map(trim_ws).collect();
                if f.len() < 8 {
                    continue;
                }
                current = Some((f[0].to_string(), f[3].to_string()));
                if let (Ok(lat), Ok(lon_w)) = (f[4].parse::<f64>(), f[5].parse::<f64>()) {
                    self.centers.insert(f[0].to_string(), Coord::new(lat, -lon_w)); // cty.dat: + is west
                }
                // A "*" on the primary prefix marks a WAE-only entity (Sicily, Shetland, European
                // Turkey…), not a DXCC one. Like WSJT-X (by default), skip them: their calls then
                // fall through to the DXCC entity (Italy, Scotland, Asiatic Turkey).
                wae_only = f[7].starts_with('*');
                wae_prefix = if wae_only { f[7][1..].split('/').next().unwrap_or("").to_uppercase() } else { String::new() };
                if !wae_only && !f[7].is_empty() {
                    if let Some(code) = by_prefix.get(f[7]) {
                        self.dxcc_names.insert(*code, f[0].to_owned());
                    }
                    self.add(f[7], Entity { name: f[0].to_string(), continent: f[3].to_string() });
                }
                pending.clear();
                continue;
            }
            let Some(cur) = current.clone() else { continue };
            pending.push_str(trim_ws(line));
            let done = pending.ends_with(';');
            for item in pending.trim_matches(';').split(',').filter(|s| !s.is_empty()) {
                if !wae_only {
                    self.parse_item(item, &cur);
                }
                // Its exact calls are listed because their prefix misleads (IT9ABC/N, MM/OK1ABC):
                // keep them, as the DXCC entity of the WAE prefix (IT9: Italy), found below.
                else if let Some(rest) = item.strip_prefix('=') {
                    if let Some(k) = Self::key(rest) {
                        wae_exact.push((k, wae_prefix.clone()));
                    }
                }
            }
            pending.clear();
            if done {
                current = None;
            }
        }
        // Not over a DXCC entity's own listing of the call (4U1VIC: Austria lists it too).
        for (call, p) in wae_exact {
            if self.exact.contains_key(&call) {
                continue;
            }
            let len = p.chars().count();
            let hit = (1..=self.max_prefix.min(len))
                .rev()
                .find_map(|n| self.prefixes.get(crate::util::prefix(&p, n)).cloned());
            if let Some(e) = hit {
                self.exact.insert(call, e);
            }
        }
        !self.prefixes.is_empty()
    }

    /// The call or prefix in a cty.dat item, without its overrides ("(14)", "[28]", "{EU}", …).
    fn key(item: &str) -> Option<String> {
        let k = upper_to_override(trim_ws(item));
        if k.is_empty() {
            None
        } else {
            Some(k)
        }
    }

    fn parse_item(&mut self, item: &str, cur: &(String, String)) {
        let mut s = trim_ws(item);
        let is_exact = s.starts_with('=');
        if is_exact {
            s = &s[1..];
        }
        let mut cont = cur.1.clone();
        if let Some(o) = s.find('{') {
            if let Some(c) = s[o..].find('}') {
                cont = s[o + 1..o + c].to_string();
            }
        }
        let key = upper_to_override(s);
        if key.is_empty() {
            return;
        }
        let e = Entity { name: cur.0.clone(), continent: cont };
        if is_exact {
            self.exact.insert(key, e);
        } else {
            self.add(&key, e);
        }
    }

    fn add(&mut self, prefix: &str, e: Entity) {
        self.prefixes.insert(prefix.to_string(), e);
        self.max_prefix = self.max_prefix.max(prefix.chars().count());
    }

    /// True if `word` is itself a listed prefix (e.g. "JA", "VK", "W"), and that prefix's entity.
    pub fn entity_for_prefix(&self, word: &str) -> Option<Entity> {
        self.prefixes.get(&word.to_uppercase()).cloned()
    }

    /// The entity of a callsign, handling portable forms (K1ABC/P, VP2E/K1ABC, K1ABC/KH6).
    pub fn entity(&self, raw: &str) -> Option<Entity> {
        if let Some(hit) = self.cache.lock().unwrap().get(raw) {
            return hit.clone();
        }
        let e = self.look_up(&Calls::clean(raw));
        let mut cache = self.cache.lock().unwrap();
        if cache.len() > 20_000 {
            cache.clear(); // a long session's worth; then start over
        }
        cache.insert(raw.to_string(), e.clone());
        e
    }

    fn look_up(&self, call: &str) -> Option<Entity> {
        if let Some(e) = self.exact.get(call) {
            return Some(e.clone());
        }
        // W1AW/4SC is in South Carolina, not in Sri Lanka (4S).
        if state_suffix(call).is_some() {
            return self.prefixes.get("K").cloned();
        }
        let parts: Vec<&str> = call.split('/').filter(|p| !p.is_empty()).collect();
        if parts.contains(&"MM") || parts.contains(&"AM") {
            return None; // maritime / aeronautical
        }
        let kept: Vec<&str> = parts
            .iter()
            .copied()
            .filter(|p| !IGNORED.contains(p) && !(p.chars().count() == 1 && p.chars().all(char::is_numeric)))
            .collect();
        let base: &str = if kept.len() >= 2 {
            // the prefix part (the first of the shortest)
            let mut b = kept[0];
            for p in &kept[1..] {
                if p.chars().count() < b.chars().count() {
                    b = p;
                }
            }
            if let Some(e) = self.prefixes.get(b) {
                return Some(e.clone());
            }
            b
        } else {
            kept.first().copied().unwrap_or(call)
        };
        if let Some(e) = self.exact.get(base) {
            return Some(e.clone());
        }
        let len = base.chars().count();
        let mut n = len.min(self.max_prefix);
        while n > 0 {
            let p = crate::util::prefix(base, n);
            n -= 1;
            // KG4 + two letters is Guantanamo Bay; any other KG4 call is a US one (cty.dat can't say so).
            if p == "KG4" && len > 3 && len != 5 {
                continue;
            }
            if let Some(e) = self.prefixes.get(p) {
                return Some(e.clone());
            }
        }
        None
    }
}

fn util_home() -> PathBuf {
    crate::util::home_dir()
}

// MARK: CQInfo extension

/// Activators anyone may call.
pub const CQ_ACTIVITY_WORDS: [&str; 9] = ["POTA", "SOTA", "WWFF", "IOTA", "BOTA", "LOTA", "GMA", "WCA", "COTA"];
pub const CQ_CONTINENTS: [&str; 7] = ["NA", "SA", "EU", "AF", "AS", "OC", "AN"];
/// US state / Canadian province codes: "CQ VA" could mean Virginia or Canada (VA prefix),
/// and we don't know the operator's state, so these are never answered.
pub const CQ_REGION_WORDS: [&str; 64] = [
    "AL", "AK", "AZ", "AR", "CA", "CO", "CT", "DE", "DC", "FL", "GA", "HI", "ID", "IL", "IN", "IA", "KS",
    "KY", "LA", "ME", "MD", "MA", "MI", "MN", "MS", "MO", "MT", "NE", "NV", "NH", "NJ", "NM", "NY", "NC",
    "ND", "OH", "OK", "OR", "PA", "RI", "SC", "SD", "TN", "TX", "UT", "VT", "VA", "WA", "WV", "WI", "WY",
    "BC", "AB", "SK", "MB", "ON", "QC", "NB", "NS", "PE", "NL", "YT", "NT", "NU",
];

/// Whether a directed CQ ("CQ <word> CALL") is meant for us.
pub fn cq_is_for(cty: &CountryFile, me: &str, word: &str, caller: &str) -> bool {
    let w = word.to_uppercase();
    let w = w.as_str();
    if CqInfo::is_contest_word(w) {
        return false;
    }
    if CQ_ACTIVITY_WORDS.contains(&w) {
        return true;
    }
    if CQ_REGION_WORDS.contains(&w) {
        return false;
    }
    let Some(mine) = cty.entity(me) else { return false };
    if CQ_CONTINENTS.contains(&w) {
        return mine.continent == w;
    }
    if w == "DX" {
        // DX: another country (DXCC entity), as DX only counts it.
        let Some(theirs) = cty.entity(caller) else { return false };
        return theirs.name != mine.name;
    }
    if w == "USA" || w == "US" {
        return mine.name == "United States";
    }
    if let Some(target) = cty.entity_for_prefix(w) {
        return target == mine; // CQ JA, CQ VK, CQ W...
    }
    false
}

/// For tests and tools: the distinct entity names loaded.
pub fn entity_names(cty: &CountryFile) -> HashSet<String> {
    cty.prefixes.values().map(|e| e.name.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_cty() -> CountryFile {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Resources/cty.dat");
        let f = CountryFile::open(&[p]);
        assert!(f.is_loaded(), "Resources/cty.dat");
        f
    }

    fn name(f: &CountryFile, call: &str) -> Option<String> {
        f.entity(call).map(|e| e.name)
    }

    #[test]
    fn lookups() {
        let f = repo_cty();
        assert_eq!(name(&f, "K1ABC").as_deref(), Some("United States"));
        assert_eq!(f.entity("K1ABC").unwrap().continent, "NA");
        assert_eq!(name(&f, "VE3XYZ").as_deref(), Some("Canada"));
        assert_eq!(name(&f, "JA1XYZ").as_deref(), Some("Japan"));
        assert_eq!(f.entity("JA1XYZ").unwrap().continent, "AS");
        // Portable forms.
        assert_eq!(name(&f, "K1ABC/P").as_deref(), Some("United States"));
        assert_eq!(name(&f, "<k1abc/p>").as_deref(), Some("United States"));
        assert_eq!(name(&f, "VP2E/K1ABC").as_deref(), Some("Anguilla"));
        assert_eq!(name(&f, "K1ABC/KH6").as_deref(), Some("Hawaii"));
        assert_eq!(name(&f, "DL1ABC/MM"), None);
        // KG4: two letters is Guantanamo Bay, anything else the US.
        assert_eq!(name(&f, "KG4AB").as_deref(), Some("Guantanamo Bay"));
        assert_eq!(name(&f, "KG4ABC").as_deref(), Some("United States"));
        // Exact-call exceptions.
        assert_eq!(name(&f, "3D2CR").as_deref(), Some("Conway Reef"));
        assert_eq!(name(&f, "3D2ABC").as_deref(), Some("Fiji"));
        // WAE-only entities fall through to the DXCC one.
        assert_eq!(name(&f, "IT9ABC").as_deref(), Some("Italy"));
        assert_eq!(name(&f, "GM4ABC").as_deref(), Some("Scotland"));
        // Cached, both hits and misses.
        assert_eq!(name(&f, "K1ABC").as_deref(), Some("United States"));
        assert_eq!(f.entity_for_prefix("vk").unwrap().name, "Australia");
        assert!(f.approximate_location("K1ABC").is_none()); // too big
        let m = f.approximate_location("3A2ABC").unwrap(); // Monaco
        assert!((m.lat - 43.73).abs() < 1e-9 && (m.lon - 7.40).abs() < 1e-9);
    }

    #[test]
    fn state_activations() {
        let f = repo_cty();
        let calls = "4AL 7AZ 5AR 6 0CO 1CT 3DE 4FL 4GA 7ID 9IL 9IN 0IA 0KS 4KY 5LA 1ME 3MD 1MA 8MI 0MN 5MS 0MO 7MT 0NE \
                     7NV 1NH 2NJ 5NM 2NY 4NC 0ND 8OH 5OK 7OR 3PA 1PA 1RI 4SC 0SD 4TN 5TX 7UT 1VT 4VA 7WA 8WV 9WI 7WY";
        for suffix in calls.split_whitespace() {
            assert_eq!(name(&f, &format!("W1AW/{suffix}")).as_deref(), Some("United States"), "{suffix}");
        }
        assert_eq!(name(&f, "<W1AW/7NV>").as_deref(), Some("United States"));
        assert_eq!(name(&f, "W1AW/KL7").as_deref(), Some("Alaska"));
        assert_eq!(name(&f, "W1AW/KH6").as_deref(), Some("Hawaii"));
        assert_eq!(name(&f, "W1AW/KP4").as_deref(), Some("Puerto Rico"));
        // Not a state, or not a US station: the suffix is a country's prefix, as before.
        assert_eq!(name(&f, "K1ABC/4S7").as_deref(), Some("Sri Lanka"));
        assert_eq!(name(&f, "K1ABC/7X").as_deref(), Some("Algeria"));
        assert_eq!(name(&f, "G4ABC/4SC").as_deref(), Some("Sri Lanka"));
        assert_eq!(name(&f, "4SC/W1AW").as_deref(), Some("Sri Lanka"));

        assert_eq!(state_suffix("W1AW/2NJ"), Some("New Jersey"));
        assert_eq!(state_suffix("W1AW/7WY"), Some("Wyoming"));
        for call in ["W1AW", "W1AW/4", "W1AW/KL7", "W1AW/4ZZ", "G4ABC/4SC", "4SC/W1AW", "W1AW/4SC/P", "4SC", ""] {
            assert_eq!(state_suffix(call), None, "{call}");
        }
    }

    #[test]
    fn small_file() {
        let text = "United States:            05:  08:  NA:   37.53:    91.67:     5.0:  K:\n    \
                    AA,K,N,W,=VE3NEW{EU};\n\
                    Canada:                   05:  09:  NA:   44.35:    78.75:     5.0:  VE:\n    \
                    VE,VA,\n    VY;\n\
                    Sicily:                   15:  28:  EU:   37.50:   -14.00:    -1.0:  *IT9:\n    \
                    IT9,=IT9XYZ/N;\n\
                    Italy:                    15:  28:  EU:   42.82:   -12.58:    -1.0:  I:\n    \
                    I,IT9;\n";
        let f = CountryFile::from_text(text);
        assert_eq!(name(&f, "VE3ABC").as_deref(), Some("Canada"));
        assert_eq!(name(&f, "VY1ABC").as_deref(), Some("Canada"));
        let e = f.entity("VE3NEW").unwrap();
        assert_eq!((e.name.as_str(), e.continent.as_str()), ("United States", "EU"));
        assert_eq!(name(&f, "IT9ABC").as_deref(), Some("Italy"));
        assert_eq!(name(&f, "IT9XYZ/N").as_deref(), Some("Italy"));
        assert!(!entity_names(&f).contains("Sicily"));
    }

    #[test]
    fn directed_cq() {
        let f = repo_cty();
        assert!(cq_is_for(&f, "K1ABC", "POTA", "W9XYZ"));
        assert!(!cq_is_for(&f, "K1ABC", "TEST", "W9XYZ"));
        assert!(!cq_is_for(&f, "K1ABC", "VA", "W9XYZ"));
        assert!(cq_is_for(&f, "K1ABC", "NA", "W9XYZ"));
        assert!(!cq_is_for(&f, "K1ABC", "EU", "W9XYZ"));
        assert!(cq_is_for(&f, "K1ABC", "DX", "DL1ABC"));
        assert!(!cq_is_for(&f, "K1ABC", "DX", "W9XYZ"));
        // Another country on the same continent counts as DX.
        assert!(cq_is_for(&f, "K1ABC", "DX", "VE3XYZ"));
        assert!(cq_is_for(&f, "VE3XYZ", "DX", "K1ABC"));
        assert!(cq_is_for(&f, "K1ABC", "USA", "DL1ABC"));
        assert!(cq_is_for(&f, "JA1XYZ", "JA", "JA2XYZ"));
        assert!(!cq_is_for(&f, "K1ABC", "JA", "JA2XYZ"));
    }
}
