//! The grammar of a shell command, as `sh` and `bash` read it: words with
//! what stands for something else in them, and the commands that they form.
//! What the commands do is in `exit_path`, and for the listing of tests in
//! `listing`.
//!
//! Quotes, escapes, comments and here-documents are read as a shell does. What
//! is substituted (`$(…)`, a variable) is a part of its word that has a name
//! and no text. What cannot be read is an error that says what it was, never a
//! guess.

use std::cell::Cell;

/// A word, and whether some of it was in quotes: then it is mostly no option,
/// but what one is given (`-k "not --co"`).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Word {
    /// As it stands, without its quotes.
    pub text: String,
    pub quoted: bool,
    pub parts: Vec<Piece>,
    /// `>log`, `2>&1`. The parts are of what it names.
    pub redirects: bool,
    /// The text of a here-document.
    pub document: Vec<Piece>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Piece {
    Text(String),
    /// What stands in `${…}`, and whether it is in quotes.
    Var(String, bool),
    /// The command in `$(…)`, or in `<(…)`.
    Command(String),
    Arith(String),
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
            parts: vec![Piece::Text(text.to_string())],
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

    /// Whether it is this word of the grammar.
    fn is(&self, of: &[&str]) -> bool {
        !self.quoted && !self.redirects && of.contains(&self.text.as_str())
    }

    fn push(&mut self, c: char) {
        self.text.push(c);
        match self.parts.last_mut() {
            Some(Piece::Text(t)) => t.push(c),
            _ => self.parts.push(Piece::Text(c.to_string())),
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
    pub(crate) fn word(self) -> Option<Word> {
        match self {
            Self::Word(w) => Some(w),
            Self::Op(_) => None,
        }
    }
}

type Read<T> = Result<T, String>;

/// How deep one thing may stand in another.
const MAX_DEPTH: usize = 40;

/// How many characters are looked at in search of the ends of brackets.
const MAX_LOOKED_AT: usize = 5_000_000;

struct Lexer<'a> {
    text: &'a [char],
    at: usize,
    depth: usize,
    /// How many more are.
    left: &'a Cell<usize>,
}

/// The words and operators of a text.
pub(crate) fn tokens(text: &str) -> Read<Vec<Token>> {
    let text: Vec<char> = text.chars().collect();
    Lexer {
        text: &text,
        at: 0,
        depth: 0,
        left: &Cell::new(MAX_LOOKED_AT),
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
        let mut in_test = false;
        while let Some(c) = self.peek(0) {
            if c == '\n' {
                self.at += 1;
                if !in_test {
                    out.push(Token::Op(Op::Next));
                }
                for (i, end, tabs, plain) in documents.drain(..) {
                    let body = self.document(&end, tabs);
                    if let Token::Word(w) = &mut out[i] {
                        w.document = match plain {
                            true => vec![Piece::Text(body)],
                            false => in_quotes(&body, self.depth)?,
                        };
                    }
                }
                continue;
            }
            if c.is_whitespace() {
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
            // A command can begin here.
            let begins = match out.last() {
                Some(Token::Word(w)) => w.is(&[
                    "if", "then", "else", "elif", "do", "while", "until", "!", "{", "time", "for",
                ]),
                _ => true,
            };
            if in_test && matches!(c, '&' | '|' | '(' | ')' | '<' | '>') {
                self.at += 1;
                out.push(Token::Word(Word::new(&c.to_string())));
                continue;
            }
            if begins
                && self.starts("((")
                && let Some(end) = self.arithmetic()
            {
                let inner: String = self.text[self.at + 2..end - 2].iter().collect();
                self.at = end;
                out.push(Token::Word(Word {
                    text: format!("(({inner}))"),
                    parts: vec![Piece::Arith(inner)],
                    ..Word::default()
                }));
                continue;
            }
            let of_file = self.starts("<(") || self.starts(">(");
            if !of_file && (matches!(c, '<' | '>') || self.starts("&>")) {
                self.redirection(String::new(), &mut out, &mut documents)?;
                continue;
            }
            const OPS: &[(&str, Op)] = &[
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
                out.push(Token::Op(*op));
                continue;
            }
            let word = self.word()?;
            let is_number = !word.quoted && word.text.bytes().all(|b| b.is_ascii_digit());
            if is_number && matches!(self.peek(0), Some('<' | '>')) {
                self.redirection(word.text, &mut out, &mut documents)?;
                continue;
            }
            in_test = match in_test {
                true => !word.is(&["]]"]),
                false => begins && word.is(&["[["]),
            };
            out.push(Token::Word(word));
        }
        Ok(out)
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
            document: match *op {
                "<<<" => to.parts.clone(),
                _ => Vec::new(),
            },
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
                    let (end, _) = self.closing(self.at + 1, ')')?;
                    w.text.extend(&self.text[self.at..=end]);
                    let inner = self.text[self.at + 2..end].iter().collect();
                    w.parts.push(Piece::Command(inner));
                    self.at = end + 1;
                }
                // `all=(a b)`: what is in it is not looked at.
                '(' if !w.quoted && w.text.ends_with('=') => {
                    self.at = self.closing(self.at, ')')?.0 + 1;
                    w.push(UNKNOWN);
                }
                ' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>' => break,
                '\'' => {
                    w.quoted = true;
                    self.single(&mut w, false)?;
                }
                '"' => {
                    self.at += 1;
                    self.double(&mut w, true)?;
                }
                '\\' => match self.peek(1) {
                    Some('\n') => self.at += 2,
                    Some(next) => {
                        // `node_modules\.bin\jest`: on Windows this is a path.
                        if next.is_ascii_alphanumeric() || next == '.' {
                            w.push('\\');
                        }
                        w.push(next);
                        self.at += 2;
                    }
                    None => {
                        w.push('\\');
                        self.at += 1;
                    }
                },
                '$' if matches!(self.peek(1), Some('\'')) => {
                    self.at += 1;
                    w.quoted = true;
                    self.single(&mut w, true)?;
                }
                '$' if matches!(self.peek(1), Some('"')) => self.at += 1,
                '$' | '`' => self.substitution(&mut w, false)?,
                _ => {
                    w.push(c);
                    self.at += 1;
                }
            }
        }
        Ok(w)
    }

    fn single(&mut self, w: &mut Word, escapes: bool) -> Read<()> {
        self.at += 1;
        loop {
            match self.peek(0) {
                None => return Err("a quote in it does not end".into()),
                Some('\'') => break,
                Some('\\') if escapes => {
                    w.push(self.peek(1).unwrap_or('\\'));
                    self.at += 2;
                }
                Some(c) => {
                    w.push(c);
                    self.at += 1;
                }
            }
        }
        self.at += 1;
        Ok(())
    }

    /// What stands in `"…"`, or in a here-document, which has no end.
    fn double(&mut self, w: &mut Word, ends: bool) -> Read<()> {
        w.quoted = true;
        loop {
            match self.peek(0) {
                None if ends => return Err("a quote in it does not end".into()),
                None => return Ok(()),
                Some('"') if ends => break,
                Some('\\') => {
                    match self.peek(1) {
                        Some('\n') => {}
                        Some(c) if matches!(c, '$' | '`' | '"' | '\\') => w.push(c),
                        Some(c) => {
                            w.push('\\');
                            w.push(c);
                        }
                        None => w.push('\\'),
                    }
                    self.at += 2;
                }
                Some('$' | '`') => self.substitution(w, true)?,
                Some(c) => {
                    w.push(c);
                    self.at += 1;
                }
            }
        }
        self.at += 1;
        Ok(())
    }

    /// What begins with `$` or a backtick.
    fn substitution(&mut self, w: &mut Word, quoted: bool) -> Read<()> {
        let from = self.at;
        let piece = if self.peek(0) == Some('`') {
            let mut inner = String::new();
            self.at += 1;
            loop {
                match self.peek(0) {
                    None => return Err("a backtick in it does not end".into()),
                    Some('`') => break,
                    Some('\\') if matches!(self.peek(1), Some('`' | '\\' | '$')) => {
                        inner.extend(self.peek(1));
                        self.at += 2;
                    }
                    Some(c) => {
                        inner.push(c);
                        self.at += 1;
                    }
                }
            }
            self.at += 1;
            Piece::Command(inner)
        } else if self.starts("$(") {
            let (end, inner) = self.closing(self.at + 1, ')')?;
            self.at = end + 1;
            let is_arithmetic = self.text[from + 2] == '(' && inner + 1 == end;
            let inner = |from: usize, end: usize| self.text[from..end].iter().collect();
            match is_arithmetic {
                true => Piece::Arith(inner(from + 3, end - 1)),
                false => Piece::Command(inner(from + 2, end)),
            }
        } else if self.starts("${") {
            let (end, _) = self.closing(self.at + 1, '}')?;
            let inner = self.text[self.at + 2..end].iter().collect();
            self.at = end + 1;
            Piece::Var(inner, quoted)
        } else {
            self.at += 1;
            let name = &self.text[self.at..];
            let len = match name.first() {
                Some(c) if c.is_ascii_digit() || "?!#@*$-".contains(*c) => 1,
                _ => name
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                    .count(),
            };
            if len == 0 {
                w.push('$');
                return Ok(());
            }
            self.at += len;
            Piece::Var(name[..len].iter().collect(), quoted)
        };
        w.text.extend(&self.text[from..self.at]);
        w.parts.push(piece);
        Ok(())
    }

    /// Where the text behind `((` ends, if this is arithmetic and not a
    /// subshell in another one.
    fn arithmetic(&self) -> Option<usize> {
        let (end, inner) = self.closing(self.at, ')').ok()?;
        (inner + 1 == end).then_some(end + 1)
    }

    /// Where the bracket at `from` is closed, past those in quotes, and where
    /// the first one in it is.
    fn closing(&self, from: usize, close: char) -> Read<(usize, usize)> {
        let missing = || Err(format!("a `{}` in it does not end", self.text[from]));
        if self.depth >= MAX_DEPTH {
            return Err("it is nested too deeply".into());
        }
        let open = self.text[from];
        let mut inner = Lexer {
            text: self.text,
            at: from + 1,
            depth: self.depth + 1,
            left: self.left,
        };
        let (mut depth, mut first) = (1, None);
        let mut before = ' ';
        while let Some(c) = inner.peek(0) {
            let mut skipped = Word::default();
            let left = self.left.get().checked_sub(1);
            self.left.set(left.ok_or("it is too long")?);
            match c {
                '\'' if close == ')' || before == '$' => {
                    inner.single(&mut skipped, before == '$')?
                }
                '"' => {
                    inner.at += 1;
                    inner.double(&mut skipped, true)?;
                }
                '\\' => inner.at += 2,
                '$' if matches!(inner.peek(1), Some('(' | '{')) => {
                    inner.substitution(&mut skipped, true)?
                }
                '`' => inner.substitution(&mut skipped, true)?,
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
                            return Ok((inner.at, first.unwrap_or(0)));
                        }
                        if depth == 1 {
                            first.get_or_insert(inner.at);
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

/// Stands for a text that is not known, in one that another shell reads.
pub(crate) const UNKNOWN: char = '\u{1}';

/// The parts of a text that a shell reads as if it was in double quotes.
fn in_quotes(text: &str, depth: usize) -> Read<Vec<Piece>> {
    let text: Vec<char> = text.chars().collect();
    let mut w = Word::default();
    Lexer {
        text: &text,
        at: 0,
        depth,
        left: &Cell::new(MAX_LOOKED_AT),
    }
    .double(&mut w, false)?;
    Ok(w.parts)
}

/// A command of a shell. Each simple one has a number of its own.
#[derive(Debug)]
pub(crate) enum Node {
    Simple(usize, Vec<Word>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Not(Box<Node>),
    Pipe(Vec<Node>),
    Beside(Box<Node>),
    /// `(…)`
    Subshell(List),
    /// `{ …; }`
    Group(List),
    /// Each condition with what follows it, and what is done `else`.
    If(Vec<(List, List)>, List),
    /// `while`, or `until`.
    While(List, List, bool),
    /// The words are not there in `for ((…))` and `for x; do`.
    For(String, Option<Vec<Word>>, List),
    /// The branches with their patterns.
    Case(Word, Vec<(Vec<Word>, List)>),
    Function(String, std::rc::Rc<Node>),
    Arith(String),
    /// `[[ … ]]`
    Test(Vec<Word>),
}

pub(crate) type List = Vec<Node>;

/// Reads a text to its end. `number` is the one of the next simple command.
pub(crate) fn parse(text: &str, number: &mut usize) -> Read<List> {
    let mut p = Parser {
        tokens: tokens(text)?,
        at: 0,
        depth: 0,
        number,
    };
    let list = p.list()?;
    match p.tokens.get(p.at) {
        None => Ok(list),
        Some(_) => Err(p.unexpected()),
    }
}

struct Parser<'a> {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    number: &'a mut usize,
}

impl Parser<'_> {
    fn op(&self) -> Option<Op> {
        match self.tokens.get(self.at) {
            Some(Token::Op(op)) => Some(*op),
            _ => None,
        }
    }

    fn is_op(&mut self, op: Op) -> bool {
        let is = self.op() == Some(op);
        self.at += usize::from(is);
        is
    }

    fn is_word(&mut self, of: &[&str]) -> bool {
        let is = matches!(self.tokens.get(self.at), Some(Token::Word(w)) if w.is(of));
        self.at += usize::from(is);
        is
    }

    fn word(&mut self) -> Option<Word> {
        let Some(Token::Word(w)) = self.tokens.get(self.at) else {
            return None;
        };
        self.at += 1;
        Some(w.clone())
    }

    fn lines(&mut self) {
        while self.is_op(Op::Next) {}
    }

    fn unexpected(&self) -> String {
        match self.tokens.get(self.at) {
            Some(Token::Word(w)) => format!("`{}` stands where it was not expected", w.text),
            Some(Token::Op(op)) => format!("an operator ({op:?}) stands where it was not expected"),
            None => "it ends too early".into(),
        }
    }

    fn expect(&mut self, word: &str) -> Read<()> {
        match self.is_word(&[word]) {
            true => Ok(()),
            false => Err(self.unexpected()),
        }
    }

    /// The commands up to what closes them.
    fn list(&mut self) -> Read<List> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("it is nested too deeply".into());
        }
        let mut all = Vec::new();
        loop {
            self.lines();
            const ENDS: &[&str] = &["then", "else", "elif", "fi", "do", "done", "esac", "}"];
            match self.tokens.get(self.at) {
                None | Some(Token::Op(Op::Close | Op::EndCase)) => break,
                Some(Token::Word(w)) if w.is(ENDS) => break,
                _ => {}
            }
            let node = self.and_or()?;
            let beside = self.is_op(Op::Beside);
            all.push(match beside {
                true => Node::Beside(Box::new(node)),
                false => node,
            });
            if !beside && !matches!(self.op(), Some(Op::Next | Op::Close | Op::EndCase)) {
                break;
            }
        }
        self.depth -= 1;
        Ok(all)
    }

    fn and_or(&mut self) -> Read<Node> {
        let mut left = self.pipeline()?;
        loop {
            let and = self.is_op(Op::And);
            if !and && !self.is_op(Op::Or) {
                return Ok(left);
            }
            self.lines();
            let (l, r) = (Box::new(left), Box::new(self.pipeline()?));
            left = match and {
                true => Node::And(l, r),
                false => Node::Or(l, r),
            };
        }
    }

    fn pipeline(&mut self) -> Read<Node> {
        let mut not = false;
        while self.is_word(&["!"]) {
            not = !not;
        }
        let mut all = vec![self.command()?];
        while self.is_op(Op::Pipe) {
            self.lines();
            all.push(self.command()?);
        }
        let node = match all.len() {
            1 => all.remove(0),
            _ => Node::Pipe(all),
        };
        Ok(match not {
            true => Node::Not(Box::new(node)),
            false => node,
        })
    }

    fn command(&mut self) -> Read<Node> {
        // `time (…)`. Before a program it is one itself.
        let timed = matches!(self.tokens.get(self.at), Some(Token::Word(w)) if w.is(&["time"]));
        self.at += usize::from(
            timed
                && match self.tokens.get(self.at + 1) {
                    Some(Token::Op(Op::Open)) => true,
                    Some(Token::Word(w)) => w.is(&["{", "if", "for", "while", "until", "case"]),
                    _ => false,
                },
        );
        let node = self.compound()?;
        if let Some(node) = node {
            while matches!(self.tokens.get(self.at), Some(Token::Word(w)) if w.redirects) {
                self.at += 1;
            }
            return Ok(node);
        }
        let mut words = Vec::new();
        while let Some(w) = self.word() {
            words.push(w);
            // `name() …`
            if let [name] = &words[..]
                && !name.quoted
                && self.op() == Some(Op::Open)
                && self.tokens.get(self.at + 1) == Some(&Token::Op(Op::Close))
            {
                self.at += 2;
                return self.function(name.text.clone());
            }
        }
        if words.is_empty() {
            return Err(self.unexpected());
        }
        *self.number += 1;
        Ok(Node::Simple(*self.number, words))
    }

    fn function(&mut self, name: String) -> Read<Node> {
        self.lines();
        let body = self.compound()?.ok_or_else(|| self.unexpected())?;
        Ok(Node::Function(name, std::rc::Rc::new(body)))
    }

    fn body(&mut self) -> Read<List> {
        self.expect("do")?;
        let body = self.list()?;
        self.expect("done")?;
        Ok(body)
    }

    fn compound(&mut self) -> Read<Option<Node>> {
        if self.is_op(Op::Open) {
            let list = self.list()?;
            return match self.is_op(Op::Close) {
                true => Ok(Some(Node::Subshell(list))),
                false => Err("a `(` in it does not end".into()),
            };
        }
        let Some(Token::Word(w)) = self.tokens.get(self.at) else {
            return Ok(None);
        };
        if w.redirects || w.quoted {
            return Ok(None);
        }
        if w.text.starts_with("((")
            && let [Piece::Arith(inner)] = &w.parts[..]
        {
            let node = Node::Arith(inner.clone());
            self.at += 1;
            return Ok(Some(node));
        }
        let first = w.text.clone();
        self.at += 1;
        Ok(Some(match first.as_str() {
            "{" => {
                let list = self.list()?;
                self.expect("}")?;
                Node::Group(list)
            }
            "if" => {
                let mut arms = Vec::new();
                loop {
                    let cond = self.list()?;
                    self.expect("then")?;
                    arms.push((cond, self.list()?));
                    if !self.is_word(&["elif"]) {
                        break;
                    }
                }
                let other = match self.is_word(&["else"]) {
                    true => self.list()?,
                    false => Vec::new(),
                };
                self.expect("fi")?;
                Node::If(arms, other)
            }
            "while" | "until" => {
                let cond = self.list()?;
                Node::While(cond, self.body()?, first == "until")
            }
            "for" | "select" => {
                let name = self.word().ok_or_else(|| self.unexpected())?.text;
                self.lines();
                let mut words = None;
                if self.is_word(&["in"]) {
                    let words = words.insert(Vec::new());
                    while let Some(w) = self.word() {
                        words.push(w);
                    }
                    self.lines();
                }
                Node::For(name, words, self.body()?)
            }
            "case" => {
                let of = self.word().ok_or_else(|| self.unexpected())?;
                self.lines();
                self.expect("in")?;
                let mut all = Vec::new();
                loop {
                    self.lines();
                    if self.is_word(&["esac"]) {
                        break;
                    }
                    self.is_op(Op::Open);
                    let mut patterns = Vec::new();
                    while let Some(w) = self.word() {
                        patterns.push(w);
                        self.is_op(Op::Pipe);
                    }
                    if !self.is_op(Op::Close) {
                        return Err(self.unexpected());
                    }
                    all.push((patterns, self.list()?));
                    self.is_op(Op::EndCase);
                }
                Node::Case(of, all)
            }
            "function" => {
                let name = self.word().ok_or_else(|| self.unexpected())?.text;
                if self.is_op(Op::Open) {
                    self.is_op(Op::Close);
                }
                return self.function(name).map(Some);
            }
            "[[" => {
                let mut words = Vec::new();
                loop {
                    match self.word() {
                        Some(w) if w.is(&["]]"]) => break,
                        Some(w) => words.push(w),
                        None => return Err("a `[[` in it does not end".into()),
                    }
                }
                Node::Test(words)
            }
            "then" | "else" | "elif" | "fi" | "do" | "done" | "esac" | "}" => {
                self.at -= 1;
                return Err(self.unexpected());
            }
            _ => {
                self.at -= 1;
                return Ok(None);
            }
        }))
    }
}
