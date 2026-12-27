//! The words and operators of a shell command, as `sh` and `bash` read them.
//! What the commands do is in `exit_path`, and for the listing of tests in
//! `listing`.
//!
//! Quotes, escapes, comments and here-documents are skipped as a shell does.
//! What is substituted (`$(…)`, a variable) stands in its word as it is
//! written, with a mark. What cannot be read is an error that says what it
//! was, never a guess.

/// A word, and whether some of it was in quotes: then it is mostly no option,
/// but what one is given (`-k "not --co"`).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Word {
    /// As it stands, without its quotes.
    pub text: String,
    pub quoted: bool,
    /// `>log`, `2>&1`
    pub redirects: bool,
    /// Something is put into it, and the commands that run for that.
    pub expands: bool,
    pub runs: Vec<String>,
}

impl AsRef<str> for Word {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

impl Word {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ..Self::default()
        }
    }

    /// The word, if it can be an option or the name of something.
    pub(crate) fn plain(&self) -> &str {
        let is_value = !self.text.starts_with('-') || self.text.contains(char::is_whitespace);
        if self.quoted && is_value {
            ""
        } else {
            &self.text
        }
    }

    /// Notes what a part of it, as written, stands for.
    fn put_in(&mut self, part: &str) {
        self.expands = true;
        self.text.push_str(part);
        if let Some(run) = part.strip_prefix("$(").and_then(|p| p.strip_suffix(')')) {
            self.runs.push(run.to_string());
        } else if part.contains("$(") || part.contains('`') {
            self.runs.push(part.trim_matches('`').to_string());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    /// `;` and the end of a line.
    Next,
    /// `&`
    Beside,
    And,
    Or,
    Pipe,
    Open,
    Close,
    /// `;;`
    EndCase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Token {
    Word(Word),
    Op(Op),
}

impl Token {
    pub(crate) fn as_word(&self) -> Option<&Word> {
        match self {
            Self::Word(w) => Some(w),
            Self::Op(_) => None,
        }
    }
}

type Read<T> = Result<T, String>;

/// How deep one thing may stand in another.
const MAX_DEPTH: usize = 40;

/// How many characters are read. Of a longer one, Linux starts no `sh -c`.
const MAX_CHARS: usize = 128 * 1024;

struct Lexer<'a> {
    text: &'a [char],
    at: usize,
    depth: usize,
}

/// The words and operators of a text.
pub(crate) fn tokens(text: &str) -> Read<Vec<Token>> {
    let text: Vec<char> = text.chars().collect();
    if text.len() > MAX_CHARS {
        return Err("it is too long".into());
    }
    Lexer {
        text: &text,
        at: 0,
        depth: 0,
    }
    .all()
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.text.get(self.at + ahead).copied()
    }

    fn starts(&self, with: &str) -> bool {
        with.chars()
            .enumerate()
            .all(|(i, c)| self.peek(i) == Some(c))
    }

    fn all(mut self) -> Read<Vec<Token>> {
        let mut out: Vec<Token> = Vec::new();
        // The here-documents that begin with the next line: which word, what
        // ends it, and whether tabs and variables are to be seen to.
        let mut documents: Vec<(usize, String, bool, bool)> = Vec::new();
        while let Some(c) = self.peek(0) {
            if c == '\n' {
                self.at += 1;
                out.push(Token::Op(Op::Next));
                for (i, end, tabs, plain) in documents.drain(..) {
                    let body = self.document(&end, tabs);
                    let runs = !plain && (body.contains("$(") || body.contains('`'));
                    if let (true, Token::Word(w)) = (runs, &mut out[i]) {
                        w.runs.push(body);
                    }
                }
                continue;
            }
            if c == ' ' || c == '\t' {
                self.at += 1;
                continue;
            }
            if self.starts("\\\n") {
                self.at += 2;
                continue;
            }
            if c == '#' {
                while self.peek(0).is_some_and(|c| c != '\n') {
                    self.at += 1;
                }
                continue;
            }
            let of_file = self.starts("<(") || self.starts(">(");
            if !of_file && (matches!(c, '<' | '>') || self.starts("&>")) {
                self.redirection(String::new(), &mut out, &mut documents)?;
                continue;
            }
            // Arithmetic, or two shells: that depends on how it ends.
            if self.starts("((") {
                self.at += 2;
                out.push(Token::Word(Word::new("((")));
                continue;
            }
            const OPS: &[(&str, Op)] = &[
                // Both go on with the next case.
                (";;&", Op::Next),
                (";&", Op::Next),
                (";;", Op::EndCase),
                ("&&", Op::And),
                ("||", Op::Or),
                ("|&", Op::Pipe),
                (";", Op::Next),
                ("&", Op::Beside),
                ("|", Op::Pipe),
                ("(", Op::Open),
                (")", Op::Close),
            ];
            if let Some((text, op)) = OPS.iter().find(|(text, _)| self.starts(text)) {
                self.at += text.len();
                self.ends_here()?;
                out.push(Token::Op(*op));
                continue;
            }
            let word = self.word()?;
            let is_number = !word.quoted && word.text.bytes().all(|b| b.is_ascii_digit());
            if is_number && matches!(self.peek(0), Some('<' | '>')) {
                self.redirection(word.text, &mut out, &mut documents)?;
                continue;
            }
            out.push(Token::Word(word));
        }
        Ok(out)
    }

    /// An operator can go on behind a `\\` at the end of the line.
    fn ends_here(&self) -> Read<()> {
        match self.starts("\\\n") && self.peek(2).is_some_and(|c| "\\|&;<>".contains(c)) {
            true => Err("an operator that goes on in the next line".into()),
            false => Ok(()),
        }
    }

    fn redirection(
        &mut self,
        number: String,
        out: &mut Vec<Token>,
        documents: &mut Vec<(usize, String, bool, bool)>,
    ) -> Read<()> {
        const OPS: &[&str] = &[
            "<<<", "<<-", "<<", "<&", "<>", "<", "&>>", "&>", ">>", ">&", ">|", ">",
        ];
        let op = OPS.iter().find(|o| self.starts(o)).unwrap_or(&">");
        self.at += op.len();
        self.ends_here()?;
        while self.peek(0).is_some_and(|c| c == ' ' || c == '\t') {
            self.at += 1;
        }
        let to = self.word()?;
        if matches!(*op, "<<" | "<<-") {
            documents.push((out.len(), to.text.clone(), *op == "<<-", to.quoted));
        }
        out.push(Token::Word(Word {
            text: format!("{number}{op}{}", to.text),
            redirects: true,
            ..to
        }));
        Ok(())
    }

    /// The lines up to one that is `end`. A shell takes the end of all for
    /// it, too.
    fn document(&mut self, end: &str, tabs: bool) -> String {
        let mut body = String::new();
        while self.at < self.text.len() {
            let rest = &self.text[self.at..];
            let len = rest.iter().position(|c| *c == '\n').unwrap_or(rest.len());
            let line: String = rest[..len].iter().collect();
            self.at = (self.at + len + 1).min(self.text.len());
            let line = match tabs {
                true => line.trim_start_matches('\t'),
                false => &line,
            };
            if line == end {
                break;
            }
            body.push_str(line);
            body.push('\n');
        }
        body
    }

    fn word(&mut self) -> Read<Word> {
        let mut w = Word::default();
        while let Some(c) = self.peek(0) {
            match c {
                '<' | '>' if w.text.is_empty() && self.peek(1) == Some('(') => {
                    let end = self.closing(self.at + 1, ')')?;
                    let inner: String = self.text[self.at + 2..end].iter().collect();
                    w.put_in(&format!("$({inner})"));
                    self.at = end + 1;
                }
                // `all=(a b)`: what is in it is not looked at.
                '(' if !w.quoted && w.text.ends_with('=') => {
                    self.at = self.closing(self.at, ')')? + 1;
                    w.expands = true;
                }
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>' => break,
                '\'' => {
                    w.quoted = true;
                    self.single(&mut w)?;
                }
                '"' => {
                    self.at += 1;
                    self.double(&mut w)?;
                }
                '\\' => match self.peek(1) {
                    Some('\n') => self.at += 2,
                    Some(next) => {
                        // `node_modules\.bin\jest`: on Windows this is a path.
                        if next.is_ascii_alphanumeric() || next == '.' {
                            w.text.push('\\');
                        }
                        w.text.push(next);
                        self.at += 2;
                    }
                    None => {
                        w.text.push('\\');
                        self.at += 1;
                    }
                },
                // To `dash`, `$'…'` is a `$` and a quote.
                '$' if self.peek(1) == Some('\'') => return Err("`$'…'`".into()),
                // Only those three part words, whatever looks like a space.
                _ if c.is_control()
                    || c.is_whitespace()
                    || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}') =>
                {
                    return Err("a character that looks like a space and is none".into());
                }
                '$' if matches!(self.peek(1), Some('"')) => self.at += 1,
                '$' | '`' => self.substitution(&mut w)?,
                _ => {
                    w.text.push(c);
                    self.at += 1;
                }
            }
        }
        Ok(w)
    }

    fn single(&mut self, w: &mut Word) -> Read<()> {
        self.at += 1;
        loop {
            match self.peek(0) {
                None => return Err("a quote in it does not end".into()),
                Some('\'') => break,
                Some(c) => {
                    w.text.push(c);
                    self.at += 1;
                }
            }
        }
        self.at += 1;
        Ok(())
    }

    fn double(&mut self, w: &mut Word) -> Read<()> {
        w.quoted = true;
        loop {
            match self.peek(0) {
                None => return Err("a quote in it does not end".into()),
                Some('"') => break,
                Some('\\') => {
                    match self.peek(1) {
                        Some('\n') => {}
                        Some(c) if matches!(c, '$' | '`' | '"' | '\\') => w.text.push(c),
                        Some(c) => {
                            w.text.push('\\');
                            w.text.push(c);
                        }
                        None => w.text.push('\\'),
                    }
                    self.at += 2;
                }
                Some('$' | '`') => self.substitution(w)?,
                Some(c) => {
                    w.text.push(c);
                    self.at += 1;
                }
            }
        }
        self.at += 1;
        Ok(())
    }

    /// What begins with `$` or a backtick.
    fn substitution(&mut self, w: &mut Word) -> Read<()> {
        let from = self.at;
        self.at += 1;
        match self.peek(0) {
            _ if self.text[from] == '`' => {
                while self.peek(0).is_some_and(|c| c != '`') {
                    self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
                }
                self.peek(0).ok_or("a backtick in it does not end")?;
                self.at += 1;
            }
            Some('(') => self.at = self.closing(self.at, ')')? + 1,
            Some('{') => self.at = self.closing(self.at, '}')? + 1,
            Some(c) if c.is_ascii_digit() || "?!#@*$-".contains(c) => self.at += 1,
            _ => {
                let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
                while self.peek(0).is_some_and(is_name) {
                    self.at += 1;
                }
            }
        }
        let part: String = self.text[from..self.at].iter().collect();
        match part.as_str() {
            "$" => w.text.push('$'),
            _ => w.put_in(&part),
        }
        Ok(())
    }

    /// Where the bracket at `from` is closed, past those in quotes.
    fn closing(&self, from: usize, close: char) -> Read<usize> {
        let missing = || Err(format!("a `{}` in it does not end", self.text[from]));
        if self.depth >= MAX_DEPTH {
            return Err("it is nested too deeply".into());
        }
        let open = self.text[from];
        let mut inner = Lexer {
            text: self.text,
            at: from + 1,
            depth: self.depth + 1,
        };
        let mut depth = 1;
        let mut before = ' ';
        while let Some(c) = inner.peek(0) {
            let mut skipped = Word::default();
            match c {
                // In `${…}` it depends on what is around it.
                '\'' if close == '}' || before == '$' => {
                    return Err("a quote in `${…}`, or `$'…'`".into());
                }
                '\'' => inner.single(&mut skipped)?,
                '"' => {
                    inner.at += 1;
                    inner.double(&mut skipped)?;
                }
                '\\' => inner.at += 2,
                '$' if matches!(inner.peek(1), Some('(' | '{')) => {
                    inner.substitution(&mut skipped)?
                }
                '`' => inner.substitution(&mut skipped)?,
                '#' if close == ')' && before.is_whitespace() => {
                    while inner.peek(0).is_some_and(|c| c != '\n') {
                        inner.at += 1;
                    }
                }
                _ => {
                    if c == open {
                        depth += 1;
                    } else if c == close {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(inner.at);
                        }
                    }
                    inner.at += 1;
                }
            }
            before = c;
        }
        missing()
    }
}

/// Commands one after another.
pub(crate) type List = Vec<Chain>;

/// One of the ways of an `if` or `case`: which that is, and which way. Only
/// one of them is taken.
pub(crate) type Way = (usize, usize);

/// Pipes joined by `&&` and `||`, and whether nobody waits for them (`&`).
#[derive(Default)]
pub(crate) struct Chain {
    pub pipes: Vec<Pipe>,
    pub beside: bool,
    pub way: Option<Way>,
}

/// The commands of a pipe, and whether it runs only if what is before failed.
#[derive(Default)]
pub(crate) struct Pipe {
    pub or: bool,
    pub commands: Vec<Command>,
}

pub(crate) enum Command {
    Simple(Vec<Word>),
    Block(Block),
}

pub(crate) struct Block {
    pub list: List,
    /// `(…)`. In `{ …; }`, `exit` ends the shell itself.
    pub own_shell: bool,
    pub redirects: Vec<Word>,
}

/// The first of the outermost commands that is not read, what it is, and
/// whether something from there on may pass a failure on.
pub(crate) struct Lost {
    pub at: usize,
    pub why: String,
    pub may_fail: bool,
}

/// The commands of a text, and what of it is not read. `&>` is a redirection
/// for sure only in `bash`.
pub(crate) fn commands(text: &str, is_bash: bool) -> Read<(List, Option<Lost>)> {
    let tokens = tokens(text)?;
    if tokens.len() > MAX_TOKENS {
        return Err("it is too long".into());
    }
    let mut p = Parser {
        tokens: &tokens,
        next: 0,
        is_bash,
        at: 0,
        lost: None,
        ways: Vec::new(),
    };
    let list = p.list(None, 0);
    Ok((list, p.lost))
}

/// How many words and operators a command may have to be read.
const MAX_TOKENS: usize = 5000;

struct Parser<'a> {
    tokens: &'a [Token],
    next: usize,
    is_bash: bool,
    /// Which of the outermost commands this is.
    at: usize,
    lost: Option<Lost>,
    /// Those that are open, and whether this is one of its ways: what is asked
    /// in an `if` is none.
    ways: Vec<(Way, bool)>,
}

const GRAMMAR: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "function", "select", "coproc", "!", "{", "}", "[[", "((",
];
/// Commands that change what the others are, or where they go on.
const CHANGES: &[&str] = &["alias", "enable", "hash", "return", "break", "continue"];
/// How deep blocks stand in each other.
const MAX_BLOCKS: usize = 24;
const FAILS: &[&str] = &["exit", "false", "return", "wait", "eval", "PIPESTATUS"];

impl Parser<'_> {
    /// What begins with the token at `from` is not read.
    fn lose(&mut self, why: &str, from: usize) {
        if self.lost.is_none() {
            let left = self.tokens[from.min(self.tokens.len())..].iter();
            let mut left = left.filter_map(Token::as_word);
            self.lost = Some(Lost {
                at: self.at,
                why: format!("`{why}`"),
                may_fail: left.any(|w| FAILS.iter().any(|f| w.text.contains(f))),
            });
        }
    }

    /// Up to `end`. What is not read is noted, and what stands in it is still
    /// taken apart, as it may start a runner.
    fn list(&mut self, end: Option<char>, depth: usize) -> List {
        let mut list = List::new();
        let mut chain = Chain::default();
        let mut pipe = Pipe::default();
        loop {
            if depth == 0 {
                self.at = list.len();
            }
            let (command, op) = self.command(end, depth);
            let is_empty = command.is_none();
            pipe.commands.extend(command);
            let goes_on = !(chain.pipes.is_empty() && pipe.commands.is_empty());
            match op {
                // The line ends behind an operator.
                Some(Op::Next) if is_empty && goes_on => continue,
                Some(Op::Pipe) => continue,
                _ => {}
            }
            if !pipe.commands.is_empty() {
                chain.pipes.push(std::mem::take(&mut pipe));
            }
            if matches!(op, Some(Op::And | Op::Or)) {
                pipe.or = op == Some(Op::Or);
                continue;
            }
            chain.beside = op == Some(Op::Beside);
            let way = self.ways.last_mut();
            chain.way = way.as_ref().filter(|w| w.1).map(|w| w.0);
            if let (Some(way), Some(Op::EndCase)) = (way, op) {
                way.0.1 += 1;
            }
            if !chain.pipes.is_empty() {
                list.push(std::mem::take(&mut chain));
            }
            match op {
                None => return list,
                Some(Op::Close) if end.is_some() => return list,
                Some(Op::Close | Op::EndCase) => self.lose(")", self.next - 1),
                _ => {}
            }
        }
    }

    /// The next command, and what it ends with. `}` is given as a bracket.
    fn command(&mut self, end: Option<char>, depth: usize) -> (Option<Command>, Option<Op>) {
        let mut words: Vec<Word> = Vec::new();
        let mut block: Option<Block> = None;
        let mut op = None;
        let from = self.next;
        while let Some(token) = self.tokens.get(self.next) {
            self.next += 1;
            let begins = words.is_empty() && block.is_none();
            let w = match token {
                Token::Op(Op::Open) if begins && depth < MAX_BLOCKS => {
                    block = Some(self.block(')', depth));
                    continue;
                }
                Token::Op(Op::Open) => {
                    self.lose("()", self.next - 1);
                    continue;
                }
                Token::Op(is) => {
                    op = Some(*is);
                    break;
                }
                Token::Word(w) => w,
            };
            let text = w.text.as_str();
            let number = text.trim_start_matches(|c: char| c.is_ascii_digit());
            let both = number.strip_prefix(">&").is_some_and(|to| {
                !to.starts_with(['-', '$', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9'])
            });
            if text.contains("PIPESTATUS") {
                self.lose("PIPESTATUS", self.next - 1);
            } else if w.redirects && (text.starts_with("&>") || both) && !self.is_bash {
                self.lose("&>", self.next - 1);
            } else if block.is_some() && !w.redirects {
                // No shell takes this.
                self.lose(text, self.next - 1);
                self.next -= 1;
                op = Some(Op::Next);
                break;
            }
            let is_grammar = begins && !w.quoted && !w.redirects && GRAMMAR.contains(&text);
            if is_grammar && text == "{" && depth < MAX_BLOCKS {
                block = Some(self.block('}', depth));
            } else if is_grammar && text == "}" && end == Some('}') {
                op = Some(Op::Close);
                break;
            } else if is_grammar {
                self.lose(text, self.next - 1);
                match (text, self.ways.last_mut()) {
                    ("if" | "case", _) => self.ways.push(((self.next, 0), text == "case")),
                    ("then" | "else", Some(way)) => *way = ((way.0.0, way.0.1 + 1), true),
                    ("elif", Some(way)) => way.1 = false,
                    ("fi" | "esac", _) => drop(self.ways.pop()),
                    _ => {}
                }
            } else if let Some(block) = &mut block {
                block.redirects.push(w.clone());
            } else {
                words.push(w.clone());
            }
        }
        // Only Bash has `builtin`: `dash` looks for a program of that name.
        if bare(&mut words) && !self.is_bash {
            self.lose("builtin", from);
        }
        let mut given = words.iter().filter(|w| !w.redirects).map(|w| &*w.text);
        let name = given.next().unwrap_or_default();
        let is_lost = match name {
            "eval" => given.next().is_some_and(|w| !w.starts_with("$(")),
            // What a tool wrote for this changes only what is found.
            "." | "source" => !given.next().is_some_and(|w| w.ends_with("/activate")),
            "shopt" => given.any(|w| w.starts_with('-') && w.contains('o')),
            "set" => given.any(|w| w.starts_with('-') && w.contains('n') || w == "noexec"),
            _ => CHANGES.contains(&name),
        };
        if is_lost {
            self.lose(name, from);
        }
        let simple = (!words.is_empty()).then_some(Command::Simple(words));
        (block.map(Command::Block).or(simple), op)
    }

    fn block(&mut self, end: char, depth: usize) -> Block {
        Block {
            list: self.list(Some(end), depth + 1),
            own_shell: end == ')',
            redirects: Vec::new(),
        }
    }
}

/// Takes off what stands before the name of a command and changes nothing of
/// what is looked at here: `command`, `builtin`, a `\`, and a `--` behind it.
/// Whether there was a `builtin`.
fn bare(words: &mut Vec<Word>) -> bool {
    let mut is_bash = false;
    let is_name = |w: &Word| !w.redirects && !crate::listing::is_setting(&w.text);
    while let Some(at) = words.iter().position(is_name) {
        let name = words[at].text.trim_start_matches('\\').to_string();
        let next = words.get(at + 1).map_or("", |w| w.text.as_str());
        match name.as_str() {
            // It only asks for one.
            "command" if matches!(next, "-v" | "-V") => return is_bash,
            "command" | "builtin" if !next.is_empty() => {
                is_bash |= name == "builtin";
                let options = usize::from(next == "-p" || next == "--");
                words.drain(at..=at + options);
            }
            _ => {
                // To `set`, what is behind it is no option.
                if next == "--" && name != "set" && is_builtin(&name) {
                    words.remove(at + 1);
                }
                words[at].text = name;
                return is_bash;
            }
        }
    }
    is_bash
}

fn is_builtin(name: &str) -> bool {
    const ALL: &[&str] = &[
        "cd", "pushd", "trap", "exit", "export", "eval", "exec", ".", "source", "unset",
    ];
    ALL.contains(&name)
}
