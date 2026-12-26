//! Where one run of a test runner started, going by the paths it reports.
//!
//! The rule: all paths that one run reports start in one directory. A
//! directory can be that one only if each of them leads from there to a file
//! that exists. Where one directory is left, the paths are exact from there;
//! where several or none are, they say no more than each of them alone. What
//! is one run has to be certain: [`crate::model::ResultHints::sessions`].

use super::parts;
use super::paths::Ends;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// The most looks at files, or at pairs of a path and a file, for one run:
/// some seconds of work, in a project of many thousand files.
const MOST_LOOKS: usize = 200_000;

/// A reported path as the way in its machine, and whether it starts there at
/// the root.
fn is_absolute(path: &str) -> bool {
    path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':')
}

/// What is taken off the front of each path, and what is put there.
type Way<'p> = (Vec<&'p str>, Vec<&'p str>);

/// `path` by this way, from the root of the project; none if that is above it.
fn by<'p>((off, on): &Way<'p>, path: &[&'p str]) -> Option<Vec<&'p str>> {
    let mut out = on.clone();
    for p in path.strip_prefix(&off[..])? {
        match *p {
            ".." => drop(out.pop()?),
            p => out.push(p),
        }
    }
    Some(out)
}

/// The files, by their places in `all`, that the paths of one run name. None
/// when they do not say where it started.
fn files_of(
    root: &Path,
    whole: &[String],
    all: &[Vec<&str>],
    ends: &Ends,
    paths: &BTreeSet<String>,
) -> Option<Vec<usize>> {
    let absolute = is_absolute(paths.first()?);
    if paths.iter().any(|p| is_absolute(p) != absolute) {
        return None;
    }
    let split: Vec<Vec<&str>> = paths.iter().map(|p| parts(p)).collect();
    let mut looks = 0;
    let mut ways: BTreeSet<Way<'_>> = BTreeSet::new();
    for path in split.iter().filter(|p| !p.contains(&"..")) {
        let name = &path[path.len().checked_sub(1)?..];
        let of = match absolute {
            true => ends.at_the_end(name),
            false => ends.at_the_end(path),
        };
        looks += of.len() + 1;
        if looks > MOST_LOOKS {
            return None;
        }
        for file in of.into_iter().map(|f| &all[f]) {
            let same = path.iter().rev().zip(file.iter().rev());
            let same = same.take_while(|(a, b)| a == b).count();
            let off = path[..path.len() - same].to_vec();
            ways.insert((off, file[..file.len() - same].to_vec()));
        }
        // From above the project its own directory comes first.
        for n in (1..path.len()).filter(|_| !absolute) {
            if whole.ends_with(&path[..n].iter().map(|p| p.to_string()).collect::<Vec<_>>())
                && !ends.exactly(&path[n..]).is_empty()
            {
                ways.insert((path[..n].to_vec(), Vec::new()));
            }
        }
    }
    // Also a file that is not known here is one that the run can have had: a
    // copy that Git ignores.
    let mut is_way = |way: &Way<'_>| {
        split.iter().all(|path| {
            looks += 1;
            looks > MOST_LOOKS || by(way, path).is_some_and(|p| root.join(p.join("/")).is_file())
        })
    };
    let mut left = ways.iter().filter(|w| is_way(w));
    let (Some(way), None) = (left.next(), left.next()) else {
        return None;
    };
    if looks > MOST_LOOKS {
        return None;
    }
    let file = |path: &Vec<&str>| ends.exactly(&by(way, path)?).first().copied();
    split.iter().map(file).collect()
}

/// The file of each path that every run which reports it means, where all of
/// them say so. `open` are the paths that are also in what is no certain run.
pub(super) fn settled(
    root: &Path,
    whole: &[String],
    all: &[Vec<&str>],
    sessions: &[BTreeSet<String>],
    open: &BTreeSet<String>,
) -> HashMap<String, usize> {
    let mut out: HashMap<String, Option<usize>> = HashMap::new();
    if sessions.is_empty() {
        return HashMap::new();
    }
    let ends = Ends::new(all.iter().cloned());
    for paths in sessions {
        let files = files_of(root, whole, all, &ends, paths);
        for (i, path) in paths.iter().enumerate() {
            let file = files.as_ref().map(|f| f[i]);
            let is = out.entry(path.clone()).or_insert(file);
            if *is != file {
                *is = None;
            }
        }
    }
    let left = out.into_iter().filter(|(path, _)| !open.contains(path));
    left.filter_map(|(path, file)| Some((path, file?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_run_starts_in_one_directory() {
        let dir = tempfile::tempdir().unwrap();
        let known = [
            "tests/test_a.py",
            "tests/test_b.py",
            "svc/tests/test_a.py",
            "svc/tests/test_c.py",
            "lib/svc/tests/test_a.py",
            "lib/svc/tests/test_b.py",
            "lib/svc/tests/test_c.py",
            "lib/svc/tests/test_made.py",
        ];
        // Written by a run, or ignored by Git.
        let more = ["svc/tests/test_made.py", "build/tests/test_a.py"];
        for f in known.iter().chain(&more) {
            let at = dir.path().join(f);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, "").unwrap();
        }
        let all: Vec<Vec<&str>> = known.iter().map(|f| parts(f)).collect();
        let whole = ["home", "shop"].map(String::from);
        let set = |paths: &[&str]| paths.iter().map(|p| p.to_string()).collect();
        let named = |sessions: &[&[&str]], open: &[&str], path: &str| {
            let sessions: Vec<BTreeSet<String>> = sessions.iter().map(|s| set(s)).collect();
            settled(dir.path(), &whole, &all, &sessions, &set(open))
                .get(path)
                .map(|&f| known[f])
        };
        let (a, c) = ("tests/test_a.py", "tests/test_c.py");
        let svc_a = "svc/tests/test_a.py";
        for (sessions, open, path, is) in [
            // Three directories have it.
            (&[&[a][..]][..], &[][..], a, None),
            (&[&[a, svc_a]], &[], a, Some(a)),
            (&[&[a, svc_a]], &[], svc_a, Some(svc_a)),
            (&[&[a, "lib/svc/tests/test_a.py"]], &[], a, Some(a)),
            (&[&[a, "../tests/test_c.py"]], &[], a, None),
            // One that is not there, or that is not known.
            (
                &[&[a, "lib/svc/tests/test_a.py", "tests/none.py"]],
                &[],
                a,
                None,
            ),
            (&[&[a, c]], &[], a, None),
            (
                &[&[a, c, "tests/test_b.py"]],
                &[],
                a,
                Some("lib/svc/tests/test_a.py"),
            ),
            // `svc` has it too, but nobody knows of it.
            (&[&[c, "tests/test_made.py"]], &[], c, None),
            // Two runs, of which one can be of another directory.
            (&[&[a, "lib/svc/tests/test_a.py"], &[a]], &[], a, None),
            (&[&[a, "lib/svc/tests/test_a.py"]], &[a], a, None),
            // Started above the project.
            (
                &[&["shop/tests/test_a.py"]],
                &[],
                "shop/tests/test_a.py",
                Some(a),
            ),
            // The paths of another machine.
            (
                &[&["/app/tests/test_a.py"]],
                &[],
                "/app/tests/test_a.py",
                None,
            ),
            (
                &[&["/app/tests/test_a.py", "/app/lib/svc/tests/test_a.py"]],
                &[],
                "/app/tests/test_a.py",
                Some(a),
            ),
            (
                &[&["/app/tests/test_a.py", "tests/test_b.py"]],
                &[],
                "/app/tests/test_a.py",
                None,
            ),
        ] {
            assert_eq!(named(sessions, open, path), is, "{sessions:?} {path}");
        }
    }
}
