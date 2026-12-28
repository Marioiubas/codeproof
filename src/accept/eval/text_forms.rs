//! The forms in which a text is compared with a corpus.
//!
//! The rule: a text is read as written and, in addition, in its normal form,
//! on both sides. The normal form is what a reader sees: HTML tags are out,
//! character references stand for their characters, letters are without
//! accents and in one compatibility form (full width, ligatures, superscripts,
//! mathematical letters), and marks that show nothing are gone. Text that is
//! escaped twice (HTML in a feed) is read once more for each time. A form is
//! only ever added, so whatever matches as written still does.
//!
//! Letters are folded in Latin, Greek, Cyrillic, kana and Hangul; other
//! scripts are compared as they are written. Of the named references those of
//! HTML 4 are known, and few others. No other encoding is undone:
//! percent-encoding, JSON within a JSON string, quoted-printable, LaTeX
//! (`\'e`) and words hyphenated at the end of a line.

use std::collections::{HashMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::OnceLock;

/// How often markup within markup is undone.
const ROUNDS: usize = 3;
/// A tag is not longer, or a `<` in a formula would take a page with it.
const TAG: usize = 4096;

/// The words of a text, in lower case.
pub(super) fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    each_word(s, |w| out.push(w));
    out
}

fn each_word(s: &str, mut f: impl FnMut(String)) {
    // Marks that show nothing (a soft hyphen, a zero-width space) stand in
    // the middle of a word without ending it.
    const UNSEEN: &[char] = &[
        '\u{ad}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}',
    ];
    s.split(|c: char| !c.is_alphanumeric() && !UNSEEN.contains(&c))
        .map(|w| w.replace(UNSEEN, "").to_lowercase())
        .filter(|w| !w.is_empty())
        .for_each(&mut f);
}

/// Calls `f` with each form of `text` that can differ, as written first. One
/// is there at a time.
pub(super) fn each_form(text: &str, mut f: impl FnMut(&str)) {
    f(text);
    if !text.is_ascii() {
        f(&folded(text));
    }
    let mut last: Option<String> = None;
    for _ in 0..ROUNDS {
        let now = last.as_deref().unwrap_or(text);
        if !now.contains(['<', '&']) {
            break;
        }
        let next = without_markup(now);
        if next == now {
            break;
        }
        if next.is_ascii() {
            f(&next);
        } else {
            f(&folded(&next));
        }
        last = Some(next);
    }
}

/// How many words `text` has as it is written.
pub(super) fn length_as_written(text: &str) -> usize {
    let mut n = 0;
    each_word(text, |_| n += 1);
    n
}

/// How many words `text` has in the form that has fewest: apart from tags and
/// from what a reference is spelled with.
pub(super) fn length(text: &str) -> usize {
    let mut least = usize::MAX;
    each_form(text, |form| least = least.min(length_as_written(form)));
    least
}

/// Always the same keys, so a report can be made again.
fn number(word: &str) -> u64 {
    let mut h = DefaultHasher::new();
    word.hash(&mut h);
    h.finish()
}

/// `BASE` to the power `n`, by squaring: `n` may be larger than any text.
fn power(mut n: usize) -> u64 {
    let (mut out, mut square) = (1u64, BASE);
    while n > 0 {
        if n % 2 == 1 {
            out = out.wrapping_mul(square);
        }
        square = square.wrapping_mul(square);
        n /= 2;
    }
    out
}

const BASE: u64 = 0x9E37_79B9_7F4A_7C15;

/// The form in which a run of words is there.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Seen {
    Not,
    /// Only once markup, accents or compatibility forms are undone.
    Normal,
    AsWritten,
}

/// The runs of an item, and in which form it has them.
pub(super) type Runs = HashMap<u64, Seen>;

/// The runs of `n` words in the texts of a dataset, and which of them a
/// corpus has. Only the dataset is kept, however large the corpus is.
pub(super) struct Overlap {
    n: usize,
    n_power: u64,
    seen: HashMap<u64, Seen>,
    shorter: Shorter,
}

/// Which runs of fewer than `n` words are looked for, too: how many words
/// they have and that power of `BASE`, by their last word. So a word of a
/// corpus costs more only where one of them may end.
#[derive(Default)]
struct Shorter {
    by_last_word: HashMap<u64, Vec<(usize, u64)>>,
    longest: usize,
}

impl Overlap {
    pub(super) fn new(n: usize) -> Self {
        Self {
            n,
            n_power: power(n),
            seen: HashMap::new(),
            shorter: Shorter::default(),
        }
    }

    /// Calls `f` with a number for each run of `n` words in `text`, as it
    /// stands, and for each that ends like one of `shorter`. It is the
    /// difference of two sums, so the length of a run costs nothing.
    fn runs(&self, text: &str, shorter: &Shorter, f: &mut impl FnMut(u64)) {
        // A word has a byte at least, so there may be no run of `n`.
        let longest = if self.n > text.len() {
            shorter.longest
        } else {
            self.n
        };
        if longest == 0 {
            return;
        }
        // The sums up to each of the last words, the latest one last.
        let mut sums: VecDeque<u64> = VecDeque::from([0]);
        let mut sum = 0u64;
        each_word(text, |w| {
            let word = number(&w);
            sum = sum.wrapping_mul(BASE).wrapping_add(word);
            // `before` is the sum up to the word before the run.
            let run = |before: u64, power: u64| sum.wrapping_sub(before.wrapping_mul(power));
            for (k, power) in shorter.by_last_word.get(&word).into_iter().flatten() {
                if let Some(at) = sums.len().checked_sub(*k) {
                    f(run(sums[at], *power));
                }
            }
            if sums.len() == self.n {
                f(run(sums[0], self.n_power));
            }
            if sums.len() == longest {
                sums.pop_front();
            }
            sums.push_back(sum);
        });
    }

    /// The runs of an item, to be looked for.
    pub(super) fn want(&mut self, text: &str, own: &mut Runs) {
        let mut how = Seen::AsWritten;
        each_form(text, |form| {
            let mut add = |r| {
                own.entry(r).or_insert(how);
            };
            // Of its own only: a short item within it makes it no copy.
            self.runs(form, &Shorter::default(), &mut add);
            how = Seen::Normal;
        });
        for r in own.keys() {
            self.seen.entry(*r).or_insert(Seen::Not);
        }
    }

    /// All words of a text in the form that has fewest, as one run to be
    /// looked for. `None` if they are not two: one word is everywhere.
    pub(super) fn want_whole(&mut self, text: &str) -> Option<u64> {
        let mut least: Option<Vec<String>> = None;
        each_form(text, |form| {
            let now = words(form);
            if least.as_ref().is_none_or(|l| now.len() < l.len()) {
                least = Some(now);
            }
        });
        let words = least.filter(|w| w.len() > 1)?;
        let sum = |sum: u64, w: &String| sum.wrapping_mul(BASE).wrapping_add(number(w));
        let run = words.iter().fold(0, sum);
        self.shorter.longest = self.shorter.longest.max(words.len());
        let ends = self
            .shorter
            .by_last_word
            .entry(number(words.last()?))
            .or_default();
        if ends.iter().all(|(k, _)| *k != words.len()) {
            ends.push((words.len(), power(words.len())));
        }
        self.seen.entry(run).or_insert(Seen::Not);
        Some(run)
    }

    /// Looks for them in a text of a corpus.
    pub(super) fn look(&mut self, text: &str) {
        let mut seen = std::mem::take(&mut self.seen);
        let mut how = Seen::AsWritten;
        each_form(text, |form| {
            self.runs(form, &self.shorter, &mut |r| {
                if let Some(seen) = seen.get_mut(&r) {
                    *seen = how.max(*seen);
                }
            });
            how = Seen::Normal;
        });
        self.seen = seen;
    }

    /// Whether a corpus has one of them: as written if it is so on both sides.
    pub(super) fn found(&self, own: &Runs) -> Seen {
        let of = |(r, how): (&u64, &Seen)| self.seen.get(r).map(|seen| *seen.min(how));
        own.iter().filter_map(of).max().unwrap_or(Seen::Not)
    }

    /// Whether a corpus has this run, in whatever form.
    pub(super) fn has(&self, run: u64) -> bool {
        self.seen.get(&run).is_some_and(|s| *s != Seen::Not)
    }
}

/// `text` with its tags taken out and its character references decoded, once.
fn without_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Whether a comment may still end: looked for once, not at each start.
    let mut comments = true;
    while let Some(i) = rest.find(['<', '&']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            out.push(' ');
            rest = r;
        } else if comments && rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => rest = &rest[end + 3..],
                None => comments = false,
            }
        } else if let Some((end, within_word)) = tag(rest) {
            if !within_word {
                out.push(' ');
            }
            rest = &rest[end..];
        } else if let Some((end, means)) = reference(rest) {
            match means {
                Means::Char(c) => out.push(c),
                Means::Text(t) => out.push_str(t),
            }
            rest = &rest[end..];
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The length of the tag at the start of `s`, and whether it can stand
/// within a word without ending it.
fn tag(s: &str) -> Option<(usize, bool)> {
    const WITHIN: &[&str] = &[
        "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "cite", "code", "data", "del", "dfn",
        "em", "font", "i", "ins", "kbd", "mark", "nobr", "q", "s", "samp", "small", "span",
        "strike", "strong", "sub", "sup", "time", "tt", "u", "var", "wbr",
    ];
    let inner = s.strip_prefix('<')?;
    let named = inner.strip_prefix('/').unwrap_or(inner);
    if !named.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '!' | '?')) {
        return None;
    }
    // No tag has another one in it, so each byte is looked at once.
    let end = 1 + inner
        .bytes()
        .take(TAG)
        .position(|b| matches!(b, b'<' | b'>'))?;
    if s.as_bytes()[end] == b'<' {
        return None;
    }
    // `<b-col>` and `<a:t>` are other tags than `<b>` and `<a>`.
    let name = named.split(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'));
    let name = name.take(1).next()?;
    let within = WITHIN.iter().any(|w| w.eq_ignore_ascii_case(name));
    Some((end + 1, within))
}

enum Means {
    Char(char),
    Text(&'static str),
}

/// The length of the character reference at the start of `s`, and what it
/// stands for. The normal form has no accents, so `&eacute;` is an `e`; a
/// name that is not known is that of a sign, which ends a word.
fn reference(s: &str) -> Option<(usize, Means)> {
    let inner = s.strip_prefix('&')?;
    if let Some(number) = inner.strip_prefix('#') {
        let hex = number.starts_with(['x', 'X']);
        let digits = &number[usize::from(hex)..];
        let radix = if hex { 16 } else { 10 };
        let len = digits.bytes().take(12);
        let len = len.take_while(|b| char::from(*b).is_digit(radix)).count();
        let c = u32::from_str_radix(&digits[..len], radix).ok()?;
        let c = numbered(c)?;
        let len = 2 + usize::from(hex) + len;
        let end = len + usize::from(s[len..].starts_with(';'));
        return Some((end, Means::Char(c)));
    }
    let name = inner.bytes().take(32);
    let len = name.take_while(u8::is_ascii_alphanumeric).count();
    let name = &inner[..len];
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    if inner[len..].starts_with(';') {
        return Some((len + 2, meaning(name)));
    }
    // Browsers read those of Latin-1 without a semicolon, too, whatever
    // follows. Of these, letters are enough: `&copy=1` is part of an address.
    const LATIN_1: &[&str] = &[
        "grave", "acute", "circ", "tilde", "uml", "cedil", "ring", "slash",
    ];
    let suffix = LATIN_1.iter().find(|x| name[1..].starts_with(**x))?;
    let name = &name[..1 + suffix.len()];
    Some((1 + name.len(), meaning(name)))
}

/// The character of a number. Those of Windows-1252 are common where HTML
/// has none, and browsers read them so.
fn numbered(c: u32) -> Option<char> {
    const WINDOWS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match c {
        0x80..=0x9f => WINDOWS.chars().nth(c as usize - 0x80),
        _ => char::from_u32(c),
    }
}

fn meaning(name: &str) -> Means {
    // The letters of HTML 4 that are no letter with an accent, and what the
    // later names have of them.
    #[rustfmt::skip]
    const NAMES: &[(&str, &str)] = &[
        ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"),
        ("shy", ""), ("zwj", ""), ("zwnj", ""), ("ZeroWidthSpace", ""), ("NoBreak", ""),
        ("lrm", ""), ("rlm", ""), ("AMP", "&"), ("LT", "<"), ("GT", ">"), ("QUOT", "\""),
        ("aelig", "æ"), ("AElig", "æ"), ("oelig", "œ"), ("OElig", "œ"), ("szlig", "ß"),
        ("eth", "ð"), ("ETH", "ð"), ("thorn", "þ"), ("THORN", "þ"), ("fnof", "ƒ"),
        ("oslash", "ø"), ("Oslash", "ø"), ("lstrok", "ł"), ("Lstrok", "ł"),
        ("dstrok", "đ"), ("Dstrok", "đ"), ("hstrok", "ħ"), ("Hstrok", "ħ"),
        ("tstrok", "ŧ"), ("Tstrok", "ŧ"), ("inodot", "ı"), ("imath", "ı"), ("eng", "ŋ"),
        ("ENG", "ŋ"), ("ijlig", "ij"), ("IJlig", "ij"), ("fflig", "ff"), ("filig", "fi"),
        ("fllig", "fl"), ("ffilig", "ffi"), ("ffllig", "ffl"), ("ordf", "a"), ("ordm", "o"),
        ("sup1", "1"), ("sup2", "2"), ("sup3", "3"), ("frac12", "½"), ("half", "½"),
        ("frac14", "¼"), ("frac34", "¾"), ("micro", "μ"), ("alpha", "α"), ("beta", "β"),
        ("gamma", "γ"), ("delta", "δ"), ("epsilon", "ε"), ("zeta", "ζ"), ("eta", "η"),
        ("theta", "θ"), ("iota", "ι"), ("kappa", "κ"), ("lambda", "λ"), ("mu", "μ"),
        ("nu", "ν"), ("xi", "ξ"), ("omicron", "ο"), ("pi", "π"), ("rho", "ρ"),
        ("sigmaf", "σ"), ("sigma", "σ"), ("tau", "τ"), ("upsilon", "υ"), ("phi", "φ"),
        ("chi", "χ"), ("psi", "ψ"), ("omega", "ω"), ("thetasym", "θ"), ("upsih", "υ"),
        ("piv", "π"), ("alefsym", "א"), ("image", "i"), ("real", "r"),
        // Signs that are written like a letter with an accent.
        ("odot", " "), ("sdot", " "), ("tdot", " "), ("xcirc", " "),
    ];
    const ACCENTS: &[&str] = &[
        "grave", "acute", "circ", "tilde", "uml", "cedil", "ring", "caron", "breve", "macr", "dot",
        "ogon", "dblac",
    ];
    if let Some((_, t)) = NAMES.iter().find(|(n, _)| *n == name) {
        return Means::Text(t);
    }
    if ACCENTS.contains(&&name[1..]) {
        return Means::Char(char::from(name.as_bytes()[0]));
    }
    // A capital of Greek.
    let small = name.to_ascii_lowercase();
    match NAMES.iter().find(|(n, _)| *n == small) {
        Some((_, t)) if t.starts_with(|c| ('α'..='ω').contains(&c)) => Means::Text(t),
        _ => Means::Char(' '),
    }
}

/// `text` in lower case, with one character for all that are a form of it.
fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        if c.is_ascii() {
            out.push(c);
            continue;
        }
        let code = u32::from(c);
        match code {
            // Accents that stand on their own, and what shows nothing.
            0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff => {}
            0xfe20..=0xfe2f | 0x3099 | 0x309a | 0xff9e | 0xff9f => {}
            0xad | 0x61c | 0x180b..=0x180e | 0x200b..=0x200f | 0x202a..=0x202e => {}
            0x2060..=0x206f | 0xfe00..=0xfe0f | 0xfeff | 0xe0100..=0xe01ef => {}
            // Full width: the same order as ASCII.
            0xff01..=0xff5e => push_ascii(&mut out, code - 0xfee0),
            // Mathematical letters (26 capitals, 26 small ones, over and over)
            // and digits.
            0x1d400..=0x1d6a3 => push_ascii(&mut out, 0x61 + (code - 0x1d400) % 26),
            0x1d7ce..=0x1d7ff => push_ascii(&mut out, 0x30 + (code - 0x1d7ce) % 10),
            // A syllable of Hangul: its two or three letters.
            0xac00..=0xd7a3 => {
                let i = code - 0xac00;
                let last = i % 28;
                let letters = [0x1100 + i / 588, 0x1161 + i % 588 / 28, 0x11a7 + last];
                let letters = &letters[..if last == 0 { 2 } else { 3 }];
                out.extend(letters.iter().filter_map(|c| char::from_u32(*c)));
            }
            _ => match same_as().get(&c) {
                Some(t) => out.push_str(t),
                None => out.push(c),
            },
        }
    }
    out
}

fn push_ascii(out: &mut String, code: u32) {
    out.extend(char::from_u32(code).map(|c| c.to_ascii_lowercase()));
}

/// What the small letters and digits of Latin, Greek, Cyrillic and kana are a
/// form of: the compatibility decomposition of Unicode without its accents.
fn same_as() -> &'static HashMap<char, &'static str> {
    static MAP: OnceLock<HashMap<char, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        let many = MANY.iter();
        let many = many.flat_map(|(base, forms)| forms.chars().map(|c| (c, *base)));
        let mut map: HashMap<char, &'static str> = many.collect();
        let mut pairs = PAIRS.char_indices();
        while let (Some((_, form)), Some((at, base))) = (pairs.next(), pairs.next()) {
            map.insert(form, &PAIRS[at..at + base.len_utf8()]);
        }
        map
    })
}

/// A base, and its forms.
#[rustfmt::skip]
const MANY: &[(&str, &str)] = &[
    ("a", "ªàáâãäåāăąǎǟǡǻȁȃȧᴬᵃḁạảấầẩẫậắằẳẵặₐ"), ("2", "²₂②"), ("3", "³₃③"), ("1", "¹₁①"),
    ("o", "ºòóôõöōŏőơǒǫǭȍȏȫȭȯȱᴼᵒṍṏṑṓọỏốồổỗộớờởỡợₒℴ"), ("c", "çćĉċčᶜḉℂℭⅽꟲ"),
    ("e", "èéêëēĕėęěȅȇȩᴱᵉḕḗḙḛḝẹẻẽếềểễệₑℯℰⅇ"), ("i", "ìíîïĩīĭįǐȉȋᴵᵢḭḯỉịⁱℐℑℹⅈⅰ"),
    ("n", "ñńņňǹᴺṅṇṉṋⁿₙℕ"), ("u", "ùúûüũūŭůűųưǔǖǘǚǜȕȗᵁᵘᵤṳṵṷṹṻụủứừửữự"), ("y", "ýÿŷȳʸẏẙỳỵỷỹ"),
    ("d", "ďᴰᵈḋḍḏḑḓⅅⅆⅾ"), ("g", "ĝğġģǧǵᴳᵍḡℊ"), ("h", "ĥȟʰᴴḣḥḧḩḫẖₕℋℌℍℎ"), ("ij", "ĳ"),
    ("j", "ĵǰʲᴶⅉⱼ"), ("k", "ķǩᴷᵏḱḳḵₖ"), ("l", "ĺļľˡᴸḷḹḻḽₗℒℓⅼ"), ("r", "ŕŗřȑȓʳᴿᵣṙṛṝṟℛℜℝ"),
    ("s", "śŝşšſșˢṡṣṥṧṩẛₛ"), ("t", "ţťțᵀᵗṫṭṯṱẗₜ"), ("w", "ŵʷᵂẁẃẅẇẉẘ"), ("z", "źżžᶻẑẓẕℤℨ"),
    ("dz", "ǆǳ"), ("lj", "ǉ"), ("nj", "ǌ"), ("æ", "ǣǽᴭ"), ("ʒ", "ǯᶾ"), ("x", "ˣẋẍₓⅹ"),
    ("ι", "ΐίϊἰἱἲἳἴἵἶἷὶίιῐῑῒΐῖῗ"), ("α", "άἀἁἂἃἄἅἆἇὰάᾀᾁᾂᾃᾄᾅᾆᾇᾰᾱᾲᾳᾴᾶᾷ"), ("ε", "έϵἐἑἒἓἔἕὲέ"),
    ("η", "ήἠἡἢἣἤἥἦἧὴήᾐᾑᾒᾓᾔᾕᾖᾗῂῃῄῆῇ"), ("υ", "ΰϋύϒϓϔὐὑὒὓὔὕὖὗὺύῠῡῢΰῦῧ"), ("ο", "όὀὁὂὃὄὅὸό"),
    ("ω", "ώὠὡὢὣὤὥὦὧὼώᾠᾡᾢᾣᾤᾥᾦᾧῲῳῴῶῷ"), ("β", "ϐᵝᵦ"), ("θ", "ϑᶿ"), ("φ", "ϕᵠᵩ"), ("π", "ϖℼℿ"),
    ("ρ", "ϱᵨῤῥ"), ("σ", "ϲς"), ("и", "йѝӣӥ"), ("е", "ѐёӗ"), ("у", "ўӯӱӳ"), ("ж", "ӂӝ"),
    ("а", "ӑӓ"), ("b", "ᴮᵇḃḅḇℬ"), ("m", "ᴹᵐḿṁṃₘℳⅿ"), ("p", "ᴾᵖṕṗₚℙ"), ("v", "ᵛᵥṽṿⅴⱽ"),
    ("γ", "ᵞᵧℽℾ"), ("χ", "ᵡᵪ"), ("f", "ᶠḟℱꟳ"), ("0", "⁰₀⓪"), ("4", "⁴₄④"), ("5", "⁵₅⑤"),
    ("6", "⁶₆⑥"), ("7", "⁷₇⑦"), ("8", "⁸₈⑧"), ("9", "⁹₉⑨"), ("q", "ℚꟴ"), ("ii", "ⅱ"),
    ("iii", "ⅲ"), ("iv", "ⅳ"), ("vi", "ⅵ"), ("vii", "ⅶ"), ("viii", "ⅷ"), ("ix", "ⅸ"),
    ("xi", "ⅺ"), ("xii", "ⅻ"), ("10", "⑩"), ("11", "⑪"), ("12", "⑫"), ("13", "⑬"), ("14", "⑭"),
    ("15", "⑮"), ("16", "⑯"), ("17", "⑰"), ("18", "⑱"), ("19", "⑲"), ("20", "⑳"), ("は", "ばぱ"),
    ("ひ", "びぴ"), ("ふ", "ぶぷ"), ("へ", "べぺ"), ("ほ", "ぼぽ"), ("より", "ゟ"), ("カ", "ガｶ"), ("キ", "ギｷ"),
    ("ク", "グｸ"), ("ケ", "ゲｹ"), ("コ", "ゴｺ"), ("サ", "ザｻ"), ("シ", "ジｼ"), ("ス", "ズｽ"), ("セ", "ゼｾ"),
    ("ソ", "ゾｿ"), ("タ", "ダﾀ"), ("チ", "ヂﾁ"), ("ツ", "ヅﾂ"), ("テ", "デﾃ"), ("ト", "ドﾄ"), ("ハ", "バパﾊ"),
    ("ヒ", "ビピﾋ"), ("フ", "ブプﾌ"), ("ヘ", "ベペﾍ"), ("ホ", "ボポﾎ"), ("ウ", "ヴｳ"), ("ワ", "ヷﾜ"),
    ("ヲ", "ヺｦ"), ("コト", "ヿ"), ("ff", "ﬀ"), ("fi", "ﬁ"), ("fl", "ﬂ"), ("ffi", "ﬃ"), ("ffl", "ﬄ"),
    ("st", "ﬅﬆ"),
];

/// A form and its base, one after the other, where there is one form only.
const PAIRS: &str = "\
    µμǿøϰκѓгїіќкѷѵӛәӟзӧоӫөӭэӵчӹыᵟδᵸнがかぎきぐくげけごこざさじしずすぜせぞそだたぢちづつでて\
    どとゔうゞゝヸヰヹヱヾヽꚜъꚝьｧァｨィｩゥｪェｫォｬャｭュｮョｯッｰーｱアｲイｴエｵオﾅナﾆニﾇヌﾈネﾉノﾏマﾐミﾑム\
    ﾒメﾓモﾔヤﾕユﾖヨﾗラﾘリﾙルﾚレﾛロﾝン\
    ";
