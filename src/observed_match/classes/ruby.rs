//! The classes and modules of Ruby files, by their indentation.

use super::{Class, Family, Parts, Steps, plain, texts};
use crate::language::Language;
use regex::Regex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

fn constant(name: &str) -> Vec<String> {
    let of = name.split("::").filter(|p| !p.is_empty());
    of.map(str::to_string).collect()
}

/// Reads the Ruby files among `files`.
pub(super) fn read(root: &Path, files: &[String]) -> Family {
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(\s*)(?:class|module)\s+([A-Z][\w:]*)(?:\s*<\s*([\w:]+))?")
            .expect("a valid pattern")
    });
    static SHARED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:include|prepend|extend)\b[\s(]*([A-Z][\w:]*(?:\s*,\s*[A-Z][\w:]*)*)")
            .expect("a valid pattern")
    });
    // `def test_a`, `test "charge doubles" do`.
    static OWN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*(?:(?:private\s+)?def\s+(\w+[?!]?)|(?:test|it|should|specify)[\s(]+(?:"([^"]*)"|'([^']*)'))"#)
            .expect("a valid pattern")
    });
    let mut classes: Vec<Class> = Vec::new();
    let mut bases: Vec<Vec<Vec<String>>> = Vec::new();
    for (file, _, text) in texts(root, files, &[Language::Ruby]) {
        let mut open: Vec<(usize, usize)> = Vec::new();
        for line in text.lines() {
            let own = line.trim_start();
            if own.is_empty() || own.starts_with('#') {
                continue;
            }
            let indent = line.len() - own.len();
            while open.last().is_some_and(|(at, _)| indent <= *at) {
                open.pop();
            }
            if let Some(c) = HEAD.captures(line) {
                let mut path = open
                    .last()
                    .map_or(Vec::new(), |&(_, c)| classes[c].path.clone());
                path.extend(constant(&c[2]));
                open.push((indent, classes.len()));
                bases.push(c.get(3).map(|b| constant(b.as_str())).into_iter().collect());
                classes.push(Class {
                    file,
                    path,
                    part: true,
                    ..Class::default()
                });
                continue;
            }
            let Some(&(_, class)) = open.last() else {
                continue;
            };
            if let Some(c) = SHARED.captures(line) {
                // The last that is included is looked at first.
                for name in c[1].split(',').rev() {
                    bases[class].insert(0, constant(name.trim()));
                }
            } else if let Some(c) = OWN.captures(line) {
                let name = c.get(1).or(c.get(2)).or(c.get(3));
                classes[class].own.extend(name.map(|n| plain(n.as_str())));
            }
        }
    }
    let mut family = Family::new(classes);
    let mut whole: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for (i, c) in family.all.iter().enumerate() {
        whole.entry(c.path.clone()).or_default().push(i);
    }
    // A constant is looked for in the modules around, from the inner ones on.
    let find = |class: usize, name: &[String]| -> Vec<Parts> {
        let own = &family.all[class].path;
        for n in (0..own.len()).rev() {
            let path = [&own[..n], name].concat();
            if let Some(of) = whole.get(&path).filter(|_| path != *own) {
                return family.as_classes(of.clone());
            }
        }
        // A module that is included in one of those has it.
        let all = name.last().map_or(&[][..], |n| family.called(n));
        let of = all
            .iter()
            .copied()
            .filter(|&c| family.all[c].path.ends_with(name));
        family.as_classes(of.filter(|c| *c != class).collect())
    };
    let steps: Vec<Steps> = bases
        .iter()
        .enumerate()
        .map(|(i, bases)| bases.iter().map(|b| find(i, b)).collect())
        .collect();
    family.steps = steps;
    family
}
