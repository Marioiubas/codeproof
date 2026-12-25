//! What the reading of a file's tests says of its places: which assertion
//! counts, and where nothing can fail a test.
//!
//! A subtest is judged by what is read here, whether its body stands in the
//! test, is a function that is handed over, or calls one: each function of
//! the file is read as if it were a test. So there is one answer to whether a
//! check can fail the test, that of [`super::inert`] and the rules of each
//! language, and none for subtests alone.

use super::inert::{Span, is_closure, is_function, span};
use crate::walk::{Visit, preorder};
use std::cell::RefCell;
use tree_sitter::Node;

thread_local! {
    /// What is noted while someone asks for it.
    static NOTED: RefCell<Option<Noted>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct Noted {
    credited: Vec<usize>,
    dead: Vec<Span>,
    bodies: Vec<Span>,
}

/// What a file's functions check, read as tests.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    /// Where the assertions stand that count, in order.
    credited: Vec<usize>,
    /// Where nothing can fail the test, the outermost, in order.
    dead: Vec<Span>,
}

impl Reading {
    /// Where the assertions that count stand in `span`.
    pub fn places(&self, (from, to): Span) -> &[usize] {
        let first = self.credited.partition_point(|s| *s < from);
        let last = self.credited.partition_point(|s| *s < to);
        &self.credited[first..last.max(first)]
    }

    /// The part around `at` where nothing can fail the test.
    pub fn dead_at(&self, at: usize) -> Option<Span> {
        let i = self.dead.partition_point(|s| s.0 <= at);
        let near = self.dead[..i].last()?;
        (at < near.1).then_some(*near)
    }
}

fn note(what: impl FnOnce(&mut Noted)) {
    NOTED.with_borrow_mut(|noted| {
        if let Some(noted) = noted {
            what(noted);
        }
    });
}

/// Notes a body that is read as a test, and where nothing in it counts.
pub(super) fn note_body(body: Node<'_>, dead: &[Span]) {
    note(|n| {
        n.bodies.push(span(body));
        n.dead.extend(dead);
    });
}

/// Notes an assertion, and whether it counts.
pub(super) fn note_assertion(at: Node<'_>, counts: bool) {
    note(|n| match counts {
        true => n.credited.push(at.start_byte()),
        false => n.dead.push(span(at)),
    });
}

/// What `analysis` notes on this thread.
pub(super) fn during(analysis: impl FnOnce()) -> Reading {
    NOTED.set(Some(Noted::default()));
    analysis();
    let mut of = NOTED.take().unwrap_or_default();
    of.credited.sort_unstable();
    of.credited.dedup();
    Reading {
        credited: of.credited,
        dead: super::decl::outermost(of.dead),
    }
}

/// The functions of a file that no test was read with, the outermost, and
/// the body of each; none when nobody asks. To be called when all tests of
/// the file were read.
pub(super) fn others<'t>(
    root: Node<'t>,
    source: &str,
    body_of: impl Fn(Node<'t>) -> Option<Node<'t>>,
) -> Vec<(Node<'t>, Node<'t>)> {
    let Some(mut read) = NOTED.with_borrow(|n| Some(n.as_ref()?.bodies.clone())) else {
        return Vec::new();
    };
    read.sort_unstable();
    let mut out = Vec::new();
    preorder(root, |n, _| {
        let made = matches!(
            n.kind(),
            "constructor_declaration" | "compact_constructor_declaration"
        );
        if !(made || is_function(n.kind()) || is_closure(n, source)) {
            return Visit::Descend;
        }
        let Some(body) = body_of(n) else {
            return Visit::Descend;
        };
        let (from, to) = span(n);
        let first = read.partition_point(|b| b.0 < from);
        let mut inside = read[first..].iter().take_while(|b| b.0 < to);
        match inside.next() {
            None => {
                out.push((n, body));
                Visit::Skip
            }
            Some(b) if *b == span(body) => Visit::Skip,
            // `describe("pay", () => { … })`
            Some(_) => Visit::Descend,
        }
    });
    out
}
