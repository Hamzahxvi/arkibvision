//! Safe Rust Jawi-to-Rumi orthographic, morphological, FST-backed lexicon, and Hijri colophon decoder.
//!
//! Supports both Modern Jawi (DBP) and Old Classical Jawi (*Jawi Lama* / *Hikayat* /
//! *Surat Diraja* / archival manuscripts), normalizing Unicode NFKC, Arabic Presentation
//! Forms-A/B (`U+FB50..=U+FDFF`, `U+FE70..=U+FEFF`), BiDi control marks, tatweel/kashida,
//! harakat, Persian/Urdu codepoints, and legacy Malaysian `پ`→`ڽ`.

#![forbid(unsafe_code)]
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{OnceLock, RwLock};

use fst::automaton::Levenshtein;
use fst::{IntoStreamer, Map as FstMap, Streamer};
use regex::Regex;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

static FST_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/jawi_lexicon.fst"));
static FST_VALUES_RAW: &str = include_str!(concat!(env!("OUT_DIR"), "/jawi_values.txt"));

struct JawiFstLexicon {
    map: FstMap<&'static [u8]>,
    values: Vec<(&'static str, &'static str)>,
}

impl JawiFstLexicon {
    fn get(&self, key: &str) -> Option<(&'static str, &'static str)> {
        let idx = self.map.get(key.as_bytes())? as usize;
        self.values.get(idx).copied()
    }

    /// DBP-only FST Levenshtein distance-1 fuzzy lookup for tokens >= 4 Jawi chars.
    /// Uses `fst::automaton::Levenshtein` when the DFA fits within `fst`'s state limit, and
    /// falls back cleanly to a char-level bounded edit-distance-1 scan over the zero-copy FST
    /// stream for multi-byte Arabic/Jawi keys.
    fn fuzzy_lookup_dist1(&self, key: &str) -> Option<(&'static str, &'static str)> {
        let key_chars: Vec<char> = key.chars().collect();
        let key_len = key_chars.len();
        if key_len < 4 {
            return None;
        }
        if let Ok(aut) = Levenshtein::new(key, 1) {
            let mut stream = self.map.search(aut).into_stream();
            let mut best: Option<(usize, (&'static str, &'static str))> = None;
            while let Some((cand_bytes, val_idx)) = stream.next() {
                if let Ok(cand_str) = std::str::from_utf8(cand_bytes)
                    && let Some(&pair) = self.values.get(val_idx as usize)
                {
                    let len_diff = cand_str.chars().count().abs_diff(key_len);
                    if best.is_none_or(|(b_diff, _)| len_diff < b_diff) {
                        best = Some((len_diff, pair));
                    }
                }
            }
            if let Some((_, pair)) = best {
                return Some(pair);
            }
        }

        // Bounded char-level edit-distance-1 scan over the zero-copy FST (handles multi-byte Arabic UTF-8).
        let mut stream = self.map.stream();
        let mut best: Option<(usize, (&'static str, &'static str))> = None;
        while let Some((cand_bytes, val_idx)) = stream.next() {
            if let Ok(cand_str) = std::str::from_utf8(cand_bytes) {
                let cand_chars: Vec<char> = cand_str.chars().collect();
                let len_diff = cand_chars.len().abs_diff(key_len);
                if len_diff > 1 {
                    continue;
                }
                if edit_distance(&key_chars, &cand_chars) == 1
                    && let Some(&pair) = self.values.get(val_idx as usize)
                    && best.is_none_or(|(b_diff, _)| len_diff < b_diff)
                {
                    best = Some((len_diff, pair));
                    if len_diff == 0 {
                        break;
                    }
                }
            }
        }
        best.map(|(_, pair)| pair)
    }
}

fn jawi_fst() -> &'static JawiFstLexicon {
    static LEX: OnceLock<JawiFstLexicon> = OnceLock::new();
    LEX.get_or_init(|| {
        let map = FstMap::new(FST_BYTES).expect("embedded jawi_lexicon.fst");
        let values: Vec<(&'static str, &'static str)> = FST_VALUES_RAW
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .collect();
        JawiFstLexicon { map, values }
    })
}

/// Process-wide hot-reloadable runtime Jawi lexicon overlay sitting on top of the immutable
/// 45,212-entry build-time FST. Hydrated from SQLite `verified` `jawi_corrections` and optional
/// `data/lexicon/runtime_additions.tsv` so newly verified ANM/DBP words take effect immediately
/// without recompiling `arkib-server`.
fn runtime_lexicon_overlay() -> &'static RwLock<HashMap<String, Vec<String>>> {
    static OVERLAY: OnceLock<RwLock<HashMap<String, Vec<String>>>> = OnceLock::new();
    OVERLAY.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Reloads the in-memory `RwLock` runtime lexicon overlay from:
/// 1. Optional `data/lexicon/runtime_additions.tsv` (`jawi\trumi` or `raw\tjawi\trumi`)
/// 2. SQLite `verified` (`deleted_at IS NULL`) entries in `data/memory/arkib_memory.db`
/// Returns the total number of normalized Jawi keys loaded into the overlay.
pub fn reload_jawi_lexicon_overlay(base: &Path) -> usize {
    let mut next_map: HashMap<String, Vec<String>> = HashMap::new();

    // 1. Optional runtime TSV additions (`data/lexicon/runtime_additions.tsv`)
    let tsv_path = base.join("lexicon").join("runtime_additions.tsv");
    if let Ok(raw) = std::fs::read_to_string(&tsv_path) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = trimmed.split('\t').collect();
            let (j_raw, r_raw) = if cols.len() >= 3 {
                (cols[0].trim(), cols[2].trim())
            } else if cols.len() == 2 {
                (cols[0].trim(), cols[1].trim())
            } else {
                continue;
            };
            let k = normalize_jawi_key(j_raw);
            if !k.is_empty() && !r_raw.is_empty() {
                let entry = next_map.entry(k).or_default();
                if !entry.iter().any(|v| v.eq_ignore_ascii_case(r_raw)) {
                    entry.push(r_raw.to_string());
                }
            }
        }
    }

    // 2. SQLite `verified` HITL corrections (takes priority at index 0)
    if let Ok(verified) = crate::memory::list_jawi_corrections(base, "verified") {
        for rec in verified {
            if rec.rumi.trim().is_empty() {
                continue;
            }
            for key_src in [&rec.raw_ocr, &rec.jawi] {
                let k = normalize_jawi_key(key_src);
                if k.is_empty() {
                    continue;
                }
                let entry = next_map.entry(k).or_default();
                if !entry.iter().any(|v| v.eq_ignore_ascii_case(&rec.rumi)) {
                    entry.insert(0, rec.rumi.clone());
                }
            }
        }
    }

    let count = next_map.len();
    if let Ok(mut guard) = runtime_lexicon_overlay().write() {
        *guard = next_map;
    }
    count
}

/// Fast in-memory read lookup against the hot-reloaded `RwLock` runtime overlay.
pub fn lookup_jawi_runtime_overlay(norm_key: &str) -> Option<String> {
    let k = normalize_jawi_key(norm_key);
    if k.is_empty() {
        return None;
    }
    let guard = runtime_lexicon_overlay().read().ok()?;
    guard.get(&k).and_then(|v| v.first()).cloned()
}

/// Old Classical Jawi (*Jawi Lama*) discourse & orthographic markers.
const OLD_JAWI_MARKERS: &[&str] = &[
    "مك",
    "تتكال",
    "تتكالا",
    "شهدان",
    "حتي",
    "حتا",
    "اركين",
    "برمول",
    "سبرمول",
    "ادڤون",
    "القصه",
    "كلكين",
    "بݢند",
    "تيته",
    "سݢل",
    "دباليروڠ",
    "ورقه",
    "ورقة",
    "سنه",
    "سنة",
    "فصل",
    "حاشيه",
    "حاشية",
];

const MALAY_RUMI_LEXICON: &[&str] = &[
    "Pembukaan",
    "dengan",
    "nama",
    "Allah",
    "yang",
    "Maha",
    "Pemurah",
    "lagi",
    "Mengasihani",
    "Segala",
    "puji",
    "tertentu",
    "bagi",
    "Tuhan",
    "memelihara",
    "dan",
    "mentadbirkan",
    "sekalian",
    "alam",
    "menguasai",
    "pemerintahan",
    "hari",
    "pembalasan",
    "akhirat",
    "Engkaulah",
    "sahaja",
    "Ya",
    "kami",
    "sembah",
    "kepada",
    "memohon",
    "pertolongan",
    "Tunjukilah",
    "jalan",
    "lurus",
    "iaitu",
    "orang",
    "orang-orang",
    "Engkau",
    "telah",
    "kurniakan",
    "nikmat",
    "mereka",
    "bukan",
    "murkai",
    "pula",
    "sesat",
    "bahawa",
    "adalah",
    "daripada",
    "pada",
    "dalam",
    "untuk",
    "tidak",
    "ini",
    "itu",
    "atau",
    "juga",
    "oleh",
    "kerana",
    "tetapi",
    "apabila",
    "seperti",
    "semua",
    "setiap",
    "antara",
    "sebagai",
    "menjadi",
    "melalui",
    "terhadap",
    "kerajaan",
    "negeri",
    "negara",
    "rakyat",
    "raja",
    "sultan",
    "menteri",
    "undang-undang",
    "persekutuan",
    "perlembagaan",
    "agama",
    "islam",
    "melayu",
    "bahasa",
    "surat",
    "perjanjian",
    "tarikh",
    "tahun",
    "bulan",
    "masa",
    "tempat",
    "daerah",
    "kampung",
    "bandar",
    "sekolah",
    "masjid",
    "mahkamah",
    "jabatan",
    "pejabat",
    "pendidikan",
    "kesihatan",
    "keselamatan",
    "kebajikan",
    "maklumat",
    "keterangan",
    "catatan",
    "tandatangan",
    "pengesahan",
    "dokumen",
    "arkib",
    "malaysia",
    "rekod",
    "sejarah",
    "warisan",
    "bangsa",
    "manuskrip",
    "pemuliharaan",
    "kemerdekaan",
    "merdeka",
    "berdaulat",
    "baginda",
    "titah",
    "balairung",
    "istana",
    "tatkala",
    "syahadan",
    "hatta",
    "arakian",
    "bermula",
    "adapun",
    "alkisah",
    "bendahara",
    "temenggung",
    "laksamana",
    "adat",
    "istiadat",
    "kertas",
    "kulat",
    "pegawai",
    "kawalan",
    "kelembapan",
    "kerosakan",
];

const ROUGH_RUMI_ALIASES: &[(&str, &str)] = &[
    ("fimboakan", "Pembukaan"),
    ("fimbukaan", "Pembukaan"),
    ("deygan", "dengan"),
    ("digan", "dengan"),
    ("naci", "nama"),
    ("nami", "nama"),
    ("alaa", "Allah"),
    ("alah", "Allah"),
    ("yag", "yang"),
    ("mahi", "Maha"),
    ("fimorah", "Pemurah"),
    ("fimurah", "Pemurah"),
    ("lai", "lagi"),
    ("layi", "lagi"),
    ("laki", "lagi"),
    ("mikhassiyahani", "Mengasihani"),
    ("migasihani", "Mengasihani"),
    ("sibkali", "Segala"),
    ("sigali", "Segala"),
    ("sikali", "Segala"),
    ("foji", "puji"),
    ("fuji", "puji"),
    ("terintento", "tertentu"),
    ("tirtinto", "tertentu"),
    ("bayi", "bagi"),
    ("baki", "bagi"),
    ("tuhman", "Tuhan"),
    ("mimiilihari", "memelihara"),
    ("mimilihari", "memelihara"),
    ("minatadirkhan", "mentadbirkan"),
    ("mintadbirkan", "mentadbirkan"),
    ("mintadirkan", "mentadbirkan"),
    ("sikkalian", "sekalian"),
    ("sikalian", "sekalian"),
    ("ncalam", "alam"),
    ("miguwasai", "menguasai"),
    ("miguasai", "menguasai"),
    ("fimeryintahan", "pemerintahan"),
    ("fimirintahan", "pemerintahan"),
    ("hary", "hari"),
    ("fimbalasan", "pembalasan"),
    ("takhira", "akhirat"),
    ("takhirat", "akhirat"),
    ("yegkolahe", "Engkaulah"),
    ("yengkawlah", "Engkaulah"),
    ("yengkaulah", "Engkaulah"),
    ("sahaaji", "sahaja"),
    ("sahaji", "sahaja"),
    ("i", "Ya"),
    ("yi", "Ya"),
    ("kai", "kami"),
    ("simebah", "sembah"),
    ("simbah", "sembah"),
    ("kifadi", "kepada"),
    ("mimouhun", "memohon"),
    ("mimo'uhun", "memohon"),
    ("firtulugan", "pertolongan"),
    ("firtolongan", "pertolongan"),
    ("tongjokilah", "Tunjukilah"),
    ("tonjokilah", "Tunjukilah"),
    ("lorus", "lurus"),
    ("yantuto", "iaitu"),
    ("yaito", "iaitu"),
    ("tuarag", "orang"),
    ("turag", "orang"),
    ("yegkau", "Engkau"),
    ("yengkau", "Engkau"),
    ("tiyalah", "telah"),
    ("tilah", "telah"),
    ("koriniakan", "kurniakan"),
    ("korniakan", "kurniakan"),
    ("niyemaa", "nikmat"),
    ("niemaat", "nikmat"),
    ("mirti", "mereka"),
    ("miriki", "mereka"),
    ("bokan", "bukan"),
    ("morikai", "murkai"),
    ("morkai", "murkai"),
    ("fuli", "pula"),
    ("sisat", "sesat"),
];

/// Applies Unicode NFKC normalization (folding Arabic Presentation Forms-A/B `U+FB50..=U+FDFF`,
/// `U+FE70..=U+FEFF` into canonical `U+0600..=U+06FF`), strips BiDi/zero-width control marks,
/// tatweel (`ـ`), and Arabic harakat, and unifies Persian/Urdu/Jawi letter variants.
pub fn normalize_jawi_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.nfkc() {
        match ch {
            '\u{0640}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06ED}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}' => {}
            'ک' | 'ڪ' => out.push('ك'),
            'ی' | 'ے' => out.push('ي'),
            'گ' | 'ڬ' | 'ݣ' => out.push('ݢ'),
            'ڨ' | 'ڦ' => out.push('ڤ'),
            'ھ' | 'ۀ' | 'ە' => out.push('ه'),
            'أ' | 'إ' | 'آ' | 'ٱ' => out.push('ا'),
            other => out.push(other),
        }
    }
    out
}

fn rough_aliases() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| ROUGH_RUMI_ALIASES.iter().copied().collect())
}

fn skeleton_index() -> &'static Vec<(Vec<char>, &'static str, String)> {
    static IDX: OnceLock<Vec<(Vec<char>, &'static str, String)>> = OnceLock::new();
    IDX.get_or_init(|| {
        MALAY_RUMI_LEXICON
            .iter()
            .map(|&word| {
                let skel: Vec<char> = jawi_phonetic_skeleton(word).chars().collect();
                (skel, word, word.to_lowercase())
            })
            .collect()
    })
}

fn bullet_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*[-*•]\s*(?:\*\*Jawi\*\*:\s*|Jawi:\s*)?").unwrap())
}

fn digits_fullmatch_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\(?\d+\)?$").unwrap())
}

fn list_number_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d+[.)]$").unwrap())
}

fn is_py_whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{001C}'..='\u{001F}')
}

fn py_trim(s: &str) -> &str {
    s.trim_matches(is_py_whitespace)
}

fn py_split_whitespace(s: &str) -> Vec<&str> {
    s.split(is_py_whitespace)
        .filter(|part| !part.is_empty())
        .collect()
}

fn py_splitlines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        let is_break = matches!(
            ch,
            '\n' | '\r'
                | '\u{000B}'
                | '\u{000C}'
                | '\u{001C}'
                | '\u{001D}'
                | '\u{001E}'
                | '\u{0085}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if is_break {
            lines.push(&s[start..idx]);
            let mut next_start = idx + ch.len_utf8();
            if ch == '\r'
                && let Some(&(_, '\n')) = iter.peek()
            {
                iter.next();
                next_start += 1;
            }
            start = next_start;
        }
    }
    if start < s.len() {
        lines.push(&s[start..]);
    }
    lines
}

fn is_jawi_punct(c: char) -> bool {
    matches!(
        c,
        '(' | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '.'
            | ','
            | '،'
            | ';'
            | '؛'
            | ':'
            | '!'
            | '?'
            | '؟'
            | '"'
            | '\''
            | '«'
            | '»'
            | '—'
            | '–'
    )
}

fn split_outer_punct(tok: &str) -> (&str, &str, &str) {
    let mut start = 0usize;
    for (idx, ch) in tok.char_indices() {
        if is_jawi_punct(ch) {
            start = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if start >= tok.len() {
        return (tok, "", "");
    }
    let mut end = tok.len();
    for (idx, ch) in tok[start..].char_indices().rev() {
        if is_jawi_punct(ch) {
            end = start + idx;
        } else {
            break;
        }
    }
    (&tok[..start], &tok[start..end], &tok[end..])
}

fn normalize_rumi_punct(p: &str) -> String {
    p.chars()
        .map(|c| match c {
            '،' => ',',
            '؛' => ';',
            '؟' => '?',
            other => other,
        })
        .collect()
}

fn jawi_phonetic_skeleton(word: &str) -> String {
    let lowered = word.to_lowercase();
    let trimmed = lowered.trim_matches(|c| {
        matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}'
        )
    });
    let mut w = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if !matches!(ch, '\'' | '’' | '`') {
            w.push(ch);
        }
    }
    w = w
        .replace("ng", "G")
        .replace("gh", "G")
        .replace("kh", "G")
        .replace("ny", "N")
        .replace("sy", "S");

    let mut mapped: Vec<char> = w
        .chars()
        .map(|ch| match ch {
            'f' | 'v' => 'p',
            'q' => 'k',
            'c' | 'z' => 'j',
            'i' | 'y' => 'e',
            'o' => 'u',
            other => other,
        })
        .collect();

    if mapped.len() > 2
        && let Some(last) = mapped.last_mut()
        && *last == 'e'
    {
        *last = 'a';
    }

    let mut collapsed = String::with_capacity(mapped.len());
    let mut prev: Option<char> = None;
    for ch in mapped {
        if ch != '\n' && prev == Some(ch) {
            continue;
        }
        collapsed.push(ch);
        prev = Some(ch);
    }
    collapsed
}

fn edit_distance(a: &[char], b: &[char]) -> usize {
    if a == b {
        return 0;
    }
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (curr[j] + 1).min(prev[j + 1] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn translate_arabic_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '٠' | '۰' => '0',
            '١' | '۱' => '1',
            '٢' | '۲' => '2',
            '٣' | '۳' => '3',
            '٤' | '۴' => '4',
            '٥' | '۵' => '5',
            '٦' | '۶' => '6',
            '٧' | '۷' => '7',
            '٨' | '۸' => '8',
            '٩' | '۹' => '9',
            other => other,
        })
        .collect()
}

fn transliterate_jawi_chars(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for ch in word.chars() {
        match ch {
            '\u{0640}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}' => {}
            'ا' | 'آ' | 'أ' | 'ع' | 'ى' => out.push('a'),
            'إ' | 'ئ' | 'ي' | 'ی' => out.push('i'),
            'ء' => {}
            'ب' => out.push('b'),
            'ت' | 'ة' | 'ط' => out.push('t'),
            'ث' | 'س' | 'ص' => out.push('s'),
            'ج' => out.push('j'),
            'چ' => out.push('c'),
            'ح' | 'ه' | 'ھ' | 'ە' => out.push('h'),
            'خ' => out.push_str("kh"),
            'د' | 'ض' => out.push('d'),
            'ذ' | 'ز' | 'ظ' => out.push('z'),
            'ر' => out.push('r'),
            'ش' => out.push_str("sy"),
            'غ' | 'ڠ' => out.push_str("ng"),
            'ف' | 'ڤ' | 'ڨ' | 'ڦ' => out.push('p'),
            'ق' | 'ك' | 'ک' => out.push('k'),
            'ݢ' | 'ڬ' | 'گ' | 'ݣ' => out.push('g'),
            'ل' => out.push('l'),
            'م' => out.push('m'),
            'ن' => out.push('n'),
            'ڽ' | 'پ' => out.push_str("ny"),
            'و' => out.push('u'),
            'ؤ' => out.push('o'),
            'ۏ' => out.push('v'),
            c if ('\u{064B}'..='\u{065F}').contains(&c) => {}
            other => out.push(other),
        }
    }
    out
}

fn is_core_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '\''
}

fn normalize_word_str(token: &str) -> String {
    let mut core_start: Option<usize> = None;
    let mut core_end: usize = token.len();
    for (idx, ch) in token.char_indices() {
        if core_start.is_none() {
            if is_core_char(ch) {
                core_start = Some(idx);
            }
        } else if !is_core_char(ch) {
            core_end = idx;
            break;
        }
    }
    let Some(start) = core_start else {
        return token.to_string();
    };
    let prefix = &token[..start];
    let core = &token[start..core_end];
    let suffix = &token[core_end..];
    if suffix.chars().any(is_core_char) {
        return token.to_string();
    }

    let low = core.to_lowercase();
    if let Some(&mapped) = rough_aliases().get(low.as_str()) {
        return format!("{prefix}{mapped}{suffix}");
    }
    let idx = skeleton_index();
    for &(_, word, ref word_low) in idx {
        if *word_low == low {
            return format!("{prefix}{word}{suffix}");
        }
    }
    let skel: Vec<char> = jawi_phonetic_skeleton(&low).chars().collect();
    if skel.len() >= 3 {
        let mut best_word: Option<&'static str> = None;
        let mut best_dist = usize::MAX;
        for (cand_skel, cand_word, _) in idx {
            let d = edit_distance(&skel, cand_skel);
            if d < best_dist {
                best_dist = d;
                best_word = Some(*cand_word);
            }
        }
        let max_dist = if skel.len() <= 5 { 1 } else { 2 };
        if let Some(word) = best_word
            && best_dist <= max_dist
        {
            return format!("{prefix}{word}{suffix}");
        }
    }
    token.to_string()
}

fn lookup_jawi_exact(key: &str, lex: &JawiFstLexicon) -> Option<(&'static str, &'static str)> {
    if let Some(hit) = lex.get(key) {
        return Some(hit);
    }
    // Legacy Malaysian Jawi Biasa fonts encode `ڽ` (ny) as `پ`, while Persian/Urdu use `پ` for `ڤ` (p).
    if key.contains('پ') {
        if let Some(hit) = lex.get(&key.replace('پ', "ڽ")) {
            return Some(hit);
        }
        if let Some(hit) = lex.get(&key.replace('پ', "ڤ")) {
            return Some(hit);
        }
    }
    // Classical / modern ta marbutah (`ة`) vs ta maftuhah (`ت`) interchange (e.g. طاعة/طاعت, رعية/رعيت).
    if let Some(stem) = key.strip_suffix('ة')
        && let Some(hit) = lex.get(&format!("{stem}ت"))
    {
        return Some(hit);
    }
    if let Some(stem) = key.strip_suffix('ت')
        && let Some(hit) = lex.get(&format!("{stem}ة"))
    {
        return Some(hit);
    }
    None
}

/// Atomic Jawi character tokenizer: guarantees the 6 unique Jawi letters
/// (`ڤ`, `ڠ`, `ݢ`, `ڽ`, `چ`, `ۏ`) are ALWAYS preserved as single indivisible tokens
/// (never decomposed into base Arabic letter + combining dots for Kraken/OCR).
pub fn tokenize_jawi_atomic(text: &str) -> Vec<String> {
    let cleaned = strip_arabic_harakat(text);
    let mut tokens = Vec::with_capacity(cleaned.chars().count());
    for ch in cleaned.chars() {
        let atomic = match ch {
            '\u{06A8}' | '\u{06A6}' => 'ڤ',
            '\u{06AF}' | '\u{06AC}' | '\u{06AD}' | '\u{06AB}' => 'ݢ',
            '\u{067E}' => 'ڽ', // Classical Jawi 3-dot-below Pa/Nya normalized to atomic Nya when standalone
            other => other,
        };
        tokens.push(atomic.to_string());
    }
    tokens
}

/// Consonant skeleton for Malay Jawi root matching: drops vowel-shift Alif/Wau (`ا`/`و`)
/// and folds classical Jawi `ف`↔`ڤ`, `پ`↔`ڽ`, `غ`↔`ڠ` so affixed forms with Jawi vowel shifts
/// (e.g. `فرجلانن` -> root `جالن`, `ممفسكاي` -> root `ڤوساک`, `مڠكياكن` -> root `کاي`, `مپتاكن` -> root `ڽات`)
/// resolve against root-only lexicon entries without storing inflected whole words.
fn jawi_root_consonant_key(s: &str) -> String {
    let norm = normalize_jawi_key(s);
    let mut out = String::with_capacity(norm.len());
    for ch in norm.chars() {
        match ch {
            'ا' | 'أ' | 'إ' | 'آ' | 'ٱ' | 'و' | 'ؤ' | 'ء' | 'ئ' => continue,
            'ف' | 'ڤ' => out.push('ڤ'),
            'پ' | 'ڽ' => out.push('ڽ'),
            'غ' | 'ڠ' => out.push('ڠ'),
            'ك' | 'ک' => out.push('ك'),
            'ي' | 'ی' | 'ى' => out.push('ي'),
            other => out.push(other),
        }
    }
    out
}

fn jawi_consonant_root_index() -> &'static HashMap<String, Vec<(&'static str, &'static str)>> {
    static IDX: OnceLock<HashMap<String, Vec<(&'static str, &'static str)>>> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut map: HashMap<String, Vec<(&'static str, &'static str)>> = HashMap::new();
        for &(jawi, rumi) in &jawi_fst().values {
            let ck = jawi_root_consonant_key(jawi);
            if ck.chars().count() >= 2 {
                let entry = map.entry(ck).or_default();
                if !entry.iter().any(|(_, r)| r.eq_ignore_ascii_case(rumi)) {
                    entry.push((jawi, rumi));
                }
            }
        }
        map
    })
}

fn lookup_root_for_morphology(root: &str, lex: &JawiFstLexicon) -> Option<&'static str> {
    if let Some((_, r)) = lex.get(root) {
        return Some(r);
    }
    let ck = jawi_root_consonant_key(root);
    if ck.chars().count() >= 2
        && let Some(cands) = jawi_consonant_root_index().get(&ck)
    {
        if cands.len() == 1 {
            return Some(cands[0].1);
        }
        // Disambiguate consonant-skeleton collisions (e.g. کاي kaya vs کايو kayu vs اكي aki)
        // by matching first Jawi consonant and Jawi vowel-ending / length.
        let r_norm = normalize_jawi_key(root);
        let r_first = r_norm.chars().next();
        let r_ends_a = r_norm.ends_with('ا');
        let r_len = r_norm.chars().count();
        let mut filtered: Vec<&(&str, &str)> = Vec::new();
        for cand in cands {
            let (cj, cr) = *cand;
            let cn = normalize_jawi_key(cj);
            let first_ok = match (r_first, cn.chars().next()) {
                (Some('ف' | 'ڤ'), Some('ف' | 'ڤ')) => true,
                (Some('پ' | 'ڽ'), Some('پ' | 'ڽ')) => true,
                (Some('غ' | 'ڠ'), Some('غ' | 'ڠ')) => true,
                (a, b) => a == b,
            };
            let len_ok = cn.chars().count().abs_diff(r_len) <= 1;
            let end_ok = !r_ends_a || cr.to_lowercase().ends_with('a');
            if first_ok
                && len_ok
                && end_ok
                && !filtered.iter().any(|&&(_, prev_r)| prev_r.eq_ignore_ascii_case(cr))
            {
                filtered.push(cand);
            }
        }
        if filtered.len() == 1 {
            return Some(filtered[0].1);
        }
    }
    None
}

/// Apply direct root check (no peluluhan) or Malay nasal assimilation (*Hukum Peluluhan* dropping `k/p/t/s`).
fn resolve_prefixed_root(
    r_pre: &str,
    root: &str,
    lex: &JawiFstLexicon,
    allow_peluluhan: bool,
) -> Option<String> {
    if !allow_peluluhan {
        if let Some(root_rumi) = lookup_root_for_morphology(root, lex) {
            let low = root_rumi.to_lowercase();
            if r_pre == "me" && !matches!(low.chars().next(), Some('l' | 'm' | 'n' | 'r' | 'w' | 'y')) {
                return None;
            }
            return Some(format!("{r_pre}{low}"));
        }
        return None;
    }
    // Peluluhan: recover elided initial consonant (k/p/t/s)
    let elided: Option<(char, char)> = match r_pre {
        "meng" | "peng" => Some(('ك', 'k')),
        "mem" | "pem" => Some(('ڤ', 'p')),
        "men" | "pen" => Some(('ت', 't')),
        "meny" | "peny" => Some(('س', 's')),
        _ => None,
    };
    if let Some((j_ch, r_ch)) = elided {
        let candidate = format!("{j_ch}{root}");
        if let Some(root_rumi) = lookup_root_for_morphology(&candidate, lex) {
            let low = root_rumi.to_lowercase();
            if let Some(stripped) = low.strip_prefix(r_ch) {
                return Some(format!("{r_pre}{stripped}"));
            }
        }
    }
    None
}

/// Deterministic Malay morphological prefix/suffix/circumfix engine validated against root-only FST lexicon.
/// Dictionary is the root checker; Malay affix + Jawi vowel-shift + peluluhan rules are the logic.
fn lookup_jawi_morphological(key: &str, lex: &JawiFstLexicon) -> Option<String> {
    const PREFIXES: &[(&str, &str)] = &[
        ("بر", "ber"),
        ("تر", "ter"),
        ("ڤر", "per"),
        ("فر", "per"),
        ("مڠ", "meng"),
        ("مغ", "meng"),
        ("مم", "mem"),
        ("من", "men"),
        ("مڽ", "meny"),
        ("مپ", "meny"),
        ("م", "me"),
        ("ڤڠ", "peng"),
        ("فڠ", "peng"),
        ("ڤم", "pem"),
        ("فم", "pem"),
        ("ڤن", "pen"),
        ("فن", "pen"),
        ("ڤڽ", "peny"),
        ("د", "di"),
        ("ك", "ke"),
        ("ک", "ke"),
        ("س", "se"),
    ];
    const SUFFIXES: &[(&str, &str)] = &[
        ("له", "lah"),
        ("كه", "kah"),
        ("که", "kah"),
        ("ته", "tah"),
        ("مو", "mu"),
        ("كو", "ku"),
        ("کو", "ku"),
        ("ڽ", "nya"),
        ("كن", "kan"),
        ("کن", "kan"),
        ("ان", "an"),
        ("ن", "an"),
        ("اءي", "i"),
        ("ي", "i"),
    ];

    // 1. Direct circumfix first (no peluluhan), then peluluhan circumfix
    for allow_pel in [false, true] {
        for &(j_pre, r_pre) in PREFIXES {
            if let Some(after_pre) = key.strip_prefix(j_pre) {
                for &(j_suf, r_suf) in SUFFIXES {
                    if let Some(root) = after_pre.strip_suffix(j_suf)
                        && root.chars().count() >= 2
                        && let Some(stem) = resolve_prefixed_root(r_pre, root, lex, allow_pel)
                    {
                        return Some(format!("{stem}{r_suf}"));
                    }
                }
            }
        }
    }

    // 2. Direct prefix + root first, then peluluhan prefix + root (menulis, memakai, mengarang, menyapu)
    for allow_pel in [false, true] {
        for &(j_pre, r_pre) in PREFIXES {
            if let Some(rest) = key.strip_prefix(j_pre)
                && rest.chars().count() >= 2
                && let Some(stem) = resolve_prefixed_root(r_pre, rest, lex, allow_pel)
            {
                return Some(stem);
            }
        }
    }

    // 3. Root + suffix
    for &(j_suf, r_suf) in SUFFIXES {
        if let Some(rest) = key.strip_suffix(j_suf)
            && rest.chars().count() >= 2
            && let Some(root_rumi) = lookup_root_for_morphology(rest, lex)
        {
            return Some(format!("{}{r_suf}", root_rumi.to_lowercase()));
        }
    }

    None
}

/// Deterministic nearest-neighbor DBP Jawi/Rumi candidate suggestor for human-review confirmation rows.
/// Never auto-replaces the main transcription; strictly returns `(suggested_jawi, suggested_rumi)` for human confirmation.
pub fn suggest_jawi_candidate(raw_jawi: &str) -> Option<(String, String)> {
    let cleaned = strip_arabic_harakat(raw_jawi)
        .trim()
        .trim_matches(|c: char| !('\u{0600}'..='\u{077F}').contains(&c))
        .to_string();
    let q_chars: Vec<char> = cleaned.chars().collect();
    if q_chars.len() < 2 {
        return None;
    }
    let lex = jawi_fst();

    // 1. Direct root nearest neighbor (edit distance <= 2)
    let mut best: Option<(usize, String, String)> = None;
    for &(cand_jawi, cand_rumi) in &lex.values {
        let c_chars: Vec<char> = cand_jawi.chars().collect();
        if q_chars.len().abs_diff(c_chars.len()) > 2 {
            continue;
        }
        let d = edit_distance(&q_chars, &c_chars);
        let max_d = if q_chars.len() <= 3 { 1 } else { 2 };
        if d <= max_d && best.as_ref().is_none_or(|b| d < b.0) {
            best = Some((d, cand_jawi.to_string(), cand_rumi.to_lowercase()));
        }
    }

    // 2. Prefix / suffix + fuzzy root (handles inflected words like برزرمڤوت -> برتومڤوق, هاتيسو -> هاتيمو, کمبراه -> کموراهن)
    const PRE: &[(&str, &str)] = &[
        ("بر", "ber"),
        ("تر", "ter"),
        ("ڤر", "per"),
        ("مڠ", "meng"),
        ("م", "me"),
        ("د", "di"),
        ("ک", "ke"),
        ("ك", "ke"),
        ("س", "se"),
    ];
    const SUF: &[(&str, &str)] = &[
        ("مو", "mu"),
        ("سو", "mu"), // common OCR confusion م <-> س before و
        ("کو", "ku"),
        ("كو", "ku"),
        ("ڽ", "nya"),
        ("کن", "kan"),
        ("كن", "kan"),
        ("ان", "an"),
        ("له", "lah"),
    ];

    for &(jp, rp) in PRE {
        if let Some(rest) = cleaned.strip_prefix(jp) {
            let r_chars: Vec<char> = rest.chars().collect();
            if r_chars.len() >= 3 {
                for &(cand_jawi, cand_rumi) in &lex.values {
                    let c_chars: Vec<char> = cand_jawi.chars().collect();
                    if r_chars.len().abs_diff(c_chars.len()) > 2 {
                        continue;
                    }
                    let d = edit_distance(&r_chars, &c_chars);
                    if d <= 2 && best.as_ref().is_none_or(|b| d < b.0) {
                        best = Some((
                            d,
                            format!("{jp}{cand_jawi}"),
                            format!("{rp}{}", cand_rumi.to_lowercase()),
                        ));
                    }
                }
            }
        }
    }

    for &(js, rs) in SUF {
        if let Some(rest) = cleaned.strip_suffix(js) {
            let r_chars: Vec<char> = rest.chars().collect();
            if r_chars.len() >= 2 {
                let canon_js = if js == "سو" { "مو" } else { js };
                for &(cand_jawi, cand_rumi) in &lex.values {
                    let c_chars: Vec<char> = cand_jawi.chars().collect();
                    if r_chars.len().abs_diff(c_chars.len()) > 1 {
                        continue;
                    }
                    let d = edit_distance(&r_chars, &c_chars);
                    let score = d + usize::from(js == "سو");
                    if score <= 2 && best.as_ref().is_none_or(|b| score < b.0) {
                        best = Some((
                            score,
                            format!("{cand_jawi}{canon_js}"),
                            format!("{}{rs}", cand_rumi.to_lowercase()),
                        ));
                    }
                }
            }
        }
    }

    best.map(|(_, j, r)| (j, r))
}

// ─── Deterministic Hijri-to-Masihi (Kuwaiti / Tabular Islamic Calendar) ──────

/// Converts a Hijri calendar date `(year, month 1..=12, day 1..=30)` to a Gregorian (Masihi)
/// `(year, month, day)` triple using the standard tabular Islamic / Kuwaiti Julian Day algorithm.
pub fn hijri_to_gregorian(hy: i32, hm: u32, hd: u32) -> (i32, u32, u32) {
    let y = i64::from(hy);
    let m = i64::from(hm.clamp(1, 12));
    let d = i64::from(hd.clamp(1, 30));

    let jd = (11 * y + 3) / 30 + 354 * y + 30 * m - (m - 1) / 2 + d + 1_948_440 - 385;

    // Fliegel–Van Flandern JDN -> Proleptic Gregorian conversion.
    let mut l = jd + 68_569;
    let n = (4 * l) / 146_097;
    l -= (146_097 * n + 3) / 4;
    let i = (4000 * (l + 1)) / 1_461_001;
    l = l - (1461 * i) / 4 + 31;
    let j = (80 * l) / 2447;
    let day = l - (2447 * j) / 80;
    l = j / 11;
    let month = j + 2 - 12 * l;
    let year = 100 * (n - 49) + i + l;

    (year as i32, month as u32, day as u32)
}

fn parse_hijri_month(raw: &str) -> Option<(u32, &'static str)> {
    let low = normalize_jawi_key(raw)
        .to_ascii_lowercase()
        .replace(['-', ' '], "");
    match low.as_str() {
        "محرم" | "muharam" | "muharram" => Some((1, "Muharam")),
        "صفر" | "safar" => Some((2, "Safar")),
        "ربيعالاول" | "rabiulawal" | "rabialawal" | "rabiulawwal" => {
            Some((3, "Rabiulawal"))
        }
        "ربيعالاخير" | "ربيعالاخر" | "ربيعالثاني" | "rabiulakhir" | "rabiulthani" => {
            Some((4, "Rabiulakhir"))
        }
        "جماديلالاول" | "جماديالاول" | "jamadilawal" | "jumadalawal" => {
            Some((5, "Jamadilawal"))
        }
        "جماديلالاخير" | "جماديالاخير" | "جماديالاخر" | "jamadilakhir" | "jumadalakhir" => {
            Some((6, "Jamadilakhir"))
        }
        "رجب" | "rejab" | "rajab" => Some((7, "Rejab")),
        "شعبان" | "syaaban" | "shaban" | "syaban" => Some((8, "Syaaban")),
        "رمضان" | "ramadan" | "ramadhan" => Some((9, "Ramadan")),
        "شوال" | "syawal" | "shawwal" => Some((10, "Syawal")),
        "ذوالقعده" | "ذوالقعدة" | "zulkaedah" | "zulqadah" | "dhulqadah" => {
            Some((11, "Zulkaedah"))
        }
        "ذوالحجه" | "ذوالحجة" | "zulhijah" | "zulhijjah" | "dhulhijjah" => {
            Some((12, "Zulhijah"))
        }
        _ => None,
    }
}

/// Extracts Hijri manuscript colophon dates in both Jawi and Rumi (e.g., `سنه ١٣٢٤`,
/// `١٣ محرم ١٣٢٤`, `تاهون ١٣٤٠ هجره`, `1324H`, `Hijrah 1324`) and deterministically converts
/// them to Gregorian (Masihi) dates.
pub fn extract_hijri_colophon_dates(text: &str) -> Vec<Value> {
    static FULL_DATE_RE: OnceLock<Regex> = OnceLock::new();
    static YEAR_COLOPHON_RE: OnceLock<Regex> = OnceLock::new();

    let norm_nfkc: String = text.nfkc().collect();
    let digits_norm = translate_arabic_digits(&norm_nfkc);

    let full_re = FULL_DATE_RE.get_or_init(|| {
        Regex::new(
            r"(?i)\b(\d{1,2})\s+(محرم|صفر|ربيع\s*(?:الاول|الأول|الاخير|الأخير|الاخر|الآخر|الثاني)|جماد(?:ي|يل)\s*(?:الاول|الأول|الاخير|الأخير|الاخر|الآخر)|رجب|شعبان|رمضان|شوال|ذوالقعد[هة]|ذوالحج[هة]|Muhar+am|Safar|Rabiul\s*awal|Rabiul\s*akhir|Jamadil\s*awal|Jamadil\s*akhir|Rejab|Rajab|Sya+ban|Ramad[ha]+n|Syawal|Zulkaedah|Zulhij+ah)\s+(\d{3,4})(?:\s*(?:H|Hijrah|Hijri|AH|هـ?|هجره|هجرة))?\b",
        )
        .expect("hijri full date regex")
    });

    let year_re = YEAR_COLOPHON_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:(?:سنه|سنة|تاهون|sanah|hijrah|tahun|AH)\s+(\d{3,4})(?:\s*(?:H|Hijrah|هجره|هجرة|هـ))?|\b(\d{3,4})\s*(?:H|AH|Hijrah|هجره|هجرة)\b)",
        )
        .expect("hijri year regex")
    });

    let mut results: Vec<Value> = Vec::new();
    let mut seen_years: Vec<i32> = Vec::new();

    for caps in full_re.captures_iter(&digits_norm) {
        let day: u32 = caps[1].parse().unwrap_or(1);
        let month_raw = &caps[2];
        let year: i32 = caps[3].parse().unwrap_or(0);
        if !(1..=30).contains(&day) || !(1..=1600).contains(&year) {
            continue;
        }
        if let Some((month_num, month_name)) = parse_hijri_month(month_raw) {
            let (gy, gm, gd) = hijri_to_gregorian(year, month_num, day);
            seen_years.push(year);
            results.push(json!({
                "matched_text": caps[0].trim(),
                "hijri_date": format!("{day} {month_name} {year}H"),
                "hijri_year": year,
                "hijri_month": month_num,
                "hijri_day": day,
                "gregorian_date_masihi": format!("{gy:04}-{gm:02}-{gd:02}"),
                "precision": "exact_day_tabular_plus_minus_1d",
            }));
        }
    }

    for caps in year_re.captures_iter(&digits_norm) {
        let raw_match = caps[0].trim();
        let year_str = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        let year: i32 = year_str.parse().unwrap_or(0);
        if !(1..=1600).contains(&year) || seen_years.contains(&year) {
            continue;
        }
        // Guard against matching modern Gregorian years written after Malay `tahun` (e.g. `tahun 1957`).
        let low = raw_match.to_ascii_lowercase();
        if (low.starts_with("tahun") || raw_match.starts_with("تاهون"))
            && year >= 1500
            && !low.contains('h')
            && !raw_match.contains("هجر")
        {
            continue;
        }
        let (gy_start, gm_s, gd_s) = hijri_to_gregorian(year, 1, 1);
        let (gy_end, gm_e, gd_e) = hijri_to_gregorian(year, 12, 29);
        seen_years.push(year);
        let year_range = if gy_start == gy_end {
            format!("{gy_start:04}")
        } else {
            format!("{gy_start:04}-{gy_end:04}")
        };
        results.push(json!({
            "matched_text": raw_match,
            "hijri_date": format!("{year}H"),
            "hijri_year": year,
            "gregorian_year_range": year_range,
            "gregorian_date_masihi": if gy_start == gy_end {
                format!("{gy_start:04}")
            } else {
                format!("{gy_start:04}-{gy_end:04} ({gy_start:04}-{gm_s:02}-{gd_s:02} to {gy_end:04}-{gm_e:02}-{gd_e:02})")
            },
            "precision": "year_range_tabular",
        }));
    }

    results
}

struct LineDecodeStats {
    jawi: String,
    rumi: String,
    total_jawi_tokens: usize,
    matched_jawi_tokens: usize,
    old_jawi_hits: usize,
    unknown_words: Vec<String>,
}

/// Fix 3: Strict Jawi Character Allowlist.
/// Output must only contain valid Jawi characters:
/// `ا ب ت ث ج چ ح خ د ذ ر ز س ش ص ض ط ظ ع غ ف ق ك ک ݢ ل م ن و ه ة ء ي ى ئ ؤ أ إ آ ې ڤ ڠ ڽ ۏ`
/// (plus whitespace, digits, Arabic-Indic digits, and standard punctuation).
/// Flags Persian `ی` (U+06CC) or non-Jawi scripts so caller rejects and re-runs with Kraken.
pub fn validate_jawi_char_allowlist(text: &str) -> (bool, Vec<char>) {
    const ALLOWED_JAWI: &[char] = &[
        'ا', 'ب', 'ت', 'ث', 'ج', 'چ', 'ح', 'خ', 'د', 'ذ', 'ر', 'ز', 'س', 'ش', 'ص', 'ض', 'ط', 'ظ',
        'ع', 'غ', 'ف', 'ق', 'ك', 'ک', 'ݢ', 'ل', 'م', 'ن', 'و', 'ه', 'ة', 'ء', 'ي', 'ى', 'ئ', 'ؤ',
        'أ', 'إ', 'آ', 'ې', 'ڤ', 'ڠ', 'ڽ', 'ۏ', 'پ', 'ڬ', 'گ', 'ݣ', 'ھ', 'ـ',
        '٠', '١', '٢', '٣', '٤', '٥', '٦', '٧', '٨', '٩', '،', '؛', '؟',
    ];
    let mut rejected: Vec<char> = Vec::new();
    for ch in text.chars() {
        if ch.is_whitespace()
            || ch.is_ascii_digit()
            || ch.is_ascii_punctuation()
            || ('\u{064B}'..='\u{065F}').contains(&ch)
            || ('\u{200B}'..='\u{200F}').contains(&ch)
            || ALLOWED_JAWI.contains(&ch)
        {
            continue;
        }
        // Explicitly reject Persian Yeh `ی` (U+06CC) and any non-Jawi letter
        if !rejected.contains(&ch) {
            rejected.push(ch);
        }
    }
    (rejected.is_empty(), rejected)
}

/// Fix 4: Jawi 3-dot / special-letter confidence check.
/// For any word containing `ڤ`, `ڠ`, `ݢ`, `ڽ`, or `چ`:
/// - PaddleOCR is strictly banned (`needs_review = true`).
/// - Kraken requires `confidence > 0.75`, otherwise flagged for human review.
pub fn check_jawi_dot_confidence(word: &str, engine: &str, confidence: f64) -> (bool, &'static str) {
    let has_jawi_dot_letter = word
        .chars()
        .any(|c| matches!(c, 'ڤ' | 'ڠ' | 'ݢ' | 'ڽ' | 'چ'));
    if !has_jawi_dot_letter {
        return (true, "no_jawi_special_dots");
    }
    let eng_low = engine.to_ascii_lowercase();
    if eng_low.contains("paddleocr") {
        return (false, "paddleocr_banned_for_jawi_dots_use_kraken");
    }
    if confidence > 0.75 {
        (true, "kraken_jawi_dots_verified")
    } else {
        (false, "jawi_dot_confidence_below_0.75_needs_review")
    }
}

/// Cached set of known DBP Rumi words from `dbp_jawi_rumi.tsv` FST + `MALAY_RUMI_LEXICON`.
fn is_known_dbp_rumi_word(word: &str) -> bool {
    static RUMI_SET: OnceLock<HashSet<String>> = OnceLock::new();
    let set = RUMI_SET.get_or_init(|| {
        let mut s = HashSet::new();
        for (_, r) in &jawi_fst().values {
            for part in r.split(|c: char| !c.is_ascii_alphabetic()) {
                if !part.is_empty() {
                    s.insert(part.to_ascii_lowercase());
                }
            }
        }
        for &w in MALAY_RUMI_LEXICON {
            for part in w.split(|c: char| !c.is_ascii_alphabetic()) {
                if !part.is_empty() {
                    s.insert(part.to_ascii_lowercase());
                }
            }
        }
        s
    });
    let clean = word.trim().to_ascii_lowercase();
    if clean.is_empty() || clean.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    clean
        .split('-')
        .all(|p| p.is_empty() || set.contains(p))
}

fn is_arabic_or_presentation_char(c: char) -> bool {
    ('\u{0600}'..='\u{06FF}').contains(&c)
        || ('\u{0750}'..='\u{077F}').contains(&c)
        || ('\u{FB50}'..='\u{FDFF}').contains(&c)
        || ('\u{FE70}'..='\u{FEFF}').contains(&c)
}

fn decode_line_with_stats(line: &str) -> LineDecodeStats {
    let stripped = py_trim(line);
    let cleaned_raw = bullet_prefix_re().replace(stripped, "");
    if cleaned_raw.is_empty() {
        return LineDecodeStats {
            jawi: String::new(),
            rumi: String::new(),
            total_jawi_tokens: 0,
            matched_jawi_tokens: 0,
            old_jawi_hits: 0,
            unknown_words: Vec::new(),
        };
    }

    // Step 1: NFKC normalize the entire line upfront so Arabic Presentation Forms-A/B become canonical U+0600..06FF.
    let cleaned: String = cleaned_raw
        .nfkc()
        .filter(|&c| {
            !matches!(
                c,
                '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{FEFF}'
            )
        })
        .collect();

    let has_arabic = cleaned.chars().any(is_arabic_or_presentation_char);

    if has_arabic {
        let lex = jawi_fst();
        let mut jawi_out: Vec<String> = Vec::new();
        let mut rumi_out: Vec<String> = Vec::new();
        let mut total_jawi_tokens = 0usize;
        let mut matched_jawi_tokens = 0usize;
        let mut old_jawi_hits = 0usize;
        let mut unknown_words: Vec<String> = Vec::new();

        for tok in py_split_whitespace(&cleaned) {
            let digit_trans = translate_arabic_digits(tok);

            // Numbered list items like "١.", "٢.", "٣." -> "1.", "2.", "3."
            if list_number_re().is_match(&digit_trans) {
                jawi_out.push(tok.to_string());
                rumi_out.push(digit_trans);
                continue;
            }

            let stripped_digits = digit_trans.trim_matches(|c| c == '(' || c == ')');
            if digits_fullmatch_re().is_match(&digit_trans) && stripped_digits != "2" {
                let tok_inner = tok.trim_matches(|c| c == '(' || c == ')');
                if tok.starts_with('(') || tok.ends_with(')') || stripped_digits.len() <= 2 {
                    jawi_out.push(format!("({tok_inner})"));
                    rumi_out.push(format!("({stripped_digits})"));
                } else {
                    // Preserve standalone multi-digit years like ١٣٢٤ -> 1324 cleanly
                    jawi_out.push(tok.to_string());
                    rumi_out.push(stripped_digits.to_string());
                }
                continue;
            }

            // Arabic-Indic percentages & fractions (e.g. "١٠٪" -> "10%", "١٠/١٠" -> "10/10")
            let digit_pct = digit_trans.replace('٪', "%");
            if digit_pct
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '%' | '/' | '.' | ',' | '(' | ')'))
                && digit_pct.chars().any(|c| c.is_ascii_digit())
                && (digit_pct.contains('%') || digit_pct.contains('/'))
            {
                jawi_out.push(tok.to_string());
                rumi_out.push(digit_pct);
                continue;
            }

            // Parenthesized Jawi list bullets: (ا) -> (a), (ب) -> (b), (ج) -> (c), (د) -> (d), (ه) -> (e)
            if tok.starts_with('(') && tok.ends_with(')') {
                let inner_bullet = normalize_jawi_key(tok.trim_matches(|c| c == '(' || c == ')'));
                let rumi_bullet = match inner_bullet.as_str() {
                    "ا" => Some("(a)"),
                    "ب" => Some("(b)"),
                    "ج" => Some("(c)"),
                    "د" => Some("(d)"),
                    "ه" => Some("(e)"),
                    _ => None,
                };
                if let Some(rb) = rumi_bullet {
                    jawi_out.push(tok.to_string());
                    rumi_out.push(rb.to_string());
                    continue;
                }
            }

            // Standalone reduplication marker `٢` / `2` following a word (e.g. `تؤراغ ٢`)
            if (tok == "٢" || tok == "2") && !rumi_out.is_empty() {
                if let Some(last_r) = rumi_out.last_mut() {
                    let lower = last_r.to_lowercase();
                    last_r.push('-');
                    last_r.push_str(&lower);
                }
                if let Some(last_j) = jawi_out.last_mut() {
                    last_j.push('٢');
                }
                continue;
            }

            let (prefix, bare, suffix) = split_outer_punct(tok);
            let rumi_prefix = normalize_rumi_punct(prefix);
            let rumi_suffix = normalize_rumi_punct(suffix);

            if bare.is_empty() {
                jawi_out.push(tok.to_string());
                rumi_out.push(format!("{rumi_prefix}{rumi_suffix}"));
                continue;
            }

            total_jawi_tokens += 1;
            let norm_key = normalize_jawi_key(bare);
            if OLD_JAWI_MARKERS.contains(&norm_key.as_str()) {
                old_jawi_hits += 1;
            }

            // 0. Hot-reloadable runtime `RwLock` lexicon overlay (hydrated from SQLite `verified`
            // `jawi_corrections` + optional `data/lexicon/runtime_additions.tsv`).
            if let Some(r_word) = lookup_jawi_runtime_overlay(&norm_key) {
                matched_jawi_tokens += 1;
                jawi_out.push(tok.to_string());
                rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                continue;
            }

            // 0b. Direct SQLite `verified` lookup fallback (handles tests/CLI invocations before reload)
            if let Some((j_word, r_word)) =
                crate::memory::lookup_learned_jawi_rumi(std::path::Path::new("data"), &norm_key)
            {
                matched_jawi_tokens += 1;
                jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                continue;
            }

            // 1. Zero-copy FST exact dictionary match (NFKC + Presentation Forms + `پ`→`ڽ`/`ڤ` + `ة`↔`ت`)
            if let Some((j_word, r_word)) = lookup_jawi_exact(&norm_key, lex) {
                matched_jawi_tokens += 1;
                jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                continue;
            }

            // 2. Attached Jawi reduplication `٢` or `2` (e.g. راج٢ -> raja-raja, اوندڠ٢ -> undang-undang)
            if let Some(stem_key) = norm_key
                .strip_suffix('٢')
                .or_else(|| norm_key.strip_suffix('2'))
                && !stem_key.is_empty()
            {
                old_jawi_hits += 1;
                if let Some((j_word, r_word)) = lookup_jawi_exact(stem_key, lex) {
                    matched_jawi_tokens += 1;
                    let lower = r_word.to_lowercase();
                    jawi_out.push(format!("{prefix}{j_word}٢{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{r_word}-{lower}{rumi_suffix}"));
                    continue;
                }
                if let Some(morph_rumi) = lookup_jawi_morphological(stem_key, lex) {
                    matched_jawi_tokens += 1;
                    let lower = morph_rumi.to_lowercase();
                    jawi_out.push(tok.to_string());
                    rumi_out.push(format!("{rumi_prefix}{morph_rumi}-{lower}{rumi_suffix}"));
                    continue;
                }
                let rough = transliterate_jawi_chars(&translate_arabic_digits(stem_key));
                let norm = normalize_word_str(&rough);
                let lower = norm.to_lowercase();
                jawi_out.push(tok.to_string());
                rumi_out.push(format!("{rumi_prefix}{norm}-{lower}{rumi_suffix}"));
                continue;
            }

            // 2b. Hyphenated Jawi reduplication / compounds (e.g., اوندڠ-اوندڠ -> undang-undang, سكوله-سكوله -> sekolah-sekolah)
            if bare.contains('-') || bare.contains('–') {
                let sep = if bare.contains('–') { '–' } else { '-' };
                let parts: Vec<&str> = bare.split(sep).filter(|s| !s.is_empty()).collect();
                if parts.len() >= 2 {
                    let mut j_parts: Vec<String> = Vec::with_capacity(parts.len());
                    let mut r_parts: Vec<String> = Vec::with_capacity(parts.len());
                    let mut all_matched = true;
                    for part in parts {
                        let sub = decode_line_with_stats(part);
                        j_parts.push(sub.jawi);
                        r_parts.push(sub.rumi);
                        if !sub.unknown_words.is_empty() {
                            all_matched = false;
                            unknown_words.extend(sub.unknown_words);
                        }
                    }
                    if all_matched {
                        matched_jawi_tokens += 1;
                    }
                    jawi_out.push(format!("{prefix}{}{suffix}", j_parts.join("-")));
                    rumi_out.push(format!("{rumi_prefix}{}{rumi_suffix}", r_parts.join("-")));
                    continue;
                }
            }

            // 2.5. Safe vertical-stroke OCR repair (`ل` <-> `ا`, e.g., جلوي -> جاوي / Jawi)
            // Runs before speculative suffix morphology so short OCR slips like `جلوي` don't
            // get mis-parsed as `جلو + ي` ("jelui"). Only accepts an unambiguous single exact
            // hit in the DBP lexicon.
            if (4..=6).contains(&norm_key.chars().count())
                && (norm_key.contains('ل') || norm_key.contains('ا'))
            {
                let chars: Vec<char> = norm_key.chars().collect();
                let mut alif_lam_hits: Vec<(&str, &str)> = Vec::new();
                for (i, &ch) in chars.iter().enumerate() {
                    // Only swap medial/joined `ل` <-> `ا` (index > 0); initial `ا` (e.g. اتوسن) is never `ل`.
                    if i > 0 && (ch == 'ل' || ch == 'ا') {
                        let mut swapped = chars.clone();
                        swapped[i] = if ch == 'ل' { 'ا' } else { 'ل' };
                        let cand: String = swapped.into_iter().collect();
                        if let Some((jw, rw)) = lookup_jawi_exact(&cand, lex)
                            && !alif_lam_hits.iter().any(|(_, r)| r.eq_ignore_ascii_case(rw))
                        {
                            alif_lam_hits.push((jw, rw));
                        }
                    }
                }
                if alif_lam_hits.len() == 1 {
                    let (j_word, r_word) = alif_lam_hits[0];
                    matched_jawi_tokens += 1;
                    jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                    continue;
                }
            }

            // 3. Deterministic morphological prefix/suffix match validated against FST roots
            if let Some(morph_rumi) = lookup_jawi_morphological(&norm_key, lex) {
                matched_jawi_tokens += 1;
                jawi_out.push(tok.to_string());
                rumi_out.push(format!("{rumi_prefix}{morph_rumi}{rumi_suffix}"));
                continue;
            }

            // 4. Safe dot-only (same rasm skeleton) FST dist-1 lookup + direct 3-dot Jawi swap
            // (`ڤ` <-> `ڠ` <-> `چ` <-> `ڽ` on tokens >= 5 chars, e.g. مڤکوق -> مڠکوق / mangkuk).
            // Guard: NEVER dot-repair isolated short tokens (<= 3 chars, e.g. OCR noise `چاث` -> `چان`/`Cana`)
            // and NEVER mutate unrelated consonants (e.g. ر<->د 'ramai' -> 'damai' or ج<->ل 'tajam' -> 'talam')!
            if norm_key.chars().count() >= 4
                && let Some((j_word, r_word)) = lex.fuzzy_lookup_dist1(&norm_key)
                && jawi_rasm_skeleton(&norm_key) == jawi_rasm_skeleton(j_word)
            {
                matched_jawi_tokens += 1;
                jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                continue;
            }
            if norm_key.chars().count() >= 5 {
                let chars: Vec<char> = norm_key.chars().collect();
                let mut three_dot_hits: Vec<(&str, &str)> = Vec::new();
                for (i, &ch) in chars.iter().enumerate() {
                    if matches!(ch, 'ڤ' | 'ڠ' | 'چ' | 'ڽ' | 'پ') {
                        for &alt in &['ڤ', 'ڠ', 'چ', 'ڽ'] {
                            if alt == ch {
                                continue;
                            }
                            let mut swapped = chars.clone();
                            swapped[i] = alt;
                            let cand: String = swapped.into_iter().collect();
                            if let Some((jw, rw)) = lookup_jawi_exact(&cand, lex)
                                && !three_dot_hits.iter().any(|(_, r)| r.eq_ignore_ascii_case(rw))
                            {
                                three_dot_hits.push((jw, rw));
                            }
                        }
                    }
                }
                if three_dot_hits.len() == 1 {
                    let (j_word, r_word) = three_dot_hits[0];
                    matched_jawi_tokens += 1;
                    jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                    continue;
                }
            }

            // 4.5. Single-candidate dotless rasm skeleton recovery (e.g., قيعكن -> ڤيڠݢن / pinggan)
            // Guard: only tokens >= 4 chars; short words (< 7 chars) allow at most 1 dot-change; longer allow at most 2.
            let skel = jawi_rasm_skeleton(&norm_key);
            if norm_key.chars().count() >= 4
                && let Some(cands) = jawi_rasm_index().get(&skel)
            {
                let key_chars: Vec<char> = norm_key.chars().collect();
                let target_len = key_chars.len();
                let max_dot_diff = if target_len < 7 { 1 } else { 2 };
                let mut same_len: Vec<(&str, &str)> = Vec::new();
                for &(cj, cr) in cands {
                    let cand_norm = normalize_jawi_key(cj);
                    let cand_chars: Vec<char> = cand_norm.chars().collect();
                    if cand_chars.len() == target_len {
                        let diff = key_chars
                            .iter()
                            .zip(cand_chars.iter())
                            .filter(|(a, b)| a != b)
                            .count();
                        if (1..=max_dot_diff).contains(&diff)
                            && !same_len.iter().any(|(_, r)| r.eq_ignore_ascii_case(cr))
                        {
                            same_len.push((cj, cr));
                        }
                    }
                }
                if same_len.len() == 1 {
                    let (j_word, r_word) = same_len[0];
                    matched_jawi_tokens += 1;
                    jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                    continue;
                }
            }

            // 4.6. Safe vertical-stroke OCR repair (`ل` <-> `ا`, e.g., جلوي -> جاوي / Jawi)
            // Only accepts an unambiguous single exact hit in the DBP lexicon.
            if norm_key.chars().count() >= 4 && (norm_key.contains('ل') || norm_key.contains('ا')) {
                let chars: Vec<char> = norm_key.chars().collect();
                let mut alif_lam_hits: Vec<(&str, &str)> = Vec::new();
                for (i, &ch) in chars.iter().enumerate() {
                    // Only swap medial/joined `ل` <-> `ا` (index > 0); initial `ا` (e.g. اتوسن) is never `ل`.
                    if i > 0 && (ch == 'ل' || ch == 'ا') {
                        let mut swapped = chars.clone();
                        swapped[i] = if ch == 'ل' { 'ا' } else { 'ل' };
                        let cand: String = swapped.into_iter().collect();
                        if let Some((jw, rw)) = lookup_jawi_exact(&cand, lex)
                            && !alif_lam_hits.iter().any(|(_, r)| r.eq_ignore_ascii_case(rw))
                        {
                            alif_lam_hits.push((jw, rw));
                        }
                    }
                }
                if alif_lam_hits.len() == 1 {
                    let (j_word, r_word) = alif_lam_hits[0];
                    matched_jawi_tokens += 1;
                    jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                    continue;
                }
            }

            // 4.7. Safe dropped-`ر` in Malay `بر-` prefix + optional classical final `ا`
            // (e.g., بهركا -> برهرݢ / berharga, برهرݢا -> برهرݢ / berharga)
            if norm_key.chars().count() >= 4 {
                let mut ber_candidates: Vec<String> = Vec::new();
                if let Some(stem_no_a) = norm_key.strip_suffix('ا')
                    && stem_no_a.chars().count() >= 3
                {
                    ber_candidates.push(stem_no_a.to_string());
                }
                if norm_key.starts_with('ب') && !norm_key.starts_with("بر") {
                    let rest = &norm_key['ب'.len_utf8()..];
                    let with_ber = format!("بر{rest}");
                    if let Some(stem_no_a) = with_ber.strip_suffix('ا') {
                        ber_candidates.push(stem_no_a.to_string());
                    }
                    ber_candidates.push(with_ber);
                }
                let mut ber_hits: Vec<(&str, &str)> = Vec::new();
                for cand in &ber_candidates {
                    if let Some((jw, rw)) = lookup_jawi_exact(cand, lex) {
                        if !ber_hits.iter().any(|(_, r)| r.eq_ignore_ascii_case(rw)) {
                            ber_hits.push((jw, rw));
                        }
                        continue;
                    }
                    let c_skel = jawi_rasm_skeleton(cand);
                    if let Some(rcands) = jawi_rasm_index().get(&c_skel) {
                        let c_chars: Vec<char> = cand.chars().collect();
                        for &(cj, cr) in rcands {
                            let cj_chars: Vec<char> = normalize_jawi_key(cj).chars().collect();
                            if cj_chars.len() == c_chars.len() {
                                let diff = c_chars
                                    .iter()
                                    .zip(cj_chars.iter())
                                    .filter(|(a, b)| a != b)
                                    .count();
                                if diff == 1
                                    && !ber_hits.iter().any(|(_, r)| r.eq_ignore_ascii_case(cr))
                                {
                                    ber_hits.push((cj, cr));
                                }
                            }
                        }
                    }
                }
                if ber_hits.len() == 1 {
                    let (j_word, r_word) = ber_hits[0];
                    matched_jawi_tokens += 1;
                    jawi_out.push(format!("{prefix}{j_word}{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{r_word}{rumi_suffix}"));
                    continue;
                }
            }

            // 4.8. Zero-Hallucination Compound-Word Space Splitter (Kraken HTR missed-space recovery):
            // Only runs when a token >= 6 chars fails Steps 0-4 and would otherwise become
            // `[Unknown word - needs human]`. Probes all split points `i` where both `left` (>= 2 chars)
            // and `right` (>= 2 chars) have an exact match in the runtime overlay or 45,212-entry base FST.
            // Accepts ONLY if strictly 1 valid `(left, right)` partition exists (0 or >= 2 -> refuse).
            let norm_chars: Vec<char> = norm_key.chars().collect();
            if norm_chars.len() >= 6 {
                let exact_part = |part: &str| -> Option<(String, String)> {
                    if let Some(r_ov) = lookup_jawi_runtime_overlay(part) {
                        return Some((part.to_string(), r_ov));
                    }
                    lookup_jawi_exact(part, lex)
                        .map(|(jw, rw)| (jw.to_string(), rw.to_string()))
                };
                let mut valid_splits: Vec<(String, String, String, String)> = Vec::new();
                for split_i in 2..=(norm_chars.len() - 2) {
                    let left: String = norm_chars[..split_i].iter().collect();
                    let right: String = norm_chars[split_i..].iter().collect();
                    if let (Some((lj, lr)), Some((rj, rr))) = (exact_part(&left), exact_part(&right)) {
                        valid_splits.push((lj, lr, rj, rr));
                        if valid_splits.len() > 1 {
                            break;
                        }
                    }
                }
                if valid_splits.len() == 1 {
                    let (lj, lr, rj, rr) = &valid_splits[0];
                    matched_jawi_tokens += 1;
                    jawi_out.push(format!("{prefix}{lj} {rj}{suffix}"));
                    rumi_out.push(format!("{rumi_prefix}{lr} {rr}{rumi_suffix}"));
                    continue;
                }
            }

            // 5. Strict DBP Lexicon Gate: NEVER run fuzzy `normalize_word_str` on unmatched Jawi tokens
            // (which previously hallucinated unrelated words like ككاءلان -> "jalan" or اولاماء -> "alam").
            // Flag honestly for human review instead.
            jawi_out.push(tok.to_string());
            unknown_words.push(tok.to_string());
            rumi_out.push(format!("{rumi_prefix}[Unknown word - needs human]{rumi_suffix}"));
        }

        return LineDecodeStats {
            jawi: jawi_out.join(" "),
            rumi: rumi_out.join(" "),
            total_jawi_tokens,
            matched_jawi_tokens,
            old_jawi_hits,
            unknown_words,
        };
    }

    let mut rumi_tokens: Vec<String> = Vec::new();
    for tok in py_split_whitespace(&cleaned) {
        if (tok == "2" || tok == "٢") && !rumi_tokens.is_empty() {
            if let Some(last) = rumi_tokens.last_mut() {
                let prev = last.trim_matches(|c| c == '(' || c == ')').to_string();
                let lower = prev.to_lowercase();
                *last = format!("{prev}-{lower}");
            }
            continue;
        }
        rumi_tokens.push(normalize_word_str(tok));
    }
    LineDecodeStats {
        jawi: String::new(),
        rumi: rumi_tokens.join(" "),
        total_jawi_tokens: 0,
        matched_jawi_tokens: 0,
        old_jawi_hits: 0,
        unknown_words: Vec::new(),
    }
}

fn decode_line_inner(line: &str) -> (String, String) {
    let stats = decode_line_with_stats(line);
    (stats.jawi, stats.rumi)
}

/// Produces a pure Latin/Rumi phonetic approximation for an unmatched Jawi token so the
/// Rumi table and red review badges never display raw Arabic/Jawi script.
pub fn phonetic_rumi_guess(raw_jawi: &str) -> String {
    let (_, bare, _) = split_outer_punct(raw_jawi);
    let norm = normalize_jawi_key(bare);
    let digits = translate_arabic_digits(&norm).replace('٪', "%");
    let raw = transliterate_jawi_chars(&digits);
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '\'' | '%' | '/'))
        .collect();
    if cleaned.is_empty() {
        "semak".to_string()
    } else {
        cleaned.to_lowercase()
    }
}

/// Port of `normalize_rough_rumi_word` (`src/utils/jawi_decoder.py:317`).
pub fn normalize_rough_rumi_word(token: String) -> Result<String, String> {
    Ok(normalize_word_str(&token))
}

/// Port of `decode_jawi_or_rough_rumi_line` (`src/utils/jawi_decoder.py:346`).
pub fn decode_jawi_or_rough_rumi_line(line: String) -> Result<Value, String> {
    let (jawi, rumi) = decode_line_inner(&line);
    Ok(json!({ "jawi": jawi, "rumi": rumi }))
}

/// Strip Arabic diacritics / harakat (`َ ُ ِ ْ ّ ً ٌ ٍ`) so Jawi output is strictly unvocalized Jawi.
pub fn strip_arabic_harakat(s: &str) -> String {
    s.chars()
        .filter(|&c| !matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06ED}'))
        .collect()
}

/// Strip leading Rumi/English instruction prefixes before `:` (e.g., `"Tukarkan teks Jawi ini ke Rumi:"`)
/// when decoding text-only Jawi requests so prompt instructions are never echoed into `Transkripsi Asal`
/// or flagged as unknown words.
pub fn strip_jawi_prompt_prefix(input: &str) -> String {
    let trimmed = input.trim();
    let is_jawi = |c: char| ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c);
    let Some(first_jawi_idx) = trimmed.char_indices().find(|&(_, c)| is_jawi(c)).map(|(i, _)| i) else {
        return trimmed.to_string();
    };
    let before_jawi = &trimmed[..first_jawi_idx];
    // 1. If there is a colon `:` (or fullwidth `：`) in the pure-Rumi prefix before the first Jawi char,
    //    strip everything up to and including the last such colon.
    if let Some(colon_pos) = before_jawi.rfind([':', '：']) {
        let after = trimmed[colon_pos + 1..].trim();
        let after_clean = after.trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'));
        if !after_clean.is_empty() {
            return after_clean.to_string();
        }
    }
    // 2. Otherwise, if the leading line(s) before the first Jawi line are pure Rumi instruction lines,
    //    drop those leading non-Jawi lines.
    let lines: Vec<&str> = trimmed.lines().collect();
    if lines.len() > 1 {
        let first_jawi_line = lines.iter().position(|l| l.chars().any(is_jawi)).unwrap_or(0);
        if first_jawi_line > 0 {
            return lines[first_jawi_line..].join("\n").trim().to_string();
        }
    }
    trimmed.to_string()
}

/// Port of `decode_jawi_text` (`src/utils/jawi_decoder.py:403`).
pub fn decode_jawi_text(text: String) -> Result<Value, String> {
    let text = strip_jawi_prompt_prefix(&text);
    let text = strip_arabic_harakat(&text);
    let mut jawi_lines: Vec<String> = Vec::new();
    let mut rumi_lines: Vec<String> = Vec::new();
    let mut total_jawi = 0usize;
    let mut matched_jawi = 0usize;
    let mut old_hits = 0usize;
    let mut unknown_words: Vec<String> = Vec::new();
    let (allowlist_valid, rejected_chars) = validate_jawi_char_allowlist(&text);

    let raw_lines: Vec<String> = py_splitlines(&text)
        .into_iter()
        .map(|l| py_trim(l).to_string())
        .filter(|l| !l.is_empty())
        .collect();
    // If a VLM/OCR returned multiple period-separated Jawi lines on a single line, split them line-by-line
    let effective_lines: Vec<String> = if raw_lines.len() == 1 {
        let split: Vec<String> = raw_lines[0]
            .split(['.', '۔'])
            .map(|s| py_trim(s).to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if split.len() > 1 { split } else { raw_lines }
    } else {
        raw_lines
    };

    let has_any_jawi_line = effective_lines.iter().any(|l| {
        l.chars()
            .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c))
    });

    for ln in &effective_lines {
        let stats = decode_line_with_stats(ln);
        // On bilingual Jawi+Rumi signboards, ignore Rumi-only subtitle lines when building the
        // 1-to-1 `| Teks Jawi | Rumi |` alignment so Jawi & Rumi rows NEVER drift out of sync.
        if has_any_jawi_line && stats.jawi.is_empty() {
            continue;
        }
        total_jawi += stats.total_jawi_tokens;
        matched_jawi += stats.matched_jawi_tokens;
        old_hits += stats.old_jawi_hits;
        unknown_words.extend(stats.unknown_words);
        if !stats.jawi.is_empty() {
            jawi_lines.push(stats.jawi);
        }
        if !stats.rumi.is_empty() {
            rumi_lines.push(stats.rumi);
        }
    }

    let rumi_text = rumi_lines.join("\n");
    let coverage_pct = if total_jawi == 0 {
        100.0
    } else {
        ((matched_jawi as f64 / total_jawi as f64) * 1000.0).round() / 10.0
    };
    let script_style = if total_jawi == 0 {
        "rough_rumi"
    } else if old_hits >= 2 {
        "old_classical_jawi_or_mixed"
    } else {
        "modern_jawi"
    };
    let hijri_colophon_dates = extract_hijri_colophon_dates(&text);
    let needs_review = !unknown_words.is_empty() || !allowlist_valid;

    Ok(json!({
        "corrected_jawi_lines": jawi_lines,
        "standard_malay_rumi_lines": rumi_lines,
        "standard_malay_rumi_text": rumi_text,
        "dictionary_matched_tokens": matched_jawi,
        "total_jawi_tokens": total_jawi,
        "coverage_pct": coverage_pct,
        "script_style": script_style,
        "needs_review": needs_review,
        "unknown_words": unknown_words,
        "allowlist_valid": allowlist_valid,
        "rerun_with_kraken": !allowlist_valid,
        "rejected_chars": rejected_chars.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
        "fst_lexicon_entries": jawi_fst().values.len(),
        "hijri_colophon_dates": hijri_colophon_dates,
    }))
}

/// Maps a Jawi/Arabic token to its dotless archival glyph skeleton (*rasm*) so dropped-dot
/// (*titik*) OCR errors (e.g. ب/ت/ث, ج/چ/ح/خ, ف/ڤ/ق, ك/ݢ, ن/ڽ) collapse to the same key.
pub fn jawi_rasm_skeleton(s: &str) -> String {
    let norm = normalize_jawi_key(s);
    let chars: Vec<char> = norm.chars().collect();
    let last_idx = chars.len().saturating_sub(1);
    let mut out = String::with_capacity(norm.len());
    for (idx, ch) in chars.into_iter().enumerate() {
        let is_final = idx == last_idx;
        let mapped = match ch {
            'ا' | 'أ' | 'إ' | 'آ' | 'ٱ' => 'A',
            // Final ي/ى (descending loop) and final ن/ڽ (deep bowl) are visually distinct from final ب/ت/ث
            'ي' | 'ی' | 'ى' if is_final => 'Y',
            'ن' | 'ڽ' if is_final => 'N',
            'ب' | 'ت' | 'ث' | 'ن' | 'ڽ' | 'پ' | 'ي' | 'ی' | 'ى' => 'B',
            'ج' | 'چ' | 'ح' | 'خ' => 'H',
            'د' | 'ذ' => 'D',
            'ر' | 'ز' => 'R',
            'س' | 'ش' => 'S',
            'ص' | 'ض' => 'C',
            'ط' | 'ظ' => 'T',
            'ع' | 'غ' | 'ڠ' => 'G',
            'ف' | 'ڤ' | 'ق' => 'F',
            'ك' | 'ک' | 'ݢ' | 'گ' => 'K',
            'ل' => 'L',
            'م' => 'M',
            'و' | 'ۏ' | 'ؤ' => 'W',
            'ه' | 'ة' | 'ھ' | 'ۀ' => 'E',
            'ء' | 'ئ' => '\'',
            other => other,
        };
        out.push(mapped);
    }
    out
}

fn jawi_rasm_index() -> &'static HashMap<String, Vec<(&'static str, &'static str)>> {
    static IDX: OnceLock<HashMap<String, Vec<(&'static str, &'static str)>>> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut map: HashMap<String, Vec<(&'static str, &'static str)>> = HashMap::new();
        for &(jawi, rumi) in &jawi_fst().values {
            let skel = jawi_rasm_skeleton(jawi);
            if skel.chars().count() >= 3 {
                map.entry(skel).or_default().push((jawi, rumi));
            }
        }
        map
    })
}

/// Stage 4A: Canonical Jawi Unicode Normalization for display & archival storage.
/// - Folds Arabic Presentation Forms-A/B & Lam-Alif ligatures (`ﻻ`/`ﻼ` -> `لا`) via NFKC
/// - Normalizes Kaf (`ك`/`ڪ` -> `ک`), Yeh (`ي`/`ے`/`ى` -> `ی`), Ga (`گ`/`ڬ`/`ݣ` -> `ݢ`)
/// - Strips stray ZWNJ/ZWJ/BiDi control marks and calligraphic tatweel (`ـ`)
pub fn normalize_jawi_unicode_display(s: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(s.len());
    let mut kaf_norm = false;
    let mut yeh_norm = false;
    let mut ga_norm = false;
    let mut ligature_norm = false;
    let mut control_strip = false;

    for raw_ch in s.chars() {
        if matches!(raw_ch, '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFE}') {
            ligature_norm = true;
        }
        for ch in raw_ch.to_string().nfkc() {
            match ch {
                '\u{0640}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}' => {
                    control_strip = true;
                }
                'ك' | 'ڪ' => {
                    kaf_norm = true;
                    out.push('ک');
                }
                'ي' | 'ے' | 'ى' => {
                    yeh_norm = true;
                    out.push('ی');
                }
                'گ' | 'ڬ' | 'ݣ' => {
                    ga_norm = true;
                    out.push('ݢ');
                }
                'ھ' | 'ۀ' | 'ە' => out.push('ه'),
                other => out.push(other),
            }
        }
    }

    let mut applied = Vec::new();
    if ligature_norm {
        applied.push("nfkc_presentation_and_lam_alif_ligatures".to_string());
    }
    if kaf_norm {
        applied.push("kaf_u0643_to_jawi_u06a9".to_string());
    }
    if yeh_norm {
        applied.push("yeh_u064a_to_jawi_u06cc".to_string());
    }
    if ga_norm {
        applied.push("ga_variant_to_jawi_u0762".to_string());
    }
    if control_strip {
        applied.push("strip_tatweel_zwnj_bidi".to_string());
    }
    (out, applied)
}

/// Legacy record migration helper (Fix 3): if an older JSON record only has `jawi`
/// (missing `jawi_original` / `jawi_normalized`), copies it to both fields and marks `migration_v1: true`.
pub fn migrate_legacy_jawi_record(record: &mut Value) {
    if let Some(obj) = record.as_object_mut() {
        let has_orig = obj.contains_key("jawi_original");
        let has_norm = obj.contains_key("jawi_normalized");
        if (!has_orig || !has_norm)
            && let Some(legacy) = obj.get("jawi").cloned()
        {
            if !has_orig {
                obj.insert("jawi_original".to_string(), legacy.clone());
            }
            if !has_norm {
                obj.insert("jawi_normalized".to_string(), legacy);
            }
            obj.insert("migration_v1".to_string(), Value::Bool(true));
        }
    }
}

/// Stage 7: Palaeography-Safe Unicode Normalization & Single-Candidate FST Dot-Repair.
/// - Preserves `jawi_original` verbatim (NO normalization, NO FST repair).
/// - Produces `jawi_normalized` separately (for search/indexing only).
/// - Auto-repairs ONLY when the dotless rasm skeleton has EXACTLY 1 candidate in the DBP lexicon
///   AND `line_confidence < 0.75` AND NOT a protected region (colophon, seal, name/place, Hijri date).
/// - If 2+ candidates exist, NEVER auto-repairs: logs `ambiguous_candidates` and sets `needs_review: true`.
pub fn post_correct_jawi_ocr_guarded(
    text: &str,
    line_confidence: f64,
    protected_region: bool,
) -> Value {
    let jawi_original = text.to_string();
    let (normalized, unicode_rules) = normalize_jawi_unicode_display(text);
    let lex = jawi_fst();
    let rasm_idx = jawi_rasm_index();

    let mut out_lines: Vec<String> = Vec::new();
    let mut repairs: Vec<Value> = Vec::new();
    let mut ambiguous: Vec<Value> = Vec::new();
    let mut max_candidates_seen: usize = 0;
    let mut needs_review = false;

    for raw_line in normalized.lines() {
        let mut search_tokens: Vec<String> = Vec::new();
        for raw_tok in raw_line.split_whitespace() {
        let norm_key = normalize_jawi_key(raw_tok);
        let has_arabic = norm_key
            .chars()
            .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c));
        let is_digit_or_hijri = norm_key.chars().all(|c| {
            c.is_ascii_digit() || ('\u{0660}'..='\u{0669}').contains(&c) || c == 'ه' || c == 'H'
        });
        if !has_arabic || is_digit_or_hijri || norm_key.chars().count() < 3 {
            search_tokens.push(raw_tok.to_string());
            continue;
        }
        // Already an exact DBP lexicon match — keep as-is
        if lookup_jawi_exact(&norm_key, lex).is_some() {
            search_tokens.push(raw_tok.to_string());
            continue;
        }
        // Protected regions (colophon, seals, names/places, Hijri dates) are NEVER auto-repaired
        if protected_region {
            needs_review = true;
            search_tokens.push(raw_tok.to_string());
            continue;
        }
        // Collect ALL distinct rasm-skeleton candidates within Hamming distance 1..=2
        let skel = jawi_rasm_skeleton(&norm_key);
        if let Some(cands) = rasm_idx.get(&skel) {
            let key_chars: Vec<char> = norm_key.chars().collect();
            let mut matched_cands: Vec<(usize, &str, &str)> = Vec::new();
            let mut seen_norm: Vec<String> = Vec::new();
            let max_dot_diff = if key_chars.len() < 7 { 1 } else { 2 };
            for &(cand_jawi, cand_rumi) in cands {
                let cand_norm = normalize_jawi_key(cand_jawi);
                let cand_chars: Vec<char> = cand_norm.chars().collect();
                if cand_chars.len() != key_chars.len() {
                    continue;
                }
                let diff = key_chars
                    .iter()
                    .zip(cand_chars.iter())
                    .filter(|(a, b)| a != b)
                    .count();
                if (1..=max_dot_diff).contains(&diff) && !seen_norm.contains(&cand_norm) {
                    seen_norm.push(cand_norm);
                    matched_cands.push((diff, cand_jawi, cand_rumi));
                }
            }
            if matched_cands.len() > max_candidates_seen {
                max_candidates_seen = matched_cands.len();
            }
            if matched_cands.len() == 1 && line_confidence < 0.75 {
                // Single unambiguous candidate AND low HTR confidence -> safe auto-repair
                let (dot_diffs, cand_jawi, cand_rumi) = matched_cands[0];
                let (display_jawi, _) = normalize_jawi_unicode_display(cand_jawi);
                repairs.push(json!({
                    "original": raw_tok,
                    "repaired": display_jawi,
                    "rumi": cand_rumi,
                    "dot_changes": dot_diffs,
                    "fst_repaired": true,
                    "fst_candidates_count": 1,
                    "reason": "single_candidate_low_conf_rasm_repair",
                }));
                search_tokens.push(display_jawi);
                continue;
            } else if matched_cands.len() >= 2 {
                // Multiple valid candidates -> NEVER auto-repair; flag for human review
                needs_review = true;
                let opts: Vec<String> = matched_cands
                    .iter()
                    .map(|(_, j, r)| format!("{j} ({r})"))
                    .collect();
                ambiguous.push(json!({
                    "original": raw_tok,
                    "ambiguous": opts,
                    "fst_candidates_count": matched_cands.len(),
                    "needs_review": true,
                }));
                search_tokens.push(raw_tok.to_string());
                continue;
            }
        }
        search_tokens.push(raw_tok.to_string());
        }
        let line_joined = search_tokens.join(" ");
        if !line_joined.trim().is_empty() {
            out_lines.push(line_joined);
        }
    }

    let jawi_normalized = out_lines.join("\n");
    json!({
        "jawi_original": jawi_original,
        "jawi_normalized": jawi_normalized,
        "normalized_jawi": jawi_normalized,
        "unicode_normalizations_applied": unicode_rules,
        "fst_repaired": !repairs.is_empty(),
        "fst_candidates_count": max_candidates_seen,
        "titik_repairs_count": repairs.len(),
        "titik_repairs": repairs,
        "ambiguous_candidates": ambiguous,
        "needs_review": needs_review,
    })
}

pub fn post_correct_jawi_ocr(text: &str) -> Value {
    post_correct_jawi_ocr_guarded(text, 0.60, false)
}

/// Cross-validates a bilingual Malaysian signboard where Jawi sits above Rumi (e.g.
/// `جالن فاسير فوتيه` vs `JALAN PASIR PUTEH`). Uses the DBP Jawi-Rumi FST transliterator
/// to confirm alignment and automatically repair ambiguous single-vs-triple dots (`ف` vs `ڤ`,
/// `ك` vs `ݢ`, `ج` vs `چ`) guided by the Rumi text underneath.
pub fn cross_validate_bilingual_signboard(jawi_line: &str, rumi_line: &str) -> Value {
    let rumi_tokens: Vec<String> = rumi_line
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let jawi_tokens: Vec<&str> = jawi_line.split_whitespace().collect();
    let mut repaired_jawi_tokens: Vec<String> = Vec::new();
    let mut repairs: Vec<Value> = Vec::new();

    let mut mismatches: Vec<Value> = Vec::new();
    for (idx, &jtok) in jawi_tokens.iter().enumerate() {
        let mut candidate = jtok.to_string();
        if let Some(rtok) = rumi_tokens.get(idx) {
            // Pipeline 5 Fix: If Jawi says ڤ (pa) but Rumi says "f", FLAG mismatch and DO NOT auto-correct! Show both.
            if (candidate.starts_with('ڤ') && rtok.starts_with('f'))
                || (candidate.contains('ڤ') && rtok.contains('f') && !rtok.contains('p'))
            {
                mismatches.push(json!({
                    "jawi_token": jtok,
                    "rumi_token": rtok,
                    "auto_corrected": false,
                    "reason": "jawi_pa_vs_rumi_f_mismatch_flag_only",
                    "display_both": format!("Jawi: {jtok} | Rumi: {rtok}"),
                }));
            } else if rtok.starts_with('p') && candidate.starts_with('ف') {
                let fixed = candidate.replacen('ف', "ڤ", 1);
                repairs.push(json!({
                    "original_jawi": jtok,
                    "repaired_jawi": fixed,
                    "guided_by_rumi": rtok,
                    "reason": "bilingual_rumi_p_repairs_fa_to_pa",
                }));
                candidate = fixed;
            } else if rtok.starts_with('g') && (candidate.starts_with('ك') || candidate.starts_with('ک')) {
                let fixed = if candidate.starts_with('ك') {
                    candidate.replacen('ك', "ݢ", 1)
                } else {
                    candidate.replacen('ک', "ݢ", 1)
                };
                repairs.push(json!({
                    "original_jawi": jtok,
                    "repaired_jawi": fixed,
                    "guided_by_rumi": rtok,
                    "reason": "bilingual_rumi_g_repairs_kaf_to_ga",
                }));
                candidate = fixed;
            } else if rtok.starts_with('c') && candidate.starts_with('ج') {
                let fixed = candidate.replacen('ج', "چ", 1);
                repairs.push(json!({
                    "original_jawi": jtok,
                    "repaired_jawi": fixed,
                    "guided_by_rumi": rtok,
                    "reason": "bilingual_rumi_c_repairs_jim_to_ca",
                }));
                candidate = fixed;
            }
        }
        repaired_jawi_tokens.push(candidate);
    }

    let verified_jawi = repaired_jawi_tokens.join(" ");
    let decoded_rumi = decode_jawi_text(verified_jawi.clone())
        .ok()
        .and_then(|v| v["standard_malay_rumi_text"].as_str().map(str::to_string))
        .unwrap_or_default();

    json!({
        "verified_jawi": verified_jawi,
        "decoded_rumi_from_jawi": decoded_rumi,
        "reference_rumi": rumi_line.trim(),
        "mismatch_flagged": !mismatches.is_empty(),
        "bilingual_mismatches": mismatches,
        "bilingual_repairs_count": repairs.len(),
        "bilingual_repairs": repairs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_jawi_original_preserved_separately_from_normalized() {
        // Fix 3: Original ك and ي must survive untouched in jawi_original; ک/ی only in jawi_normalized
        let raw = "اركيب نڬارا مليسيا";
        let out = post_correct_jawi_ocr_guarded(raw, 0.90, false);
        let orig = out["jawi_original"].as_str().unwrap_or("");
        let norm = out["jawi_normalized"].as_str().unwrap_or("");
        assert!(orig.contains('ك') && orig.contains('ي'), "jawi_original must keep original ك/ي: {orig}");
        assert!(norm.contains('ک') && norm.contains('ی'), "jawi_normalized must use ک/ی: {norm}");

        // Legacy migration test
        let mut legacy = json!({ "jawi": "اركيب" });
        migrate_legacy_jawi_record(&mut legacy);
        assert_eq!(legacy["jawi_original"], "اركيب");
        assert_eq!(legacy["jawi_normalized"], "اركيب");
        assert_eq!(legacy["migration_v1"], true);
    }

    #[test]
    fn test_fst_dot_repair_refuses_multi_candidate_ambiguity() {
        // Fix 4: Find a real rasm skeleton in our embedded DBP lexicon with 2+ distinct same-length words,
        // corrupt one dot so it is not an exact match, and verify FST refuses to auto-repair.
        let rasm_idx = jawi_rasm_index();
        let lex = jawi_fst();
        // Find a multi-candidate rasm skeleton where at least 2 distinct lexicon words differ at
        // the exact same tooth position (so replacing that position with `ث` is distance 1 from both).
        let probe = rasm_idx
            .iter()
            .find_map(|(_, v)| {
                let mut uniq: Vec<String> = Vec::new();
                for &(j, _) in v {
                    let nk = normalize_jawi_key(j);
                    if nk.chars().count() >= 4 && !uniq.contains(&nk) {
                        uniq.push(nk);
                    }
                }
                for a in &uniq {
                    let ac: Vec<char> = a.chars().collect();
                    for b in &uniq {
                        if a == b {
                            continue;
                        }
                        let bc: Vec<char> = b.chars().collect();
                        if ac.len() != bc.len() {
                            continue;
                        }
                        let diffs: Vec<usize> = ac
                            .iter()
                            .zip(bc.iter())
                            .enumerate()
                            .filter(|(_, (x, y))| x != y)
                            .map(|(idx, _)| idx)
                            .collect();
                        if diffs.len() == 1 {
                            let pos = diffs[0];
                            if matches!(ac[pos], 'ب' | 'ت' | 'ن' | 'ي')
                                && matches!(bc[pos], 'ب' | 'ت' | 'ن' | 'ي')
                            {
                                let mut cand = ac.clone();
                                cand[pos] = 'ث';
                                let p: String = cand.into_iter().collect();
                                if lookup_jawi_exact(&p, lex).is_none()
                                    && jawi_rasm_skeleton(&p) == jawi_rasm_skeleton(a)
                                {
                                    return Some(p);
                                }
                            }
                        }
                    }
                }
                None
            })
            .expect("DBP lexicon should contain at least one deterministic multi-candidate rasm probe");

        let out = post_correct_jawi_ocr_guarded(&probe, 0.50, false);
        assert_eq!(out["fst_repaired"], false, "Multi-candidate skeleton must NOT be auto-repaired: {out}");
        assert_eq!(out["needs_review"], true, "Multi-candidate skeleton must flag needs_review: {out}");
        assert!(out["fst_candidates_count"].as_u64().unwrap_or(0) >= 2);
    }

    #[test]
    fn test_hijri_1250_masihi_range_1834_1835() {
        // Fix 6.2 & 6.6: Hijri 1250 -> Masihi 1834-1835, and ١٢٥٠ must not be reversed
        let dates = extract_hijri_colophon_dates("تمت سنه ١٢٥٠");
        assert_eq!(dates.len(), 1);
        assert_eq!(dates[0]["hijri_date"], "1250H");
        assert_eq!(dates[0]["gregorian_year_range"], "1834-1835");
    }

    #[test]
    fn test_bilingual_signboard_cross_validation() {
        let out = cross_validate_bilingual_signboard("جالن فاسير فوتيه", "JALAN PASIR PUTEH");
        assert_eq!(out["verified_jawi"], "جالن ڤاسير ڤوتيه");
        assert_eq!(out["bilingual_repairs_count"], 2);
    }

    #[test]
    fn test_jawi_unicode_normalization_and_titik_repair() {
        // Presentation form Lam-Alif (\u{FEFB}) + Arabic Kaf (ك) + Yeh (ي) + ZWNJ (\u{200C}) + tatweel
        let raw = "\u{FEFB} \u{200C}اركـيب نـگـارا مليسبا";
        let out = post_correct_jawi_ocr(raw);
        let norm = out["normalized_jawi"].as_str().unwrap_or("");
        assert!(norm.contains("لا"), "Lam-Alif ligature should unfold: {norm}");
        assert!(norm.contains('ک'), "Kaf should normalize to Jawi U+06A9: {norm}");
        assert!(norm.contains('ی'), "Yeh should normalize to Jawi U+06CC: {norm}");
        assert!(norm.contains('ݢ'), "Ga should normalize to Jawi U+0762: {norm}");
        // Dropped-dot token "مليسبا" (ba instead of ya) should repair via rasm skeleton to Malaysia
        assert!(
            out["titik_repairs_count"].as_u64().unwrap_or(0) >= 1,
            "Expected dropped-dot rasm repair for مليسبا: {out}"
        );
    }

    #[test]
    fn test_al_fatihah_rough_rumi() {
        let sample = "Fimboakan\nDeygan Naci Alaa Yag Mahi Fimorah Lai Maha\nMikhassiyahani (1) Sibkali Foji Terintento Bayi\nTuarag 2 Yag Sisat (7)";
        let out = decode_jawi_text(sample.to_string()).unwrap();
        let lines = out["standard_malay_rumi_lines"].as_array().unwrap();
        assert_eq!(lines[0], "Pembukaan");
        assert_eq!(lines[1], "dengan nama Allah yang Maha Pemurah lagi Maha");
        assert_eq!(lines[2], "Mengasihani (1) Segala puji tertentu bagi");
        assert_eq!(lines[3], "orang-orang yang sesat (7)");
    }

    #[test]
    fn test_jawi_3dot_restoration() {
        let out = decode_jawi_or_rough_rumi_line("فيمبوكان ديغان تؤراغ ٢".to_string()).unwrap();
        assert_eq!(out["jawi"], "ڤيمبوكأن ديڠان ئؤراڠ٢");
        assert_eq!(out["rumi"], "Pembukaan dengan orang-orang");
    }

    #[test]
    fn test_modern_jawi_archival_sentence() {
        let sample = "ارکيب نݢارا مليسيا ممليهارا ريكود سجاره دان واريثن بڠسا.";
        let out = decode_jawi_text(sample.to_string()).unwrap();
        assert_eq!(
            out["standard_malay_rumi_text"],
            "Arkib Negara Malaysia memelihara rekod sejarah dan warisan bangsa."
        );
        assert_eq!(out["coverage_pct"], 100.0);
    }

    #[test]
    fn test_old_classical_jawi_hikayat() {
        let sample = "مک تتکال ايت سݢل راج٢ دان اورڠ بسر٢ ڤون برهيمڤون دباليروڠ سري منجنجوڠ تيته بݢند سلطان دڠن ڤنوه طاعة ستيا.";
        let out = decode_jawi_text(sample.to_string()).unwrap();
        assert_eq!(
            out["standard_malay_rumi_text"],
            "maka tatkala itu segala raja-raja dan orang besar-besar pun berhimpun di balairung seri menjunjung titah baginda sultan dengan penuh taat setia."
        );
        assert_eq!(out["script_style"], "old_classical_jawi_or_mixed");
        assert_eq!(out["coverage_pct"], 100.0);
    }

    #[test]
    fn test_long_8_line_mixed_jawi_no_hallucination() {
        let sample = concat!(
            "١. سورت ڤرجنجين اين دتنداتڠني ڤد ليم هاري بولن اوݢوس تاهون سريبو سمبيلن راتوس ليم ڤولوه توجوه.\n",
            "٢. سݢل راج٢ ملايو تله برستوجو اونتوق منوبوهکن ڤرسکوتوان تانه ملايو يڠ مرديک دان بردولت.\n",
            "٣. مک سݢل اوندڠ٢ دان عادت استعادت نݢري هندقله دڤليهارا دڠن باءيق اوليه کراجأن.\n",
            "٤. ڤد تيݢ ڤولوه ساتو اوݢوس تاهون يڠ سام، تونکو عبدالرحمن ڤوترا الحاج تله ممشهورکن کمرديکأن د ستاديوم مرديک، کوالا لومڤور.\n",
            "٥. رعية سکلين ڤون برسوك ريا مپمبوت هاري برسجاره ايت.\n",
            "٦. ارکيب نݢارا مليسيا مپيمڤن سݢل ريكود راسمي دان مانوسکريڤ لام د بهاݢين ڤموليهارأن.\n",
            "٧. سبارڠ کيرتس يڠ ڤودر، کويق، اتاو برکولت اکن دبايكي اوليه ڤݢاواي يڠ برکلياقن.\n",
            "٨. کراجأن جوݢ مپدياکن کاوالن سوهو دان کلمبڤن يڠ کيتت باݢي مڠيلقکن کروسقن لنجوت."
        );
        let out = decode_jawi_text(sample.to_string()).unwrap();
        let lines = out["standard_malay_rumi_lines"].as_array().unwrap();
        assert_eq!(lines.len(), 8);
        assert_eq!(
            lines[0],
            "1. surat perjanjian ini ditandatangani pada lima hari bulan Ogos tahun seribu sembilan ratus lima puluh tujuh."
        );
        assert_eq!(
            lines[1],
            "2. segala raja-raja Melayu telah bersetuju untuk menubuhkan Persekutuan Tanah Melayu yang merdeka dan berdaulat."
        );
        assert_eq!(
            lines[2],
            "3. maka segala undang-undang dan adat istiadat negeri hendaklah dipelihara dengan baik oleh kerajaan."
        );
        assert_eq!(
            lines[3],
            "4. pada tiga puluh satu Ogos tahun yang sama, Tunku Abdul Rahman Putra Al-Haj telah memasyhurkan kemerdekaan di Stadium merdeka, Kuala Lumpur."
        );
        assert_eq!(
            lines[4],
            "5. rakyat sekalian pun bersuka ria menyambut hari bersejarah itu."
        );
        assert_eq!(
            lines[5],
            "6. Arkib Negara Malaysia menyimpan segala rekod rasmi dan manuskrip lama di bahagian pemuliharaan."
        );
        assert_eq!(
            lines[6],
            "7. sebarang kertas yang pudar, koyak, atau berkulat akan dibaiki oleh pegawai yang berkelayakan."
        );
        assert_eq!(
            lines[7],
            "8. kerajaan juga menyediakan kawalan suhu dan kelembapan yang ketat bagi mengelakkan kerosakan lanjut."
        );
        assert_eq!(out["coverage_pct"], 100.0);
    }

    #[test]
    fn test_calligraphic_tatweel_and_persian_variants() {
        let sample = "ارکـيـب نـگـارا مـلـيـسـیـا مـمـلـيـهـارا سـجـاره";
        let out = decode_jawi_text(sample.to_string()).unwrap();
        assert_eq!(
            out["standard_malay_rumi_text"],
            "Arkib Negara Malaysia memelihara sejarah"
        );
    }

    #[test]
    fn test_presentation_forms_b_bidi_and_fst_fuzzy() {
        // Arabic Presentation Forms-B glyphs for "سجاره" (\u{FEB3}\u{FE9F}\u{FE8E}\u{FEAD}\u{FEE9})
        // and "سلطان" (\u{FEB3}\u{FEDF}\u{FEC3}\u{FE8E}\u{FEE5}) wrapped in BiDi marks
        let sample = "\u{200F}\u{FEB3}\u{FE9F}\u{FE8E}\u{FEAD}\u{FEE9} \u{FEB3}\u{FEDF}\u{FEC3}\u{FE8E}\u{FEE5}\u{200E}";
        let out = decode_jawi_text(sample.to_string()).unwrap();
        assert_eq!(out["standard_malay_rumi_text"], "sejarah sultan");
        assert!(out["fst_lexicon_entries"].as_u64().unwrap() >= 300);

        // 1-char OCR typo on "مليسيا" -> "مليسبا" should recover via FST Levenshtein dist-1
        let fuzzy = decode_jawi_or_rough_rumi_line("مليسبا".to_string()).unwrap();
        assert_eq!(fuzzy["rumi"], "Malaysia");
    }

    #[test]
    fn test_hijri_to_masihi_colophon_conversion() {
        // 13 Muharam 1324H -> 1906-03-09 (civil/Kuwaiti tabular calendar)
        assert_eq!(hijri_to_gregorian(1324, 1, 13), (1906, 3, 9));
        // 1 Muharam 1446H -> 2024-07-08 (civil tabular epoch; ±1 day from lunar sighting)
        assert_eq!(hijri_to_gregorian(1446, 1, 1), (2024, 7, 8));

        let dates = extract_hijri_colophon_dates("تمت کيتاب اين ڤد ١٣ محرم ١٣٢٤ دان سنه ١٣٤٠");
        assert_eq!(dates.len(), 2);
        assert_eq!(dates[0]["hijri_date"], "13 Muharam 1324H");
        assert_eq!(dates[0]["gregorian_date_masihi"], "1906-03-09");
        assert_eq!(dates[1]["hijri_date"], "1340H");
    }

    #[test]
    fn test_pipeline5_bilingual_pa_vs_f_flags_mismatch_without_autocorrect() {
        let res = cross_validate_bilingual_signboard("ڤاسير", "fasir");
        assert_eq!(res["mismatch_flagged"], true);
        assert_eq!(res["verified_jawi"], "ڤاسير", "Must NOT auto-correct ڤ to ف");
        let mm = res["bilingual_mismatches"].as_array().unwrap();
        assert_eq!(mm.len(), 1);
        assert_eq!(mm[0]["auto_corrected"], false);
        assert_eq!(mm[0]["jawi_token"], "ڤاسير");
        assert_eq!(mm[0]["rumi_token"], "fasir");
    }

    #[test]
    fn test_jawi_kitchen_words_and_qaf3dot_normalization() {
        // Vision OCR often emits U+06A8 (ڨ) instead of U+06A4 (ڤ) for Jawi Pa:
        // داڨور -> dapur, ڨريوق -> periuk, ڨيڠݢن -> pinggan, مڠکوق -> mangkuk, سودو -> sudu
        let sample = "داڨور\nڨريوق\nڨيڠݢن\nمڠکوق\nسودو";
        let out = decode_jawi_text(sample.to_string()).unwrap();
        let lines = out["standard_malay_rumi_lines"].as_array().unwrap();
        assert_eq!(lines[0], "dapur");
        assert_eq!(lines[1], "periuk");
        assert_eq!(lines[2], "pinggan");
        assert_eq!(lines[3], "mangkuk");
        assert_eq!(lines[4], "sudu");
    }

    #[test]
    fn test_signboard_jawi_5_lines_pinggan_mangkuk_no_kiakn() {
        // Exact failing OCR string from signboard_jawi_5_lines.jpg:
        // "داڤور ڤریوق قیعکن مڤکوق سودو" -> must output Dapur, Periuk, Pinggan, Mangkuk, Sudu (NEVER "kiakn")
        let wrong_ocr = "داڤور ڤریوق قیعکن مڤکوق سودو";

        // 1. Allowlist must catch Persian ی (U+06CC) in ڤریوق and flag rerun_with_kraken
        let (ok, rejected) = validate_jawi_char_allowlist(wrong_ocr);
        assert!(!ok, "Persian ی must be rejected by Jawi allowlist");
        assert!(rejected.contains(&'ی'));

        // 2. Decode must recover pinggan & mangkuk and NEVER output "kiakn"
        let out = decode_jawi_text(wrong_ocr.to_string()).unwrap();
        let rumi = out["standard_malay_rumi_text"].as_str().unwrap_or("");
        assert!(!rumi.to_ascii_lowercase().contains("kiakn"), "Must NEVER output kiakn: {rumi}");
        assert!(rumi.to_ascii_lowercase().contains("pinggan"), "Must output pinggan: {rumi}");
        assert!(rumi.to_ascii_lowercase().contains("mangkuk"), "Must output mangkuk: {rumi}");
        assert_eq!(rumi, "dapur periuk pinggan mangkuk sudu");
        assert_eq!(out["rerun_with_kraken"], true);

        // 2b. Variant with Arabic harakat and Qaf-Ain-Qaf-Nun ("قِيعَقن") must also decode cleanly to pinggan
        let harakat_ocr = "داڤور ڤریوق قِيعَقن مڤکوق سودو";
        let out_h = decode_jawi_text(harakat_ocr.to_string()).unwrap();
        assert_eq!(
            out_h["standard_malay_rumi_text"].as_str().unwrap_or(""),
            "dapur periuk pinggan mangkuk sudu"
        );

        // 3. Truly unknown gibberish word NOT in dbp_jawi_rumi.tsv -> MUST set needs_review=true and output Unknown placeholder
        let gib = decode_jawi_text("قظضثغ".to_string()).unwrap();
        assert_eq!(gib["needs_review"], true);
        assert!(
            gib["standard_malay_rumi_text"]
                .as_str()
                .unwrap_or("")
                .contains("Unknown word - needs human"),
            "Unknown word must not hallucinate: {gib}"
        );

        // 4. Dot check: PaddleOCR banned for ڤ/ڠ/ݢ/ڽ/چ; Kraken requires > 0.75
        assert!(!check_jawi_dot_confidence("ڤيڠݢن", "paddleocr-ar", 0.99).0);
        assert!(!check_jawi_dot_confidence("ڤيڠݢن", "kraken", 0.70).0);
        assert!(check_jawi_dot_confidence("ڤيڠݢن", "kraken", 0.85).0);
    }

    #[test]
    fn test_malay_jawi_morphology_subword_roots_and_atomic_tokens() {
        // 1. Atomic tokenizer: ڤ ڠ ݢ ڽ چ ۏ MUST stay single indivisible tokens
        let toks = tokenize_jawi_atomic("ڤڠݢڽچۏ");
        assert_eq!(toks, vec!["ڤ", "ڠ", "ݢ", "ڽ", "چ", "ۏ"]);

        // 2. Classical & modern affixed Jawi words decoded purely from ROOT entries via Malay morphology
        let out = decode_jawi_text("فرجلانن\nممفسكاي\nمڠكياكن\nمپتاكن".to_string()).unwrap();
        let lines: Vec<&str> = out["standard_malay_rumi_lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(lines, vec!["perjalanan", "mempusakai", "mengkayakan", "menyatakan"]);

        // 3. Malay nasal assimilation (peluluhan meN- dropping t/p/k/s) from roots only
        let pel = decode_jawi_text("منوليس\nمماکاي\nمڠارڠ\nمڽاڤو".to_string()).unwrap();
        let pel_lines: Vec<&str> = pel["standard_malay_rumi_lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(pel_lines, vec!["menulis", "memakai", "mengarang", "menyapu"]);
    }

    #[test]
    fn test_kraken_v4_jawi_alif_lam_and_berharga_repair() {
        let ocr = "توليسن جلوي اداله واريثن بودايا بڠسا ملايو يڠ امت بهركا\nبهاس ملايو دتوليس دالم توليسن جلوي دان رومي سباݢاي بهاس كبڠساءن";
        let out = decode_jawi_text(ocr.to_string()).unwrap();
        let rumi = out["standard_malay_rumi_text"].as_str().unwrap_or("");
        assert!(!rumi.to_ascii_lowercase().contains("celut"), "Must NEVER mutate جلوي into celut: {rumi}");
        assert!(rumi.to_ascii_lowercase().contains("tulisan jawi adalah warisan budaya bangsa melayu yang amat berharga"), "Line 1 mismatch: {rumi}");
        assert!(rumi.to_ascii_lowercase().contains("bahasa melayu ditulis dalam tulisan jawi dan rumi sebagai bahasa kebangsaan"), "Line 2 mismatch: {rumi}");

        // Hyphenated reduplication & zero-hallucination gate
        let hyph = decode_jawi_text("اوندڠ-اوندڠ دان سكوله-سكوله ككاءلان".to_string()).unwrap();
        let hr = hyph["standard_malay_rumi_text"].as_str().unwrap_or("");
        assert!(hr.to_ascii_lowercase().contains("undang-undang"), "Must decode hyphenated undang-undang: {hr}");
        assert!(hr.to_ascii_lowercase().contains("sekolah-sekolah"), "Must decode hyphenated sekolah-sekolah: {hr}");
        assert!(!hr.to_ascii_lowercase().contains("jalan"), "Must NEVER hallucinate jalan for ككاءلان: {hr}");
        assert!(hr.contains("[Unknown word - needs human]"), "Must flag ككاءلان honestly: {hr}");
    }

    #[test]
    fn test_profesor_korea_jawi_headline() {
        let out = decode_jawi_text("ڤروفيسور كوريا يڠ ݢيلا جاوي".to_string()).unwrap();
        let rumi = out["standard_malay_rumi_text"].as_str().unwrap_or("");
        assert_eq!(
            rumi.to_ascii_lowercase(),
            "profesor korea yang gila jawi",
            "Expected Profesor Korea yang gila Jawi, got: {rumi}"
        );
        assert!(
            rumi.contains("Korea"),
            "Expected capitalized proper noun 'Korea' from DBP lexicon, got: {rumi}"
        );
    }

    #[test]
    fn test_missed_space_compound_split_unambiguous() {
        // 1. Unambiguous concatenated pair of known FST words ("توليسن" + "جاوي" -> "tulisan jawi")
        let stats = decode_line_with_stats("توليسنجاوي");
        assert_eq!(
            stats.rumi.to_ascii_lowercase(),
            "tulisan jawi",
            "Expected unambiguous missed-space split to decode to 'tulisan jawi', got: {}",
            stats.rumi
        );
        assert_eq!(stats.matched_jawi_tokens, 1);
        assert!(
            stats.unknown_words.is_empty(),
            "Must not flag recovered compound as unknown: {:?}",
            stats.unknown_words
        );

        let stats2 = decode_line_with_stats("بهاسملايو");
        assert_eq!(
            stats2.rumi.to_ascii_lowercase(),
            "bahasa melayu",
            "Expected 'بهاسملايو' -> 'bahasa melayu', got: {}",
            stats2.rumi
        );

        // 2. Unrecognized gibberish token (>= 6 chars) must still be flagged honestly (0 valid partitions)
        let unk = decode_line_with_stats("کبکبکبکب");
        assert!(
            unk.rumi.contains("[Unknown word - needs human]"),
            "Unknown gibberish must stay flagged: {}",
            unk.rumi
        );
        assert_eq!(unk.unknown_words.len(), 1);

        // 3. Ambiguous multi-partition token (>= 2 valid exact FST splits) must refuse to split
        let lex = jawi_fst();
        let ambig_candidates = ["دالمدان", "ماکندان", "ساتودوا", "کيتادان", "اورڠدان", "ادادان", "بارودان", "کالودان"];
        for cand in ambig_candidates {
            let norm = normalize_jawi_key(cand);
            if lookup_jawi_exact(&norm, lex).is_some() {
                continue;
            }
            let cs: Vec<char> = norm.chars().collect();
            let mut count = 0usize;
            for i in 2..=(cs.len() - 2) {
                let l: String = cs[..i].iter().collect();
                let r: String = cs[i..].iter().collect();
                if lookup_jawi_exact(&l, lex).is_some() && lookup_jawi_exact(&r, lex).is_some() {
                    count += 1;
                }
            }
            if count >= 2 {
                let amb = decode_line_with_stats(cand);
                assert!(
                    amb.rumi.contains("[Unknown word - needs human]"),
                    "Ambiguous token '{cand}' ({count} valid splits) must refuse to split, got: {}",
                    amb.rumi
                );
                break;
            }
        }
    }

    #[test]
    fn test_anjing_kawan_baik_manusia_and_short_token_guard() {
        let out = decode_jawi_text("انجيڠ اداله كاون باءيق مأنسيا".to_string()).unwrap();
        let rumi = out["standard_malay_rumi_text"].as_str().unwrap_or("");
        assert_eq!(
            rumi.to_ascii_lowercase(),
            "anjing adalah kawan baik manusia",
            "Expected 'Anjing adalah kawan baik manusia', got: {rumi}"
        );
        assert!(
            !rumi.to_ascii_lowercase().contains("menasi"),
            "Must never decode مأنسيا as menasi: {rumi}"
        );

        // Also verify مانسيا maps to manusia
        let out2 = decode_jawi_text("مانسيا".to_string()).unwrap();
        assert_eq!(
            out2["standard_malay_rumi_text"].as_str().unwrap_or("").to_ascii_lowercase(),
            "manusia"
        );

        // Short-token dot-repair guard: isolated <= 3 char OCR noise (e.g. چاث) must NOT mutate into چان/Cana
        let noise = decode_line_with_stats("چاث");
        assert!(
            noise.rumi.contains("[Unknown word - needs human]"),
            "Short OCR noise token چاث must stay [Unknown word - needs human], got: {}",
            noise.rumi
        );
        assert!(
            !noise.rumi.to_ascii_lowercase().contains("cana"),
            "Short OCR noise token چاث must never mutate into Cana: {}",
            noise.rumi
        );
    }

    #[test]
    fn test_jawi_prompt_stripping_ae_norm_and_dbp_lexicon_fixes() {
        // Fix 3: Strip leading Rumi prompt prefix before `:`
        let stripped = strip_jawi_prompt_prefix(
            "Tukarkan teks Jawi ini ke Rumi dan berikan jadual: سجارە نݢارا مليسيا",
        );
        assert_eq!(stripped, "سجارە نݢارا مليسيا");

        let decoded_prompt = decode_jawi_text(
            "Tukarkan teks Jawi ini ke Rumi: سجارە تندس ونيتا مڠمبيل لڠکه دراستيک دوکومينتاسي کتا٢ ڤرليمينمليسيا"
                .to_string(),
        )
        .unwrap();
        let rumi = decoded_prompt["standard_malay_rumi_text"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase();

        // Fix 4: U+06D5 normalization + exact DBP mappings + Step 4.8 compound split
        assert_eq!(normalize_jawi_key("سجارە"), "سجاره");
        assert!(!rumi.contains("tukarkan"), "Prompt prefix must be stripped: {rumi}");
        assert!(rumi.contains("sejarah"), "Expected sejarah: {rumi}");
        assert!(rumi.contains("tandas") && !rumi.contains("tandes"), "Expected tandas (not tandes): {rumi}");
        assert!(rumi.contains("wanita") && !rumi.contains("unta"), "Expected wanita (not unta): {rumi}");
        assert!(rumi.contains("mengambil") && !rumi.contains("mengmobil"), "Expected mengambil: {rumi}");
        assert!(rumi.contains("langkah"), "Expected langkah: {rumi}");
        assert!(rumi.contains("drastik"), "Expected drastik: {rumi}");
        assert!(rumi.contains("dokumentasi"), "Expected dokumentasi: {rumi}");
        assert!(rumi.contains("kata-kata"), "Expected kata-kata: {rumi}");
        assert!(rumi.contains("parlimen malaysia"), "Expected Step 4.8 split parlimen malaysia: {rumi}");
    }
}
