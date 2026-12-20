//! TypeScript / JavaScript path aliases (v0.37): `compilerOptions.paths`
//! and `baseUrl` of the nearest `tsconfig.json` or `jsconfig.json`.
//!
//! The configuration is read as JSONC (comments and trailing commas), and
//! `extends` is followed to relative files. An alias resolves only when
//! exactly one of its substitutions names a module of the repository; the
//! index abstains when several do, when none does, and when the
//! configuration extends a package (whose `paths` cannot be seen).

use super::cache::Probes;
use super::{Module, Resolved, normalize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How many `extends` hops are followed.
const MAX_EXTENDS: usize = 8;

/// The effective alias settings of one configuration file.
#[derive(Debug, Default)]
struct Aliases {
    /// `baseUrl`, repository-relative.
    base_url: Option<String>,
    /// `paths`: pattern → substitutions, repository-relative.
    paths: Vec<(String, Vec<String>)>,
    /// Why aliases under this configuration cannot be resolved (an
    /// `extends` naming a package or a missing file, invalid JSON).
    poisoned: Option<&'static str>,
}

/// Configurations found so far, per directory.
#[derive(Default)]
pub(super) struct TsConfigs {
    nearest: Mutex<BTreeMap<PathBuf, Option<Arc<Aliases>>>>,
}

/// Removes `//` and `/* */` comments and trailing commas, outside strings.
pub fn strip_jsonc(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                out.push(b'"');
                i += 1;
                while i < b.len() {
                    out.push(b[i]);
                    if b[i] == b'\\' && i + 1 < b.len() {
                        out.push(b[i + 1]);
                        i += 2;
                        continue;
                    }
                    i += 1;
                    if b[i - 1] == b'"' {
                        break;
                    }
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            b',' => {
                // A trailing comma: the next significant byte closes.
                let mut j = i + 1;
                loop {
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if b.get(j) == Some(&b'/') && b.get(j + 1) == Some(&b'/') {
                        while j < b.len() && b[j] != b'\n' {
                            j += 1;
                        }
                    } else if b.get(j) == Some(&b'/') && b.get(j + 1) == Some(&b'*') {
                        j += 2;
                        while j < b.len() && !(b[j] == b'*' && b.get(j + 1) == Some(&b'/')) {
                            j += 1;
                        }
                        j += 2;
                    } else {
                        break;
                    }
                }
                if !matches!(b.get(j), Some(b'}') | Some(b']')) {
                    out.push(b',');
                }
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// `dir` relative to `root`, with `/` separators, if it is inside it.
fn rel_dir(root: &Path, dir: &Path) -> Option<String> {
    let rel = dir.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

fn join_rel(dir: &str, path: &str) -> Option<String> {
    if path.starts_with('/') {
        return None;
    }
    normalize(&format!("{dir}/{path}"))
}

/// Reads the configuration at `path` and the relative files it extends.
fn load(root: &Path, path: &Path, probes: &Probes, depth: usize) -> Aliases {
    let poisoned = |why| Aliases {
        poisoned: Some(why),
        ..Aliases::default()
    };
    if depth > MAX_EXTENDS {
        return poisoned("tsconfig extends too deep");
    }
    let Some(text) = probes.read(path) else {
        return poisoned("tsconfig extends a missing file");
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&strip_jsonc(&text)) else {
        return poisoned("unreadable tsconfig");
    };
    let Some(dir) = path.parent() else {
        return poisoned("unreadable tsconfig");
    };
    let Some(rel) = rel_dir(root, dir) else {
        return poisoned("tsconfig outside the repository");
    };
    let mut out = Aliases::default();
    let extends: Vec<&str> = match json.get("extends") {
        Some(serde_json::Value::String(s)) => vec![s.as_str()],
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).collect(),
        _ => Vec::new(),
    };
    for e in extends {
        if !(e.starts_with("./") || e.starts_with("../")) {
            return poisoned("tsconfig extends a package");
        }
        let mut target = dir.join(e);
        if !e.ends_with(".json") && probes.read(&target).is_none() {
            target = dir.join(format!("{e}.json"));
        }
        let base = load(root, &target, probes, depth + 1);
        if base.poisoned.is_some() {
            return base;
        }
        // Later bases override earlier ones, setting by setting.
        if base.base_url.is_some() {
            out.base_url = base.base_url;
        }
        if !base.paths.is_empty() {
            out.paths = base.paths;
        }
    }
    let opts = json.get("compilerOptions");
    if let Some(b) = opts.and_then(|o| o.get("baseUrl")).and_then(|v| v.as_str()) {
        match join_rel(&rel, b) {
            Some(b) => out.base_url = Some(b),
            None => return poisoned("baseUrl outside the repository"),
        }
    }
    if let Some(p) = opts
        .and_then(|o| o.get("paths"))
        .and_then(|v| v.as_object())
    {
        // Relative to baseUrl when there is one, else to this file.
        let base = out.base_url.clone().unwrap_or_else(|| rel.clone());
        out.paths = p
            .iter()
            .map(|(k, v)| {
                let subs = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str())
                    .filter_map(|s| join_rel(&base, s))
                    .collect();
                (k.clone(), subs)
            })
            .collect();
    }
    out
}

impl TsConfigs {
    /// The aliases of the configuration nearest to `dir` (within `root`).
    fn nearest(&self, root: &Path, dir: &Path, probes: &Probes) -> Option<Arc<Aliases>> {
        if let Some(hit) = self.nearest.lock().ok()?.get(dir) {
            return hit.clone();
        }
        let mut found = None;
        for name in ["tsconfig.json", "jsconfig.json"] {
            let p = dir.join(name);
            if probes.read(&p).is_some() {
                found = Some(Arc::new(load(root, &p, probes, 0)));
                break;
            }
        }
        if found.is_none() && dir != root && dir.starts_with(root) {
            found = dir
                .parent()
                .and_then(|parent| self.nearest(root, parent, probes));
        }
        self.nearest
            .lock()
            .ok()?
            .insert(dir.to_path_buf(), found.clone());
        found
    }

    /// Resolves a bare specifier through the aliases that govern the file
    /// at `abs_path` (`rel_path` in the repository). `None` when no
    /// configuration applies to it.
    pub(super) fn resolve(
        &self,
        abs_path: &Path,
        rel_path: &str,
        spec: &str,
        ms: &BTreeMap<String, Module>,
        probes: &Probes,
    ) -> Option<Resolved> {
        let depth = rel_path.split('/').count();
        let root = abs_path.ancestors().nth(depth)?;
        let dir = abs_path.parent()?;
        let aliases = self.nearest(root, dir, probes)?;
        if let Some(why) = aliases.poisoned {
            // Only what looks like an alias: `react` is still a package.
            return looks_like_alias(spec).then_some(Resolved::Abstain(why));
        }
        // `paths`: an exact key, else the pattern with the longest prefix.
        let mut best: Option<(usize, &Vec<String>, &str)> = None;
        for (pattern, subs) in &aliases.paths {
            if pattern == spec {
                best = Some((usize::MAX, subs, ""));
                break;
            }
            if let Some((pre, post)) = pattern.split_once('*')
                && spec.len() >= pre.len() + post.len()
                && spec.starts_with(pre)
                && spec.ends_with(post)
                && best.is_none_or(|(n, _, _)| pre.len() > n)
            {
                best = Some((pre.len(), subs, &spec[pre.len()..spec.len() - post.len()]));
            }
        }
        if let Some((_, subs, star)) = best {
            let mut hits: Vec<String> = Vec::new();
            for s in subs {
                let target = s.replacen('*', star, 1);
                if let Some(id) = module_at(&target, ms)
                    && !hits.contains(&id)
                {
                    hits.push(id);
                }
            }
            return Some(match hits.len() {
                0 => Resolved::Abstain("unresolved path alias"),
                1 => Resolved::Module(hits.remove(0)),
                _ => Resolved::Abstain("ambiguous path alias"),
            });
        }
        // `baseUrl` alone: a module under it, else a package.
        if let Some(base) = &aliases.base_url
            && let Some(target) = join_rel(base, spec)
            && let Some(id) = module_at(&target, ms)
        {
            return Some(Resolved::Module(id));
        }
        None
    }
}

/// A specifier that is conventionally a path alias, never a package.
pub(super) fn looks_like_alias(spec: &str) -> bool {
    spec.starts_with("@/") || spec.starts_with("~/") || spec.starts_with('#')
}

/// The module a repository-relative path names (`a/b`, `a/b.ts`,
/// `a/b/index`), if any.
pub(super) fn module_at(target: &str, ms: &BTreeMap<String, Module>) -> Option<String> {
    let stem = target
        .rsplit_once('.')
        .filter(|(_, e)| super::JS_EXTS.contains(e))
        .map_or(target, |(s, _)| s);
    let index = if stem.is_empty() {
        "index".to_string()
    } else {
        format!("{stem}/index")
    };
    [stem.to_string(), index]
        .into_iter()
        .find(|c| ms.contains_key(c))
}
