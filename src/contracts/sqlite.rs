use crate::config::ContractSpec;
use crate::contracts::{ContractAdapter, ContractRunConfig, check_json_fields};
use crate::exec::redact_secrets;
use crate::model::{ContractOutcome, ContractResult};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;

/// Behavioral contract adapter running read-only queries against workspace-confined SQLite DBs.
pub struct SqliteContractAdapter;

impl ContractAdapter for SqliteContractAdapter {
    fn kind(&self) -> &str {
        "sqlite"
    }

    fn evaluate(&self, spec: &ContractSpec, cfg: &ContractRunConfig) -> ContractResult {
        let start = Instant::now();
        let Some(raw_db) = spec
            .db_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return error_result(
                spec,
                "<missing db_path>",
                start,
                "SQLite contract requires `db_path`",
            );
        };
        let Some(query) = spec
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return error_result(spec, raw_db, start, "SQLite contract requires `query`");
        };

        // Dot-commands (`.shell`, `.system`, `.output`, `.load`, ...) are sqlite3 CLI
        // directives, not SQL. Contracts may only run SQL.
        if query.lines().any(|l| l.trim_start().starts_with('.')) {
            return error_result(
                spec,
                raw_db,
                start,
                "SQLite contract queries must be SQL; sqlite3 dot-commands are not allowed",
            );
        }

        // What SQLite makes of one depends on where it stands: a vertical tab
        // is space after a space, and an error elsewhere. So the checks below
        // could read another query than it does (1.0.0-rc.14).
        let odd = |c: &char| c.is_control() && !matches!(c, '\t' | '\n' | '\r' | '\u{c}');
        if let Some(c) = query.chars().find(odd) {
            return error_result(
                spec,
                raw_db,
                start,
                &format!(
                    "the query has the character U+{:04X}, a control character, which SQLite reads in ways of its own: leave it out, or write char({}) for it",
                    c as u32, c as u32
                ),
            );
        }

        if is_only_comments(query) {
            return error_result(
                spec,
                raw_db,
                start,
                "the query is only a comment, so it asks nothing",
            );
        }

        if let Some(name) = odd_parameter(query) {
            return error_result(
                spec,
                raw_db,
                start,
                &format!(
                    "the query has a parameter with parentheses, `{name}`: SQLite reads all of it as one name, and a contract gives parameters no value. Write the value instead"
                ),
            );
        }

        if let Some(name) = reaches_files(query) {
            return error_result(
                spec,
                raw_db,
                start,
                &format!(
                    "the query names `{name}`, with which sqlite3 can read other files than the database or run SQL from a text: a contract may not. A column or table of that name can be read through a view that gives it another one; a value is written in single quotes"
                ),
            );
        }

        let db_path = match resolve_confined_db(&cfg.root, raw_db) {
            Ok(p) => p,
            Err(msg) => return error_result(spec, raw_db, start, &msg),
        };

        let timeout_ms = if spec.timeout_ms > 0 {
            spec.timeout_ms
        } else {
            cfg.default_timeout_ms
        }
        .clamp(100, 60_000);

        let failed = |status: ExitStatus, stderr: &str| ContractResult {
            name: spec.name.clone(),
            requirement_id: spec.requirement_id.clone(),
            target: raw_db.to_string(),
            outcome: ContractOutcome::Failed,
            status_code: status.code().and_then(|c| u16::try_from(c).ok()),
            duration_ms: start.elapsed().as_millis() as u64,
            message: redact_secrets(&format!("sqlite3 failed: {stderr}")),
        };
        // Before the query, which may read such a file, and in a run of its
        // own: with `-cmd`, sqlite3 3.52 to 3.54 leaves the query out and
        // exits 0, and 3.53 goes on to the next text when one has failed.
        match ask(&cfg.root, &db_path, STORED_FILE_TABLES, start, timeout_ms) {
            Err(msg) => return error_result(spec, raw_db, start, &msg),
            Ok((status, _, stderr)) if !status.success() => return failed(status, &stderr),
            Ok((_, stdout, _)) if stdout.starts_with(&format!("[{{\"{FILE_TABLE}\":")) => {
                return error_result(
                    spec,
                    raw_db,
                    start,
                    "the database has a virtual table that reads another file (CREATE VIRTUAL TABLE … USING zipfile): a contract may not ask it",
                );
            }
            Ok(_) => {}
        }
        let stdout = match ask(&cfg.root, &db_path, query, start, timeout_ms) {
            Err(msg) => return error_result(spec, raw_db, start, &msg),
            Ok((status, _, stderr)) if !status.success() => return failed(status, &stderr),
            Ok((_, stdout, _)) => stdout,
        };

        let rows: Vec<serde_json::Value> = if stdout.is_empty() {
            Vec::new()
        } else {
            match serde_json::from_str(&stdout) {
                Ok(v) => v,
                Err(err) => {
                    return ContractResult {
                        name: spec.name.clone(),
                        requirement_id: spec.requirement_id.clone(),
                        target: raw_db.to_string(),
                        outcome: ContractOutcome::Failed,
                        status_code: Some(0),
                        duration_ms: start.elapsed().as_millis() as u64,
                        message: redact_secrets(&format!(
                            "Failed parsing sqlite3 JSON output: {err}"
                        )),
                    };
                }
            }
        };

        // It would pass whatever is in the database (1.0.0-rc.8 audit).
        if spec.expect_row_count.is_none() && spec.expect_json_fields.is_empty() {
            return error_result(
                spec,
                raw_db,
                start,
                &format!(
                    "the contract says nothing about the rows it expects, so any answer would satisfy it (this one had {}): add `expect_row_count` or `expect_json_fields`",
                    rows.len()
                ),
            );
        }

        if let Some(expected_rows) = spec.expect_row_count
            && rows.len() != expected_rows
        {
            return ContractResult {
                name: spec.name.clone(),
                requirement_id: spec.requirement_id.clone(),
                target: raw_db.to_string(),
                outcome: ContractOutcome::Failed,
                status_code: Some(0),
                duration_ms: start.elapsed().as_millis() as u64,
                message: format!("Expected {expected_rows} row(s), got {}", rows.len()),
            };
        }

        if !spec.expect_json_fields.is_empty() {
            let Some(first_row) = rows.first() else {
                return ContractResult {
                    name: spec.name.clone(),
                    requirement_id: spec.requirement_id.clone(),
                    target: raw_db.to_string(),
                    outcome: ContractOutcome::Failed,
                    status_code: Some(0),
                    duration_ms: start.elapsed().as_millis() as u64,
                    message: "Expected at least 1 row for JSON field assertions, got 0".to_string(),
                };
            };
            if let Err(msg) = check_json_fields(first_row, &spec.expect_json_fields) {
                return ContractResult {
                    name: spec.name.clone(),
                    requirement_id: spec.requirement_id.clone(),
                    target: raw_db.to_string(),
                    outcome: ContractOutcome::Failed,
                    status_code: Some(0),
                    duration_ms: start.elapsed().as_millis() as u64,
                    message: redact_secrets(&msg),
                };
            }
        }

        ContractResult {
            name: spec.name.clone(),
            requirement_id: spec.requirement_id.clone(),
            target: raw_db.to_string(),
            outcome: ContractOutcome::Passed,
            status_code: Some(0),
            duration_ms: start.elapsed().as_millis() as u64,
            message: format!(
                "SQLite read-only query returned {} row(s) and satisfied all assertions",
                rows.len()
            ),
        }
    }
}

fn resolve_confined_db(root: &Path, raw_db: &str) -> Result<PathBuf, String> {
    let canon_root = crate::paths::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let candidate = if Path::new(raw_db).is_absolute() {
        PathBuf::from(raw_db)
    } else {
        canon_root.join(raw_db)
    };
    let canon_db = crate::paths::canonicalize(&candidate)
        .map_err(|_| format!("SQLite database `{raw_db}` does not exist or cannot be resolved"))?;
    if !crate::paths::is_inside(&canon_root, &canon_db) {
        return Err(format!(
            "Refused SQLite path `{raw_db}` outside workspace root `{}`",
            canon_root.display()
        ));
    }
    if !canon_db.is_file() {
        return Err(format!("SQLite path `{raw_db}` is not a regular file"));
    }
    Ok(canon_db)
}

fn error_result(spec: &ContractSpec, target: &str, start: Instant, msg: &str) -> ContractResult {
    ContractResult {
        name: spec.name.clone(),
        requirement_id: spec.requirement_id.clone(),
        target: target.to_string(),
        outcome: ContractOutcome::Error,
        status_code: None,
        duration_ms: start.elapsed().as_millis() as u64,
        message: redact_secrets(msg),
    }
}

/// How sqlite3 ended, what it answered to `sql` on `db`, and what it said.
fn ask(
    root: &Path,
    db: &Path,
    sql: &str,
    start: Instant,
    timeout_ms: u64,
) -> Result<(ExitStatus, String, String), String> {
    let mut cmd = Command::new("sqlite3");
    // -safe disables .shell/.system, ATTACH, load_extension and file I/O functions;
    // not fsdir, zipfile and sha3_query or sha1_query (`reaches_files`).
    // -init /dev/null and -batch keep sqlite3 from reading rc files or prompting.
    cmd.arg("-safe")
        .arg("-readonly")
        .arg("-batch")
        .arg("-bail")
        .arg("-init")
        .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
        .arg("-json")
        .arg(db)
        // Below a line break: one that starts with `-`, as a comment
        // does, would be taken for an option.
        .arg(format!("\n{sql}"))
        .current_dir(root)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Ok(path_env) = std::env::var("PATH") {
        cmd.env("PATH", path_env);
    }
    // sqlite3.exe needs `SystemRoot` and friends once the environment is cleared.
    #[cfg(windows)]
    cmd.envs(crate::runner::windows_system_env(std::env::vars()));

    let left = Duration::from_millis(timeout_ms).saturating_sub(start.elapsed());
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to launch sqlite3: {err}"))?;

    // Drain both pipes while waiting: a result larger than the pipe
    // buffer would otherwise block sqlite3 and read as a timeout.
    const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let out_reader =
        std::thread::spawn(move || crate::runner::read_bounded(out_pipe, MAX_RESULT_BYTES));
    let err_reader = std::thread::spawn(move || crate::runner::read_bounded(err_pipe, 64 * 1024));

    let status = match child.wait_timeout(left) {
        Ok(Some(st)) => st,
        Ok(None) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("SQLite query timed out after {timeout_ms} ms"));
        }
        Err(err) => return Err(format!("SQLite wait failed: {err}")),
    };

    let (stdout, out_truncated) = out_reader.join().unwrap_or_default();
    let (stderr, _) = err_reader.join().unwrap_or_default();
    if out_truncated {
        return Err(format!(
            "SQLite result exceeds {MAX_RESULT_BYTES} bytes; narrow the query"
        ));
    }
    Ok((status, stdout.trim().to_string(), stderr.trim().to_string()))
}

/// What `-safe` leaves of the shell's own tables that reach other files. No
/// option of the shell takes them away.
const FILE_NAMES: [&str; 2] = ["fsdir", "zipfile"];

/// How the names of the shell's functions end that run SQL out of a text,
/// where nothing here sees what it asks: `sha3_query`, and since 3.47
/// `sha1_query`, which a list with the first alone let through (1.0.0-rc.13
/// audit). So every call of a function of such a name is refused; a column, a
/// table or a value may have one.
const RUNS_SQL: &str = "_query";

/// Asked before the query: a table over a file can be stored in the database,
/// and has any name there. With `writable_schema` its statement can be written
/// in any way, so only the words are looked for: one that merely looks like it
/// is refused, too. Without `(` it is a table called `zipfile` over nothing.
const STORED_FILE_TABLES: &str = "SELECT name AS codeproof_file_table FROM sqlite_master WHERE CAST(sql AS TEXT) LIKE '%virtual%using%zipfile%(%' OR CAST(sql AS TEXT) LIKE '%virtual%using%fsdir%(%' LIMIT 1;";
const FILE_TABLE: &str = "codeproof_file_table";

/// The first of [`FILE_NAMES`] that `query` uses as a name, or function of
/// [`RUNS_SQL`] that it calls. SQLite takes a name in any quotes, in those of
/// a text too (`FROM 'fsdir'`): such a text is a name where a table can
/// stand, or before `(`.
fn reaches_files(query: &str) -> Option<&str> {
    let tokens = tokens(query);
    let is = |i: usize, words: &[&str]| {
        let t = tokens.get(i);
        t.is_some_and(|t| words.iter().any(|w| t.eq_ignore_ascii_case(w)))
    };
    // For each open parenthesis, whether a comma goes on to another table.
    let mut tables = vec![false];
    for (i, t) in tokens.iter().enumerate() {
        let follows = |words: &[&str]| i > 0 && is(i - 1, words);
        let listed = tables.last() == Some(&true) && follows(&[",", "("]);
        // `IS DISTINCT FROM` compares.
        let from = follows(&["from"]) && !(i > 1 && is(i - 2, &["distinct"]));
        let table = listed || from || follows(&["join", "in", "."]);
        match *t {
            "(" => tables.push(listed || follows(&["from", "join"])),
            ")" if tables.len() > 1 => {
                tables.pop();
            }
            _ => {}
        }
        if is(i, &["from", "join"]) {
            tables.pop();
            tables.push(true);
        } else if is(i, &["select", "where", "group", "order", "having", "limit"]) {
            tables.pop();
            tables.push(false);
        }
        let name = match t.chars().next() {
            Some('\'') if !table && !is(i + 1, &["("]) => continue,
            Some(q @ ('\'' | '"' | '`')) => t.trim_matches(q),
            Some('[') => t.trim_matches(['[', ']']),
            _ => *t,
        };
        let mut names = FILE_NAMES.into_iter();
        let runs_sql = || {
            name.to_ascii_lowercase().ends_with(RUNS_SQL)
                && is(i + 1, &["("])
                && !defines_table(&tokens[i + 1..])
        };
        if names.any(|n| name.eq_ignore_ascii_case(n)) || runs_sql() {
            return Some(name);
        }
    }
    None
}

/// The first parameter of `query` that goes on in parentheses, as Tcl writes
/// an element of an array: `$x('), … -- '` hid what follows it.
fn odd_parameter(query: &str) -> Option<&str> {
    let is = |t: &&str| t.starts_with(['$', '@', ':', '#']) && t.contains('(');
    tokens(query).into_iter().find(is)
}

/// Whether the parentheses that `tokens` begin with hold the columns of a
/// table of a `WITH`: `last_query(id, sql) AS (SELECT …)`.
fn defines_table(tokens: &[&str]) -> bool {
    // Names alone: an argument can hold a `WITH` of its own.
    let columns = tokens.iter().skip(1);
    let columns = columns.take_while(|t| !matches!(**t, "(" | ")")).count();
    let mut rest = tokens[1 + columns..].iter();
    if rest.next() != Some(&")") {
        return false;
    }
    rest.next().is_some_and(|t| t.eq_ignore_ascii_case("as"))
        && rest
            .find(|t| !["not", "materialized"].contains(&t.to_ascii_lowercase().as_str()))
            .is_some_and(|t| *t == "(")
}

/// The names, texts and signs of a query, without its comments.
fn tokens(query: &str) -> Vec<&str> {
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$') || !c.is_ascii();
    let mut out = Vec::new();
    let mut rest = query;
    while let Some(c) = rest.chars().next() {
        // Up to where a token goes that ends with `end`.
        let through = |from: usize, end: &str| {
            let found = rest[from..].find(end);
            found.map_or(rest.len(), |i| from + i + end.len())
        };
        let comment = rest.starts_with("--") || rest.starts_with("/*");
        // SQLite skips a byte order mark before a token, and takes one within
        // a name, like any other sign that is not ASCII, for a part of it.
        let space = c.is_ascii_whitespace() || c == '\u{feff}';
        let len = match c {
            '-' if comment => through(2, "\n"),
            '/' if comment => through(2, "*/"),
            '[' => through(1, "]"),
            '\'' | '"' | '`' => through(1, &rest[..1]),
            '$' | '@' | ':' | '#' => parameter(rest, is_name),
            // Of `?1from`, the number alone.
            '?' => rest[1..]
                .find(|c: char| !c.is_ascii_digit())
                .map_or(rest.len(), |i| i + 1),
            _ if is_name(c) && !space => rest.find(|c| !is_name(c)).unwrap_or(rest.len()),
            _ => c.len_utf8(),
        };
        if !comment && !space {
            out.push(&rest[..len]);
        }
        rest = &rest[len..];
    }
    out
}

/// The length of the parameter that `rest` begins with, as SQLite's tokenizer
/// has it: a name, `::` in it, and once what stands in parentheses up to a
/// space. Without a name it is the sign alone.
fn parameter(rest: &str, is_name: impl Fn(char) -> bool) -> usize {
    let mut at = 1;
    let mut named = false;
    while let Some(c) = rest[at..].chars().next() {
        if is_name(c) {
            named = true;
            at += c.len_utf8();
        } else if c == '(' && named {
            let ends = |c: char| c == ')' || c.is_ascii_whitespace();
            let end = rest[at + 1..].find(ends).map(|i| at + 1 + i);
            return end.map_or(rest.len(), |i| i + usize::from(rest[i..].starts_with(')')));
        } else if rest[at..].starts_with("::") {
            at += 2;
        } else {
            break;
        }
    }
    at
}

/// Whether no statement is left when the comments are taken away.
fn is_only_comments(query: &str) -> bool {
    let mut rest = query;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ';');
        let end = if rest.starts_with("--") {
            rest.find('\n')
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.find("*/").map(|i| i + 3)
        } else {
            return rest.is_empty();
        };
        rest = end.map_or("", |i| &rest[i + 1..]);
    }
}
