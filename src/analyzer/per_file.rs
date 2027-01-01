//! What is read once of a file, and asked for each of its tests.

use std::cell::RefCell;
use std::rc::Rc;

/// What was read of the last file, with its text: another file of the same
/// place in memory is not taken for it.
pub(super) type Last<T> = RefCell<Option<(String, Rc<T>)>>;

/// What `read` makes of `source`, read again only for another text.
pub(super) fn of_file<T>(last: &Last<T>, source: &str, read: impl FnOnce(&str) -> T) -> Rc<T> {
    if let Some((text, known)) = &*last.borrow()
        && text == source
    {
        return known.clone();
    }
    let new = Rc::new(read(source));
    *last.borrow_mut() = Some((source.to_string(), new.clone()));
    new
}

/// The words of a text, and where each begins.
pub(super) fn placed_words(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    source
        .split(move |c: char| !word(c))
        .filter(|w| !w.is_empty())
        .map(|w| (w.as_ptr() as usize - source.as_ptr() as usize, w))
}
