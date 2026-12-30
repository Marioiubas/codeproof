//! Where a run of `make` can lead to, by the words of all that it reads.
//!
//! [`super::starts`] follows the plain forms of a Makefile. What else `make`
//! can do is not worked out. A directory beside the project is out of reach
//! only if its name is nowhere in the command, the Makefiles and the scripts
//! that they name, reached or not, and nothing in them makes names or text.

use super::starts::{joined, read, shell_script};
use regex::Regex;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A line that is longer is not read.
const MAX_LINE: usize = 16 << 10;

#[derive(Debug, Default)]
pub(super) struct Made {
    words: HashSet<String>,
    /// Something makes names or text, or a file was not read.
    is_open: bool,
    /// Something is run in a container or on another machine.
    is_far: bool,
}

fn pattern(of: &[&str]) -> Regex {
    Regex::new(&format!("(?m){}", of.join("|"))).expect("a valid pattern")
}

/// What makes names or text, or changes what `make` or its shell does. What
/// may belong here is here: it costs a remark.
static OPEN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&[
        // `$(shell …)` and all functions, `$(X:a=b)`, `$($(X))`, `$$(ls)`
        r"`|\$\$\(|\$[({][\w.-]*[^\w.)}-]",
        // `cd *`, `svc?`, `svc[12]`, `svc{1..3}`, but not `*.py` or `.*`
        r"(?:^|[^$.*\\])\*(?:\.?[^.\w]|\w|$)|[\w\s/]\?(?:[\w\s/]|$)|[\w\s/-]\[[^\]\s]+\]|\{\w+\.\.",
        // A name of two parts: `svc$(N)`, `$(P)svc`, `svc$$i`, `svc%`
        r"(?:^|[^\w-]|\w)[^\W_]\$\$?[\w({*@<^]|(?:\$[({][\w.-]+[)}]|\$\*)[^\W_]|[^\W_]%(?:[\s:/]|$)",
        // `cd ..`, which starts all that is there
        r#"(?:^|[\s"'=/(])\.\./*(?:[\s"';&|)]|$)"#,
        r"\b(?:xargs|eval|read)\b|-exec|\|\s*(?:ba|da|z)?sh\b|^\s*(?:override\s+)?define\b|^\s*[\w.-]+\s*!=",
        // `bash $(X)/run`, `$(X)/run`: a script that is not known
        r#"(?:^|[\s;&|/@"'(-])(?:(?:ba|da|z|k)?sh|source|\.|\$\(SHELL\))[ \t]+(?:-\w+[ \t]+)*["']?[^\s;&|"']*\$"#,
        r#"(?:^\t|&&|[;|])[\s@+-]*(?:\w+=\S*[ \t]+)*["']?\$[({]?\w+[)}]?/"#,
        r"SHELL\s*[:?+]*=|\.SHELLFLAGS|MAKEFLAGS|MAKEFILES|\.RECIPEPREFIX|\.SECONDEXPANSION|--eval",
    ])
});

/// What is none of that: a plain shell, `make -C ..`, a number or a version.
static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&[
        r"SHELL[ \t]*[:?+]*=[ \t]*(?:/\S*/env[ \t]+)?(?:/\S*/)?(?:ba|da|z|k|a)?sh(?:\s|$)",
        r"\.SHELLFLAGS[ \t]*[:?+]*=(?:[ \t]*(?:-[a-z]+|pipefail))+[ \t]*$",
        r"MAKEFLAGS[ \t]*[:+]?=(?:[ \t]*(?:-j\d*|--(?:no-[a-z-]+|silent|quiet|keep-going|warn-undefined-variables|jobs|output-sync)))+[ \t]*$",
        r"(?:\bsource|\.)[ \t]+\S*/bin/activate\b|\$[({]?(?:\w+[)}]?/bin|\w*BIN[)}]?)/\w+",
        r"(?i:\bg?make\b)\)?[^\n;&|]*?[ \t](?:-\w*C|--directory)[ =]*(?:\.\./?)+(?:\s|$)",
        r"\$?\$\((?:shell\s+)?(?:nproc|date|uname|git\s+describe)\b[^()\n;&`]*\)",
    ])
});

/// Lines whose words are files that are read, whatever they are called.
static READS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(&[
        r"^\s*[-s]?(include)\s([^#\n]*)|(?:\bsh|\bbash|\bsource|[\s;&|]\.)[ \t]+([^\n#;&|]*)",
    ])
});

/// A command that runs another in a container or on another machine, or a
/// variable that is one. It is not looked for in what `echo` prints.
static FAR: LazyLock<Regex> = LazyLock::new(|| {
    let begins = r#"(?:^|&&|[;|(`{]|:-|":"|-\w*c[ \t]+\\?["'])[\s@+-]*"#;
    let before = "sudo|env|exec|time|nice|nohup|command|timeout|xargs|shell|then|do|else|if|!";
    let set = r"\w+=\S*[ \t]+|\w+[ \t]*[:?+]*=[ \t]*";
    let by = "docker(?:-compose)?|podman(?:-compose)?|nerdctl|kubectl|ssh|compose|act";
    pattern(&[&format!(
        r#"{begins}(?:(?:{before})(?:[ \t]+(?:-\S+|\d\w*))*[ \t]+|{set})*(?:\S*/)?(?:{by})(?:[\s"}}]|$)"#
    )])
});

/// Whether `command` or a script of it uses what runs a command in a container
/// or on another machine.
pub(crate) fn runs_elsewhere(command: &str, root: &Path) -> bool {
    Made::new(command, root, super::starts::starts_of(command, root).1).is_far
}

impl Made {
    /// `makefiles` are those that `command` gives `make`, each with the
    /// directory it runs in.
    pub fn new(command: &str, root: &Path, makefiles: Vec<(PathBuf, String)>) -> Self {
        let mut files: Vec<PathBuf> = makefiles.iter().map(|(dir, f)| dir.join(f)).collect();
        let mut dirs: BTreeSet<PathBuf> = makefiles.into_iter().map(|(dir, _)| dir).collect();
        dirs.insert(root.to_path_buf());
        let (mut out, mut known) = (Self::default(), BTreeSet::new());
        let mut next = Some((root.to_path_buf(), command.to_string()));
        // How many words are looked for as a file.
        let mut left = 20_000_usize;
        while let Some((own, text)) = next.take() {
            let is_said = |l: &&str| !l.trim_start().starts_with('#');
            let said: Vec<&str> = text.lines().filter(is_said).collect();
            let text = joined(&said.join("\n"));
            // The patterns take long for a long line.
            let (said, long): (Vec<&str>, Vec<&str>) =
                text.lines().partition(|l| l.len() <= MAX_LINE);
            out.is_open |= !long.is_empty();
            let text = said.join("\n");
            out.is_far |= FAR.is_match(&text);
            out.is_open |= OPEN.is_match(&PLAIN.replace_all(&text, " "));
            out.name(&text);
            let find = |word: &str| {
                let dirs = std::iter::once(&own).chain(&dirs);
                let mut there = dirs.map(|d| d.join(word.trim_start_matches('/')));
                there.find(|p| p.exists())
            };
            let is_apart = |c: char| !(c.is_alphanumeric() || "._-/+@".contains(c));
            for c in READS.captures_iter(&text) {
                let words = c.get(2).or(c.get(3)).map_or("", |m| m.as_str());
                for word in words.split(is_apart).filter(|w| !w.is_empty()) {
                    let file = find(word).filter(|f| f.is_file());
                    out.is_open |= c.get(1).is_some() && file.is_none();
                    files.extend(file);
                }
            }
            let words: HashSet<&str> = text.split(is_apart).filter(|w| !w.is_empty()).collect();
            out.is_open |= words.len() > left;
            let mut names = vec!["GNUmakefile", "makefile", "Makefile"];
            if ["npm", "yarn", "bun"].iter().any(|by| text.contains(by)) {
                names.push("package.json");
                files.push(own.join("package.json"));
            }
            for word in words.into_iter().take(left) {
                left -= 1;
                let Some(path) = find(word) else {
                    out.is_open |= word.ends_with(".sh");
                    continue;
                };
                // A link has another name than what it leads to.
                if let Ok(to) = crate::paths::canonicalize(&path) {
                    let way = own.ancestors().find_map(|a| to.strip_prefix(a).ok());
                    out.name(&way.unwrap_or(&to).to_string_lossy());
                }
                files.extend(names.iter().map(|n| path.join(n)).filter(|f| f.is_file()));
                files.extend(shell_script(&path).map(|_| path));
            }
            while let (None, Some(file)) = (&next, files.pop()) {
                let is_package = file.ends_with("package.json");
                if !known.insert(file.clone()) || is_package && !file.exists() {
                    continue;
                }
                let text = read(&file).filter(|_| known.len() <= 100);
                out.is_open |= text.is_none();
                let mut text = text.unwrap_or_default();
                if is_package {
                    let all: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
                    text = all["scripts"].to_string();
                }
                // What is `$(…)` for a shell is written `$$(…)` for `make`.
                if is_package || shell_script(&file).is_some() {
                    text = text.replace("$(", "$$(");
                }
                next = file.parent().map(|dir| (dir.to_path_buf(), text));
            }
        }
        out
    }

    fn name(&mut self, text: &str) {
        let words = text.split(|c: char| !c.is_alphanumeric());
        self.words.extend(words.map(str::to_lowercase));
    }

    /// Whether it can lead to the directory `name`. `svc-$*` makes one of
    /// parts, so each part is looked for.
    pub fn can_lead_to(&self, name: &str) -> bool {
        let mut parts = name.split(|c: char| !c.is_alphanumeric());
        self.is_open || parts.all(|p| self.words.contains(&p.to_lowercase()))
    }
}
