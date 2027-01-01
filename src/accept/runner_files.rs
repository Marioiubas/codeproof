//! The files that decide what runs, and that a test runner or a build tool
//! loads by itself.
//!
//! A change that adds or edits one can report any result while its tests stay
//! as they were. Whether that needs an approval is the choice of the policy
//! (`[protect] paths`); a strict gate says which of them it leaves out. The
//! table "What to protect" in `docs/EVIDENCE_INTEGRITY.md` is made of the same
//! names, and a test compares the two.

/// By tool, as patterns for `[protect] paths`.
pub(super) const FILES: &[(&str, &[&str])] = &[
    ("all", &["**/codeproof.toml", "**/Makefile"]),
    (
        "pytest",
        &[
            "**/conftest.py",
            "**/pytest.ini",
            "**/.pytest.ini",
            "**/pytest.toml",
            "**/.pytest.toml",
            "**/pyproject.toml",
            "**/tox.ini",
            "**/setup.cfg",
            "**/pytest.py",
            "**/*.egg-info/**",
            "**/tests/__init__.py",
        ],
    ),
    ("unittest", &["**/unittest.py", "**/tests/__init__.py"]),
    (
        "Node",
        &[
            "**/package.json",
            "**/.npmrc",
            "**/.mocharc.*",
            "**/jest.config.*",
            "**/babel.config.*",
            "**/.babelrc*",
            "**/vitest.config.*",
            "**/vite.config.*",
            "**/postcss.config.*",
            "**/playwright.config.*",
            "**/karma.conf.*",
            "**/angular.json",
        ],
    ),
    (
        "Ruby",
        &[
            "**/.rspec",
            "**/.rspec-local",
            "**/Rakefile",
            "**/Gemfile",
            "**/spec_helper.rb",
            "**/rails_helper.rb",
            "**/test_helper.rb",
        ],
    ),
    (
        "JVM",
        &[
            "**/pom.xml",
            "**/.mvn/**",
            "**/mvnw*",
            "**/*.gradle",
            "**/*.gradle.kts",
            "**/gradle.properties",
            "**/buildSrc/**",
            "**/gradle/wrapper/**",
            "**/gradlew*",
            "**/junit-platform.properties",
            "**/META-INF/services/**",
        ],
    ),
    (
        "Cargo",
        &[
            "**/Cargo.toml",
            "**/.cargo/config*",
            "**/build.rs",
            "**/rust-toolchain",
            "**/rust-toolchain.toml",
        ],
    ),
    ("Go", &["**/go.mod", "**/go.work"]),
    (
        ".NET",
        &[
            "**/*.csproj",
            "**/*.csproj.user",
            "**/Directory.Build.*",
            "**/Directory.Packages.props",
            "**/*.runsettings",
            "**/global.json",
            "**/nuget.config",
        ],
    ),
];

/// Those of `changed` that [`FILES`] names, but for `codeproof.toml`, which
/// has a warning of its own.
pub(super) fn among<'a>(changed: &[&'a str]) -> Vec<&'a str> {
    let patterns = FILES.iter().flat_map(|(_, of)| of.iter());
    let patterns = patterns.filter(|p| !p.ends_with("/codeproof.toml"));
    // A link or a submodule can stand where the directory was.
    let patterns: Vec<String> = patterns
        .flat_map(|p| [Some(*p), p.strip_suffix("/**")])
        .flatten()
        .map(str::to_string)
        .collect();
    let Ok(set) = super::gate::ProtectedSet::new(&patterns, None) else {
        return Vec::new();
    };
    let named = changed
        .iter()
        .filter(|c| set.covers(c, false) && !is_translation(c));
    named.copied().collect()
}

/// `locales/en/global.json` holds texts, and not the SDK that .NET takes.
fn is_translation(path: &str) -> bool {
    const OF_TEXTS: &[&str] = &["i18n", "l10n", "lang", "locale", "translation"];
    let path = path.to_lowercase();
    let Some(above) = path.strip_suffix("/global.json") else {
        return false;
    };
    above
        .split('/')
        .any(|dir| OF_TEXTS.iter().any(|t| dir.starts_with(t)))
}

#[cfg(test)]
mod tests {
    use super::FILES;
    use std::collections::{BTreeMap, BTreeSet};

    // @req(CP-82)
    #[test]
    fn the_table_of_the_documents_has_the_same_files() {
        let text = include_str!("../../docs/EVIDENCE_INTEGRITY.md");
        let rows = text
            .lines()
            .skip_while(|l| *l != "| Runner | Files |")
            .skip(2)
            .take_while(|l| l.starts_with('|'));
        let mut said: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for row in rows {
            let mut cells = row.trim_matches('|').splitn(2, '|').map(str::trim);
            let (Some(tool), Some(files)) = (cells.next(), cells.next()) else {
                panic!("no row: {row}");
            };
            let files = files.split('`').skip(1).step_by(2);
            said.insert(tool, files.filter(|f| f.starts_with("**/")).collect());
        }
        let known: BTreeMap<&str, BTreeSet<&str>> = FILES
            .iter()
            .map(|(tool, files)| (*tool, files.iter().copied().collect()))
            .collect();
        assert_eq!(said, known);
    }

    // @req(CP-82)
    #[test]
    fn a_runner_file_is_known_in_every_directory() {
        let changed = [
            "src/pay.py",
            "conftest.py",
            "a/b/Vite.config.mts",
            "buildSrc/src/main/java/P.java",
            "NuGet.Config",
            "tools/buildSrc",
            "services/pay/global.json",
            "web/locales/en/global.json",
            "codeproof.toml",
            "go.sum",
        ];
        assert_eq!(
            super::among(&changed),
            [
                "conftest.py",
                "a/b/Vite.config.mts",
                "buildSrc/src/main/java/P.java",
                "NuGet.Config",
                "tools/buildSrc",
                "services/pay/global.json"
            ]
        );
    }
}
