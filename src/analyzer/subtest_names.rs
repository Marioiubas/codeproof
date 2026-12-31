//! Names that say what a call does to a test, where its definition is not in
//! the project: the assertions of libraries, what ends the run, and the few
//! functions that surely fail no test.

use super::subtest_bodies::Expr;
use super::subtest_checks::Call;
use crate::language::Language;
use regex::Regex;
use std::sync::LazyLock;

/// Functions that every file has and that check nothing.
#[rustfmt::skip]
pub(super) const BUILT_IN: &[&str] = &[
    // Python
    "print", "len", "str", "int", "float", "bool", "bytes", "list", "dict", "set", "tuple",
    "range", "sorted", "reversed", "enumerate", "zip", "map", "filter", "open", "repr", "type",
    "isinstance", "getattr", "setattr", "hasattr", "min", "max", "sum", "abs", "round", "iter",
    "next", "super", "vars", "id", "hash", "input", "any", "all", "format",
    // JavaScript
    "String", "Number", "Boolean", "Array", "Object", "Promise", "Symbol", "BigInt", "Date",
    "Map", "Set", "RegExp", "Buffer", "URL", "setTimeout", "setImmediate", "setInterval",
    "clearTimeout", "clearInterval", "queueMicrotask", "structuredClone", "parseInt",
    "parseFloat", "fetch", "import", "alert",
    // Java and Kotlin
    "println", "listOf", "mapOf", "setOf", "arrayOf", "mutableListOf", "to", "let", "run",
    "apply", "also", "with", "runBlocking", "lazy", "of", "dynamicTest", "dynamicContainer",
];

/// Objects of a language or its library with methods that check nothing, and
/// such methods whatever they are of.
#[rustfmt::skip]
pub(super) const BUILT_IN_OBJECTS: &[&str] = &[
    "console", "Math", "JSON", "Object", "Array", "Promise", "Number", "String", "Date",
    "Symbol", "Reflect", "process", "performance", "fs", "path", "os", "sys", "time", "json",
    "math", "random", "re", "logging", "logger", "log", "asyncio", "datetime", "shutil",
    "tempfile", "System", "Thread", "Arrays", "List", "Map", "Set", "Collections",
];
#[rustfmt::skip]
pub(super) const BUILT_IN_METHODS: &[&str] = &[
    "append", "extend", "insert", "remove", "pop", "push", "shift", "add", "put", "get", "set",
    "has", "update", "clear", "copy", "sort", "reverse", "slice", "splice", "concat", "keys",
    "values", "items", "entries", "join", "split", "strip", "trim", "lower", "upper",
    "toLowerCase", "toUpperCase", "replace", "format", "encode", "decode", "toString", "size",
    "startswith", "endswith", "startsWith", "endsWith", "includes", "contains", "indexOf",
    "map", "filter", "forEach", "reduce", "find", "some", "every", "flat", "flatMap", "of",
    "then", "catch", "finally", "log", "debug", "info", "warn", "warning", "print", "println",
    "printf", "write", "read", "close", "flush", "sleep", "now", "stream", "collect", "toList",
];

/// Methods of Go's `testing.T` that fail nothing.
#[rustfmt::skip]
pub(super) const OF_HANDLES: &[&str] = &[
    "Helper", "Log", "Logf", "Name", "TempDir", "Setenv", "Chdir", "Context", "Parallel", "Run",
    "Skip", "Skipf", "SkipNow", "Skipped", "Cleanup", "Deadline", "Output", "Attr",
];

/// Methods of a Python test case that check nothing.
pub(super) const NO_CHECKS: &[&str] = &[
    "subTest",
    "skipTest",
    "id",
    "shortDescription",
    "addCleanup",
    "enterContext",
];

/// Methods of the context of a JavaScript test that check nothing.
#[rustfmt::skip]
pub(super) const NO_HANDLE_CHECKS: &[&str] = &[
    "test", "it", "only", "skip", "todo", "subtest", "before", "after", "beforeEach", "afterEach",
    "diagnostic", "plan", "runOnly", "waitFor", "comment",
];

/// Methods of testify's suites that check nothing.
const OF_SUITES: &[&str] = &["T", "SetT", "SetS", "Require", "Assert", "Suite"];

/// Methods that run what they are given.
#[rustfmt::skip]
const RUN_WHAT_THEY_GET: &[&str] = &[
    "map", "filter", "forEach", "reduce", "find", "some", "every", "flatMap", "then", "catch",
    "finally", "let", "run", "apply", "also", "with", "runBlocking", "setTimeout", "setImmediate",
    "setInterval", "queueMicrotask", "Run", "Cleanup", "sorted", "min", "max", "any", "all", "sort",
];

/// The one method of an object that stands for a function.
const OF_FUNCTIONS: &[&str] = &[
    "invoke", "execute", "run", "call", "accept", "apply", "get", "test",
];

/// The first part of the paths of Go's own packages.
#[rustfmt::skip]
const STD: &[&str] = &[
    "archive", "bufio", "bytes", "cmp", "compress", "container", "context", "crypto", "database",
    "debug", "embed", "encoding", "errors", "expvar", "flag", "fmt", "hash", "html", "image",
    "index", "io", "iter", "log", "maps", "math", "mime", "net", "os", "path", "reflect", "regexp",
    "runtime", "slices", "sort", "strconv", "strings", "structs", "sync", "syscall", "text", "time",
    "unicode", "unique", "unsafe",
];

/// What Go has without an import, and methods of its own types.
#[rustfmt::skip]
pub(super) const GO_BUILT_IN: &[&str] = &[
    "append", "cap", "clear", "close", "complex", "copy", "delete", "imag", "len", "make", "max",
    "min", "new", "print", "println", "real", "recover", "bool", "byte", "error", "float32",
    "float64", "int", "int8", "int16", "int32", "int64", "rune", "string", "uint", "uint8",
    "uint16", "uint32", "uint64", "uintptr", "any",
];
#[rustfmt::skip]
const GO_METHODS: &[&str] = &[
    "Add", "Close", "Done", "Lock", "Unlock", "RLock", "RUnlock", "Wait", "String", "Len", "Err",
    "Now", "Sub", "Unix", "Bytes", "Write", "WriteString", "Reset", "Store", "Load",
];

/// Whether a package of Go's own has this path.
pub(super) fn is_std(path: &str) -> bool {
    STD.contains(&path.split('/').next().unwrap_or(path))
}

/// Whether a method that is declared nowhere runs what it is given.
pub(super) fn runs_what_it_gets(name: &str) -> bool {
    RUN_WHAT_THEY_GET.contains(&name)
}

/// `e.execute()`, `f.invoke()`: a call of `e` and `f` themselves.
pub(super) fn is_of_a_function(name: &str) -> bool {
    OF_FUNCTIONS.contains(&name)
}

/// A function that ends the run, or that throws unless what it is given
/// holds; `text` is the call.
pub(super) fn ends_the_run(language: Language, c: &Call<'_>, text: &str) -> bool {
    if text.ends_with("(0)") {
        return false;
    }
    let bare = c.root == c.name;
    match language {
        Language::Go => {
            bare && c.name == "panic"
                || c.root == "log" && (c.name.starts_with("Fatal") || c.name.starts_with("Panic"))
                || c.root == "os" && c.name == "Exit"
                || c.root == "runtime" && c.name == "Goexit"
        }
        Language::Kotlin => {
            let throws = [
                "check",
                "require",
                "checkNotNull",
                "requireNotNull",
                "error",
                "TODO",
                "exitProcess",
            ];
            bare && throws.contains(&c.name) || c.root == "System" && c.name == "exit"
        }
        Language::Java => c.root == "System" && c.name == "exit",
        Language::Python => {
            c.root == "sys" && c.name == "exit"
                || c.root == "os" && matches!(c.name, "_exit" | "abort")
                || bare && matches!(c.name, "exit" | "quit")
        }
        _ => c.root == "process" && matches!(c.name, "exit" | "abort" | "emitWarning" | "kill"),
    }
}

/// Whether a function of a language's own library throws on what it is given,
/// or on what it is called on: `JSON.parse(render(6))`, `Pay.find(4).get()`.
/// It then fails the test for what the tested code gave.
pub(super) fn can_throw(language: Language, c: &Call<'_>, text: &str) -> bool {
    let bare = c.root == c.name;
    // `new URL(base + render(6))` is a text as well.
    let calls = text.split_once('(').is_some_and(|(_, a)| a.contains('('));
    let known = !calls && c.args.iter().all(|a| matches!(a, Expr::Data));
    let nothing = c.args.is_empty();
    match language {
        Language::Go => false,
        Language::Java | Language::Kotlin => match c.name {
            // `rows.get(0)`
            "get" if c.args.len() == 1 => language == Language::Java,
            "get" | "getAsInt" | "getAsLong" | "getAsDouble" | "orElseThrow" | "next" => nothing,
            "getOrThrow" | "getFirst" | "getLast" | "removeFirst" | "removeLast" | "getValue"
            | "requireNonNull" | "toInt" | "toLong" | "toDouble" | "toBigDecimal" => true,
            // `rows.first { it.paid }`, `rows.get(0)`
            "first" | "last" | "single" | "elementAt" | "reduce" => language == Language::Kotlin,
            "parseInt" | "parseLong" | "parseDouble" | "valueOf" | "parse" => !known,
            _ => false,
        },
        Language::Python => {
            bare && matches!(c.name, "int" | "float") && !known
                || bare && c.name == "next" && c.args.len() == 1
                || c.root == "json" && matches!(c.name, "load" | "loads") && !known
        }
        _ => {
            c.root == "JSON" && c.name == "parse" && !known
                || c.root == "fs" && !known
                || matches!(c.name, "URL" | "RegExp") && c.made && !known
                || bare && matches!(c.name, "BigInt" | "structuredClone") && !known
        }
    }
}

/// Whether an argument is an assertion by its name, which who gets it can run:
/// `self.addCleanup(self.assertEqual, total, 6)`, `this::assertPaid`.
pub(super) fn names_an_assertion(argument: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':');
    let last = argument.rsplit(['.', ':']).next().unwrap_or(argument);
    let of = argument.split(['.', ':']).next().unwrap_or("");
    argument.chars().all(word)
        && (is_assertion(last) || of != last && matches!(of, "assert" | "expect" | "require"))
}

/// Go: `Errorf`, `Fatal`, `FailNow`; `err.Error()` is none.
pub(super) fn fails_go_test(c: &Call<'_>) -> bool {
    let name = |p: &&str| c.name.starts_with(*p);
    ["Fatal", "Fail"].iter().any(name)
        || c.name.starts_with("Error") && !(c.name == "Error" && c.args.is_empty())
}

/// Whether a method has the name of an assertion, on an object that is made
/// with the test's handle: `is.Equal(…)`, `s.Require().NoError(err)`.
pub(super) fn is_go_assertion(name: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:Not?)?(?:Equal|Error|Err|True|False|Nil|Contains|Len|Empty|Zero|Is|Same|JSONEq",
            r"|YAMLEq|Panics|Greater|Less|Positive|Negative|InDelta|InEpsilon|Regexp|Subset|Exactly",
            r"|ElementsMatch|Eventually|Never|Implements|WithinDuration|WithinRange|Condition",
            r"|FileExists|DirExists|HTTP|Fail|Assert|Check|To|ToNot|Should|ShouldNot)",
        ))
        .expect("a valid pattern")
    });
    NAMES.is_match(name)
}

/// The same of the context of a JavaScript test: `t.is(…)`, `t.equal(…)`.
pub(super) fn is_script_assertion(name: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:not|un|does_?not)?_?(?:ok|is|equals?|same|deep|like|true|false|truthy|falsy",
            r"|throws|rejects|resolves|match|error|if_?error|fail|snapshot|assert|strict|expect",
            r"|has|type|emits|partial)",
        ))
        .expect("a valid pattern")
    });
    NAMES.is_match(name)
}

/// The names of assertions that a library has: `assertEquals`,
/// `total.shouldBe(6)`, `verify(store)`.
pub(super) fn is_assertion(name: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:assert|expect|should)(?:[A-Z_]|$)|^verify").expect("a valid pattern")
    });
    NAMES.is_match(name)
}

/// Those of the libraries by their full names. One of the tests can be called
/// like an assertion and fill in what it is given: `expectCharge(gateway, 4)`.
pub(super) fn is_known_assertion(name: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^(?:assert|expect|should|fail|verify|assertThat|assertThrows(?:Exactly)?",
            r"|assertDoesNotThrow|assertFails(?:With)?|assertRaises(?:Regex)?|assertWarns(?:Regex)?",
            r"|assertLogs|assertAll|assertTimeout(?:Preemptively)?|assertContentEquals",
            r"|assert(?:Not|IsNot|Is)?(?:AlmostEqual|Equals?|Same|Null|None|In|InstanceOf|IsInstance)",
            r"|assertIs|assertIsNot|assertNotNull|assertTrue|assertFalse|assertGreater(?:Equal)?",
            r"|assertLess(?:Equal)?|assertRegex|assertNotRegex|assertCountEqual|assertContains",
            r"|assert(?:Array|Iterable|Dict|List|Tuple|Set|Sequence|MultiLine|LinesMatch)(?:Not)?(?:Equals?|Match)?",
            r"|should(?:Not)?(?:Be|Equal|Contain|Throw|Match|HaveSize|BeNull|BeTrue|BeFalse|BeEmpty))$",
        ))
        .expect("a valid pattern")
    });
    NAMES.is_match(name)
}

/// Whether a call that is declared nowhere in the project is an assertion of
/// a library. `None` where it only begins one, `assertThat(total)`, and may
/// be all there is.
pub(super) fn of_a_library(language: Language, c: &Call<'_>) -> Option<bool> {
    // `assertThat(total)`, `expect(total)`, `Expect(total)`
    let begins = |name: &str| {
        matches!(
            name,
            "expect" | "Expect" | "expectThat" | "assertThat" | "should" | "that"
        )
    };
    let bare = c.root == c.name;
    let assertion = match language {
        Language::Go => {
            matches!(c.root, "assert" | "require") && !bare
                || c.root == "Expect" && is_go_assertion(c.name)
        }
        // `require("node:assert")`, and Kotlin's is no assertion of a
        // library.
        _ if c.root == "require" => false,
        // `expect(total).toBe(6)`
        _ => {
            matches!(c.root, "assert" | "expect" | "should")
                || begins(c.root) && !bare
                || is_assertion(c.name)
        }
    };
    // Hamcrest's has what it asks for with it.
    let only_begins = begins(c.name) && c.args.len() < 2
        || matches!(
            c.name,
            "as" | "describedAs" | "withFailMessage" | "extracting"
        );
    if only_begins && (bare || !matches!(c.root, "assert")) {
        return None;
    }
    Some(assertion)
}

/// Whether a call that is declared nowhere in the project surely fails no
/// test.
pub(super) fn is_harmless(language: Language, c: &Call<'_>) -> bool {
    let bare = c.root == c.name;
    if language == Language::Go {
        return match bare {
            true => GO_BUILT_IN.contains(&c.name),
            false => GO_METHODS.contains(&c.name) || c.name == "Error" && c.args.is_empty(),
        };
    }
    let script = matches!(
        language,
        Language::JavaScript | Language::TypeScript | Language::Tsx
    );
    // `import("./shop")`, whose word is no name.
    if script && matches!(c.name, "require" | "import") && (bare || c.root.is_empty()) {
        return true;
    }
    // `importlib.import_module("shop")`, and `partial(check, 4)`, which runs
    // nothing yet.
    let loads = ["import_module", "__import__", "partial"].contains(&c.name);
    if language == Language::Python
        && loads
        && (bare || ["importlib", "functools"].contains(&c.root))
    {
        return true;
    }
    if bare {
        return BUILT_IN.contains(&c.name);
    }
    c.root == "subtests"
        || c.root == "self" && NO_CHECKS.contains(&c.name)
        || BUILT_IN_OBJECTS.contains(&c.root)
        || BUILT_IN_METHODS.contains(&c.name)
}

/// The same for a method of the test's own handle, or of a suite's.
pub(super) fn is_harmless_of_handle(c: &Call<'_>, suite: bool) -> bool {
    OF_HANDLES.contains(&c.name) || suite && OF_SUITES.contains(&c.name)
}

/// Whether a file that is not test code may be there for the tests all the
/// same, by its name: `helpers.js` beside what is tested. Something that cannot
/// be followed in it is not known to check nothing.
pub(super) fn may_be_for_tests(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    [
        "test", "spec", "helper", "support", "fixture", "util", "assert", "check", "common",
    ]
    .iter()
    .any(|w| path.contains(w))
}
