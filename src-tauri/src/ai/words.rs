//! Turning English text into the sounds a voice model speaks.
//!
//! Most words come from a pronunciation dictionary. Numbers, prices, addresses
//! and abbreviations are written out first. Words the dictionary lacks are built
//! from its parts, spelled out, or as a last resort read letter by letter with
//! the usual spelling rules.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::Value;

/// The most sounds the voice model can say in one go, with some room to spare.
const LONGEST: usize = 460;

/// Words common in software that the dictionary lacks or gets wrong.
const EXTRA: &[(&str, &str)] = &[
    ("ios", "ˌIˌOˈɛs"),
    ("macos", "mˈækˌOˈɛs"),
    ("linux", "lˈɪnəks"),
    ("ubuntu", "ubˈuntu"),
    ("json", "ʤˈAsᵊn"),
    ("yaml", "jˈæmᵊl"),
    ("kubernetes", "kˌubəɹnˈɛɾiz"),
    ("oauth", "ˈOˌɔθ"),
    ("sudo", "sˈudu"),
    ("nginx", "ˈɛnʤən ˈɛks"),
    ("postgres", "pˈOstɡɹɛs"),
    ("regex", "ɹˈɛʤɛks"),
    ("wifi", "wˈIfˌI"),
    ("async", "ˈAsˌɪŋk"),
    ("app", "ˈæp"),
    ("apps", "ˈæps"),
    ("emoji", "ɪmˈOʤi"),
    ("chatbot", "ʧˈætbˌɑt"),
    ("repo", "ɹˈipO"),
    ("admin", "ˈædmˌɪn"),
    ("config", "kˈɑnfɪɡ"),
    ("auth", "ˈɔθ"),
    ("mp", "ˌɛmpˈi"),
];

/// Said as letters even though they spell a word.
const SPELLED: &[&str] = &["us", "it", "ai", "ui", "ux", "id", "pr", "qa", "hr", "pc", "tv", "ip", "os", "ar", "vr", "url", "am", "pm"];

const SHORT_FORMS: &[(&str, &str)] = &[
    ("e.g.", "for example"),
    ("i.e.", "that is"),
    ("etc.", "et cetera"),
    ("vs.", "versus"),
    ("mr.", "mister"),
    ("mrs.", "missus"),
    ("dr.", "doctor"),
    ("a.m.", "AM"),
    ("p.m.", "PM"),
    ("c++", "C plus plus"),
    ("c#", "C sharp"),
    ("w/", "with"),
];

/// Units written straight after a number.
const UNITS: &[(&str, &str)] = &[
    ("kb", "kilobytes"),
    ("mb", "megabytes"),
    ("gb", "gigabytes"),
    ("tb", "terabytes"),
    ("ms", "milliseconds"),
    ("px", "pixels"),
    ("km", "kilometers"),
    ("kg", "kilograms"),
    ("s", "seconds"),
];

const AFTER_THESE_A_VERB: &[&str] = &[
    "to", "i", "you", "we", "they", "can", "can't", "will", "won't", "could", "should", "would", "must", "may",
    "might", "don't", "didn't", "let's", "please", "not", "now", "then",
];
const DETERMINERS: &[&str] = &[
    "the", "a", "an", "your", "my", "our", "their", "his", "her", "its", "this", "that", "these", "those", "any",
    "all", "each", "every", "it", "them",
];

const VOWELS: &str = "AIOWYaiuæɑɐɔəɛɜɪʊʌᵻᵊ";
const BEFORE_A_FLAP: &str = "AIOWYiuæɑəɛɪɹʊʌ";

#[derive(Debug, Clone, PartialEq)]
enum Item {
    Word(String),
    /// Said one letter at a time.
    Letters(String),
    Mark(char),
}

struct Entry {
    usual: String,
    /// How it sounds as a verb, and in the past, when that differs.
    verb: Option<String>,
    past: Option<String>,
}

pub struct Pronouncer {
    words: HashMap<String, Entry>,
}

impl Pronouncer {
    /// Read the dictionaries. Entries in the first win.
    pub fn load(files: &[&Path]) -> Result<Self> {
        let mut words = HashMap::new();
        for file in files.iter().rev() {
            let list: HashMap<String, Value> = serde_json::from_slice(&std::fs::read(file)?)
                .with_context(|| format!("{} is damaged", file.display()))?;
            words.extend(list.into_iter().filter_map(|(word, value)| {
                let part = |key: &str| value.get(key).and_then(Value::as_str).map(String::from);
                let usual = value.as_str().map(String::from).or_else(|| part("DEFAULT"))?;
                Some((word, Entry { usual, verb: part("VERB"), past: part("VBN").or_else(|| part("VBD")) }))
            }));
        }
        Ok(Self { words })
    }

    /// The sounds of a text, in pieces the voice model can take one at a time.
    pub fn pronounce(&self, text: &str) -> Vec<String> {
        let items = read(text);
        let mut sounds: Vec<String> = vec![String::new(); items.len()];
        // From the back, because some words depend on how the next one starts.
        for i in (0..items.len()).rev() {
            let next = sounds.get(i + 1).filter(|_| !matches!(items[i + 1], Item::Mark(_)));
            sounds[i] = match &items[i] {
                Item::Mark(mark) => mark.to_string(),
                Item::Letters(letters) => self.spell(letters),
                Item::Word(word) => {
                    let near = |at: Option<usize>| match at.and_then(|at| items.get(at)) {
                        Some(Item::Word(word)) => word.to_lowercase(),
                        _ => String::new(),
                    };
                    self.in_place(word, &near(i.checked_sub(1)), &near(Some(i + 1)), next.map(String::as_str))
                }
            };
        }
        join(&items, &sounds)
    }

    /// A word as it sounds between its neighbours.
    fn in_place(&self, word: &str, before: &str, after: &str, next: Option<&str>) -> String {
        let vowel_next = next.map(|s| s.trim_start_matches(['ˈ', 'ˌ']).starts_with(|c| VOWELS.contains(c)));
        let lower = word.to_lowercase();
        match (lower.as_str(), vowel_next) {
            ("a", Some(_)) => return "ɐ".into(),
            ("an", _) => return "ɐn".into(),
            ("the", Some(true)) => return "ði".into(),
            ("the", _) => return "ðə".into(),
            ("to", Some(true)) => return "tʊ".into(),
            ("to", Some(false)) => return "tə".into(),
            ("in", Some(_)) => return "ɪn".into(),
            ("in", None) => return "ˈɪn".into(),
            ("i", _) => return "ˌI".into(),
            _ => {}
        }
        if let Some(entry) = self.words.get(&lower) {
            let helped = ["is", "are", "be", "was", "were", "been", "have", "has", "had"].contains(&before);
            if let Some(past) = &entry.past {
                if (lower == "used" && after == "to" && !helped) || (lower == "read" && helped) {
                    return past.clone();
                }
            }
            if let Some(verb) = &entry.verb {
                let named = DETERMINERS.contains(&before);
                if AFTER_THESE_A_VERB.contains(&before) || (!named && DETERMINERS.contains(&after)) {
                    return verb.clone();
                }
            }
        }
        self.word(word)
    }

    fn word(&self, word: &str) -> String {
        let lower = word.to_lowercase();
        if let Some((_, sounds)) = EXTRA.iter().find(|(name, _)| *name == lower) {
            return sounds.to_string();
        }
        let capitals = word.chars().filter(|c| c.is_uppercase()).count();
        let shouted = capitals > 1 && capitals == word.chars().count();
        if (shouted && SPELLED.contains(&lower.as_str())) || word.chars().count() == 1 || lower == "url" {
            return self.spell(word);
        }
        if let Some(plural) = word.strip_suffix('s').filter(|w| w.len() > 1 && w.chars().all(char::is_uppercase)) {
            return with_s(&self.word(plural));
        }
        self.known(&lower)
            .or_else(|| self.words.get(word).map(|e| e.usual.clone()))
            .or_else(|| (shouted && word.len() < 5).then(|| self.spell(word)))
            .or_else(|| self.humps(word))
            .or_else(|| self.joined(&lower))
            .unwrap_or_else(|| {
                if lower.contains(|c| "aeiouy".contains(c)) {
                    by_rule(&lower)
                } else {
                    self.spell(word)
                }
            })
    }

    fn entry(&self, word: &str) -> Option<String> {
        let entry = self.words.get(word).or_else(|| {
            // Names are listed with a capital.
            let mut letters = word.chars();
            let first = letters.next()?.to_uppercase().collect::<String>();
            self.words.get(&(first + letters.as_str()))
        });
        entry.map(|e| e.usual.clone())
    }

    /// From the dictionary, as it stands or with a common beginning or ending.
    fn known(&self, word: &str) -> Option<String> {
        self.entry(word).or_else(|| self.with_ending(word)).or_else(|| {
            [("un", "ˌʌn"), ("re", "ɹˌi"), ("pre", "pɹˌi"), ("non", "nˌɑn"), ("multi", "mˌʌlti"), ("auto", "ˌɔɾO")]
                .iter()
                .find_map(|(start, sounds)| {
                    let rest = word.strip_prefix(start).filter(|rest| rest.len() > 2)?;
                    Some(format!("{sounds}{}", self.entry(rest).or_else(|| self.with_ending(rest))?))
                })
        })
    }

    fn with_ending(&self, word: &str) -> Option<String> {
        // `saved` comes from `save`, `stopped` from `stop`, `tries` from `try`.
        let stem = |ending: &str| {
            let stem = word.strip_suffix(ending).filter(|stem| stem.len() > 1)?;
            let mut end = stem.chars().rev();
            let doubled = end.next() == end.next();
            self.entry(&format!("{stem}e"))
                .filter(|_| ending != "ly")
                .or_else(|| self.entry(stem))
                .or_else(|| doubled.then(|| self.entry(&stem[..stem.len() - 1])).flatten())
                .or_else(|| self.entry(&format!("{}y", stem.strip_suffix('i')?)))
        };
        if let Some(owner) = word.strip_suffix("'s").or_else(|| word.strip_suffix("s'")) {
            return self.known(owner).map(|s| with_s(&s));
        }
        if let Some(one) = word.strip_suffix('s').filter(|w| w.len() > 1 && !w.ends_with('s')) {
            let single = self.entry(one).or_else(|| self.entry(one.strip_suffix('e')?));
            let single = single.or_else(|| self.entry(&format!("{}y", one.strip_suffix("ie")?)));
            if let Some(sounds) = single.or_else(|| self.with_ending(one)) {
                return Some(with_s(&sounds));
            }
        }
        if let Some(sounds) = stem("ed") {
            return Some(with_ed(&sounds));
        }
        [("ing", "ɪŋ"), ("er", "əɹ"), ("able", "əbᵊl"), ("ly", "li"), ("ness", "nəs"), ("less", "ləs"), ("ment", "mənt")]
            .iter()
            .find_map(|(ending, sounds)| {
                let start = stem(ending)?;
                let vowel = sounds.starts_with(|c| VOWELS.contains(c));
                Some(if vowel { flapped(&start) } else { start } + sounds)
            })
    }

    /// `GitHub` is `git` and `hub`.
    fn humps(&self, word: &str) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let mut last_lower = false;
        for c in word.chars() {
            if parts.is_empty() || (c.is_uppercase() && last_lower) {
                parts.push(String::new());
            }
            parts.last_mut()?.push(c);
            last_lower = c.is_lowercase();
        }
        (parts.len() > 1).then(|| parts.iter().map(|part| self.word(part)).collect::<Vec<_>>().join(" "))
    }

    /// `webhook` is `web` and `hook`.
    fn joined(&self, word: &str) -> Option<String> {
        (3..word.len().saturating_sub(2))
            .rev()
            .filter(|at| word.is_char_boundary(*at))
            .find_map(|at| {
                let (first, second) = word.split_at(at);
                let second = self.words.get(second).map(|e| e.usual.clone()).or_else(|| self.with_ending(second))?;
                Some(self.words.get(first)?.usual.clone() + &second.replace('ˈ', "ˌ"))
            })
    }

    fn spell(&self, letters: &str) -> String {
        let count = letters.chars().count();
        let names: Vec<String> = letters
            .to_uppercase()
            .chars()
            .enumerate()
            .filter_map(|(i, c)| {
                let name = self.words.get(&c.to_string())?.usual.clone();
                // The last letter carries the weight.
                Some(if i + 1 < count { name.replace('ˈ', "ˌ") } else { name })
            })
            .collect();
        names.concat()
    }
}

fn with_s(sounds: &str) -> String {
    let end = match sounds.chars().last() {
        Some('p' | 't' | 'k' | 'f' | 'θ' | 'ʔ') => "s",
        Some('s' | 'z' | 'ʃ' | 'ʒ' | 'ʧ' | 'ʤ') => "ᵻz",
        _ => "z",
    };
    format!("{sounds}{end}")
}

fn with_ed(sounds: &str) -> String {
    match sounds.chars().last() {
        Some('p' | 'k' | 'f' | 'θ' | 'ʃ' | 's' | 'ʧ') => format!("{sounds}t"),
        Some('d') => format!("{sounds}ᵻd"),
        Some('t') => format!("{}ᵻd", flapped(sounds)),
        _ => format!("{sounds}d"),
    }
}

/// Between vowels an American `t` is a quick tap.
fn flapped(sounds: &str) -> String {
    match sounds.strip_suffix('t') {
        Some(start) if start.ends_with(|c| BEFORE_A_FLAP.contains(c)) => format!("{start}ɾ"),
        _ => sounds.to_string(),
    }
}

/// Reading a made-up word the way English usually would.
fn by_rule(word: &str) -> String {
    const RULES: &[(&str, &str)] = &[
        ("tion", "ʃən"), ("sion", "ʒən"), ("ight", "It"), ("ough", "O"), ("augh", "ɔ"),
        ("tch", "ʧ"), ("sch", "sk"), ("igh", "I"), ("eau", "O"),
        ("ch", "ʧ"), ("sh", "ʃ"), ("th", "θ"), ("ph", "f"), ("wh", "w"), ("ck", "k"), ("ng", "ŋ"), ("qu", "kw"),
        ("kn", "n"), ("wr", "ɹ"), ("gh", "ɡ"), ("ce", "sɛ"), ("ci", "sɪ"), ("cy", "sI"), ("ge", "ʤɛ"), ("gi", "ʤɪ"),
        ("ee", "i"), ("ea", "i"), ("oo", "u"), ("ou", "W"), ("ow", "O"), ("oi", "Y"), ("oy", "Y"), ("ai", "A"),
        ("ay", "A"), ("au", "ɔ"), ("aw", "ɔ"), ("ie", "i"), ("ei", "A"), ("ey", "i"), ("eu", "ju"), ("ew", "u"),
        ("oa", "O"), ("oe", "O"), ("ue", "u"), ("ui", "u"),
        ("ar", "ɑɹ"), ("er", "əɹ"), ("ir", "ɜɹ"), ("or", "ɔɹ"), ("ur", "ɜɹ"),
        ("a", "æ"), ("b", "b"), ("c", "k"), ("d", "d"), ("e", "ɛ"), ("f", "f"), ("g", "ɡ"), ("h", "h"), ("i", "ɪ"),
        ("j", "ʤ"), ("k", "k"), ("l", "l"), ("m", "m"), ("n", "n"), ("o", "ɑ"), ("p", "p"), ("q", "k"), ("r", "ɹ"),
        ("s", "s"), ("t", "t"), ("u", "ʌ"), ("v", "v"), ("w", "w"), ("x", "ks"), ("y", "i"), ("z", "z"),
    ];
    let plain: Vec<char> = word.chars().filter_map(unaccented).collect();
    let word: String = plain.iter().collect();
    let vowel = |c: Option<&char>| c.is_some_and(|c| "aeiou".contains(*c));
    let mut sounds: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < plain.len() {
        let rest = &word[at..];
        let left = plain.len() - at;
        // A last `e` is silent but makes the vowel before it say its name.
        if left == 1 && plain[at] == 'e' && !sounds.is_empty() {
            break;
        }
        let consonant_then_e = left == 3 && plain[at + 2] == 'e' && !vowel(plain.get(at + 1));
        let ends_open = left == 1 && !sounds.is_empty();
        let (length, sound) = match plain[at] {
            'a' if consonant_then_e => (1, "A"),
            'i' if consonant_then_e => (1, "I"),
            'o' if consonant_then_e || ends_open => (1, "O"),
            'u' if consonant_then_e || ends_open => (1, "u"),
            'a' if ends_open => (1, "ə"),
            'i' if ends_open => (1, "i"),
            'y' if vowel(plain.get(at + 1)) => (1, "j"),
            c if !vowel(Some(&c)) && plain.get(at + 1) == Some(&c) => (1, ""),
            _ => RULES.iter().find(|(l, _)| rest.starts_with(l)).map_or((1, ""), |(l, s)| (l.len(), *s)),
        };
        sounds.push(sound);
        at += length;
    }
    let beats: Vec<usize> =
        (0..sounds.len()).filter(|i| sounds[*i].contains(|c| VOWELS.contains(c))).collect();
    let stressed = beats.len().checked_sub(if beats.len() > 2 { 2 } else { beats.len() }).and_then(|i| beats.get(i));
    if let Some(stressed) = stressed {
        let sound = sounds[*stressed];
        let split = sound.find(|c| VOWELS.contains(c)).unwrap_or(0);
        let marked = format!("{}ˈ{}", &sound[..split], &sound[split..]);
        return sounds[..*stressed].concat() + &marked + &sounds[*stressed + 1..].concat();
    }
    sounds.concat()
}

fn unaccented(c: char) -> Option<char> {
    Some(match c {
        'a'..='z' => c,
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' | 'ẹ' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ọ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ṣ' => 's',
        _ => return None,
    })
}

/// Put the sounds together, starting a new piece where a sentence ends once
/// the piece is long enough, and at a pause or a word if it has to be.
fn join(items: &[Item], sounds: &[String]) -> Vec<String> {
    let mut sentences: Vec<String> = vec![String::new()];
    for (item, sound) in items.iter().zip(sounds) {
        let current = sentences.last_mut().expect("there is always one");
        match item {
            Item::Mark('(') => *current += " (",
            Item::Mark(mark) => {
                // A sentence cannot start with a pause, nor have two in a row.
                if current.chars().last().is_some_and(|c| c.is_alphabetic() || c == 'ˈ') {
                    current.push(*mark);
                    if ".!?…".contains(*mark) {
                        sentences.push(String::new());
                    }
                }
            }
            _ if sound.is_empty() => {}
            _ => {
                if !current.is_empty() && !current.ends_with('(') {
                    current.push(' ');
                }
                *current += sound;
            }
        }
    }
    let mut pieces: Vec<String> = Vec::new();
    for sentence in sentences.iter().map(|s| s.trim()).filter(|s| s.contains(char::is_alphabetic)) {
        let mut rest: Vec<char> = sentence.chars().collect();
        while rest.len() > LONGEST {
            let head = &rest[..LONGEST];
            let cut = head.iter().rposition(|c| ",;:—".contains(*c)).filter(|at| *at > LONGEST / 3).map(|at| at + 1);
            let cut = cut.or_else(|| head.iter().rposition(|c| *c == ' ')).unwrap_or(LONGEST).max(1);
            pieces.push(rest.drain(..cut).collect::<String>().trim().to_string());
        }
        let rest: String = rest.into_iter().collect::<String>().trim().to_string();
        match pieces.last_mut() {
            Some(last) if last.chars().count() + rest.chars().count() < LONGEST / 2 => *last += &format!(" {rest}"),
            _ => pieces.push(rest),
        }
    }
    // The model writes these two differently from the dictionary.
    pieces.iter().map(|p| p.replace('ɾ', "T").replace('ʔ', "t")).collect()
}

/// Split a text into words and pauses, with everything else written out.
fn read(text: &str) -> Vec<Item> {
    let mut out = Vec::new();
    let text = text.replace(['’', '‘'], "'").replace("...", "…").replace(['"', '“', '”'], "");
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let mut held: Option<&str> = None;
        for (i, token) in tokens.iter().enumerate() {
            if ["-", "–", "—", "--"].contains(token) {
                out.push(Item::Mark('—'));
                continue;
            }
            let start = token.trim_start_matches(['(', '[', '{', '\'']);
            if start.len() < token.len() && token.contains('(') {
                out.push(Item::Mark('('));
            }
            let whole = start.trim_end_matches([',', ';', ':', '!', '?', ')', ']']);
            let short = |text: &str| SHORT_FORMS.iter().find(|(s, _)| *s == text.to_lowercase()).map(|(_, long)| *long);
            let (core, end) = match short(whole) {
                Some(long) => {
                    long.split(' ').for_each(|word| out.push(Item::Word(word.into())));
                    ("", &start[whole.len()..])
                }
                None => {
                    let core = start.trim_end_matches(|c: char| ".,;:!?…)]}'—".contains(c));
                    // `screens'` keeps its apostrophe out of the way.
                    (core, &start[core.len()..])
                }
            };
            let next = tokens.get(i + 1).map(|t| t.trim_end_matches(|c: char| !c.is_alphabetic()).to_lowercase());
            let size = next.is_some_and(|t| ["thousand", "million", "billion", "trillion"].contains(&t.as_str()));
            let unit = expand(core, size, &mut out);
            out.extend(held.take().map(|unit: &str| Item::Word(unit.into())));
            held = unit;
            out.extend(end.chars().filter(|c| ".,;:!?…)—".contains(*c)).map(Item::Mark));
        }
        out.extend(held.map(|unit| Item::Word(unit.into())));
        if out.last().is_some_and(|last| !matches!(last, Item::Mark(_))) {
            out.push(Item::Mark('.'));
        }
    }
    out
}

/// Write out one run of text without spaces. `$5` before `million` gives the
/// `dollars` back, to be said after it.
fn expand(token: &str, size_follows: bool, out: &mut Vec<Item>) -> Option<&'static str> {
    let token = token.trim_start_matches("https://").trim_start_matches("http://");
    let chars: Vec<char> = token.chars().collect();
    let say = |text: &str, out: &mut Vec<Item>| {
        out.extend(text.split([' ', '-']).filter(|w| !w.is_empty()).map(|w| Item::Word(w.into())));
    };
    let run = |from: usize, keep: &dyn Fn(usize) -> bool| {
        let mut end = from;
        while end < chars.len() && keep(end) {
            end += 1;
        }
        end
    };
    let digit = |i: usize| chars.get(i).is_some_and(char::is_ascii_digit);
    let letter = |i: usize| chars.get(i).is_some_and(|c| c.is_alphabetic());
    let mut held = None;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if letter(at) {
            let end = run(at, &|i| letter(i) || (chars[i] == '\'' && letter(i + 1)));
            let word: String = chars[at..end].iter().collect();
            // A lone letter in the middle of something is its name.
            let part = chars.len() > 1 && end - at == 1;
            out.push(if part { Item::Letters(word) } else { Item::Word(word) });
            at = end;
        } else if digit(at) || ("$£€".contains(c) && digit(at + 1)) {
            let money = !digit(at);
            let from = at + usize::from(money);
            let end = run(from, &|i| digit(i) || (matches!(chars[i], '.' | ',') && digit(i + 1)));
            let number: String = chars[from..end].iter().filter(|c| **c != ',').collect();
            let grouped = chars[from..end].contains(&',');
            at = end;
            if money {
                let (one, many, small) = match c {
                    '£' => ("pound", "pounds", "pence"),
                    '€' => ("euro", "euros", "cents"),
                    _ => ("dollar", "dollars", "cents"),
                };
                let (whole, part) = number.split_once('.').unwrap_or((&number, ""));
                if size_follows || part.len() == 1 || part.len() > 2 {
                    say(&decimal(&number), out);
                    held = Some(many);
                } else {
                    say(&cardinal(whole), out);
                    say(if whole == "1" { one } else { many }, out);
                    if part.contains(|c| c != '0') {
                        say(&format!("and {} {small}", cardinal(part.trim_start_matches('0'))), out);
                    }
                }
                continue;
            }
            // `3:30`
            let time = chars.get(at) == Some(&':') && digit(at + 1) && digit(at + 2) && !digit(at + 3);
            if time {
                let minutes: String = chars[at + 1..at + 3].iter().collect();
                say(&cardinal(&number), out);
                match minutes.strip_prefix('0') {
                    Some("0") => {}
                    Some(few) => say(&format!("oh {}", cardinal(few)), out),
                    None => say(&cardinal(&minutes), out),
                }
                at += 3;
            }
            let end = run(at, &letter);
            let after = chars[at..end].iter().collect::<String>().to_lowercase();
            if ["st", "nd", "rd", "th"].contains(&after.as_str()) {
                say(&ordinal(&number), out);
                at = end;
                continue;
            }
            let year = number.len() == 4 && !grouped && !number.contains('.');
            if !time {
                say(&if year { pairs(&number) } else { decimal(&number) }, out);
            }
            if let Some((_, unit)) = UNITS.iter().find(|(short, _)| *short == after) {
                let unit = if number == "1" { unit.trim_end_matches('s') } else { unit };
                say(unit, out);
                at = end;
            } else if ["am", "pm", "x", "k", "p", "d"].contains(&after.as_str()) {
                out.push(Item::Letters(after));
                at = end;
            } else if chars.get(at) == Some(&'-') && digit(at + 1) {
                say("to", out);
                at += 1;
            }
        } else {
            let between = at > 0 && at + 1 < chars.len();
            let word = match c {
                '%' => "percent",
                '&' => "and",
                '+' => "plus",
                '@' => "at",
                '=' => "equals",
                '/' if between => "slash",
                '.' if at + 1 < chars.len() => "dot",
                '-' if at == 0 && digit(1) => "minus",
                '#' if digit(at + 1) => "number",
                '#' => "hash",
                '°' => "degrees",
                _ => "",
            };
            say(word, out);
            if c == '—' || c == '–' {
                out.push(Item::Mark('—'));
            }
            at += 1;
        }
    }
    held
}

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

fn one_by_one(digits: &str) -> String {
    digits.chars().filter_map(|c| c.to_digit(10)).map(|d| ONES[d as usize]).collect::<Vec<_>>().join(" ")
}

fn cardinal(digits: &str) -> String {
    // Long numbers and codes such as 007 are read out.
    match digits.parse::<u64>() {
        Ok(n) if digits.len() <= 12 && (digits.len() == 1 || !digits.starts_with('0')) => number(n),
        _ => one_by_one(digits),
    }
}

fn number(n: u64) -> String {
    let with = |head: String, rest: u64| if rest == 0 { head } else { format!("{head} {}", number(rest)) };
    match n {
        0..=19 => ONES[n as usize].into(),
        20..=99 => with(TENS[n as usize / 10].into(), n % 10),
        100..=999 => with(format!("{} hundred", number(n / 100)), n % 100),
        _ => {
            let (size, name) = [(1_000_000_000, "billion"), (1_000_000, "million"), (1_000, "thousand")]
                .into_iter()
                .find(|(size, _)| n >= *size)
                .expect("n is at least a thousand");
            with(format!("{} {name}", number(n / size)), n % size)
        }
    }
}

/// `2.5`, or a version such as `2.10.3`.
fn decimal(text: &str) -> String {
    let mut parts = text.split('.');
    let mut out = cardinal(parts.next().unwrap_or_default());
    let rest: Vec<&str> = parts.collect();
    for part in &rest {
        let said = if rest.len() > 1 { cardinal(part) } else { one_by_one(part) };
        out += &format!(" point {said}");
    }
    out
}

/// Four digits said as years and screen sizes are.
fn pairs(digits: &str) -> String {
    let n: u64 = digits.parse().unwrap_or(0);
    let (high, low) = (n / 100, n % 100);
    match n {
        1080 | 1100..=1999 | 2010..=2099 => match low {
            0 => format!("{} hundred", number(high)),
            1..=9 => format!("{} oh {}", number(high), number(low)),
            _ => format!("{} {}", number(high), number(low)),
        },
        _ => cardinal(digits),
    }
}

fn ordinal(digits: &str) -> String {
    let said = cardinal(digits);
    let (start, last) = said.rsplit_once(' ').map_or(("", said.as_str()), |(a, b)| (a, b));
    let last = match last {
        "one" => "first".into(),
        "two" => "second".into(),
        "three" => "third".into(),
        "five" => "fifth".into(),
        "eight" => "eighth".into(),
        "nine" => "ninth".into(),
        "twelve" => "twelfth".into(),
        other => match other.strip_suffix('y') {
            Some(tens) => format!("{tens}ieth"),
            None => format!("{other}th"),
        },
    };
    format!("{start} {last}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(text: &str) -> String {
        read(text)
            .iter()
            .map(|item| match item {
                Item::Word(word) => word.clone(),
                Item::Letters(letters) => letters.to_uppercase(),
                Item::Mark(mark) => mark.to_string(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn numbers_and_symbols_are_written_out() {
        for (text, said) in [
            ("It costs $4.99, or 20% less.", "It costs four dollars and ninety nine cents , or twenty percent less ."),
            ("Over $5 million!", "Over five million dollars !"),
            ("In 2026 we had 1,250 users", "In twenty twenty six we had one thousand two hundred fifty users ."),
            ("Version 2.5 at 3:05pm", "Version two point five at three oh five PM ."),
            ("the 21st and 12th", "the twenty first and twelfth ."),
            ("1080p at 60 fps, 5-10 MB", "ten eighty P at sixty fps , five to ten MB ."),
            ("Go to example.com/help", "Go to example dot com slash help ."),
            ("mail me@site.org", "mail me at site dot org ."),
            ("e.g. drag-and-drop", "for example drag and drop ."),
            ("Wait... what?", "Wait … what ?"),
            ("line one\nline two", "line one . line two ."),
            ("500MB in 1s", "five hundred megabytes in one second ."),
        ] {
            assert_eq!(written(text), said);
        }
    }

    fn small() -> Pronouncer {
        let words = [
            ("save", "sˈAv"), ("stop", "stˈɑp"), ("try", "tɹˈI"), ("web", "wˈɛb"), ("hook", "hˈʊk"), ("git", "ɡˈɪt"),
            ("hub", "hˈʌb"), ("apple", "ˈæpᵊl"), ("start", "stˈɑɹt"), ("A", "ˈA"), ("P", "pˈi"), ("I", "ˈI"),
        ];
        let entry = |usual: &str, verb: Option<&str>| Entry { usual: usual.into(), verb: verb.map(Into::into), past: None };
        let mut words: HashMap<String, Entry> = words.iter().map(|(w, s)| (w.to_string(), entry(s, None))).collect();
        words.insert("record".into(), entry("ɹˈɛkəɹd", Some("ɹəkˈɔɹd")));
        Pronouncer { words }
    }

    #[test]
    fn unlisted_words_are_built_from_known_parts() {
        let p = small();
        for (word, sounds) in [
            ("saved", "sˈAvd"),
            ("stopping", "stˈɑpɪŋ"),
            ("started", "stˈɑɹɾᵻd"),
            ("tries", "tɹˈIz"),
            ("webhooks", "wˈɛbhˌʊks"),
            ("GitHub", "ɡˈɪt hˈʌb"),
            ("restart", "ɹˌistˈɑɹt"),
            ("API", "ˌApˌiˈI"),
            ("APIs", "ˌApˌiˈIz"),
            ("zorbane", "zˈɔɹbAn"),
        ] {
            assert_eq!(p.word(word), sounds, "{word}");
        }
    }

    #[test]
    fn neighbours_change_how_a_word_sounds() {
        let said = |text: &str| small().pronounce(text).join("|");
        assert_eq!(said("The apple"), "ði ˈæpᵊl.");
        assert_eq!(said("The web"), "ðə wˈɛb.");
        assert_eq!(said("Record the web"), "ɹəkˈɔɹd ðə wˈɛb.");
        assert_eq!(said("The record"), "ðə ɹˈɛkəɹd.");
    }

    #[test]
    fn long_texts_are_cut_where_a_reader_would_pause() {
        let p = small();
        let pieces = p.pronounce(&"Save the web, stop the record. ".repeat(60));
        assert!(pieces.len() > 3);
        assert!(pieces.iter().all(|s| s.chars().count() <= LONGEST && s.ends_with('.')), "{pieces:?}");
        let endless = p.pronounce(&"save ".repeat(400));
        assert!(endless.iter().all(|s| s.chars().count() <= LONGEST));
        assert_eq!(p.pronounce(" ?! \n ... "), Vec::<String>::new());
    }
}
