//! v1.0.0-rc.11: a copy is found in what a corpus means and not only in how
//! it is spelled, and an interval is as wide as it says (CP-78, area B of the
//! 1.0.0-rc.10 audit). Every refusal is checked beside a control.

use codeproof::accept::eval::{dataset, judge, model};
use codeproof::accept::evidence::{AcceptanceReport, Check, CheckVerdict};
use codeproof::accept::gate::Decision;
use codeproof::accept::{fleet, monitor, stats};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

struct Dir(tempfile::TempDir);

impl Dir {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.0.path().join(rel)
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) -> &Self {
        let p = self.path(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        self
    }

    fn json(&self, rel: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.path(rel)).unwrap()).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_codeproof"));
        c.args(["--color", "never"])
            .args(args)
            .env_remove("CODEPROOF_POLICY_DIGEST")
            .current_dir(self.0.path());
        c
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = self.command(args).output().unwrap();
        let all = [o.stdout, o.stderr].concat();
        (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&all).into_owned(),
        )
    }

    /// The contamination check of one item against one corpus.
    fn overlap(&self, item: &str, corpus: &str) -> (Check, AcceptanceReport) {
        let line = json!({"id": 1, "input": item, "expected": "42"});
        self.write("ds.jsonl", format!("{line}\n"))
            .write("corpus.txt", corpus);
        let options = dataset::DatasetCheckOptions {
            corpora: vec![self.path("corpus.txt")],
            ..Default::default()
        };
        let r = dataset::check_dataset(&self.path("ds.jsonl"), None, &options).unwrap();
        let of = |c: &&Check| c.id == "dataset.contamination";
        (r.checks.iter().find(of).unwrap().clone(), r)
    }
}

const ITALIAN: &str =
    "Perché la città più antica è così lontana dal però già noto caffè dove si può andare lunedì?";
const OTHER: &str =
    "Perché il fiume più lungo è così lento dove la pianura è già larga e più bassa del mare?";
const GERMAN: &str =
    "Welche größte Stadt hätte früher über mächtige Türme für schöne Gärten geführt?";
const ENGLISH: &str =
    "Tom said \"I don't know\" but she's sure they're late, isn't it Bob's car that wasn't Ann's?";
const OFFICE: &str =
    "The efficient official office staff offered different flags for final traffic effects";
const CODE: &str = "if a<b and c>d then x < y or z > w else q<r end of the loop";

/// `text` with each character that `of` takes in the form that it gives.
fn spelled(text: &str, of: impl Fn(char) -> Option<String>) -> String {
    text.chars()
        .map(|c| of(c).unwrap_or_else(|| c.to_string()))
        .collect()
}

fn foreign(c: char) -> bool {
    !c.is_ascii() || "'\"&<>".contains(c)
}

fn named(text: &str) -> String {
    const NAMES: &[(char, &str)] = &[
        ('é', "eacute"),
        ('è', "egrave"),
        ('à', "agrave"),
        ('ù', "ugrave"),
        ('ì', "igrave"),
        ('ò', "ograve"),
        ('ö', "ouml"),
        ('ü', "uuml"),
        ('ä', "auml"),
        ('ß', "szlig"),
        ('\'', "rsquo"),
        ('"', "ldquo"),
        ('<', "lt"),
        ('>', "gt"),
    ];
    spelled(text, |c| {
        let name = NAMES.iter().find(|(x, _)| *x == c)?.1;
        Some(format!("&{name};"))
    })
}

fn decimal(text: &str) -> String {
    spelled(text, |c| foreign(c).then(|| format!("&#{};", u32::from(c))))
}

fn page(text: &str) -> String {
    format!("<html><body><p>{text}</p></body></html>\n")
}

// A corpus of web pages writes `perch&eacute;`, and the check looked for the
// words `perch`, `eacute`: a verbatim copy passed, in most languages but
// English. The same went for every other way to write what a reader sees as
// the same text. Of each form, another text is a control.
// @req(CP-78)
#[test]
fn a_copy_is_found_in_what_the_text_means() {
    let hex = |t: &str| spelled(t, |c| foreign(c).then(|| format!("&#X{:x};", u32::from(c))));
    let bare = |t: &str| {
        named(t)
            .replace("grave;", "grave")
            .replace("acute;", "acute")
    };
    let line = |t: String| format!("{}\n", json!({ "text": t }));
    let split = |mark: &'static str| {
        move |t: &str| {
            let word = |w: &str| {
                let at = w.char_indices().nth(2).map_or(w.len(), |(i, _)| i);
                format!("{}{mark}{}", &w[..at], &w[at..])
            };
            t.split(' ').map(word).collect::<Vec<_>>().join(" ")
        }
    };
    let decomposed = |t: &str| {
        spelled(t, |c| {
            let i = "éèàùìòöüä".chars().position(|x| x == c)?;
            let base = "eeauiooua".chars().nth(i)?;
            let mark = ['\u{301}', '\u{300}', '\u{308}'][usize::from(i > 0) + usize::from(i > 5)];
            Some(format!("{base}{mark}"))
        })
    };
    let wide = |t: &str| {
        spelled(t, |c| {
            let code = u32::from(c) + 0xfee0;
            c.is_ascii_alphanumeric()
                .then(|| char::from_u32(code).unwrap().to_string())
        })
    };
    let bold = |t: &str| {
        spelled(t, |c| {
            let small = u32::from(c).checked_sub(0x61).filter(|i| *i < 26)?;
            char::from_u32(0x1d41a + small).map(String::from)
        })
    };
    let ligatures = |t: &str| t.replace("ffi", "ﬃ").replace("ff", "ﬀ").replace("fi", "ﬁ");
    type Form<'a> = Box<dyn Fn(&str) -> String + 'a>;
    let forms: Vec<(&str, Form)> = vec![
        ("as written", Box::new(|t| t.to_string())),
        ("a page", Box::new(page)),
        ("names", Box::new(|t| page(&named(t)))),
        ("decimal", Box::new(|t| page(&decimal(t)))),
        ("hexadecimal", Box::new(|t| page(&hex(t)))),
        ("no semicolon", Box::new(|t| page(&bare(t)))),
        ("names in JSON lines", Box::new(|t| line(page(&named(t))))),
        ("decimal in JSON lines", Box::new(|t| line(decimal(t)))),
        (
            "a feed: escaped twice",
            Box::new(|t| decimal(&page(&named(t)))),
        ),
        (
            "CDATA",
            Box::new(|t| format!("<d><![CDATA[{}]]></d>", named(t))),
        ),
        (
            "a comment between",
            Box::new(|t| named(t).replacen(' ', " <!-- a > b, <i>not</i> &amp; shown --> ", 2)),
        ),
        ("no-break spaces", Box::new(|t| t.replace(' ', "&nbsp;"))),
        ("soft hyphens", Box::new(split("&shy;"))),
        ("raw soft hyphens", Box::new(split("\u{ad}"))),
        ("zero-width spaces", Box::new(split("&#8203;"))),
        ("marks of direction", Box::new(split("\u{200e}"))),
        ("line breaks allowed", Box::new(split("<wbr>"))),
        ("a tag in each word", Box::new(split("<B class='x'>"))),
        (
            "a tag at each word",
            Box::new(|t| t.replace(' ', "</b> <b>")),
        ),
        ("lines", Box::new(|t| t.replace(' ', "<br/>"))),
        ("cells", Box::new(|t| t.replace(' ', "</td>\n<td>"))),
        ("accents apart", Box::new(decomposed)),
        (
            "no accents",
            Box::new(|t| decomposed(t).replace(['\u{300}', '\u{301}', '\u{308}'], "")),
        ),
        ("full width", Box::new(wide)),
        ("mathematical letters", Box::new(bold)),
        ("ligatures", Box::new(ligatures)),
    ];
    let d = Dir::new();
    for (form, write) in &forms {
        for text in [ITALIAN, GERMAN, ENGLISH, OFFICE, CODE] {
            // A tag or a comment in the middle of a comparison is none.
            if text == CODE && write("a<b") == "a<b" && write("x y").contains('<') {
                continue;
            }
            let (c, _) = d.overlap(text, &write(text));
            assert_eq!(c.measurements["contaminated_items"], 1.0, "{form}: {text}");
            assert_eq!(c.verdict, CheckVerdict::Inconclusive, "{form}");
            // The item in that form, and the corpus plain.
            let (c, _) = d.overlap(&write(text), text);
            assert_eq!(c.measurements["contaminated_items"], 1.0, "{form}: {text}");
        }
        for (item, corpus) in [(OTHER, write(ITALIAN)), (GERMAN, write(ENGLISH))] {
            let (c, _) = d.overlap(item, &corpus);
            assert_eq!(c.verdict, CheckVerdict::Pass, "{form}: {:?}", c.reasons);
        }
    }
}

// Beside the normal form the text counts as written: whatever was found
// before still is, also where the normal form takes something for a tag.
// @req(CP-78)
#[test]
fn what_was_found_as_written_still_is() {
    let d = Dir::new();
    let generic = "let m: Map<String, Vec<u8>> = parse(input) or return None for any other key";
    let markup = "Write <b class=\"big\">eacute</b> as &eacute; in the title of a page";
    for (item, corpus, found) in [
        (generic, format!("fn f() {{ {generic} }}"), true),
        (
            generic,
            generic.replace('<', "&lt;").replace('>', "&gt;"),
            true,
        ),
        (markup, markup.to_string(), true),
        (
            markup,
            markup.replace('&', "&amp;").replace('<', "&lt;"),
            true,
        ),
        (CODE, format!("<pre>{}</pre>", named(CODE)), true),
        // No reference and no tag, though it begins like one.
        (
            "R&D and AT&T cost x & y in the first year of all",
            "R&amp;D and AT&amp;T cost x &amp; y in the first year of all".into(),
            true,
        ),
        (
            "see a.example/?a=1&copy=2&region=eu&lang=it for the full list",
            "see a.example/?a=1&copy=2&region=eu&lang=it for the full list".into(),
            true,
        ),
        // A tag that never ends, and a comment that does not.
        (
            "one two three four five six seven <eight nine ten",
            "one two three four five six seven &lt;eight nine ten".into(),
            true,
        ),
        (
            "one two three four five six seven <!-- eight nine",
            "one two three four five six seven &lt;!-- eight nine".into(),
            true,
        ),
        // What the numbers and names do not stand for is no word either way.
        (
            "a b c d &#x110000; e f g h i j",
            "a b c d &#x110000; e f g h i j".into(),
            true,
        ),
        // Words in the markup alone are no copy.
        (ENGLISH, page("&eacute;").repeat(40), false),
        (
            GERMAN,
            format!("<a title=\"{ENGLISH}\">&uuml;ber</a>"),
            false,
        ),
    ] {
        let (c, _) = d.overlap(item, &corpus);
        let n = c.measurements["contaminated_items"];
        assert_eq!(n, f64::from(u8::from(found)), "{item} in {corpus}");
    }
}

/// The names of the characters from U+00C0 to U+00FF, as HTML 4 has them.
const LATIN: &str = "Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave uacute ucirc uuml yacute thorn yuml";

// A name that the table has not is a gap between words, so one missing letter
// would hide every copy in the language that uses it.
// @req(CP-78)
#[test]
fn every_latin_letter_of_html_has_its_name() {
    let d = Dir::new();
    let later = [
        ("OElig", 'Œ'),
        ("oelig", 'œ'),
        ("Scaron", 'Š'),
        ("scaron", 'š'),
        ("Yuml", 'Ÿ'),
        ("fnof", 'ƒ'),
    ];
    let of = |(i, name): (usize, &'static str)| (name, char::from_u32(0xc0 + i as u32).unwrap());
    let letters: Vec<(&str, char)> = LATIN.split(' ').enumerate().map(of).chain(later).collect();
    assert_eq!(letters.len(), 70);
    for (name, letter) in letters {
        // Two of them are signs and no letters.
        if !letter.is_alphabetic() {
            continue;
        }
        let item = format!("one two t{letter}st three four five six seven");
        for form in [format!("&{name};"), format!("&#{};", u32::from(letter))] {
            let (c, _) = d.overlap(&item, &item.replace(letter, &form));
            assert_eq!(c.measurements["contaminated_items"], 1.0, "{form}");
            let (c, _) = d.overlap(&item, &item.replace(letter, &form.replace('&', "& ")));
            assert_eq!(c.measurements["contaminated_items"], 0.0, "{form}");
        }
    }
}

// Other alphabets, and the letters that the later names have.
// @req(CP-78)
#[test]
fn letters_are_the_same_in_every_alphabet() {
    let d = Dir::new();
    let polish = "Zażółć gęślą jaźń, a potem źle śpiący łoś zjadł ćmę w ogródku";
    let greek = "Η Αθήνα είναι η πρωτεύουσα της Ελλάδας και μία από τις παλαιότερες πόλεις";
    let russian = "Ёж и чайка ещё не знают, какой район нашёл твой старший брат зимой";
    let french = "Un œuf très cher fut acheté près du cœur de l'île où naît le garçon";
    for (item, corpus) in [
        (
            polish,
            "Za&zdot;&oacute;&lstrok;&cacute; g&eogon;&sacute;l&aogon; ja&zacute;&nacute;, a potem &zacute;le &sacute;pi&aogon;cy &lstrok;o&sacute; zjad&lstrok; &cacute;m&eogon; w ogr&oacute;dku",
        ),
        (
            greek,
            "&Eta; &Alpha;&theta;ή&nu;&alpha; &epsilon;ί&nu;&alpha;&iota; &eta; &pi;&rho;&omega;&tau;&epsilon;ύ&omicron;&upsilon;&sigma;&alpha; &tau;&eta;&sigmaf; &Epsilon;&lambda;&lambda;ά&delta;&alpha;&sigmaf; &kappa;&alpha;&iota; &mu;ί&alpha;",
        ),
        (
            greek,
            "Η ΑΘΗΝΑ ΕΙΝΑΙ Η ΠΡΩΤΕΥΟΥΣΑ ΤΗΣ ΕΛΛΑΔΑΣ ΚΑΙ ΜΙΑ ΑΠΟ ΤΙΣ ΠΑΛΑΙΟΤΕΡΕΣ ΠΟΛΕΙΣ",
        ),
        (
            russian,
            "Е\u{308}ж и чаи\u{306}ка еще не знают, какои\u{306} раи\u{306}он нашел",
        ),
        (
            french,
            "Un &oelig;uf tr&egrave;s cher fut achet&eacute; pr&egrave;s du c&oelig;ur de l&#146;&icirc;le o&ugrave; na&icirc;t le gar&ccedil;on",
        ),
        (
            "한국 의 수도 는 서울 이고 가장 큰 도시 이다",
            "한국 의 수도 는 서울 이고 가장 큰",
        ),
        (
            "ガラス の コップ が テーブル から 床 に 落ちた",
            "ｶﾞﾗｽ の ｺｯﾌﾟ か\u{3099} ﾃｰﾌﾞﾙ から 床 に 落ちた",
        ),
    ] {
        let (c, _) = d.overlap(item, corpus);
        assert_eq!(
            c.measurements["contaminated_items"], 1.0,
            "{item}: {corpus}"
        );
        let (c, _) = d.overlap(ITALIAN, corpus);
        assert_eq!(c.verdict, CheckVerdict::Pass, "{corpus}: {:?}", c.reasons);
    }
}

// `<p>` and `&egrave;` count as words of a question, so it was long enough to
// be compared with its markup, and only so: thirty short questions that were
// all in the corpus as plain text passed with a note. All that is left of the
// question is looked for now. Found, it is too short to tell; else it is new.
// @req(CP-78)
#[test]
fn a_question_that_is_short_apart_from_its_markup_is_looked_for_as_a_whole() {
    let d = Dir::new();
    let other = "Nothing of all this is in here, whoever looks for it and however long";
    let alone = "1 item(s) ask in fewer than two words apart from markup: only a copy with the same markup is seen";
    let link = "What does <a href=\"a.example/x\" target=\"_blank\" rel=\"noopener\"> do?";
    let spelled = "What does &lt;a href=&quot;x&quot; target=&quot;_blank&quot;&gt; do?";
    let coffee = "<p>Qual &egrave; il caff&egrave; pi&ugrave; caro?</p>";
    let planet = "<p>Which <b>planet</b> is the largest?</p>";
    // What the corpus has, whether that is too short to tell, and whether
    // there is a note.
    for (item, corpus, short, note) in [
        (coffee, other, false, false),
        (link, other, false, false),
        (spelled, other, false, false),
        (planet, other, false, false),
        // Not all of it, not in a row, not in this order.
        (
            planet,
            "Which planet is the smallest? The largest?",
            false,
            false,
        ),
        (planet, "Which is the largest planet?", false, false),
        // As plain text, with other markup, and within a longer text.
        (planet, "which planet is the largest", true, false),
        (
            planet,
            "So: Which <i>planet</i> is <u>the</u> largest? Jupiter",
            true,
            false,
        ),
        (
            coffee,
            "Dimmi, qual è il caffè più caro? Quello",
            true,
            false,
        ),
        (coffee, "Qual e il caffe piu caro", true, false),
        (coffee, "Qual &#232; il caff&#xe8; più caro?", true, false),
        (link, "And what does <a> do?", true, false),
        // Short with its markup, too: too short whatever the corpus has.
        ("Qual è il caffè più caro?", other, true, false),
        ("<p>Che ora &egrave;?</p>", other, true, false),
        // Long without it.
        (
            "<p>Qual &egrave; il caff&egrave; pi&ugrave; caro in citt&agrave;, oggi?</p>",
            other,
            false,
            false,
        ),
        (
            "What is the type of Vec<u8> in the first line?",
            other,
            false,
            false,
        ),
        // One word is in every corpus, and none is nowhere.
        (
            "<p class=\"a b c\"><b>Nothing</b></p><br><br>",
            other,
            false,
            true,
        ),
        (
            "<img src=\"a.example/a/b/c/d.png\" width=\"3\">",
            other,
            false,
            true,
        ),
        (
            "<p class=\"a b c\"><b>Nothing</b> new</p><br><br>",
            other,
            false,
            false,
        ),
    ] {
        let (c, r) = d.overlap(item, corpus);
        let short_items = f64::from(u8::from(short));
        assert_eq!(
            c.measurements["items_shorter_than_ngram"], short_items,
            "{item} | {corpus}"
        );
        assert_eq!(
            c.measurements["contaminated_items"], 0.0,
            "{item} | {corpus}"
        );
        assert_eq!(c.verdict == CheckVerdict::Pass, !short, "{item} | {corpus}");
        assert_eq!(
            c.verdict == CheckVerdict::Inconclusive,
            short,
            "{item} | {corpus}"
        );
        let limits = r.limitations.join("\n");
        assert_eq!(limits.contains(alone), note, "{item}: {limits}");
        // With the same markup it is found, whatever its length without.
        if item.len() > 30 {
            let (c, _) = d.overlap(item, &format!("so {item} it"));
            assert_eq!(c.measurements["contaminated_items"], 1.0, "{item}");
        }
    }
    let (c, _) = d.overlap(planet, "Which planet is the largest?");
    let said = "1 item(s) have fewer than 8 words apart from markup, and a corpus has them all in a row: too short to tell";
    assert!(
        c.reasons.iter().any(|r| r.contains(said)),
        "{:?}",
        c.reasons
    );
}

// The same for a whole set, for a set in which a longer item has the words of a
// short one, and for a `--ngram` that no text reaches.
// @req(CP-78)
#[test]
fn a_set_of_short_questions_with_markup_is_no_new_one() {
    let d = Dir::new();
    let check = |items: &[String], corpus: &str, ngram: usize, max_overlap: f64| {
        let lines = items.iter().enumerate();
        let lines = lines.map(|(i, q)| json!({"id": i, "input": q, "expected": "A"}).to_string());
        d.write("ds.jsonl", lines.collect::<Vec<_>>().join("\n"))
            .write("corpus.txt", corpus);
        let options = dataset::DatasetCheckOptions {
            corpora: vec![d.path("corpus.txt")],
            ngram,
            max_overlap,
            ..Default::default()
        };
        let r = dataset::check_dataset(&d.path("ds.jsonl"), None, &options).unwrap();
        let c = r
            .checks
            .into_iter()
            .find(|c| c.id == "dataset.contamination")
            .unwrap();
        let of = |name: &str| c.measurements[name];
        (
            c.verdict,
            of("items_shorter_than_ngram"),
            of("contaminated_items"),
        )
    };
    let of_what = [
        "planet", "ocean", "river", "desert", "mountain", "country", "island", "lake", "city",
        "volcano",
    ];
    let marked = of_what.map(|w| format!("<p>Which <b>{w}</b> is the largest?</p>"));
    let plain = of_what.map(|w| format!("Which {w} is the largest? A"));
    let (pass, unsure) = (CheckVerdict::Pass, CheckVerdict::Inconclusive);
    assert_eq!(
        check(&marked, &plain.join("\n"), 8, 0.01),
        (unsure, 10.0, 0.0)
    );
    assert_eq!(
        check(&marked, &plain[..1].join("\n"), 8, 0.01),
        (unsure, 1.0, 0.0)
    );
    // As many as --max-overlap allows.
    assert_eq!(
        check(&marked, &plain[..1].join("\n"), 8, 0.1),
        (pass, 1.0, 0.0)
    );
    assert_eq!(
        check(&marked, "Which town is the largest?", 8, 0.01),
        (pass, 0.0, 0.0)
    );
    // The way out that the reason names: they are copies, then.
    assert_eq!(
        check(&marked, &plain.join("\n"), 5, 0.01),
        (unsure, 0.0, 10.0)
    );
    // No text has so many words, but some have as many as is looked for.
    let long = "word ".repeat(50);
    let tags = [format!(
        "<p>Which planet is the largest?</p>{}",
        "<br>".repeat(60)
    )];
    assert_eq!(
        check(&tags, &format!("{} {long}", plain[0]), 60, 0.01),
        (unsure, 1.0, 0.0)
    );
    assert_eq!(check(&tags, &plain[0], 60, 0.01), (unsure, 1.0, 0.0));
    assert_eq!(check(&tags, &long, 60, 0.01), (pass, 0.0, 0.0));
    // A longer item with those words is no copy because of them.
    let longer =
        "Tell us which planet is the largest and why nobody has ever been there".to_string();
    let both = [marked[0].clone(), longer.clone()];
    assert_eq!(check(&both, &plain[0], 8, 0.5), (pass, 1.0, 0.0));
    let both = [longer, marked[0].clone()];
    assert_eq!(check(&both, &plain[0], 8, 0.5), (pass, 1.0, 0.0));
}

// A name that only begins like that of a tag within a word glued two words.
// @req(CP-78)
#[test]
fn a_tag_is_known_by_its_whole_name() {
    let d = Dir::new();
    let plain = "one two three four five six seven eight nine ten";
    for (mark, ends) in [
        ("<b-col>", true),
        ("</b-col><b-col class=\"x\">", true),
        ("<a:t>", true),
        ("<i.x>", true),
        ("<td>", true),
        ("<b>", false),
        ("<b/>", false),
        ("</B >", false),
        ("<a\nhref=\"x\">", false),
    ] {
        let between = plain.replace(' ', mark);
        let within = plain.replace("e", &format!("e{mark}"));
        assert_eq!(
            d.overlap(plain, &between).0.measurements["contaminated_items"] > 0.0,
            ends,
            "{mark}"
        );
        assert_eq!(
            d.overlap(plain, &within).0.measurements["contaminated_items"] > 0.0,
            !ends,
            "{mark}"
        );
    }
}

// A copy that is one only once markup is undone looked like one as written:
// nobody who searched the corpus for the text would find it.
// @req(CP-78)
#[test]
fn a_match_in_the_normal_form_only_is_said_to_be_one() {
    let d = Dir::new();
    for (item, corpus, normal) in [
        (ITALIAN, page(&named(ITALIAN)), true),
        (&named(ITALIAN), ITALIAN.to_string(), true),
        (&named(ITALIAN), named(ITALIAN), false),
        (ITALIAN, format!("{}\n{ITALIAN}", named(ITALIAN)), false),
        (ITALIAN, ITALIAN.to_uppercase(), false),
        // JSON escapes are read before anything is compared.
        (OFFICE, json!({"text": OFFICE}).to_string(), false),
    ] {
        let (c, _) = d.overlap(item, &corpus);
        assert_eq!(
            c.measurements["contaminated_items"], 1.0,
            "{item}: {corpus}"
        );
        let said = c
            .reasons
            .iter()
            .any(|r| r.contains("1 of the 1 overlapping item(s) match only once"));
        assert_eq!(said, normal, "{item}: {:?}", c.reasons);
    }
}

// A run of words longer than any text took as many steps as it had words.
// @req(CP-78)
#[test]
fn a_run_longer_than_the_text_ends_at_once() {
    let d = Dir::new();
    d.overlap(ITALIAN, ITALIAN);
    let start = Instant::now();
    for n in ["10000000000", "18446744073709551615"] {
        let args = [
            "eval",
            "dataset",
            "--dataset",
            "ds.jsonl",
            "--against",
            "corpus.txt",
            "--ngram",
            n,
        ];
        let (code, out) = d.run(&args);
        assert!(code == 3 && out.contains("could not be checked"), "{out}");
    }
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    // Control: exactly as long as the text is still one run.
    let words = ENGLISH
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .count();
    for (n, found) in [(words, 1.0), (words + 1, 0.0)] {
        let options = dataset::DatasetCheckOptions {
            corpora: vec![d.path("corpus.txt")],
            ngram: n,
            ..Default::default()
        };
        d.overlap(ENGLISH, ENGLISH);
        let r = dataset::check_dataset(&d.path("ds.jsonl"), None, &options).unwrap();
        let c = r
            .checks
            .iter()
            .find(|c| c.id == "dataset.contamination")
            .unwrap();
        assert_eq!(
            c.measurements["contaminated_items"], found,
            "{n} of {words}"
        );
    }
}

// The forms that are not read are named where the result is.
// @req(CP-78)
#[test]
fn the_report_names_the_encodings_that_it_does_not_read() {
    let d = Dir::new();
    let (_, r) = d.overlap(ITALIAN, OTHER);
    for open in [
        "percent-encoding",
        "JSON within",
        "quoted-printable",
        "LaTeX",
        "hyphenated",
    ] {
        assert!(
            r.limitations[0].contains(open),
            "{open}: {:?}",
            r.limitations
        );
    }
    let none = dataset::DatasetCheckOptions::default();
    let r = dataset::check_dataset(&d.path("ds.jsonl"), None, &none).unwrap();
    assert!(!r.limitations[0].contains("LaTeX"), "{:?}", r.limitations);
}

// Text that begins like markup over and over, and an n-gram as long as the
// text: each pass looks at a character once.
// @req(CP-78)
#[test]
fn the_check_grows_with_the_corpus_and_not_with_its_square() {
    let d = Dir::new();
    let time = |corpus: &str| {
        let start = Instant::now();
        assert_eq!(d.overlap(ITALIAN, corpus).0.verdict, CheckVerdict::Pass);
        start.elapsed()
    };
    for unit in [
        "<a ",
        "<!-- ",
        "&",
        "&#",
        "<![CDATA[",
        "&eacute;",
        "<b>x</b> ",
        "&amp;amp;",
    ] {
        let once = time(&format!("word {}", unit.repeat(40_000)));
        let more = time(&format!("word {}", unit.repeat(320_000)));
        assert!(
            more < once * 24 + Duration::from_millis(400),
            "{unit}: {once:?}, eight times as much {more:?}"
        );
    }
}

/// The probabilities of 0 to `n` of `n` when each has `p`.
fn binomial(n: usize, p: f64) -> Vec<f64> {
    let mut all = vec![0.0; n + 1];
    // From the likeliest one outwards, then divided by the sum.
    let top = ((n as f64 + 1.0) * p).floor().min(n as f64) as usize;
    all[top] = 1.0;
    let odds = p / (1.0 - p);
    for k in top..n {
        all[k + 1] = all[k] * (n - k) as f64 / (k + 1) as f64 * odds;
    }
    for k in (0..top).rev() {
        all[k] = all[k + 1] * (k + 1) as f64 / (n - k) as f64 / odds;
    }
    let sum: f64 = all.iter().sum();
    all.iter().map(|x| x / sum).collect()
}

/// What `eval compare` says of `b` and `c` discordant pairs, by its rule:
/// whether the drop is within the margin, or beyond it.
fn decided(b: usize, c: usize, n: usize, level: f64, margin: f64, passes: bool) -> bool {
    let error = (1.0 - level) / 2.0;
    if passes {
        stats::paired_difference_p(b, c, n, -margin) <= error
    } else {
        stats::paired_difference_p(c, b, n, margin) <= error
    }
}

// The percentile bootstrap passed a drop as large as the margin in 3 to 6 of
// 100 cases where 2.5 were stated, and far more often at high levels. This
// adds up every outcome of the comparison instead of sampling some.
//
// The method is not proved to keep the rate, as it estimates how often the
// models differ. From 30 items on, at levels from 80% to 99.99% and margins up
// to 0.2, a wrong pass stays below it, also where only 0 to 15 items differ. A
// wrong fail, or a wrong pass where an improvement is demanded, is above it by
// up to 8% where the drop is a few items (0.027 for 0.025): the last sizes here
// are the worst of all from 30 to 330 and of every third one up to 1,000. 9% is
// the tolerance. Smaller sets can be further above it, on both sides.
// @req(CP-78)
#[test]
fn a_drop_as_large_as_the_margin_passes_no_more_often_than_stated() {
    let mut worst = [(0.0, String::new()), (0.0, String::new())];
    let sizes = [50, 100, 200, 500, 1000];
    let sizes = sizes.map(|n| (n, &[0.01, 0.02, 0.05, 0.10][..]));
    let few = [
        (45, &[0.2][..]),
        (117, &[0.2]),
        (126, &[0.05]),
        (209, &[0.03]),
        (249, &[0.025]),
        (250, &[0.025]),
        (414, &[0.015]),
    ];
    for (n, margins) in sizes.into_iter().chain(few) {
        for &margin in margins {
            for level in [0.90, 0.95, 0.99, 0.999, 0.9999] {
                for passes in [true, false] {
                    // For each number of wins, up to how many losses pass, or
                    // from how many on it is a failure: it only grows.
                    let mut edge = Vec::new();
                    let mut b = 0;
                    let most = (0.3 * n as f64) as usize;
                    for c in 0..=most {
                        while b + c <= n && decided(b, c, n, level, margin, passes) == passes {
                            b += 1;
                        }
                        edge.push(b);
                    }
                    for wins in [0.0, 0.001, 0.002, 0.004, 0.007, 0.01, 0.02, 0.05, 0.2] {
                        let mut wrong = 0.0;
                        for (c, chance) in binomial(n, wins).iter().enumerate() {
                            if c > most || *chance < 1e-14 {
                                continue;
                            }
                            let losses = binomial(n - c, (wins + margin) / (1.0 - wins));
                            let edge = edge[c].min(losses.len());
                            let of = if passes {
                                &losses[..edge]
                            } else {
                                &losses[edge..]
                            };
                            wrong += chance * of.iter().sum::<f64>();
                        }
                        let stated = (1.0 - level) / 2.0;
                        let side = &mut worst[usize::from(passes)];
                        if wrong / stated > side.0 {
                            *side = (
                                wrong / stated,
                                format!("n={n} margin={margin} level={level} wins={wins}"),
                            );
                        }
                    }
                }
            }
        }
    }
    for ((share, at), most) in worst.iter().zip([1.09, 1.0]) {
        assert!(*share <= most, "{share} of the stated rate: {at}");
        // Nor is it so careful that nothing passes.
        assert!(*share > 0.9, "{share} of the stated rate: {at}");
    }
}

// Below ten items that differ there was another interval, so that one more loss
// made a PASS of an INCONCLUSIVE one. Now it can only make a verdict worse.
// @req(CP-78)
#[test]
fn one_more_loss_never_makes_a_better_verdict() {
    let d = Dir::new();
    let verdict = |n: usize, b: usize, c: usize, drop: f64, options: model::CompareOptions| {
        compared(&d, n, b, c);
        let of = |f: &str| model::load_predictions(&d.path(f)).unwrap();
        let set = model::load_dataset(&d.path("d.jsonl")).unwrap();
        let options = model::CompareOptions {
            max_regression: Some(drop),
            ..options
        };
        let info = model_info();
        let r = model::compare_models(&info, &set, &of("c.jsonl"), &of("b.jsonl"), "b", &options);
        let e = r.checks[0].estimate.clone().unwrap();
        (r.checks[0].verdict, e.method)
    };
    for (n, drop, level) in [
        (200, 0.05, 0.95),
        (100, 0.1, 0.9),
        (400, 0.02, 0.99),
        (60, 0.0, 0.8),
    ] {
        for c in [0, 1, 4, 9, 15] {
            let options = model::CompareOptions {
                confidence: level,
                ..Default::default()
            };
            let of = |b| verdict(n, b, c, drop, options.clone());
            let all: Vec<_> = (0..40).map(of).collect();
            let rank = |v: CheckVerdict| match v {
                CheckVerdict::Pass => 0,
                CheckVerdict::Inconclusive => 1,
                _ => 2,
            };
            assert!(
                all.is_sorted_by_key(|v| rank(v.0)),
                "{n} {drop} {level} {c}: {all:?}"
            );
            assert!(
                all.iter()
                    .all(|v| v.1 == "exact-paired-restricted-estimate")
            );
            // Control: they are not all the same.
            assert_ne!(all[0].0, all[39].0, "{n} {drop} {level} {c}");
        }
    }
    // The case of the review, and the wider interval for who asks for it.
    let of = |b, min_discordant| {
        let options = model::CompareOptions {
            min_discordant,
            ..Default::default()
        };
        verdict(200, b, 4, 0.05, options)
    };
    assert_eq!(
        (of(5, 0).0, of(6, 0).0),
        (CheckVerdict::Pass, CheckVerdict::Pass)
    );
    let (asked, method) = of(5, 10);
    assert_eq!(asked, CheckVerdict::Inconclusive);
    assert_eq!(method, "exact-paired-clopper-pearson");
}

// The interval says the same as the test it is made of, is the same from both
// sides, grows with the level without an end, and holds the measured value.
// @req(CP-78)
#[test]
fn the_interval_of_a_paired_difference_is_that_of_its_test() {
    for (b, c, n) in [
        (10, 0, 400),
        (0, 0, 60),
        (25, 25, 50),
        (50, 0, 50),
        (40, 12, 300),
        (300, 290, 9000),
    ] {
        let mut width = 0.0;
        for level in [0.8, 0.95, 0.9998, 0.999_999, 1.0 - 1e-10] {
            let (delta, lo, hi) = stats::paired_difference_interval(b, c, n, level);
            assert_eq!(delta, (c as f64 - b as f64) / n as f64);
            assert!(
                (-1.0..=delta).contains(&lo) && (delta..=1.0).contains(&hi),
                "{lo} {hi}"
            );
            assert!(hi - lo > width, "{b} {c} {n} at {level}: {lo} {hi}");
            width = hi - lo;
            let (_, other_lo, other_hi) = stats::paired_difference_interval(c, b, n, level);
            assert_eq!((lo, hi), (-other_hi, -other_lo));
            for step in 1..40 {
                let margin = f64::from(step) / 40.0;
                let error = (1.0 - level) / 2.0;
                let passes = stats::paired_difference_p(b, c, n, -margin) <= error;
                if (lo + margin).abs() > 1e-8 {
                    assert_eq!(lo >= -margin, passes, "{b} {c} {n} {level} {margin}");
                }
            }
        }
    }
    // Two values that others can check: all of 20 pairs lost, a difference of
    // -1 has the lower bound -1; and without wins the test of 0 is that of
    // McNemar, one side: 0.5^10 for ten losses.
    assert_eq!(stats::paired_difference_interval(20, 0, 20, 0.95).1, -1.0);
    let p = stats::paired_difference_p(0, 10, 10, 0.0);
    assert!((p - 0.5_f64.powi(10)).abs() < 1e-12, "{p}");
    for (b, c, n, level) in [
        (1, 1, 0, 0.95),
        (3, 3, 5, 0.95),
        (1, 1, 10, 1.0),
        (1, 1, 10, f64::NAN),
    ] {
        let (_, lo, hi) = stats::paired_difference_interval(b, c, n, level);
        assert!(lo.is_nan() && hi.is_nan(), "{b} {c} {n} {level}");
    }
}

fn model_info() -> model::ModelInfo {
    model::ModelInfo {
        name: "m".into(),
        version: None,
        digest: None,
        task: "t".into(),
        split: None,
        provider: None,
        location: None,
    }
}

/// Files with `n` items: the candidate is wrong on the first `b`, the
/// baseline on the next `c`.
fn compared(d: &Dir, n: usize, b: usize, c: usize) {
    let (mut set, mut cand, mut base) = (String::new(), String::new(), String::new());
    for i in 0..n {
        let wrong = |w: bool| if w { "x" } else { "1" };
        set += &format!("{}\n", json!({"id": i, "input": "q", "expected": "1"}));
        cand += &format!("{}\n", json!({"id": i, "output": wrong(i < b)}));
        base += &format!(
            "{}\n",
            json!({"id": i, "output": wrong((b..b + c).contains(&i))})
        );
    }
    d.write("d.jsonl", set)
        .write("c.jsonl", cand)
        .write("b.jsonl", base);
}

const COMPARE: &[&str] = &[
    "eval",
    "compare",
    "--model",
    "m",
    "--task",
    "t",
    "--dataset",
    "d.jsonl",
    "--predictions",
    "c.jsonl",
    "--output",
    "o.json",
    "--baseline",
];

// (1 - 0.95) / 2 is 0.025000000000000022, so a comparison at 95% was not
// enough for `family_alpha = 0.025`, which is what it has. Nor was one at
// 99.9999% for 0.0000005: 1 - 0.999999 is off by the rounding of 0.999999.
// @req(CP-78)
#[test]
fn a_level_that_is_reached_exactly_is_reached() {
    let d = Dir::new();
    compared(&d, 200, 10, 0);
    for (level, how, alpha, code) in [
        ("0.95", "holm", "0.025", 0),
        ("0.95", "by", "0.025", 0),
        ("0.99", "holm", "0.005", 0),
        ("0.9", "holm", "0.05", 0),
        // The nearer to 1 a level is, the more its rounding is of the rest.
        ("0.999", "holm", "0.0005", 0),
        ("0.99999", "holm", "0.000005", 0),
        ("0.999999", "holm", "0.0000005", 0),
        ("0.999999", "by", "0.0000005", 0),
        ("0.99999999", "holm", "0.000000005", 0),
        // Truly larger, if only by a little.
        ("0.94999999", "holm", "0.025", 3),
        ("0.95", "by", "0.02499999", 3),
        ("0.95", "holm", "0.0249999999", 3),
        ("0.999999", "holm", "0.0000004999", 3),
        ("0.999999", "holm", "0.0000004999999", 3),
        ("0.99999899", "by", "0.0000005", 3),
        ("0.99999999", "holm", "0.00000000499", 3),
    ] {
        d.run(&[COMPARE, &["b.jsonl", "--confidence", level]].concat());
        d.write("p.toml", format!("[policy]\nschema_version = \"2\"\nname = \"p\"\nmultiplicity = \"{how}\"\nfamily_alpha = {alpha}\n[[rules]]\nid = \"r\"\nchecks = \"model.*\"\nmetric = \"delta_exact_match\"\nmin = -0.2\n"));
        let args = [
            "gate",
            "--policy",
            "p.toml",
            "--report",
            "o.json",
            "--decision-out",
            "g.json",
        ];
        let (got, out) = d.run(&args);
        assert_eq!(got == 0, code == 0, "{level} {how} {alpha}: {out}");
    }
}

// The level that a report states was not that of its interval: 10,000
// resamples say nothing about one in a million, the verdict changed with the
// seed, and a policy that corrects for many comparisons took it.
// @req(CP-78)
#[test]
fn a_comparison_states_the_level_that_it_has() {
    let d = Dir::new();
    for (n, b, c, margin, level, verdict) in [
        // Passed by the bootstrap, whose bound was too near.
        (200, 12, 0, "0.1", "0.95", "inconclusive"),
        (500, 16, 0, "0.05", "0.95", "inconclusive"),
        (1000, 30, 20, "0.05", "0.9999999", "inconclusive"),
        // Controls: clear ones on both sides, and the same at a usual level.
        (200, 10, 0, "0.1", "0.95", "pass"),
        (1000, 30, 20, "0.05", "0.95", "pass"),
        (1000, 90, 10, "0.05", "0.95", "fail"),
    ] {
        compared(&d, n, b, c);
        let of = |seed: &[&str]| {
            let more = ["b.jsonl", "--max-regression", margin, "--confidence", level];
            let (_, out) = d.run(&[COMPARE, &more, seed].concat());
            (d.json("o.json")["checks"][0].clone(), out)
        };
        let (check, out) = of(&[]);
        assert_eq!(
            check["verdict"], verdict,
            "{n} {b} {c} {margin} {level}: {out}"
        );
        let e = &check["estimate"];
        assert_eq!(e["method"], "exact-paired-restricted-estimate", "{e}");
        assert!(!out.contains("--seed has no effect"), "{out}");
        let (again, out) = of(&["--seed", "7"]);
        assert_eq!(again, check);
        assert!(out.contains("--seed has no effect"), "{out}");
        // The level is there as it is: 0.9999999 was "at 100%".
        let stated: f64 = level.parse::<f64>().unwrap() * 100.0;
        let stated = format!("at {}%", (stated * 1e6).round() / 1e6);
        assert!(check["reasons"].to_string().contains(&stated), "{check}");
    }
}

// The mean over trials has no exact interval of its own, so the bootstrap
// stays where its resamples say something. Above that the exact interval of
// whole items is there instead, and the report says so.
// @req(CP-78)
#[test]
fn trials_at_a_level_that_no_resample_reaches_have_an_exact_interval() {
    let d = Dir::new();
    compared(&d, 300, 30, 25);
    let trials = |level: f64, seed: u64| {
        let info = model_info();
        let set = model::load_dataset(&d.path("d.jsonl")).unwrap();
        let of = |f: &str| model::load_predictions(&d.path(f)).unwrap();
        let options = model::TrialOptions {
            confidence: level,
            seed,
            ..Default::default()
        };
        let r = model::evaluate_trials(&info, &set, &[of("c.jsonl"), of("b.jsonl")], &options);
        let said = r.checks[0].reasons.join("\n");
        (r.checks[0].estimate.clone().unwrap(), said)
    };
    for (level, exact) in [
        (0.95, false),
        (0.995, false),
        (0.999, true),
        (0.999_999, true),
    ] {
        let (e, said) = trials(level, 1);
        assert_eq!(
            e.method == "clopper-pearson-of-items+wilson",
            exact,
            "{level}: {}",
            e.method
        );
        assert_eq!(said.contains("cannot resolve"), exact, "{level}: {said}");
        let (lo, hi) = stats::wilson_interval_of(e.value, e.n, level);
        assert!(e.lower <= lo && e.upper >= hi, "{level}: {e:?}");
        if exact {
            assert_eq!(
                (e.lower, e.upper),
                (trials(level, 2).0.lower, trials(level, 2).0.upper)
            );
            // 272 of 300 and a half: from the whole ones on both sides.
            let least = stats::clopper_pearson_interval(272, 300, level).0;
            assert!(e.lower <= least, "{level}: {e:?}");
        }
    }
    // Asked for more than it has, the function itself gives none.
    let values: Vec<f64> = (0..50).map(|i| f64::from(i % 2)).collect();
    assert!(
        stats::bootstrap_mean_interval(&values, 0.9999, 1000, 1)
            .0
            .is_nan()
    );
    assert!(stats::bootstrap_mean_interval(&values, 0.95, 1000, 1).0 < 0.5);
}

// A report of an earlier release keeps its interval and its method, and what
// reads it does not compute them again.
// @req(CP-78)
#[test]
fn an_interval_of_an_earlier_release_is_read_as_it_is() {
    let d = Dir::new();
    compared(&d, 200, 12, 0);
    d.run(&[COMPARE, &["b.jsonl", "--max-regression", "0.1"]].concat());
    let mut r = d.json("o.json");
    r["verdict"] = json!("pass");
    r["checks"][0]["verdict"] = json!("pass");
    r["checks"][0]["estimate"]["method"] = json!("paired-bootstrap-percentile");
    r["checks"][0]["estimate"]["lower"] = json!(-0.095);
    let policy = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"model.*\"\nmetric = \"delta_exact_match\"\nmin = -0.1\n";
    d.write("old.json", r.to_string()).write("p.toml", policy);
    let gate = |report: &str| {
        let args = [
            "gate",
            "--policy",
            "p.toml",
            "--report",
            report,
            "--decision-out",
            "g.json",
        ];
        d.run(&args)
    };
    let (code, out) = gate("old.json");
    assert_eq!(code, 0, "{out}");
    let decision = serde_json::from_value::<Decision>(d.json("g.json")).unwrap();
    assert!(decision.verify(None).unwrap());
    // Control: the interval that is computed now does not reach the bound.
    assert_ne!(gate("o.json").0, 0);
}

// "at 100%" stood for every level from 99.5% on.
// @req(CP-78)
#[test]
fn a_level_is_written_as_it_is() {
    let d = Dir::new();
    compared(&d, 100, 20, 0);
    for (level, text) in [("0.95", "95%"), ("0.995", "99.5%"), ("0.9999", "99.99%")] {
        let base = [
            "eval",
            "model",
            "--model",
            "m",
            "--task",
            "t",
            "--dataset",
            "d.jsonl",
        ];
        let more = [
            "--predictions",
            "c.jsonl",
            "--output",
            "m.json",
            "--confidence",
            level,
        ];
        let bound = ["--min-score", "0.3", "--min-samples", "10"];
        d.run(&[&base[..], &more, &bound].concat());
        let r = d.json("m.json");
        assert!(
            r["checks"][0]["reasons"]
                .to_string()
                .contains(&format!("at {text}")),
            "{r}"
        );
        let report: AcceptanceReport = serde_json::from_value(r).unwrap();
        let options = monitor::MonitorOptions {
            confidence: level.parse().unwrap(),
            look: Some(2),
            ..Default::default()
        };
        let m = monitor::monitor(&report, &report, "a", "b", &options).report;
        let said = m.checks[0].reasons.join("\n");
        assert!(said.contains(&format!("keeps {text} overall")), "{said}");
    }
}

fn software(d: &Dir, file: &str, passed: usize, at: &str) {
    let checks: Vec<Value> = (0..10)
        .map(|i| {
            let verdict = if i < passed { "pass" } else { "inconclusive" };
            json!({"id": format!("m.{i}"), "title": "t", "kind": "observed", "verdict": verdict})
        })
        .collect();
    let verdict = if passed == 10 { "pass" } else { "inconclusive" };
    let r = json!({
        "schema_version": "1.0", "tool_version": "1.0.0",
        "generated_at": format!("2026-12-22T0{at}:00:00Z"),
        "subject": {"kind": "software", "name": "svc"}, "verdict": verdict, "checks": checks,
    });
    d.write(file, r.to_string());
}

fn in_log(d: &Dir, reports: &[&str]) {
    let policy = "[policy]\nname = \"p\"\n[[rules]]\nid = \"r\"\nchecks = \"m.0\"\n";
    d.write("p.toml", policy);
    let mut args = vec!["gate", "--policy", "p.toml", "--log", "a.jsonl"];
    args.extend(reports.iter().flat_map(|r| ["--report", r]));
    let (code, out) = d.run(&args);
    assert_eq!(code, 0, "{out}");
}

// A newer and worse report that no decision cites came before the older one
// that was gated, so the change was "+100 pp" and the trend went up.
// @req(CP-78)
#[test]
fn trend_and_change_are_those_of_the_reports_that_have_a_place() {
    let d = Dir::new();
    d.write("repos.txt", "svc r\n");
    let of = |anchored: bool| {
        let options = fleet::FleetOptions {
            log: anchored.then(|| d.path("a.jsonl")),
            evidence_key: None,
        };
        let f = fleet::fleet_report_with(&d.path("repos.txt"), &options).unwrap();
        (f.repositories[0].clone(), fleet::render_markdown(&f))
    };
    software(&d, "r/1.json", 9, "1");
    in_log(&d, &["r/1.json"]);
    software(&d, "r/2.json", 1, "2");
    let (r, text) = of(true);
    assert_eq!(
        (r.trend.len(), r.pass_rate_change, r.unanchored),
        (1, None, 1)
    );
    assert_eq!(r.history.len(), 2, "both are still listed");
    assert!(text.contains("| `?` (1 not anchored) |"), "{text}");
    assert!(text.contains("Not anchored: no logged decision"), "{text}");
    // Two with a place, whatever is between them.
    software(&d, "r/3.json", 10, "3");
    in_log(&d, &["r/3.json"]);
    let (r, text) = of(true);
    let change = r.pass_rate_change.unwrap();
    assert!((change - 0.1).abs() < 1e-9 && r.unanchored == 1, "{change}");
    assert!(text.contains("| `?P` (1 not anchored) |"), "{text}");
    // Controls: without a log all of them count, by their own time; and with
    // all of them gated nothing is said.
    let (r, text) = of(false);
    assert_eq!((r.trend.len(), r.unanchored), (3, 0));
    assert!((r.pass_rate_change.unwrap() - 0.9).abs() < 1e-9);
    assert!(
        !text.contains("not anchored") && !text.contains("Not anchored"),
        "{text}"
    );
    std::fs::remove_file(d.path("r/2.json")).unwrap();
    assert!(!of(true).1.contains("ot anchored"));
    // One that says that it is newer is named, whether or not it is.
    let newer = "Newer than the latest here by the time that they state themselves";
    assert!(!of(true).1.contains(newer));
    software(&d, "r/0.json", 1, "2");
    assert!(!of(true).1.contains(newer), "an older one");
    software(&d, "r/8.json", 1, "8");
    let (r, text) = of(true);
    assert!(
        text.contains(newer) && text.contains("8.json (2026-12-22T08:00:00Z)"),
        "{text}"
    );
    assert_eq!(r.latest.unwrap().log_seq, Some(1));
    software(&d, "r/9.json", 1, "9");
    assert!(of(true).1.contains("2 reports, the last of them"));
    assert!(
        !of(false).1.contains(newer),
        "without a log the time decides"
    );
    for gone in ["r/0.json", "r/8.json", "r/9.json"] {
        std::fs::remove_file(d.path(gone)).unwrap();
    }
    // Nothing has a place.
    std::fs::remove_file(d.path("r/1.json")).unwrap();
    software(&d, "r/3.json", 3, "3");
    let (r, text) = of(true);
    assert!(r.trend.is_empty() && r.latest.is_none());
    assert!(text.contains("| - (1 not anchored) |"), "{text}");
}

// A report cited by the same accepted decision as the latest one, and gone,
// was not named: only later decisions were looked at.
// @req(CP-78)
#[test]
fn a_missing_report_of_the_same_decision_is_named() {
    for (together, named) in [(true, true), (false, false)] {
        let d = Dir::new();
        d.write("repos.txt", "svc r\n");
        software(&d, "r/1.json", 9, "1");
        software(&d, "r/2.json", 10, "2");
        if together {
            in_log(&d, &["r/1.json", "r/2.json"]);
        } else {
            in_log(&d, &["r/2.json"]);
            in_log(&d, &["r/1.json"]);
        }
        std::fs::remove_file(d.path("r/2.json")).unwrap();
        let options = fleet::FleetOptions {
            log: Some(d.path("a.jsonl")),
            evidence_key: None,
        };
        let f = fleet::fleet_report_with(&d.path("repos.txt"), &options).unwrap();
        let r = &f.repositories[0];
        assert_eq!(r.notes.len(), usize::from(named), "{:?}", r.notes);
        // A note, and no result.
        assert!(r.skipped.is_empty(), "{:?}", r.skipped);
        assert_eq!(fleet::render_markdown(&f).contains("Not older than"), named);
    }
}

// A second set in the same lock file took the place of the first without a
// word, and a changed file of that one passed.
// @req(CP-78)
#[test]
fn a_golden_lock_keeps_the_set_that_it_has() {
    let d = Dir::new();
    d.write("a.jsonl", "1\n")
        .write("b.jsonl", "2\n")
        .write("c.jsonl", "3\n");
    let lock = |args: &[&str]| d.run(&[&["golden", "lock", "--name"], args].concat());
    assert_eq!(lock(&["orders", "a.jsonl", "b.jsonl"]).0, 0);
    let first = std::fs::read(d.path("golden.lock")).unwrap();
    let (code, out) = lock(&["other", "c.jsonl"]);
    assert_eq!(code, 2, "{out}");
    for part in ["`orders`", "2 file(s)", "--lock", "remove"] {
        assert!(out.contains(part), "{part}: {out}");
    }
    assert_eq!(std::fs::read(d.path("golden.lock")).unwrap(), first);
    // Its own file is what the message says to do.
    assert_eq!(lock(&["other", "--lock", "other.lock", "c.jsonl"]).0, 0);
    // The same set again: as it was, with one more, and without two.
    let (code, out) = lock(&["orders", "./b.jsonl", "a.jsonl"]);
    assert!(code == 0 && !out.contains("no longer"), "{out}");
    assert_eq!(std::fs::read(d.path("golden.lock")).unwrap(), first);
    let (code, out) = lock(&["orders", "a.jsonl", "b.jsonl", "c.jsonl"]);
    assert!(code == 0 && !out.contains("no longer"), "{out}");
    let (code, out) = lock(&["orders", "c.jsonl"]);
    assert!(
        code == 0 && out.contains("2 file(s)") && out.contains("a.jsonl, b.jsonl"),
        "{out}"
    );
    // What is no lock is not written over.
    let (code, out) = lock(&["orders", "--lock", "a.jsonl", "b.jsonl"]);
    assert!(code == 2 && out.contains("not a golden lock"), "{out}");
    assert_eq!(std::fs::read(d.path("a.jsonl")).unwrap(), b"1\n");
}

// The labels of the judge given as those of people, too, are an agreement of
// 1, and the judge passed.
// @req(CP-78)
#[test]
fn a_judge_is_not_compared_with_itself() {
    let d = Dir::new();
    let labels = |wrong: usize, who: Option<&str>| -> String {
        let of = |i: usize| {
            let label = if i.is_multiple_of(2) != (i < wrong) {
                "pass"
            } else {
                "fail"
            };
            format!("{}\n", json!({"id": i, "label": label, "reviewer": who}))
        };
        (0..60).map(of).collect()
    };
    d.write("j.jsonl", labels(0, None))
        .write("h.jsonl", labels(3, Some("al")));
    d.write("copy.jsonl", labels(0, None));
    let run = |judge: &str, human: &str| {
        let who = [
            "eval",
            "judge",
            "--subject",
            "m",
            "--name",
            "j",
            "--min-agreement",
            "0.6",
        ];
        let files = ["--judge", judge, "--human", human, "--output", "o.json"];
        d.run(&[&who[..], &files].concat())
    };
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("j.jsonl", d.path("link.jsonl")).unwrap();
        std::fs::hard_link(d.path("j.jsonl"), d.path("hard.jsonl")).unwrap();
    }
    let same: &[&str] = match cfg!(unix) {
        true => &["j.jsonl", "./j.jsonl", "link.jsonl", "hard.jsonl"],
        false => &["j.jsonl", "./j.jsonl"],
    };
    for human in same {
        let (code, out) = run("j.jsonl", human);
        assert_eq!(code, 2, "{human}: {out}");
        assert!(out.contains("always agrees"), "{human}: {out}");
    }
    // A judge can be right about everything, so a file of the same contents
    // is not refused. The report says what it may be.
    let copied = |d: &Dir| {
        d.json("o.json")["limitations"]
            .to_string()
            .contains("byte for byte")
    };
    let (code, out) = run("j.jsonl", "copy.jsonl");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("warning: the labels of the judge"), "{out}");
    assert!(copied(&d));
    let (code, out) = run("j.jsonl", "h.jsonl");
    assert!(code == 0 && !out.contains("warning"), "{out}");
    assert!(!copied(&d));
    let (judge, jd) = judge::load_labels(&d.path("j.jsonl")).unwrap();
    assert_eq!((judge.len(), jd.len()), (60, 64));

    // The same answers of two models are a result, as before.
    compared(&d, 400, 0, 0);
    for (base, same) in [("c.jsonl", true), ("b.jsonl", true), ("other.jsonl", false)] {
        let other = std::fs::read_to_string(d.path("b.jsonl")).unwrap();
        d.write("other.jsonl", format!("{other}\n"));
        let (code, out) = d.run(&[COMPARE, &[base, "--max-regression", "0.02"]].concat());
        assert_eq!(code, 0, "{base}: {out}");
        assert_eq!(copied(&d), same, "{base}");
        assert_eq!(
            out.contains("warning: the predictions of both"),
            same,
            "{out}"
        );
    }
}

/// The name of this host, as `codeproof` finds it when told.
const HOST: &str = "here";

/// Appends to the log: whether it could, how long it took, and what it said.
fn append(d: &Dir, wait: &str) -> (bool, Duration, String) {
    let mut c = d.command(&["audit", "append", "a.jsonl", "--kind", "policy", "r.json"]);
    c.env("CODEPROOF_LOG_LOCK_WAIT_SECS", wait)
        .env("HOSTNAME", HOST);
    let start = Instant::now();
    let o = c.output().unwrap();
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    (o.status.success(), start.elapsed(), said)
}

// A machine that went down while a writer wrote its name left the length of
// it and NUL bytes, or the first part. That named nobody, and nobody could
// write to the log again until the file was removed by hand; the message
// spoke of another host.
// @req(CP-78)
#[test]
fn a_lock_file_that_a_crash_left_stops_nobody() {
    let new = || {
        let d = Dir::new();
        d.write("r.json", "{}");
        assert!(append(&d, "5").0);
        d
    };
    // As `codeproof` finds it, which looks in its own namespace only.
    let namespace = std::fs::read_link("/proc/self/ns/pid");
    let namespace = namespace.map_or("-".into(), |n| n.to_string_lossy().into_owned());
    let name =
        format!("4000000 {HOST} 2026-12-27T08:00:00.123456789Z {namespace} os-lock ThreadId(1)\n");
    let of = |namespace: &str| namespace[..namespace.len() / 2].to_string();
    let part = of(&namespace);
    let cut = |at: &str| name[..name.find(at).unwrap() + at.len()].to_string();
    let nul = |text: String, n: usize| text + &"\0".repeat(n);
    let free = [
        nul(String::new(), 1),
        nul(String::new(), 80),
        nul(String::new(), 4096),
        cut("here "),
        cut("2026-12-2"),
        cut("Z"),
        cut("Z "),
        cut(&format!("Z {part}")),
        cut(&namespace),
        cut(&format!("{namespace} ")),
        cut("os-l"),
        nul(cut("2026-12-2"), 60),
    ];
    // Windows is not asked whether a process is gone: there a part of a name
    // stays until somebody removes the file.
    let (free, stays): (Vec<_>, Vec<_>) = free
        .into_iter()
        .partition(|text| !cfg!(windows) || text.starts_with('\0'));
    assert_eq!(free.len(), if cfg!(windows) { 3 } else { 12 });
    std::thread::scope(|all| {
        for text in &free {
            all.spawn(move || {
                let d = new();
                d.write("a.jsonl.lock", text);
                let (ok, took, said) = append(&d, "60");
                assert!(ok, "{text:?}: {said}");
                // As long as an empty one: its writer may be about to go on.
                assert!(took >= Duration::from_secs(5), "{text:?}: {took:?}");
                assert!(!d.path("a.jsonl.lock").exists(), "{text:?}");
            });
        }
    });
    let d = new();
    // What somebody else has written stays, however long one waits.
    let held = [
        "4000000".to_string(),
        "4000000 her".into(),
        "4000000 here".into(),
        cut("2026-12-2").replace(HOST, "there"),
        cut(&format!("Z {part}")).replace(HOST, "hereafter"),
        // Another namespace, as far as it is there: its process cannot be asked.
        cut("Z ") + "pid:[1]",
        cut("Z ") + "pid:[x",
        "4000000 here do not write, migration".into(),
        "4000000 here until 2026-12-28 at noon".into(),
        // A whole name of an older release that has no process to ask.
        name.replace(" os-lock ThreadId(1)", "")
            .replace(HOST, "there"),
        " \n".into(),
        "do not write\n".into(),
        "\0\0 do not write".into(),
    ];
    for text in held.iter().chain(&stays) {
        d.write("a.jsonl.lock", text);
        let (ok, _, said) = append(&d, "0");
        assert!(
            !ok && said.contains("locked by another writer"),
            "{text:?}: {said}"
        );
        assert_eq!(
            std::fs::read(d.path("a.jsonl.lock")).unwrap(),
            text.as_bytes()
        );
    }
    // A name without its end whose process runs is no part that a crash left:
    // this one was taken over after five seconds. Its process is this test.
    let mine = std::process::id().to_string();
    let live = |text: String| text.replace("4000000", &mine);
    let running = [
        live(cut("here ")),
        live(cut("2026-12-2")),
        live(cut("Z")),
        live(cut(&namespace)),
        live(cut("os-l")),
        format!("{mine} {HOST} 1798000000"),
        live(cut("Z ")) + "pid:[1]",
        live(cut("Z")) + "\0\0\0",
    ];
    std::thread::scope(|all| {
        for text in &running {
            all.spawn(move || {
                let d = new();
                d.write("a.jsonl.lock", text);
                let (ok, took, said) = append(&d, "7");
                assert!(!ok && took >= Duration::from_secs(7), "{text:?}: {said}");
                // Waiting longer would not help.
                assert!(!said.contains("wait longer"), "{text:?}: {said}");
                let there = std::fs::read(d.path("a.jsonl.lock")).unwrap();
                assert_eq!(there, text.as_bytes());
            });
        }
    });
    d.write("a.jsonl.lock", &held[4]);
    let (ok, took, said) = append(&d, "6");
    assert!(!ok && took >= Duration::from_secs(6), "{said}");
    // The message says what is there, and what to do.
    for (text, part) in [
        ("\0\0\0", "it holds NUL bytes only"),
        ("", "it is empty"),
        (
            "4000000",
            "does not name it (4000000). If no writer is at work, remove",
        ),
        (
            " \n",
            "it holds white space only). If no writer is at work, remove",
        ),
        ("\0", "If no writer is at work, wait longer"),
        (
            &cut("2026-12-2"),
            if cfg!(windows) {
                "by hand"
            } else {
                "CODEPROOF_LOG_LOCK_WAIT_SECS"
            },
        ),
        (
            &name.replace(HOST, "there").replace(" os-lock", ""),
            "was on another host",
        ),
    ] {
        d.write("a.jsonl.lock", text);
        let (ok, _, said) = append(&d, "0");
        assert!(!ok && said.contains(part), "{text:?}: {said}");
    }
}
