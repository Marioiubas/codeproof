//! Which environment Jest runs a test file in, by what the project's scripts
//! and configuration say.
//!
//! A directory's `package.json` may start Jest in several ways, and one
//! configuration may hold several projects. Each is a [`Project`]: the files
//! it is for, where that can be read, and whether it is run in jsdom. A file
//! is in jsdom when every project that may be the one it is in says so.

use super::setup::read;
use globset::{GlobBuilder, GlobMatcher};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// What one configuration, or one of its `projects`, says.
#[derive(Debug, Clone)]
pub(super) struct Project {
    jsdom: bool,
    /// The directory its patterns start at, and the patterns of `testMatch`:
    /// `false` for one with a `!`. `None` where they were not understood.
    files: Option<(PathBuf, Vec<(bool, GlobMatcher)>)>,
}

impl Project {
    fn all(jsdom: bool) -> Self {
        Self { jsdom, files: None }
    }

    fn may_have(&self, file: &Path) -> bool {
        let Some((root, patterns)) = &self.files else {
            return true;
        };
        let Ok(rel) = file.strip_prefix(root) else {
            return false;
        };
        let has = |with: bool| patterns.iter().any(|(w, g)| *w == with && g.is_match(rel));
        has(true) && !has(false)
    }
}

/// Whether Jest runs `file` in jsdom.
pub(super) fn in_jsdom(projects: &[Project], file: &Path) -> bool {
    let mut its = projects.iter().filter(|p| p.may_have(file)).peekable();
    its.peek().is_some() && its.all(|p| p.jsdom)
}

/// Other ways to start Jest, whose own configuration has jsdom.
const IN_JSDOM: &[&str] = &[
    "react-scripts test",
    "craco test",
    "react-app-rewired test",
    "vue-cli-service test:unit",
];
/// Presets and builders with jsdom in them.
const PRESETS: &[&str] = &[
    "jest-preset-angular",
    "@angular-builders/jest",
    "@vue/cli-plugin-unit-jest",
];
const OTHERS: &[&str] = &["vitest", "mocha", "karma"];

fn names_jest(script: &str) -> bool {
    script.contains("jest") || IN_JSDOM.iter().any(|w| script.contains(w))
}

/// The commands of a script that start Jest.
fn runs(script: &str) -> impl Iterator<Item = &str> {
    let is = |word: &str| {
        let word = word.trim_matches(['"', '\'']);
        let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
        matches!(name, "jest" | "jest.js" | "jest-cli") || name.starts_with("jest@")
    };
    let parts = script.split(['&', ';', '|', '\n']);
    parts.filter(move |p| p.split_whitespace().any(is) || IN_JSDOM.iter().any(|w| p.contains(w)))
}

/// The value of an option, as `--name value`, `--name=value` or in quotes.
fn option<'c>(command: &'c str, names: &[&str]) -> Option<&'c str> {
    let value = names.iter().find_map(|o| {
        let mut all = command.match_indices(o);
        all.find_map(|(i, _)| {
            let rest = command[i + o.len()..].strip_prefix(['=', ' '])?;
            command[..i].ends_with(char::is_whitespace).then_some(rest)
        })
    })?;
    let value = value.trim_start();
    match value.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        Some(q) => value[1..].split(q).next(),
        None => value.split_whitespace().next(),
    }
}

/// `--env=jsdom` in a command that runs Jest: whether it is jsdom.
fn environment_option(command: &str) -> Option<bool> {
    option(
        command,
        &["--env", "--testEnvironment", "--test-environment"],
    )
    .map(|v| v.contains("jsdom"))
}

/// What Jest runs by the configuration a command names, from `dir`. One that
/// was not read may say anything, which is held against no test.
fn named_config(command: &str, dir: &Path) -> Option<Vec<Project>> {
    if !command.contains("jest") {
        return None;
    }
    let named = option(command, &["--config", "-c"])?;
    // `--config '{"testEnvironment": "jsdom"}'`
    if named.starts_with('{') {
        return Some(projects(named, dir));
    }
    let path = joined(dir, named);
    let text = read(&path);
    Some(match text.zip(path.parent()) {
        Some((text, dir)) => projects(&text, dir),
        None => vec![Project::all(false)],
    })
}

/// What the project's test command says that Jest runs, from `dir`, and
/// whether it also starts Jest without saying it: `jest --env=jsdom ui; cd api
/// && jest`.
pub(super) fn commanded(command: &str, dir: &Path) -> (Option<Vec<Project>>, bool) {
    let mut all: Vec<&str> = runs(command).collect();
    if all.len() < 2 {
        // `npm test -- --env=jsdom`
        all = vec![command];
    }
    let mut named: Option<Vec<Project>> = None;
    let mut plain = false;
    for run in all {
        match environment_option(run) {
            Some(jsdom) => (named.get_or_insert_default()).push(Project::all(jsdom)),
            None => match named_config(run, dir) {
                Some(projects) => named.get_or_insert_default().extend(projects),
                None => plain = true,
            },
        }
    }
    (named, plain)
}

/// The scripts that `from` run, themselves included, by the names that
/// `npm run`, `yarn` and the like are given.
fn closure<'j>(scripts: &[(&'j str, &'j str)], from: Vec<usize>) -> Vec<&'j str> {
    let mut seen: BTreeSet<usize> = from.iter().copied().collect();
    let mut next = from;
    let mut out = Vec::new();
    while let Some(i) = next.pop() {
        out.push(scripts[i].1);
        next.extend(named_scripts(scripts, scripts[i].1).filter(|i| seen.insert(*i)));
    }
    out
}

/// The scripts a command names for npm or one of its kind to run.
fn named_scripts(scripts: &[(&str, &str)], command: &str) -> impl Iterator<Item = usize> {
    const RUNNERS: &[&str] = &[
        "npm",
        "pnpm",
        "yarn",
        "bun",
        "npm-run-all",
        "run-s",
        "run-p",
        "concurrently",
    ];
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '&' | ';' | '|' | '(' | ')');
    let words = || command.split(ends);
    let mut names: BTreeSet<&str> = BTreeSet::new();
    if words().any(|w| RUNNERS.contains(&w.strip_prefix("npm:").map_or(w, |_| "npm"))) {
        names.extend(words().map(|w| w.strip_prefix("npm:").unwrap_or(w)));
        if names.contains("t") {
            names.insert("test");
        }
    }
    let of: Vec<usize> = (scripts.iter().enumerate())
        .filter(|(_, (k, _))| {
            // `run-p test:*`
            let family = k.rsplit_once(':').map(|(f, _)| format!("{f}:*"));
            names.contains(k) || family.is_some_and(|f| names.contains(f.as_str()))
        })
        .map(|(i, _)| i)
        .collect();
    of.into_iter()
}

/// What a directory's `package.json` and configuration files say Jest runs,
/// and whether its tests are for something else.
pub(super) fn configured(
    dir: &Path,
    package: &Value,
    command: Option<&str>,
) -> (Vec<Project>, bool) {
    let scripts: Vec<(&str, &str)> = package
        .get("scripts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)))
        .collect();
    let other = |s: &&&str| OTHERS.iter().any(|w| s.contains(w));
    let says = |used: &Vec<&str>| used.iter().any(|s| names_jest(s) || other(&s));
    // Those the command runs, those for tests, or whichever there are.
    let tests = |(i, (k, _)): (usize, &(&str, &str))| k.contains("test").then_some(i);
    let used = [
        command.map_or_else(Vec::new, |c| named_scripts(&scripts, c).collect()),
        scripts.iter().enumerate().filter_map(tests).collect(),
        (0..scripts.len()).collect(),
    ];
    let used = used.into_iter().map(|from| closure(&scripts, from));
    let used = used.into_iter().find(says).unwrap_or_default();
    let has = |name: &str| {
        ["dependencies", "devDependencies"]
            .iter()
            .any(|d| package.get(d).is_some_and(|d| d.get(name).is_some()))
    };
    let not_jest = match used.is_empty() {
        // A `jest.config.js` that was left behind.
        true => has("vitest") && !["jest", "ts-jest", "react-scripts"].iter().any(|n| has(n)),
        false => !used.iter().any(|s| names_jest(s)),
    };

    let mut out = Vec::new();
    // Whether something runs Jest with what it finds in the directory.
    let mut plain = false;
    let mut runs = used.iter().flat_map(|s| runs(s)).peekable();
    plain |= runs.peek().is_none();
    for run in runs {
        let own = environment_option(run)
            .map(|e| vec![Project::all(e)])
            .or_else(|| named_config(run, dir))
            .or_else(|| {
                IN_JSDOM.iter().find(|w| run.contains(*w))?;
                let changed = ["craco.config.js", "craco.config.ts", "config-overrides.js"];
                let changed = changed.iter().find_map(|f| read(&dir.join(f)));
                let changed = changed.and_then(|t| environment(&t, &t));
                Some(vec![Project::all(changed.unwrap_or(true))])
            });
        match own {
            Some(own) => out.extend(own),
            None => plain = true,
        }
    }
    if plain {
        let before = out.len();
        let own = package.get("jest").map(ToString::to_string);
        let exts = ["js", "cjs", "mjs", "ts", "cts", "mts", "json"].iter();
        let files = exts.filter_map(|ext| read(&dir.join(format!("jest.config.{ext}"))));
        out.extend(
            own.into_iter()
                .chain(files)
                .take(1)
                .flat_map(|t| projects(&t, dir)),
        );
        let angular = || {
            let text = read(&dir.join("angular.json"))?;
            let builders = [
                "@angular-builders/jest",
                "@angular-devkit/build-angular:jest",
            ];
            builders.iter().any(|b| text.contains(b)).then_some(())
        };
        let known = out.iter().any(|p| p.jsdom);
        if !known && angular().is_some() {
            out.clear();
            out.push(Project::all(true));
        } else if !out.is_empty() && out.len() == before {
            // `jest --env=jsdom ui && jest api`: the second has what Jest has
            // without a configuration, which is Node.
            out.push(Project::all(false));
        }
    }
    (out, not_jest)
}

/// `path` from `dir`, without the `..` in it.
fn joined(dir: &Path, path: &str) -> PathBuf {
    let mut out = dir.to_path_buf();
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// JavaScript, or JSON that allows them, without its comments.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == '\\' {
                    out.extend(chars.next());
                } else if c == q || (c == '\n' && q != '`') {
                    quote = None;
                }
            }
            None if matches!(c, '"' | '\'' | '`') => {
                quote = Some(c);
                out.push(c);
            }
            None if c == '/' && chars.peek() == Some(&'/') => {
                while chars.next_if(|c| *c != '\n').is_some() {}
            }
            None if c == '/' && chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            None => out.push(c),
        }
    }
    out
}

/// What follows each `name:`, `"name":`, `c.name =` and `c["name"] =`: neither
/// a longer name nor a word in some text.
fn given<'t>(text: &'t str, name: &'t str) -> impl Iterator<Item = &'t str> {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    text.match_indices(name).filter_map(move |(i, w)| {
        let rest = &text[i + w.len()..];
        if text[..i].ends_with(word) || rest.starts_with(word) {
            return None;
        }
        let rest = rest.trim_start_matches(['"', '\'']).trim_start();
        let rest = rest.strip_prefix(']').unwrap_or(rest).trim_start();
        let set = rest
            .strip_prefix('=')
            .filter(|r| !r.starts_with(['=', '>']));
        rest.strip_prefix(':').or(set).map(str::trim_start)
    })
}

/// Whether a configuration's environment is jsdom, if it says. `whole` is the
/// file it is in, for `const env = "jsdom"`.
fn environment(text: &str, whole: &str) -> Option<bool> {
    let end = |v: &'_ str| v.split([',', '\n', '}', ';']).next().unwrap_or("").len();
    let mut jsdom = None;
    for value in given(text, "testEnvironment") {
        let mut value = value[..end(value)].trim();
        let name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        if !value.is_empty() && value.chars().all(name) {
            let mut all = given(whole, value);
            value = match (all.next(), all.next()) {
                (Some(only), None) => &only[..end(only)],
                _ => "",
            };
        }
        // `CI ? "node" : "jsdom"` and `process.env.IN || "jsdom"` are neither,
        // and an environment of the project's own may do anything.
        let open = ["?", "|", "&", "./", "<rootDir>"];
        let is = value.contains("jsdom") && !open.iter().any(|w| value.contains(w));
        jsdom = Some(jsdom.unwrap_or(true) && is);
    }
    // `delete config.testEnvironment`
    if whole.contains("delete ") {
        jsdom = jsdom.map(|_| false);
    }
    jsdom.or_else(|| PRESETS.iter().any(|p| text.contains(p)).then_some(true))
}

/// The elements of a list, given what comes after its `[`.
fn elements(text: &str) -> Vec<&str> {
    let (mut depth, mut quote, mut start) = (0usize, None, 0);
    let mut out = Vec::new();
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if let Some(q) = quote {
            if !escaped && c == q {
                quote = None;
            }
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            '{' | '[' | '(' => depth += 1,
            '}' | ')' => depth = depth.saturating_sub(1),
            ']' if depth > 0 => depth -= 1,
            ',' | ']' if depth == 0 => {
                out.push(text[start..i].trim());
                start = i + 1;
                if c == ']' {
                    break;
                }
            }
            _ => {}
        }
    }
    out.retain(|e| !e.is_empty());
    out
}

/// The text in quotes that all of `written` is.
fn literal(written: &str) -> Option<&str> {
    let q = written
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let inner = written.strip_prefix(q)?.strip_suffix(q)?;
    (!inner.contains([q, '\\', '$'])).then_some(inner)
}

/// What the configuration `text`, in `dir`, says Jest runs.
fn projects(text: &str, dir: &Path) -> Vec<Project> {
    let text = &without_comments(text);
    let mut out = Vec::new();
    let list = given(text, "projects").find_map(|l| l.strip_prefix('['));
    for e in list.map(elements).unwrap_or_default() {
        if e.starts_with('{') {
            out.push(project(e, text, dir));
        } else if let Some(path) = literal(e) {
            // Of a directory, the configuration in it is read there.
            let path = path.trim_start_matches("<rootDir>").trim_start_matches('/');
            let path = joined(dir, path);
            if let Some((text, dir)) = read(&path).zip(path.parent()) {
                let text = without_comments(&text);
                out.push(project(&text, &text, dir));
            }
        } else {
            out.push(Project::all(false));
        }
    }
    if out.is_empty() {
        out.push(project(text, text, dir));
    }
    out
}

/// One project: `text`, of the file `whole`.
fn project(text: &str, whole: &str, dir: &Path) -> Project {
    // `preset: "../jest.preset.js"`, `...require("./jest.base")`
    let shared = || {
        text.split(['"', '\'', '`'])
            .filter(|p| p.starts_with("./") || p.starts_with("../"))
            .take(8)
            .flat_map(|p| ["", ".js", ".cjs", ".ts", ".json"].map(|ext| format!("{p}{ext}")))
            .filter_map(|p| read(&dir.join(p)))
            .find_map(|t| {
                let t = without_comments(&t);
                environment(&t, &t)
            })
    };
    Project {
        // Jest's own default is Node.
        jsdom: environment(text, whole).or_else(shared).unwrap_or(false),
        files: matched(text, dir),
    }
}

/// The files that `testMatch` says, or `None` when that was not understood.
fn matched(text: &str, dir: &Path) -> Option<(PathBuf, Vec<(bool, GlobMatcher)>)> {
    let mut lists = given(text, "testMatch");
    let list = lists.next()?.strip_prefix('[')?;
    if lists.next().is_some() || given(text, "testRegex").next().is_some() {
        return None;
    }
    let mut roots = given(text, "rootDir");
    let root = match roots.next() {
        Some(root) => joined(dir, literal(root.split([',', '\n', '}']).next()?.trim())?),
        None => dir.to_path_buf(),
    };
    let pattern = |e: &str| {
        let e = literal(e)?;
        let (with, e) = e.strip_prefix('!').map_or((true, e), |e| (false, e));
        let rel = e.strip_prefix("<rootDir>/");
        let glob = rel.or(e.starts_with("**/").then_some(e))?;
        // `**/?(*.)+(spec|test).js`
        if glob.contains('(') {
            return None;
        }
        let glob = GlobBuilder::new(glob)
            .literal_separator(true)
            .build()
            .ok()?;
        Some((with, glob.compile_matcher()))
    };
    let patterns: Option<Vec<_>> = elements(list).into_iter().map(pattern).collect();
    Some((root, patterns?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_is_what_is_written() {
        for (text, is) in [
            ("module.exports = { testEnvironment: 'jsdom' }", Some(true)),
            (
                r#"{"testEnvironment":"jest-environment-jsdom"}"#,
                Some(true),
            ),
            ("{ testEnvironment: 'node' }", Some(false)),
            ("{ testEnvironmentOptions: { url: 'http://jsdom' } }", None),
            (
                "projects: [{ testEnvironment: 'node' }, { testEnvironment: 'jsdom' }]",
                Some(false),
            ),
            ("{ preset: 'jest-preset-angular' }", Some(true)),
            ("{ verbose: true }", None),
            // What `jest --init` writes, with jsdom chosen and with Node.
            (
                "const config = {\n  // The test environment that will be used for testing\n  \
                 testEnvironment: \"jsdom\",\n\n  // Options that will be passed to the \
                 testEnvironment\n  // testEnvironmentOptions: {},\n};",
                Some(true),
            ),
            (
                "const config = {\n  // The test environment that will be used for testing\n  \
                 // testEnvironment: \"jest-environment-node\",\n};",
                None,
            ),
            ("{\n  // testEnvironment: 'jsdom',\n  bail: 1 }", None),
            ("{ /* testEnvironment: 'jsdom', */ bail: 1 }", None),
            (
                "{ roots: ['http://x'], testEnvironment: 'jsdom' }",
                Some(true),
            ),
            ("{ testEnvironment: 'node' // not jsdom\n }", Some(false)),
            ("{ testEnvironment: ci ? 'node' : 'jsdom' }", Some(false)),
            (
                "const env = 'jsdom';\nx = { testEnvironment: env }",
                Some(true),
            ),
            (
                "let env = 'jsdom';\nenv = 'node';\nx = { testEnvironment: env }",
                Some(false),
            ),
            ("c.testEnvironment = 'jsdom';", Some(true)),
            ("c['testEnvironment'] = 'jsdom'", Some(true)),
            ("if (c.testEnvironment == 'jsdom') {}", None),
            ("{ testEnvironment: './jsdom-env.js' }", Some(false)),
        ] {
            let text = &without_comments(text);
            assert_eq!(environment(text, text), is, "{text}");
        }
        for (command, is) in [
            ("jest --env=jsdom", Some(true)),
            ("npx jest --env node src", Some(false)),
            ("jest --environment", None),
            ("jest", None),
        ] {
            assert_eq!(environment_option(command), is, "{command}");
        }
    }

    #[test]
    fn a_file_is_in_the_projects_that_match_it() {
        let dir = Path::new("/r");
        let text = "module.exports = { projects: [\n\
                    { displayName: 'ui, a', testEnvironment: 'jsdom', testMatch: ['<rootDir>/ui/**/*.test.js', '!**/node/**'] },\n\
                    { testMatch: ['**/api/*.test.js'] } ] };";
        for (file, is) in [
            ("/r/ui/a.test.js", true),
            ("/r/ui/b/a.test.js", true),
            ("/r/ui/node/a.test.js", false),
            ("/r/ui/api/a.test.js", false),
            ("/r/api/a.test.js", false),
            ("/r/a.test.js", false),
        ] {
            assert_eq!(
                in_jsdom(&projects(text, dir), Path::new(file)),
                is,
                "{file}"
            );
        }
    }

    #[test]
    fn a_script_runs_those_it_names() {
        let scripts = [
            ("test", "npm run unit && run-p lint:*"),
            ("unit", "jest"),
            ("lint:js", "eslint ."),
            ("e2e", "mocha e2e"),
        ];
        let of = |c: &str| closure(&scripts, named_scripts(&scripts, c).collect());
        assert_eq!(of("npm test").len(), 3);
        assert_eq!(of("yarn e2e --bail"), ["mocha e2e"]);
        assert!(of("npx jest unit").is_empty());
        assert_eq!(runs("eslint jest.config.js && npx jest --ci").count(), 1);
    }
}
