use tsuzuri::diagnostic::Diagnostic;
use tsuzuri::lexer::{self, TokenWithTrivia, TriviaKind};
use tsuzuri::syntax::{Edition, Token};
use tsuzuri::{
    formatter::{ast_fingerprint, format_source},
    parser,
    syntax::SourceKind,
};

// These tests read manifest-less sources, so they use the latest edition.
fn lex(source: &str) -> Result<Vec<Token>, Diagnostic> {
    lexer::lex(source, Edition::LATEST)
}

fn lex_with_trivia(source: &str) -> Result<Vec<TokenWithTrivia>, Diagnostic> {
    lexer::lex_with_trivia(source, Edition::LATEST)
}

#[test]
fn documentation_text_survives_formatting_and_span_changes() {
    let source = "/// First.  \r\ndef answer::i64\r\nfn answer=42\r\n/// Point.\r\nrecord Point{x:i64}\r\n/// Class.\r\nclass Measure<'a>{\r\n  /// ```tsuzuri\r\n  /// measure value\r\n  /// ```\r\n  def measure::ref 'a->i64\r\n}\r\n";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert_eq!(first.formatted, second.formatted);
    assert!(first.formatted.contains("/// First.  \r\n"));
    let before = parser::parse(source).unwrap();
    let after = parser::parse(&first.formatted).unwrap();
    assert_eq!(
        before.classes[0].methods[0].doc.as_ref().unwrap().text,
        after.classes[0].methods[0].doc.as_ref().unwrap().text
    );
    assert_eq!(ast_fingerprint(before), ast_fingerprint(after));
}

#[test]
fn keeps_a_shebang_line() {
    for (source, expected) in [
        (
            "#!/usr/bin/env tsuzuri script\nlet   x =  1\nx\n",
            "#!/usr/bin/env tsuzuri script\nlet x = 1\nx\n",
        ),
        (
            "#!/usr/bin/env -S tsuzuri script -O0\r\nlet x=1\r\n// keep\r\nx\r\n",
            "#!/usr/bin/env -S tsuzuri script -O0\r\nlet x = 1\r\n// keep\r\nx\r\n",
        ),
        (
            "#!/usr/bin/env tsuzuri script",
            "#!/usr/bin/env tsuzuri script\n",
        ),
    ] {
        let result = format_source("Main.tz", source, SourceKind::Code).unwrap();
        assert_eq!(result.formatted, expected);
        assert_eq!(
            format_source("Main.tz", expected, SourceKind::Code)
                .unwrap()
                .formatted,
            expected
        );
    }
}

#[test]
fn trims_only_external_whitespace_and_preserves_newline_style() {
    for (source, expected) in [
        (
            "\u{feff}let value=1  \r\n// keep   \r\nvalue\r\n\n",
            "\u{feff}let value = 1\r\n// keep   \r\nvalue\r\n",
        ),
        (
            "let value=1  \n/* keep  \r\n  here   */  \nvalue\t \n\n",
            "let value = 1\n/* keep  \r\n  here   */\nvalue\n",
        ),
        ("// keep   ", "// keep   \n"),
        ("", "\n"),
    ] {
        let result = format_source("Main.tz", source, SourceKind::Code).unwrap();
        assert_eq!(result.formatted, expected);
        assert_eq!(
            format_source("Main.tz", expected, SourceKind::Code)
                .unwrap()
                .formatted,
            expected
        );
    }
}

#[test]
fn spacing_preserves_calls_indices_generics_and_prefix_operators() {
    for (source, expected) in [
        ("let value=1+2\nvalue", "let value = 1 + 2\nvalue\n"),
        ("f (1,2)", "f (1, 2)\n"),
        ("f(1,2)", "f(1, 2)\n"),
        ("f [1,2]", "f [1, 2]\n"),
        ("f[1]", "f[1]\n"),
        (
            "record Pair<'a,'b>{left:'a,right:'b}",
            "record Pair<'a, 'b> { left: 'a, right: 'b }\n",
        ),
        (
            "def get::ref i64->i64\nfn get value=deref value",
            "def get :: ref i64 -> i64\nfn get value = deref value\n",
        ),
        (
            "Maybe{let! value=Some 1;return value}",
            "Maybe { let! value = Some 1; return value }\n",
        ),
        (
            "IO{do! Routine.yield ();return 1}",
            "IO { do! Routine.yield (); return 1 }\n",
        ),
        (
            "Maybe{use ! value=Some 1;return value}",
            "Maybe { use! value = Some 1; return value }\n",
        ),
        ("use  held=make 1\nheld", "use held = make 1\nheld\n"),
        (
            "let f=\\ x->\\ y->\\ z->x+y+z\nf 2 3 4",
            "let f = \\x -> \\y -> \\z -> x + y + z\nf 2 3 4\n",
        ),
        (
            "let add=\\ left right->left+right\nadd 20 22",
            "let add = \\left right -> left + right\nadd 20 22\n",
        ),
        (
            "(\\ (value:i64)->value+1) 41",
            "(\\(value: i64) -> value + 1) 41\n",
        ),
        ("(\\ ()->42) ()", "(\\() -> 42) ()\n"),
        ("let value = - 1\nvalue", "let value = - 1\nvalue\n"),
    ] {
        let formatted = format_source("Main.tz", source, SourceKind::Code)
            .unwrap_or_else(|error| panic!("{source}: {}", error.message));
        assert_eq!(formatted.formatted, expected);
    }
}

#[test]
fn inline_definitions_and_implicit_unions_preserve_layout_and_fingerprints() {
    for source in [
        "def add::i64->i64->i64 =\n  \\left->\\right->left+right\nadd 20 22\n",
        "def rec even::i64->bool=\\value->if value==0 then true else odd (value-1)\nand odd::i64->bool=\\value->if value==0 then false else even (value-1)\n",
        "def (|Even|Odd|)::i64->'T =\n  \\value->if value%2==0 then Even else Odd\nmatch 42 with |Even->42|Odd->0|_-> -1\n",
        "def (|Small|Large|)::'a->'T=\\value->if true then Small value else Large value\n",
    ] {
        let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
        let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
        assert_eq!(first.formatted, second.formatted);
        tsuzuri::analyze(&first.formatted).unwrap();
    }
}

#[test]
fn formats_exclusive_slices() {
    let source = "def fill::ref mut [i64..]->i64->unit=\\values value->Array.write 0 value values\nlet mut values:[i64]=[1,2,3]\nlet tail=ref mut values[1..]\nfill tail 2\nlet head=ref mut values[..2]\nfill head 1\nlet whole:ref mut [i64..]=ref mut values[0..]\nwhole.length\n";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert_eq!(first.formatted, second.formatted);
    assert!(first.formatted.contains("ref mut [i64..] -> i64 -> unit"));
    assert!(first.formatted.contains("ref mut values[1 ..]"));
    assert!(first.formatted.contains("values[.. 2]"));
    let before = parser::parse(source).unwrap();
    let after = parser::parse(&first.formatted).unwrap();
    assert_eq!(ast_fingerprint(before), ast_fingerprint(after));
    tsuzuri::analyze(&first.formatted).unwrap();
}

#[test]
fn formats_fixed_arrays_and_length_parameters() {
    let source = "record Grid<'a,const N:i64>{cells:['a;(N+1)]}\ndef total::[i64;((1<<<3)+4)]->i64=\\v->v.length\ndef first::Grid<f64,(1>>>0)>->f64=\\g->g.cells[0]\ndef kern<const KIND:i64,const STOPS:bool>::i64->i64\nfn kern x=if STOPS then x+KIND else x\nlet v:[i64;3]=[1,2,3]\nlet mut sum=kern::<1,true> 0+kern::<-2,false>(1)\nfor index in 0i64 ..= 2 do sum=sum+v[index]\nsum\n";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert_eq!(first.formatted, second.formatted);
    assert!(
        first
            .formatted
            .contains("record Grid<'a, const N: i64> { cells: ['a; (N + 1)] }"),
        "{}",
        first.formatted
    );
    assert!(
        first
            .formatted
            .contains("def kern<const KIND: i64, const STOPS: bool> :: i64 -> i64"),
        "{}",
        first.formatted
    );
    assert!(
        first
            .formatted
            .contains("kern::<1, true> 0 + kern::<-2, false>(1)"),
        "{}",
        first.formatted
    );
    assert!(
        first
            .formatted
            .contains("def total :: [i64; ((1 <<< 3) + 4)] -> i64"),
        "{}",
        first.formatted
    );
    assert!(
        first.formatted.contains("Grid<f64, (1 >>> 0)> -> f64"),
        "{}",
        first.formatted
    );
    assert!(
        first.formatted.contains("let v: [i64; 3] = [1, 2, 3]"),
        "{}",
        first.formatted
    );
    // A statement's range keeps its spaces (its implicit `unit` annotation is no type text).
    assert!(
        first.formatted.contains("for index in 0il ..= 2 do"),
        "{}",
        first.formatted
    );
    let before = parser::parse(source).unwrap();
    let after = parser::parse(&first.formatted).unwrap();
    assert_eq!(ast_fingerprint(before), ast_fingerprint(after));
    tsuzuri::analyze(&first.formatted).unwrap();
}

#[test]
fn lambda_guards_and_where_preserve_layout() {
    for source in [
        "def choose::i64->i64=\\value->\n  |diff>10->diff\n  |otherwise->0\n  where\n    diff=Int.abs value\n",
        "def choose::i64->i64\nfn choose value\n  |diff>10->diff\n  |otherwise->0\n  where\n    diff=Int.abs value\n",
        "let choose=\\left->\\right->\n  |total>0->total\n  |otherwise->0\n  where\n    first:i64=left+1\n    total=first+right\nchoose 20 21\n",
        "def (|Even|Odd|)::i64->'T=\\value->\n  |value%2==0->Even\n  |otherwise->Odd\nmatch 42 with |Even->42|Odd->0|_-> -1\n",
        "def (|Even|Odd|)::i64->'T=\\value->\n  |remainder==0->Even value\n  |otherwise->Odd value\n  where\n    remainder=value%2\nmatch 42 with |Even number->number|Odd _->0|_-> -1\n",
        "def (|Even|Odd|)::'number->'T\n  @'number:Integer,Copy=\\value->\n  |remainder==0->Even value\n  |otherwise->Odd value\n  where\n    remainder=value%2\nmatch 42i32 with |Even number->number|Odd _->0|_-> -1\n",
    ] {
        let first = format_source("Main.tz", source, SourceKind::Code)
            .unwrap_or_else(|error| panic!("{source}: {}", error.message));
        let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
        assert_eq!(first.formatted, second.formatted);
        assert_eq!(
            ast_fingerprint(parser::parse(source).unwrap()),
            ast_fingerprint(parser::parse(&first.formatted).unwrap())
        );
        tsuzuri::analyze(&first.formatted).unwrap();
    }
}

/// B09: `let rec` and the `and` members of a local group keep their keywords and their indentation,
/// and a different grouping is a different program.
#[test]
fn formats_local_let_rec_without_changing_meaning() {
    let group = "def f::i64->bool=\\n->\n  let rec even=\\m->if m==0 then true else odd(m-1)\n  and odd=\\m->if m==0 then false else even(m-1)\n  even n\n";
    for (source, formatted) in [
        (
            "def f::i64->i64=\\n->\n  let rec go=\\k->if k==0 then 0 else go(k-1)\n  go n\n",
            "def f :: i64 -> i64 = \\n ->\n    let rec go = \\k -> if k == 0 then 0 else go(k - 1)\n    go n\n",
        ),
        (
            group,
            "def f :: i64 -> bool = \\n ->\n    let rec even = \\m -> if m == 0 then true else odd(m - 1)\n    and odd = \\m -> if m == 0 then false else even(m - 1)\n    even n\n",
        ),
        (
            "def g::i64->i64\nfn g n={let rec go=\\k->if k==0 then 0 else go(k-1);go n}\n",
            "def g :: i64 -> i64\nfn g n = { let rec go = \\k -> if k == 0 then 0 else go(k - 1); go n }\n",
        ),
        (
            "def g::i64->bool\nfn g n={let rec a=\\m->b m;and b=\\m->m==0;a n}\n",
            "def g :: i64 -> bool\nfn g n = { let rec a = \\m -> b m; and b = \\m -> m == 0; a n }\n",
        ),
        // The statements of an entry file.
        (
            "let rec go=\\n->if n==0 then 0 else go(n-1)\nand other=\\n->go n\ngo 3\n",
            "let rec go = \\n -> if n == 0 then 0 else go(n - 1)\nand other = \\n -> go n\ngo 3\n",
        ),
    ] {
        let first = format_source("Main.tz", source, SourceKind::Code)
            .unwrap_or_else(|error| panic!("{source}: {}", error.message));
        assert_eq!(first.formatted, formatted, "{source}");
        let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
        assert_eq!(first.formatted, second.formatted);
        assert_eq!(
            ast_fingerprint(parser::parse(source).unwrap()),
            ast_fingerprint(parser::parse(&first.formatted).unwrap())
        );
        tsuzuri::analyze(&first.formatted).unwrap();
    }
    // `rec` and `and` are part of the program: the fingerprint tells them apart.
    let plain = "def f :: i64 -> i64 = \\n ->\n    let go = \\k -> k\n    go n\n";
    let recursive = "def f :: i64 -> i64 = \\n ->\n    let rec go = \\k -> k\n    go n\n";
    assert_ne!(
        ast_fingerprint(parser::parse(plain).unwrap()),
        ast_fingerprint(parser::parse(recursive).unwrap())
    );
    let separate = "def f :: i64 -> i64 = \\n ->\n    let rec a = \\k -> k\n    let rec b = \\k -> a k\n    b n\n";
    let together = separate.replace("let rec b", "and b");
    assert_ne!(
        ast_fingerprint(parser::parse(separate).unwrap()),
        ast_fingerprint(parser::parse(&together).unwrap())
    );
}

#[test]
fn namespace_and_using_headers_keep_their_lines() {
    let source = "namespace   Sample::Features\nusing  Sample   // shared\nusing Other::Tools\n\ndef main::unit->i32=\\()->Tools::Math.add 40 2\n";
    let formatted = format_source("Main.tz", source, SourceKind::Code)
        .unwrap()
        .formatted;
    assert_eq!(
        formatted,
        "namespace Sample::Features\nusing Sample   // shared\nusing Other::Tools\n\ndef main :: unit -> i32 = \\() -> Tools::Math.add 40 2\n"
    );
    let program = parser::parse(&formatted).unwrap();
    assert_eq!(
        program.namespace.as_ref().unwrap().path.text,
        "Sample::Features"
    );
    let usings: Vec<_> = program
        .usings
        .iter()
        .map(|using| using.path.text.as_str())
        .collect();
    assert_eq!(usings, ["Sample", "Other::Tools"]);
    assert_eq!(
        ast_fingerprint(parser::parse(source).unwrap()),
        ast_fingerprint(program)
    );
}

#[test]
fn builder_aliases_keep_their_lines_and_fingerprints() {
    let source = "// the spelling\n@alias    query   // lowercase\n\n@alias   other\n/// Returns the value.\ndef Return::'a->'a\nfn Return value=value\n";
    let formatted = format_source("Query.tc", source, SourceKind::Computation)
        .unwrap()
        .formatted;
    assert_eq!(
        formatted,
        "// the spelling\n@alias query   // lowercase\n\n@alias other\n/// Returns the value.\ndef Return :: 'a -> 'a\nfn Return value = value\n"
    );
    assert_eq!(
        format_source("Query.tc", &formatted, SourceKind::Computation)
            .unwrap()
            .formatted,
        formatted
    );
    let program = parser::parse(&formatted).unwrap();
    let aliases: Vec<_> = program
        .aliases
        .iter()
        .map(|alias| alias.text.as_str())
        .collect();
    assert_eq!(aliases, ["query", "other"]);
    assert_eq!(
        ast_fingerprint(parser::parse(source).unwrap()),
        ast_fingerprint(program)
    );
    // The fingerprint sees which aliases a file declares.
    assert_ne!(
        ast_fingerprint(parser::parse("@alias query\n").unwrap()),
        ast_fingerprint(parser::parse("@alias other\n").unwrap())
    );
    assert_ne!(
        ast_fingerprint(parser::parse("@alias query\n").unwrap()),
        ast_fingerprint(parser::parse("\n").unwrap())
    );
}

#[test]
fn layout_tracks_bodies_delimiters_and_else_owners() {
    for (source, expected) in [
        (
            "def choose :: bool -> i64\nfn choose flag =\n  if flag then\n    1\n  else\n    2\n",
            "def choose :: bool -> i64\nfn choose flag =\n    if flag then\n        1\n    else\n        2\n",
        ),
        (
            "record Point {\n  x:i64,\n  y:i64\n}\n",
            "record Point {\n    x: i64,\n    y: i64\n}\n",
        ),
        (
            "def nested :: bool -> bool -> i64\nfn nested first second =\n  if first then\n    if second then\n      1\n    else\n      2\n  else\n    3\n",
            "def nested :: bool -> bool -> i64\nfn nested first second =\n    if first then\n        if second then\n            1\n        else\n            2\n    else\n        3\n",
        ),
    ] {
        let formatted = format_source("Main.tz", source, SourceKind::Code)
            .unwrap_or_else(|error| panic!("{source}: {}", error.message));
        assert_eq!(formatted.formatted, expected);
        assert_eq!(
            format_source("Main.tz", expected, SourceKind::Code)
                .unwrap()
                .formatted,
            expected
        );
    }
}

#[test]
fn inline_control_alignment_follows_formatted_keyword_positions() {
    for source in [
        "def choose::bool->i64\nfn choose flag=(if flag then\n                 1\n                else\n                 2)\n",
        "def choose::bool->i64\nfn choose flag=match flag with\n               |true->1\n               |false->0\n",
    ] {
        let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
        let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
        assert_eq!(first.formatted, second.formatted);
        assert_eq!(
            ast_fingerprint(parser::parse(source).unwrap()),
            ast_fingerprint(parser::parse(&first.formatted).unwrap())
        );
    }
    assert_eq!(
        format_source("Main.tz", "let value = (", SourceKind::Code)
            .unwrap_err()
            .code,
        "E0002"
    );
}

#[test]
fn fingerprints_ignore_positions_but_preserve_program_structure() {
    for (before, after) in [
        ("let value=1\nvalue", "let value = 1\nvalue\n"),
        (
            "(\\(left, right) -> left+right) (1,2)",
            "(\\(left, right) -> left + right) (1, 2)\n",
        ),
        (
            "def (|Whole|) :: i64 -> i64\nfn (|Whole|) value=value",
            "def (|Whole|) :: i64 -> i64\nfn (|Whole|) value = value\n",
        ),
    ] {
        assert_eq!(
            ast_fingerprint(parser::parse(before).unwrap()),
            ast_fingerprint(parser::parse(after).unwrap())
        );
    }
    assert_ne!(
        ast_fingerprint(parser::parse("f (1, 2)").unwrap()),
        ast_fingerprint(parser::parse("f(1, 2)").unwrap())
    );
    assert_ne!(
        ast_fingerprint(parser::parse("f [1]").unwrap()),
        ast_fingerprint(parser::parse("f[1]").unwrap())
    );
    assert_ne!(
        ast_fingerprint(parser::parse("Set.union (a, b)").unwrap()),
        ast_fingerprint(parser::parse("Set.union(a, b)").unwrap())
    );
}

#[test]
fn corpus_is_idempotent_and_semantically_unchanged() {
    use std::{fs, path::Path};
    fn visit(path: &Path, count: &mut usize, shop_count: &mut usize) {
        let mut entries: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                // Negative diagnostics deliberately include syntax errors.
                if !path.ends_with("benchmarks/ai/corpus/diag") {
                    visit(&path, count, shop_count);
                }
            } else if let Some(kind) = path
                .extension()
                .and_then(|extension| extension.to_str())
                .and_then(SourceKind::from_extension)
            {
                let source = fs::read_to_string(&path).unwrap();
                let edition = tsuzuri::syntax::Edition::LATEST;
                let format = |text: &str| {
                    tsuzuri::formatter::format_source_with_edition(
                        &path.to_string_lossy(),
                        text,
                        kind,
                        edition,
                    )
                };
                let parse = |text: &str| parser::parse_with_source(text, 0, edition).unwrap();
                let first = format(&source)
                    .unwrap_or_else(|error| panic!("{}: {}", path.display(), error.message));
                let second = format(&first.formatted).unwrap();
                assert_eq!(first.formatted, second.formatted, "{}", path.display());
                assert_eq!(
                    ast_fingerprint(parse(&source)),
                    ast_fingerprint(parse(&first.formatted)),
                    "{}",
                    path.display()
                );
                *count += 1;
                if path
                    .parent()
                    .is_some_and(|parent| parent.ends_with("benchmarks/ai/corpus/shop"))
                {
                    *shop_count += 1;
                }
            }
        }
    }
    let mut count = 0;
    let mut shop_count = 0;
    for directory in ["std", "tests/fixtures", "examples", "benchmarks"] {
        visit(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join(directory),
            &mut count,
            &mut shop_count,
        );
    }
    assert!(count > 50, "{count} source files");
    assert_eq!(
        shop_count, 6,
        "all positive AI benchmark sources are covered"
    );
}

#[test]
fn cli_formats_flat_directories_without_a_compiler_or_entry_point() {
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-fmt-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let source = "let value=1+2\nvalue  ";
    let input = root.join("Example.tz");
    fs::write(&input, source).unwrap();
    fs::write(
        root.join("Traits.tt"),
        "class Score<'a>{def score::'a->i64}",
    )
    .unwrap();
    fs::write(
        root.join("Builder.tc"),
        "def Return::'a->'a\nfn Return value=value",
    )
    .unwrap();
    fs::write(root.join("notes.txt"), "  unchanged  ").unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/Other.tz"), source).unwrap();
    let cli = |check: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tsuzuri"));
        command
            .arg("fmt")
            .arg(&root)
            .arg("--json")
            .env("TSUZURI_CLANG", root.join("missing-clang"));
        if check {
            command.arg("--check");
        }
        command.output().unwrap()
    };
    let checked = cli(true);
    assert_eq!(checked.status.code(), Some(1));
    let stderr = String::from_utf8(checked.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 3, "{stderr}");
    assert!(stderr.contains("file is not formatted"));
    assert_eq!(fs::read_to_string(&input).unwrap(), source);
    let formatted = cli(false);
    assert!(
        formatted.status.success(),
        "{}",
        String::from_utf8_lossy(&formatted.stderr)
    );
    assert!(formatted.stdout.is_empty());
    assert_eq!(
        fs::read_to_string(&input).unwrap(),
        "let value = 1 + 2\nvalue\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("notes.txt")).unwrap(),
        "  unchanged  "
    );
    assert_eq!(
        fs::read_to_string(root.join("nested/Other.tz")).unwrap(),
        source
    );
    let modified = fs::metadata(&input).unwrap().modified().unwrap();
    assert!(cli(false).status.success());
    assert_eq!(fs::metadata(&input).unwrap().modified().unwrap(), modified);
    assert!(cli(true).status.success());
    fs::create_dir(root.join("bad")).unwrap();
    fs::write(root.join("bad/A.tz"), source).unwrap();
    fs::write(root.join("bad/Z.tz"), "let broken = (").unwrap();
    assert!(tsuzuri::driver::format_sources(&root.join("bad"), false).is_err());
    assert_eq!(fs::read_to_string(root.join("bad/A.tz")).unwrap(), source);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn atomic_source_updates_preserve_modes_and_reject_symlinks() {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        time::{SystemTime, UNIX_EPOCH},
    };
    let root = std::env::temp_dir().join(format!(
        "tsuzuri-fmt-mode-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let input = root.join("Source.tz");
    let linked = root.join("original.txt");
    let source = "let value=1\nvalue";
    fs::write(&input, source).unwrap();
    fs::set_permissions(&input, fs::Permissions::from_mode(0o640)).unwrap();
    fs::hard_link(&input, &linked).unwrap();
    tsuzuri::driver::format_sources(&input, false).unwrap();
    assert_eq!(
        fs::metadata(&input).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read_to_string(linked).unwrap(), source);
    let link = root.join("Link.tz");
    symlink(&input, &link).unwrap();
    assert_eq!(
        tsuzuri::driver::format_sources(&link, false)
            .unwrap_err()
            .diagnostic
            .code,
        "E2003"
    );
    let directory_link = root.join("directory-link");
    symlink(&root, &directory_link).unwrap();
    assert_eq!(
        tsuzuri::driver::format_sources(&directory_link, false)
            .unwrap_err()
            .diagnostic
            .code,
        "E2003"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn trivia_reconstructs_source_without_changing_tokens() {
    let source = "let value=1 // keep  \r\n/* outer\n  /* nested */ keep  \r\n*/\nvalue\n\n";
    let plain = lex(source).unwrap();
    let retained = lex_with_trivia(source).unwrap();
    assert_eq!(plain.len(), retained.len());
    let mut restored = String::new();
    for (original, retained) in plain.iter().zip(&retained) {
        assert_eq!(original.kind, retained.token.kind);
        assert_eq!(original.span, retained.token.span);
        for trivia in &retained.leading {
            assert_eq!(trivia.text, source[trivia.span.start..trivia.span.end]);
            restored.push_str(&trivia.text);
        }
        restored.push_str(&source[retained.token.span.start..retained.token.span.end]);
    }
    assert_eq!(restored, source);
    let comments: Vec<_> = retained
        .iter()
        .flat_map(|token| &token.leading)
        .filter(|trivia| {
            matches!(
                trivia.kind,
                TriviaKind::LineComment | TriviaKind::BlockComment
            )
        })
        .collect();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].text, "// keep  ");
    assert_eq!(comments[1].text, "/* outer\n  /* nested */ keep  \r\n*/");
}

#[test]
fn bom_is_metadata_not_comment_or_token_text() {
    let source = "\u{feff}let value = '\\uD800'\r\nvalue\r\n";
    let tokens = lex_with_trivia(source).unwrap();
    assert_eq!(tokens[0].token.span.start, 3);
    assert!(tokens[0].leading.is_empty());
}

#[test]
fn formats_effect_attributes_and_round_trips() {
    let source = "@no_alloc\n@cpu [\"avx2\"]  @no_trap\ndef f :: i64->i64 = \\n -> n+1\n\n@terminates\nexport pure def g :: i64 -> i64 = \\n -> n\n";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    assert_eq!(
        first.formatted,
        "@no_alloc\n@cpu [\"avx2\"] @no_trap\ndef f :: i64 -> i64 = \\n -> n + 1\n\n@terminates\nexport pure def g :: i64 -> i64 = \\n -> n\n"
    );
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert_eq!(first.formatted, second.formatted);
    let before = parser::parse(source).unwrap();
    let after = parser::parse(&first.formatted).unwrap();
    assert_eq!(after.effect_attributes.len(), 3);
    assert_eq!(ast_fingerprint(before), ast_fingerprint(after));
}

#[test]
fn holes_keep_their_spacing() {
    // G25: `?name` stays one hole, `? name` passes `name` to a hole, and other spacing is canonical.
    for (source, expected) in [
        ("let x = f   ?a ?\nx\n", "let x = f ?a ?\nx\n"),
        ("let y = ? b\ny\n", "let y = ? b\ny\n"),
    ] {
        let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
        assert_eq!(first.formatted, expected);
        let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
        assert_eq!(second.formatted, expected);
        assert_eq!(
            ast_fingerprint(parser::parse(source).unwrap()),
            ast_fingerprint(parser::parse(expected).unwrap())
        );
    }
}

/// A24: formats `source` in `edition` twice, checks the fixed point and the parse tree, and returns
/// the formatted text.
fn formatted_in(source: &str, edition: Edition) -> String {
    let first = tsuzuri::formatter::format_source_with_edition(
        "Main.tz",
        source,
        SourceKind::Code,
        edition,
    )
    .unwrap_or_else(|error| panic!("{source}: {}", error.message));
    let second = tsuzuri::formatter::format_source_with_edition(
        "Main.tz",
        &first.formatted,
        SourceKind::Code,
        edition,
    )
    .unwrap();
    assert_eq!(first.formatted, second.formatted, "{source}");
    assert_eq!(
        ast_fingerprint(parser::parse_with_source(source, 0, edition).unwrap()),
        ast_fingerprint(parser::parse_with_source(&first.formatted, 0, edition).unwrap()),
        "{source}"
    );
    first.formatted
}

#[test]
fn formats_anonymous_unions() {
    for edition in [Edition::E2026, Edition::E2027] {
        let formatted = formatted_in(
            "def f::own (i64|string)->Maybe<(i64|f64)> =\\v->None\nlet xs:[(i64|  string)]=[1,\"a\"]\nxs.length\n",
            edition,
        );
        assert_eq!(
            formatted,
            "def f :: own (i64 | string) -> Maybe<(i64 | f64)> = \\v -> None\nlet xs: [(i64 | string)] = [1, \"a\"]\nxs.length\n",
            "{edition:?}"
        );
        // The multi-line form keeps its lines; this is its fixed point.
        let multi = "type Value =\n    (i64\n    | f64\n    | string)\n";
        assert_eq!(formatted_in(multi, edition), multi, "{edition:?}");
        assert_eq!(
            formatted_in(
                "type Value =\n    ( i64\n    | f64\n    | string )\n",
                edition
            ),
            multi,
            "{edition:?}"
        );
        // Function and tuple members, nested unions.
        assert_eq!(
            formatted_in("type V=((i64->i64)|i64*i64|(bool|char))\n", edition),
            "type V = ((i64 -> i64) | i64 * i64 | (bool | char))\n"
        );
    }
}

#[test]
fn formats_type_tests() {
    for edition in [Edition::E2026, Edition::E2027] {
        let source = "def f::own (i64|string|(i64*i64))->i64=\\v->\n    match v with\n    |:?i64 as n->n\n    |   :?  string as _->0\n    |(:? (i64*i64) as pair)->1\n";
        assert_eq!(
            formatted_in(source, edition),
            "def f :: own (i64 | string | (i64 * i64)) -> i64 = \\v ->\n    match v with\n    | :? i64 as n -> n\n    | :? string as _ -> 0\n    | (:? (i64 * i64) as pair) -> 1\n",
            "{edition:?}"
        );
        // Function guards, tuples, cases, lambdas and `for`.
        let source = "def g::own (i64|Maybe<i64>)->i64=\\v->\n    |(:?Maybe<i64> as m)->0\n    |:?i64 as n->n\nlet h=\\(:?i64 as n)->n\nlet k=\\:?i64 as n->n\nlet xs:[(i64|string)]=[1]\nfor (:?i64 as n) in xs do ()\nmatch (Some 1,2) with\n|(Some (:?i64 as n),_)->0\n|_->1\n";
        let formatted = formatted_in(source, edition);
        for expected in [
            "    | (:? Maybe<i64> as m) -> 0\n",
            "    | :? i64 as n -> n\n",
            "let h = \\(:? i64 as n) -> n\n",
            "let k = \\:? i64 as n -> n\n",
            "for (:? i64 as n) in xs do ()\n",
            "| (Some (:? i64 as n), _) -> 0\n",
        ] {
            assert!(formatted.contains(expected), "{expected}\n{formatted}");
        }
        // A hole after a field's colon is no type test: the arm stays a predicate and the colon
        // is spaced as a field's (review round 2).
        assert_eq!(
            formatted_in(
                "record R{x:i64}\ndef get::R->i64=\\r->r.x\ndef f::i64->i64=\\n->\n    |get (R{x:?h})>n->1\n    |get (R{x:?h+1})>n->2\n    |otherwise->0\n",
                edition
            ),
            "record R { x: i64 }\ndef get :: R -> i64 = \\r -> r.x\ndef f :: i64 -> i64 = \\n ->\n    | get (R { x: ?h }) > n -> 1\n    | get (R { x: ?h + 1 }) > n -> 2\n    | otherwise -> 0\n"
        );
        // A `?` elsewhere keeps the space written after it (typed holes, G25).
        assert_eq!(
            formatted_in("let a:i64=?x\nlet b:i64=? y\na\n", edition),
            "let a: i64 = ?x\nlet b: i64 = ? y\na\n"
        );
    }
}

#[test]
fn format_is_idempotent_for_anonymous_unions() {
    for edition in [Edition::E2026, Edition::E2027] {
        for source in [
            "def describe :: own (i64 | string | bool) -> string = \\value ->\n    match value with\n    | :? i64 as n -> $\"int {n}\"\n    | :? string as s -> s\n    | :? bool as b -> if b then \"yes\" else \"no\"\n\nlet first: (string | bool | i64) = 42\ndescribe first\n",
            "record Cell { value: (i64 | string), next: Maybe<(bool | [i64])> }\nunion Shape = Dot | Text of (string | char)\n",
            "def f :: own (i64 | string) -> i64 =\n    \\v ->\n        match v with\n        | (:? i64 as n) as whole -> n\n        | :? string -> 0\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
    }
}

#[test]
fn elif_after_else_less_if_preserves_outer_chain() {
    let wrap =
        |chain: &str| format!("def f :: i64 -> i64\nfn f x =\n    let mut r = 0\n{chain}\n    r\n");
    let table = [
        // a: multi-statement else-less inner `if` at end of `elif`, followed by outer `elif`
        (
            "a",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        r = 2\n        if x > 0 then\n            r = 3\n            r = 4\n    elif x == 2 then\n        r = 5",
        ),
        // b: single-statement else-less inner `if` at end of `elif`, followed by outer `elif`
        (
            "b",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        r = 2\n        if x > 0 then\n            r = 3\n    elif x == 2 then\n        r = 5",
        ),
        // i: inline else-less inner `if` at end of `elif`, followed by outer `elif`
        (
            "i",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        r = 2\n        if x > 0 then r = 3\n    elif x == 2 then\n        r = 5",
        ),
        // e: `elif` body is solely an else-less inner `if`, followed by outer `elif`
        (
            "e",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        if x > 0 then\n            r = 3\n            r = 4\n    elif x == 2 then\n        r = 5",
        ),
        // d: else-less inner `if` at end of first `if` branch, followed by outer `elif`
        (
            "d",
            "    if x == 0 then\n        r = 1\n        if x > 0 then\n            r = 3\n            r = 4\n    elif x == 2 then\n        r = 5",
        ),
        // k: first `if` body is solely a single-statement else-less inner `if`, followed by outer `elif`
        (
            "k",
            "    if x == 0 then\n        if x > 0 then\n            r = 3\n    elif x == 2 then\n        r = 5",
        ),
        // m: k with trailing outer `else`
        (
            "m",
            "    if x == 0 then\n        if x > 0 then\n            r = 3\n    elif x == 2 then\n        r = 5\n    else\n        r = 6",
        ),
        // n: else-less inner `if let` followed by outer `elif`
        (
            "n",
            "    if x == 0 then\n        if let Maybe.Some v = Maybe.Some x then\n            r = v\n    elif x == 2 then\n        r = 5",
        ),
        // c: a with final `else` instead of `elif`
        (
            "c",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        r = 2\n        if x > 0 then\n            r = 3\n            r = 4\n    else\n        r = 5",
        ),
        // j: k with `else` instead of `elif`
        (
            "j",
            "    if x == 0 then\n        if x > 0 then\n            r = 3\n    else\n        r = 5",
        ),
        // l: k where inner `if` has its own `else`
        (
            "l",
            "    if x == 0 then\n        if x > 0 then\n            r = 3\n        else\n            r = 4\n    elif x == 2 then\n        r = 5",
        ),
        // g: a with another statement after the inner `if`
        (
            "g",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        r = 2\n        if x > 0 then\n            r = 3\n            r = 4\n        r = 6\n    elif x == 2 then\n        r = 5",
        ),
        // h: a with `while` instead of inner `if`
        (
            "h",
            "    if x == 0 then\n        r = 1\n    elif x == 1 then\n        r = 2\n        while r < 5 do\n            r = r + 1\n            r = r + 1\n    elif x == 2 then\n        r = 5",
        ),
        // o: inner `if` wrapped inside a `match` arm at end of outer branch
        (
            "o",
            "    if x == 0 then\n        match x with\n        | 0 ->\n            if x > 0 then\n                r = 3\n        | _ -> ()\n    elif x == 2 then\n        r = 5",
        ),
    ];

    for (label, chain) in table {
        let source = wrap(chain);
        let result = format_source("Main.tz", &source, SourceKind::Code).unwrap_or_else(|error| {
            panic!(
                "case {label} failed: {}: {}\n{source}",
                error.code, error.message
            )
        });
        assert_eq!(result.formatted, source, "case {label}");
        assert!(!result.changed, "case {label}");
    }

    // Computation blocks (`IO { ... }`): both computation `if` / `if let` and expression `if`
    // ending a branch before an outer `elif`.
    for (label, source) in [
        (
            "comp_if",
            "def run :: i64 -> IO<i64>\nfn run x =\n    IO {\n        let mut r = 0\n        if x == 0 then\n            if x > 0 then\n                do! IO.pure ()\n        elif x == 2 then\n            r = 5\n        return r\n    }\n",
        ),
        (
            "comp_if_let",
            "def run :: i64 -> IO<i64>\nfn run x =\n    IO {\n        let mut r = 0\n        if x == 0 then\n            if let Maybe.Some v = Maybe.Some x then\n                r = v\n        elif x == 2 then\n            r = 5\n        return r\n    }\n",
        ),
        (
            "inline_outer_else",
            "def f :: i64 -> i64\nfn f x =\n    let mut r = 0\n    (if x == 0 then\n         if x > 0 then\n             r = 3\n     else\n         r = 5)\n    r\n",
        ),
    ] {
        let result = format_source("Main.tz", source, SourceKind::Code).unwrap_or_else(|error| {
            panic!(
                "case {label} failed: {}: {}\n{source}",
                error.code, error.message
            )
        });
        assert_eq!(result.formatted, source, "case {label}");
        assert!(!result.changed, "case {label}");
    }

    // Unformatted input where `elif` belongs to the inner `if` (indented at the inner column)
    // must still format as the inner `if`'s `elif`, distinct from an outer `elif`.
    let inner_elif = "def f :: i64 -> i64\nfn f x =\n  let mut r = 0\n  if x == 0 then\n    if x > 0 then\n      r = 3\n    elif x == 2 then\n      r = 5\n  r\n";
    let expected_inner = "def f :: i64 -> i64\nfn f x =\n    let mut r = 0\n    if x == 0 then\n        if x > 0 then\n            r = 3\n        elif x == 2 then\n            r = 5\n    r\n";
    let formatted_inner = format_source("Main.tz", inner_elif, SourceKind::Code).unwrap();
    assert_eq!(formatted_inner.formatted, expected_inner);
    assert_eq!(
        ast_fingerprint(parser::parse(inner_elif).unwrap()),
        ast_fingerprint(parser::parse(&formatted_inner.formatted).unwrap()),
    );

    let outer_elif = "def f :: i64 -> i64\nfn f x =\n  let mut r = 0\n  if x == 0 then\n    if x > 0 then\n      r = 3\n  elif x == 2 then\n    r = 5\n  r\n";
    let expected_outer = "def f :: i64 -> i64\nfn f x =\n    let mut r = 0\n    if x == 0 then\n        if x > 0 then\n            r = 3\n    elif x == 2 then\n        r = 5\n    r\n";
    let formatted_outer = format_source("Main.tz", outer_elif, SourceKind::Code).unwrap();
    assert_eq!(formatted_outer.formatted, expected_outer);
    assert_eq!(
        ast_fingerprint(parser::parse(outer_elif).unwrap()),
        ast_fingerprint(parser::parse(&formatted_outer.formatted).unwrap()),
    );
}

#[test]
fn g69_formats_leading_bitwise_operators_idempotently() {
    for edition in [Edition::E2026, Edition::E2027] {
        for source in [
            "let word =\n    (1u)\n    ||| (2u <<< 8)\n    ||| (3u <<< 16)\nword\n",
            "let bits =\n    0xffil\n    &&& 0x3fil\n    ^^^ 0x0fil\n    <<< 4\n    >>> 2\nbits\n",
            "union Tag = A | B\ndef pick :: Tag -> i64 -> i64 -> i64\nfn pick tag a b =\n    match tag with\n    | A ->\n        a\n        ||| b\n    | B ->\n        a\n        ^^^ b\npick Tag.A 1 2\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
    }
}

#[test]
fn g72_formats_contextual_to_and_downto_idempotently() {
    for edition in [Edition::E2026, Edition::E2027] {
        for source in [
            "record Edge { to: [i32], downto: i32 }\nlet e = Edge { to: [1i, 2i], downto: 0i }\nlet e2 = { e with to = [3i], downto = 1i }\nlet first = e.to[0]\nmatch e2 with\n| Edge { to = xs, downto = d } -> xs[0] + d + first\n",
            "fn to(x: i32) -> i32 {\n    x\n}\ndef downto :: i32 -> i32\nfn downto x = x\n",
            "record Edge { to: i64 }\nlet edge = Edge { to: 1 }\nlet ch: Channel<i64> = Channel.make 1\nselect\n| send edge.to to ch -> 1\n| default -> 0\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
    }
}

#[test]
fn c15_formats_record_field_punning_idempotently() {
    for edition in [Edition::E2026, Edition::E2027] {
        for source in [
            "record Point { x: i64, y: i64 }\ndef make :: i64 -> i64 -> Point\nfn make x y = Point { x, y }\n",
            "record Point { x: i64, y: i64 }\ndef bump :: Point -> i64 -> Point\nfn bump p x =\n    let q = { p with x }\n    let { x, y } = q\n    Point { x, y: y + 1 }\n",
            "record Point { x: i64, y: i64 }\ndef read :: Point -> i64\nfn read p =\n    match p with\n    | Point { x, y } -> x + y\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
    }
}

#[test]
fn b16_formats_shorthand_match_lambda_idempotently() {
    for edition in [Edition::E2026, Edition::E2027] {
        // Already canonical single-line, multiline indented, aligned, and nested forms stay fixed.
        for source in [
            "let xs = [Maybe.Some 1, Maybe.None]\nxs |> Array.map (\\match | Maybe.Some x -> x | Maybe.None -> 0)\n",
            "let out = apply cmd (\\match\n    | Maybe.Some x -> x + 1\n    | Maybe.None -> 0)\nout\n",
            "def decode :: Maybe<i64> -> i64 = \\match\n    | Maybe.Some x ->\n        let y = x + 1\n        y\n    | Maybe.None -> 0\n",
            "let f = \\match\n    | true -> \\match\n        | Maybe.Some x -> x\n        | Maybe.None -> 0\n    | false -> \\match\n        | _ -> 0\nf\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        // Sloppy spacing, 2-space indentation, and `\`-aligned arms normalize cleanly and idempotently.
        assert_eq!(
            formatted_in("items|>Array.map (\\ match |Some x->x|None->0)\n", edition),
            "items |> Array.map (\\match | Some x -> x | None -> 0)\n",
            "{edition:?}"
        );
        assert_eq!(
            formatted_in(
                "Request.new cmd (\\match\n  |SimpleString s->Ok s\n  |ErrorReply err->Error err)\n",
                edition
            ),
            "Request.new cmd (\\match\n    | SimpleString s -> Ok s\n    | ErrorReply err -> Error err)\n",
            "{edition:?}"
        );
        assert_eq!(
            formatted_in(
                "def choose::bool->i64=\\match\n                      |true->1\n                      |false->0\n",
                edition
            ),
            "def choose :: bool -> i64 = \\match\n                            | true -> 1\n                            | false -> 0\n",
            "{edition:?}"
        );
    }
}

#[test]
fn d23_formats_bitwise_shift_compound_assign_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "let mut x = 1\nx &= 3\nx |= 4\nx ^= 1\nx &&&= 7\nx |||= 8\nx ^^^= 2\nx <<<= 2\nx >>>= 1\nx\n",
            "let mut bitbuf: i64u = 0ul\nbitbuf |=\n    (1ul <<< 8)\nbitbuf >>>=\n    2il\nbitbuf\n",
            "record Box<'a> { value: 'a }\nlet b: Box<Box<Box<i64>>>= Box { value: Box { value: Box { value: 1 } } }\nb.value.value.value\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "let mut x=1\nx&=3\nx|=4\nx^=1\nx&&&=7\nx|||=8\nx^^^=2\nx<<<=2\nx>>>=1\nx\n",
                edition
            ),
            "let mut x = 1\nx &= 3\nx |= 4\nx ^= 1\nx &&&= 7\nx |||= 8\nx ^^^= 2\nx <<<= 2\nx >>>= 1\nx\n",
            "{edition:?}"
        );
    }
}

#[test]
fn b17_formats_while_let_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "def drain :: [i64] -> i64 = \\xs ->\n    let mut v = Vec.of_array xs\n    let mut acc = 0\n    while let Some x = Vec.pop_mut (ref mut v) when x > 0 do\n        acc += x\n    acc\n",
            "let mut m = Some 2\nlet mut s = 0\nwhile let Some x = m { s += x; m = None }\ns\n",
            "def run :: [i64] -> IO<i64> = \\xs ->\n    IO {\n        let mut v = Vec.of_array xs\n        let mut s = 0\n        while let Some x = Vec.pop_mut (ref mut v) when x > 0 do\n            let! d = IO.pure 1\n            s += x + d\n        return s\n    }\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "let mut m=Some 3\nlet mut s=0\nwhile  let Some x=m  when x>0  do s+=x;m=None\ns\n",
                edition,
            ),
            "let mut m = Some 3\nlet mut s = 0\nwhile let Some x = m when x > 0 do s += x; m = None\ns\n",
            "{edition:?}"
        );
    }
}

#[test]
fn a44_formats_byte_string_and_array_rest_patterns_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        let source = "def classify :: ref [ubyte] -> i64 = \\bs ->\n    match bs with\n    | \"\"B -> 0\n    | \"OK\"B -> 1\n    | ['+'B, ..rest, '\\r'B, '\\n'B] -> rest.length\n    | [..init, 0uy] -> init.length\n    | [..] -> -1\n";
        assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        assert_eq!(
            formatted_in(
                "def f::ref [i64]->i64=\\xs->match xs with |[a, .. rest, z]->a+rest.length+z|[ .. ]->0\n",
                edition,
            ),
            "def f :: ref [i64] -> i64 = \\xs -> match xs with | [a, ..rest, z] -> a + rest.length + z | [..] -> 0\n",
            "{edition:?}"
        );
    }
}

#[test]
fn b11_formats_early_return_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "def guard_check :: bool -> i64 -> bool = \\flag n ->\n    if n < 0 then\n        return !flag\n    flag\n",
            "def finish_early :: bool -> unit = \\stop ->\n    if stop then\n        return\n    ()\n",
            "def in_comp :: Maybe<i64> -> Maybe<i64> = \\m ->\n    Maybe {\n        return! m\n    }\n",
            "def is_odd :: i64 -> bool = \\n ->\n    let even = n % 2 == 0\n    return !even\n",
            "def pick :: bool -> i64 = \\ok ->\n    match !ok with\n    | true -> 1\n    | false -> 2\n",
            "def in_builder :: bool -> Maybe<bool> = \\flag ->\n    Maybe {\n        yield !flag\n        do !flag |> ignore\n        return !flag\n    }\n",
            "def match_bang :: Maybe<bool> -> Maybe<i64> = \\m ->\n    Maybe {\n        match! m with\n        | true -> return 1\n        | false -> return 2\n    }\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "def f :: Maybe<bool> -> Maybe<i64> = \\m ->\n    Maybe {\n        match ! m with\n        | true -> return 1\n        | false -> return 2\n    }\n",
                edition,
            ),
            "def f :: Maybe<bool> -> Maybe<i64> = \\m ->\n    Maybe {\n        match! m with\n        | true -> return 1\n        | false -> return 2\n    }\n",
            "{edition:?}"
        );
    }
}

#[test]
fn b15_formats_let_else_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "def parse_port :: Maybe<i64> -> Result<string, i64> -> Result<i64, i64> = \\m r ->\n    let Some p = m else return Error 1\n    let Ok host = r else\n        return Error 2\n    Ok (p + host.length)\n",
            "def with_braces :: Maybe<i64> -> i64 = \\m -> {\n    let Some x = m else { return 0 };\n    x + 1\n}\n",
            "def own_line_else :: bool -> Maybe<i64> -> i64 = \\flag m ->\n    if flag then\n        let Some x = m\n        else\n            return -1\n        x + 1\n    else\n        0\n",
            "def loop_guards :: [Maybe<i64>] -> i64 = \\xs ->\n    let mut acc = 0\n    for item in xs do\n        let Some v = item else continue\n        let true = v < 100 else\n            acc += 1\n            break\n        acc += v\n    acc\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }

        // Sloppy spacing and indentation normalize while keeping statements after `let ... else` flat.
        assert_eq!(
            formatted_in(
                "def f::Maybe<i64>->Result<i64,string>->i64=\\m r->\n  let Some a=m  else  return 0\n  let Ok b=r else\n      let fallback = -1\n      return fallback\n  a+b\n",
                edition,
            ),
            "def f :: Maybe<i64> -> Result<i64, string> -> i64 = \\m r ->\n    let Some a = m else return 0\n    let Ok b = r else\n        let fallback = -1\n        return fallback\n    a + b\n",
            "{edition:?}"
        );
    }
}

#[test]
fn a50_formats_packed_records_and_bit_widths_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "@packed(i16u)\nrecord TransEntry {\n    state: 12,\n    null_kind: i8u @bits(2),\n    @json \"skip\" mut skip_mode: 2,\n    flag: bool,\n} deriving (Eq, Ord, Hash, Display, Default)\n",
            "@packed(i128u) private record Wide { lo: i64u, hi: i64 @bits(60) }\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "@packed( i32u )\nrecord Entry{state:12,delta:i16 @bits( 10 ),mut flag:bool @bits(1)}\n",
                edition,
            ),
            "@packed(i32u)\nrecord Entry { state: 12, delta: i16 @bits(10), mut flag: bool @bits(1) }\n",
            "{edition:?}"
        );
    }
}

#[test]
fn c20_formats_soa_records_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "@soa\nrecord Node<'a> {\n    tag: i8u,\n    flags: i8u,\n    payload: 'a,\n} deriving (Eq)\n",
            "@soa private record Hidden { id: i64, name: string }\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in("@soa\nrecord  Point{x:i32,y:i32}\n", edition),
            "@soa\nrecord Point { x: i32, y: i32 }\n",
            "{edition:?}"
        );
    }
}

#[test]
fn a55_formats_optional_chaining_and_arena_cyclic_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "record Node { value: i64, next: Maybe<Arena.Handle<Node>> }\ndef step :: ref Arena.Arena<Node> -> Arena.Handle<Node> -> Maybe<i64> = \\g h -> g?[g?[h]?.next]?.value\n",
            "record Item { id: i64 }\ndef weak_id :: ref Arc.Weak<Item> -> Maybe<i64> = \\w -> (Arc.upgrade w)?.id\n",
            "record Edge { peer: Arena.Handle<Edge>, weight: i64 }\ndef ring :: unit -> i64 = \\() ->\n    let mut g = Arena.empty ()\n    let (h1, h2) = Arena.cyclic g {\n        let a: Edge = Edge { peer: b, weight: 10 }\n        let b = Edge { peer: a, weight: 20 }\n        (a, b)\n    }\n    (Arena.at h1 (ref g)).weight + (Arena.at h2 (ref g)).weight\n",
            "record Edge { peer: Arena.Handle<Edge> }\ndef build :: ref mut Arena.Arena<Edge> -> unit = \\g -> Arena.cyclic g { let a = Edge { peer: b }; let b = Edge { peer: a }; 42il; }\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "def f::Maybe<[i64]>->i64=\\xs->Maybe.default 0 xs?[ 0 ]\n",
                edition,
            ),
            "def f :: Maybe<[i64]> -> i64 = \\xs -> Maybe.default 0 xs?[0]\n",
            "{edition:?}"
        );
    }
}

#[test]
fn a56_formats_postfix_at_lookups_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "record Node { value: i64, next: Maybe<Arena.Handle<Node>> }\ndef step :: ref Arena.Arena<Node> -> Arena.Handle<Node> -> Maybe<i64> = \\g h -> h?@[g]?.next?@[g]?.value\n",
            "record Node { value: i64, next: Arena.Handle<Node> }\ndef bump :: ref mut Arena.Arena<Node> -> Arena.Handle<Node> -> unit = \\g h -> h@[g].next@[g].value += 10\n",
            "record Node { value: i64 }\ndef both :: ref mut Arena.Arena<Node> -> Arena.Handle<Node> -> Arena.Handle<Node> -> i64 = \\g a b ->\n    let (x, y) = ref mut (a, b)@[g]\n    x.value + y.value\n",
            "def pick :: ref [[i64]] -> i64 -> i64 = \\rows i -> (i + 1)@[i@[rows]] + (ref 0@[rows]).length\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "def f::[i64]->Maybe<i64>->i64=\\xs k->0@[ xs ]+Maybe.default 0 k?@[ xs ]\n",
                edition,
            ),
            "def f :: [i64] -> Maybe<i64> -> i64 = \\xs k -> 0@[xs] + Maybe.default 0 k?@[xs]\n",
            "{edition:?}"
        );
    }
}

#[test]
fn a57_formats_optional_pipes_and_pipe_topics_idempotently() {
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "record Node { value: i64, next: Maybe<Arena.Handle<Node>> }\ndef step :: ref Arena.Arena<Node> -> Arena.Handle<Node> -> Maybe<i64> = \\g h -> g?[h]?.next |?> g?[$]?.next |?> $@[g].value\n",
            "def sub :: i64 -> i64 -> i64 = \\a b -> a - b\ndef f :: i64 -> i64 = \\x -> x |> sub $ 3 |> ($ * $) |> ($ + (2 |> $ * 3))\n",
            "record Bag { label: string, items: [i64] }\ndef f :: ref Maybe<Bag> -> Maybe<i64> = \\m ->\n    m\n    |?> $.items\n    |?> $?[0]\n    |?> $ + 1\n",
            "def f :: Maybe<string> -> Maybe<i64> = \\m -> m |?> $.length |?> (\\n -> n + 1)\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
        }
        assert_eq!(
            formatted_in(
                "def f::Maybe<i64>->i64->i64=\\m k->Maybe.or 0 (m|?>$+k|?>( $*$ ))\n",
                edition,
            ),
            "def f :: Maybe<i64> -> i64 -> i64 = \\m k -> Maybe.or 0 (m |?> $ + k |?> ($ * $))\n",
            "{edition:?}"
        );
    }
}

#[test]
fn ga01_lambda_body_starting_with_block_continues_operators_and_formats_idempotently() {
    use std::{fs, path::Path, path::PathBuf, process::Command};
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    for edition in [Edition::E2026, Edition::E2027, Edition::E2028] {
        for source in [
            "def pad :: ref string -> i64 -> i64 = \\s n -> s.length + n\n\ndef f :: own string -> i64 = \\s -> { s } |> pad $ 2\n",
            "def g :: own string -> i64 = \\s -> { s.length } + 2\n\ndef main :: unit -> i32 = \\() ->\n    0\n",
            "record Point { x: i64 }\ndef bump :: Point -> i64 = \\p -> { p with x = p.x + 1 }.x * 10\ndef opt :: own Maybe<string> -> Maybe<i64> = \\m -> { m } |?> $.length |?> $ + 3\n",
            "def pad :: ref string -> i64 -> i64 = \\s n -> s.length + n\ndef h :: own string -> i64 = \\s -> {\n    let kept = s;\n    kept\n}\n    |> pad $ 4\n",
        ] {
            assert_eq!(formatted_in(source, edition), source, "{edition:?}");
            let module = tsuzuri::analyze_with_edition(source, edition).unwrap_or_else(|error| {
                panic!("{edition:?}\n{source}\n{}: {}", error.code, error.message)
            });
            for wasm in [false, true] {
                let ir = tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm)
                    .unwrap();
                assert_eq!(
                    ir,
                    tsuzuri::llvm::emit_target(&module, tsuzuri::llvm::Entry::Library, wasm)
                        .unwrap(),
                    "{edition:?} wasm={wasm}"
                );
            }
        }
        assert_eq!(
            formatted_in(
                "def pad::ref string->i64->i64=\\s n->s.length+n\ndef f::own string->i64=\\ s->{s}|>pad $ 2\ndef g::own string->i64=\\s->{s.length}+2\n",
                edition,
            ),
            "def pad :: ref string -> i64 -> i64 = \\s n -> s.length + n\ndef f :: own string -> i64 = \\s -> { s } |> pad $ 2\ndef g :: own string -> i64 = \\s -> { s.length } + 2\n",
            "{edition:?}"
        );
        // `(\s -> { s }) |> apply` pipes the lambda itself, distinct from `\s -> { s } |> ...`.
        let outer_pipe = "def apply :: (i64 -> i64) -> i64 = \\fn_val -> fn_val 5\ndef k :: i64 = (\\x -> { x + 1 }) |> apply\n";
        let inner_pipe =
            "def inc :: i64 -> i64 = \\n -> n + 1\ndef k :: i64 -> i64 = \\x -> { x } |> inc\n";
        assert_eq!(formatted_in(outer_pipe, edition), outer_pipe, "{edition:?}");
        assert_eq!(formatted_in(inner_pipe, edition), inner_pipe, "{edition:?}");
        assert_ne!(
            ast_fingerprint(parser::parse_with_source(outer_pipe, 0, edition).unwrap()),
            ast_fingerprint(parser::parse_with_source(inner_pipe, 0, edition).unwrap()),
        );
    }

    // End-to-end execution: A59 stage-end drop on `\d -> { d } |> ...`, binary/record-update
    // suffixes after `{ ... }`, parenthesized outer pipe, and unchanged `if` branch block bounds.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/scratch/ga01");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let _guard = Scratch(root.clone());
    let program = "\
record DropLog {
    events: Rc<Atomic<i64>>,
    tag: i64,
}

instance Drop<DropLog> {
    fn drop self =
        let _ = Atomic.fetch_add (Rc.get (ref self.events)) self.tag
        ()
}

record Point { x: i64 }

def pad :: string -> i64 -> i64 = \\s n -> s.length + n
def f :: own string -> i64 = \\s -> { s } |> pad $ 2
def g :: own string -> i64 = \\s -> { s.length } + 2
def multi :: own string -> i64 = \\s -> {
    let kept = s;
    kept
}
    |> pad $ 4
def bump_point :: Point -> i64 = \\p -> { p with x = p.x + 2 }.x * 10
def borrow_drop :: DropLog -> i64 = \\d -> d.tag
def apply5 :: (i64 -> i64) -> i64 = \\cb -> cb 5
def stage_dropped :: ref Rc<Atomic<i64>> -> own DropLog -> i64 = \\events_ref d -> { d } |> borrow_drop $ |> (\\v -> v + Atomic.load (Rc.get events_ref) * 100)
def scope_kept :: ref Rc<Atomic<i64>> -> own DropLog -> i64 = \\events_ref d -> d |> borrow_drop $ |> (\\v -> v + Atomic.load (Rc.get events_ref) * 100)

test \"ga01 lambda block body operators and stage drop\" =
    assert (f (\"he\" + \"llo\") == 7)
    assert (g (\"he\" + \"llo\") == 7)
    assert (multi (\"a\" + \"bc\") == 7)
    assert (bump_point (Point { x: 3 }) == 50)
    assert (((\\x -> { x + 1 }) |> apply5) == 6)
    assert ((if true then { 10 } else { 20 } + 3) == 13)
    let events = Rc.new (Atomic.create 0il)
    let r1 = stage_dropped (ref events) (DropLog { events: Rc.share (ref events), tag: 1 })
    assert (r1 == 101)
    assert (Atomic.load (Rc.get (ref events)) == 1)
    let r2 = scope_kept (ref events) (DropLog { events: Rc.share (ref events), tag: 10 })
    assert (r2 == 110)
    assert (Atomic.load (Rc.get (ref events)) == 11)
";
    let main_tz = root.join("Main.tz");
    fs::write(&main_tz, program).unwrap();
    let formatted = format_source("Main.tz", program, SourceKind::Code).unwrap();
    assert_eq!(formatted.formatted, program);
    let output = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .arg("test")
        .arg(&main_tz)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn nl01_normalizes_type_name_and_alias_suffixes_to_canonical_short_forms() {
    let input = "\
let ints = (1i8, 1sbyte, 0x7Fsbyte, 2i8u, 2ubyte, 2byte, 0xFFubyte, 0xFFbyte, 3i16, 4i16u, 5i32, 6i32u, 7i64, 8i64u, 9i128, 9iq, 10i128u, 11I)
let floats = (1.5f16, 1.5f32, 1.5f64, 1.5f128, 2.5d32, 2.5d64, 2.5d128, 3r64, 4r128)
let preserved = (0xFFf, 0xFFb, 0x10il, 0b101uy, 1_000m, 12.50fx, 1200fx2, 12.50qfx, 'a'B)
0
";
    let expected = "\
let ints = (1y, 1y, 0x7Fy, 2uy, 2uy, 2uy, 0xFFuy, 0xFFuy, 3s, 4us, 5i, 6u, 7il, 8ul, 9q, 9q, 10uq, 11n)
let floats = (1.5hf, 1.5f, 1.5lf, 1.5qf, 2.5hm, 2.5m, 2.5qm, 3r, 4qr)
let preserved = (0xFFf, 0xFFb, 0x10il, 0b101uy, 1_000m, 12.50fx, 1200fx2, 12.50qfx, 'a'B)
0
";
    let once = format_source("Main.tz", input, SourceKind::Code).unwrap();
    assert!(once.changed);
    assert_eq!(once.formatted, expected);
    let twice = format_source("Main.tz", &once.formatted, SourceKind::Code).unwrap();
    assert!(!twice.changed);
    assert_eq!(twice.formatted, expected);
    assert_eq!(
        ast_fingerprint(parser::parse(input).unwrap()),
        ast_fingerprint(parser::parse(&once.formatted).unwrap()),
    );
    tsuzuri::analyze(&once.formatted).unwrap();
}

#[test]
fn gd49_brace_first_body_formats_idempotently() {
    let source = "def double :: i64 -> i64 = \\n -> n * 2\ndef looped :: unit -> i64 = \\() ->\n    let mut x = 0\n    for _i in 0 ..< 3 do\n        { x = x + 1 }\n        x = x + 10\n    x\ndef branch :: bool -> i64 = \\c ->\n    let mut x = 0\n    if c then\n        { x = x + 1 }\n        x = x + 10\n    x\ndef pick :: Maybe<i64> -> i64 = \\m ->\n    match m with\n    | None -> 100\n    | Some n ->\n        { n + 1 } |> double\n";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert_eq!(first.formatted, second.formatted);
    assert!(!second.changed);
    assert_eq!(
        ast_fingerprint(parser::parse(source).unwrap()),
        ast_fingerprint(parser::parse(&first.formatted).unwrap()),
    );
}

#[test]
fn gd51_multiline_application_and_let_block_format_idempotently() {
    let source = "def volume :: i64 -> i64 -> i64 -> i64 = \\w h d -> w * h * d\ndef scaled :: i64 -> i64 = \\n ->\n    let y =\n        let z = n + 1\n        z * 10\n    y + 2\ndef main :: unit -> i32 = \\() ->\n    let v = (volume\n        2\n        3\n        4)\n    do! IO.puts $\"{v} {scaled 4}\"\n    0\n";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert_eq!(first.formatted, second.formatted);
    assert!(!second.changed);
    assert_eq!(
        ast_fingerprint(parser::parse(source).unwrap()),
        ast_fingerprint(parser::parse(&first.formatted).unwrap()),
    );
}

#[test]
fn ga80_preserves_negative_pattern_and_subtraction_spacing() {
    let source = "\
const MAX: i64 = 4
union Wrap = Empty | Full of i64

def (|Wrapped|_|) :: i64 -> Maybe<Wrap> = \\n -> if n == 0 then Maybe.None else Maybe.Some (Full n)
def (|Divisible|_|) :: i64 -> i64 -> bool = \\d n -> n % d == 0
def (|Within|_|) :: (i64 * i64) -> i64 -> bool = \\bounds n ->
    match bounds with
    | (lo, hi) -> lo <= n && n <= hi

def check :: Wrap -> Maybe<Wrap> -> i64 -> i64 -> i64 = \\w mw lo value ->
    match (w, mw, value) with
    | ((Full -1), _, _) -> 1
    | ((Full (-1)), _, _) -> 2
    | (_, Maybe.Some (Full -1), _) -> 3
    | (_, Maybe.Some (Full (-1)), _) -> 4
    | (_, _, Wrapped (Full -1)) -> 5
    | (_, _, Divisible (MAX - 1)) -> 6
    | (_, _, Within (lo, (MAX - 1))) -> 7
    | _ -> 0
";
    let first = format_source("Main.tz", source, SourceKind::Code).unwrap();
    for line in [
        "    | ((Full -1), _, _) -> 1",
        "    | ((Full (-1)), _, _) -> 2",
        "    | (_, Maybe.Some (Full -1), _) -> 3",
        "    | (_, Maybe.Some (Full (-1)), _) -> 4",
        "    | (_, _, Wrapped (Full -1)) -> 5",
        "    | (_, _, Divisible (MAX - 1)) -> 6",
        "    | (_, _, Within (lo, (MAX - 1))) -> 7",
    ] {
        assert!(
            first.formatted.lines().any(|actual| actual == line),
            "missing line `{line}` in:\n{}",
            first.formatted
        );
    }
    let second = format_source("Main.tz", &first.formatted, SourceKind::Code).unwrap();
    assert!(!second.changed);
    assert_eq!(
        ast_fingerprint(parser::parse(source).unwrap()),
        ast_fingerprint(parser::parse(&first.formatted).unwrap()),
    );
}

#[test]
fn gd94_spaced_bang_matches_parenthesized_ast() {
    for (spaced, grouped) in [
        (
            "def f :: i64 -> bool = \\n ->\n    let even = n % 2 == 0\n    return !even\n",
            "def f :: i64 -> bool = \\n ->\n    let even = n % 2 == 0\n    return (!even)\n",
        ),
        (
            "def f :: bool -> i64 = \\ok ->\n    match !ok with\n    | true -> 1\n    | false -> 2\n",
            "def f :: bool -> i64 = \\ok ->\n    match (!ok) with\n    | true -> 1\n    | false -> 2\n",
        ),
        (
            "def f :: bool -> Maybe<bool> = \\ok -> Maybe {\n    let! _ = Some 1\n    return !ok\n}\n",
            "def f :: bool -> Maybe<bool> = \\ok -> Maybe {\n    let! _ = Some 1\n    return (!ok)\n}\n",
        ),
        (
            "def f :: bool -> IO<unit> = \\ok -> IO {\n    do !ok |> ignore\n    return ()\n}\n",
            "def f :: bool -> IO<unit> = \\ok -> IO {\n    do (!ok) |> ignore\n    return ()\n}\n",
        ),
        (
            "def f :: bool -> Flow<bool> = \\flag -> Flow {\n    yield !flag\n}\n",
            "def f :: bool -> Flow<bool> = \\flag -> Flow {\n    yield (!flag)\n}\n",
        ),
        (
            "def f :: bool -> bool = \\even ->\n    return /* c */ !even\n",
            "def f :: bool -> bool = \\even ->\n    return (!even)\n",
        ),
        (
            "def f :: bool -> Maybe<bool> = \\even -> Maybe {\n    let! _ = Some 1\n    return\n        !even\n}\n",
            "def f :: bool -> Maybe<bool> = \\even -> Maybe {\n    let! _ = Some 1\n    return (!even)\n}\n",
        ),
        (
            "let f = \\(n: i64) ->\n    let even = n % 2 == 0\n    return !even\n",
            "let f = \\(n: i64) ->\n    let even = n % 2 == 0\n    return (!even)\n",
        ),
    ] {
        assert_eq!(
            ast_fingerprint(parser::parse(spaced).unwrap()),
            ast_fingerprint(parser::parse(grouped).unwrap()),
            "{spaced}"
        );
    }
}

#[test]
fn gc89_formats_else_after_semicolon_terminated_if_block() {
    let source = "\
def run :: i64 -> unit = \\n ->
    if n > 0 then
        let _a = n - 1;
    else
        let _b = n + 1;
";
    let formatted = format_source("Main.tz", source, SourceKind::Code)
        .unwrap()
        .formatted;
    assert_eq!(formatted, source);
}

#[test]
fn gc38_formats_accepted_interpolation_arm_and_block_layouts() {
    let check_stable = |source: &str, expected: &str| {
        let once = format_source("Main.tz", source, SourceKind::Code)
            .unwrap_or_else(|err| panic!("{source}\n{}: {}", err.code, err.message))
            .formatted;
        assert_eq!(once, expected, "{source}");
        let twice = format_source("Main.tz", &once, SourceKind::Code)
            .unwrap()
            .formatted;
        assert_eq!(twice, once, "{once}");
        assert_eq!(
            ast_fingerprint(parser::parse(source).unwrap()),
            ast_fingerprint(parser::parse(&once).unwrap()),
            "{source}"
        );
    };

    // A: `{` at start of interpolation placeholder keeps one leading space.
    let interp_update = "record P { x: i64, y: i64 }\ndef main :: unit -> i32 = \\() ->\n    let p = P { x: 1, y: 2 }\n    do! IO.puts $\"moved: { { p with x = 10 }.x }\"\n    0\n";
    let interp_update_expected = "record P { x: i64, y: i64 }\ndef main :: unit -> i32 = \\() ->\n    let p = P { x: 1, y: 2 }\n    do! IO.puts $\"moved: { { p with x = 10 }.x}\"\n    0\n";
    check_stable(interp_update, interp_update_expected);

    let interp_block = "def main :: unit -> i32 = \\() ->\n    do! IO.puts $\"block: { { let a = 20; a + 1 } }\"\n    0\n";
    let interp_block_expected = "def main :: unit -> i32 = \\() ->\n    do! IO.puts $\"block: { { let a = 20; a + 1 }}\"\n    0\n";
    check_stable(interp_block, interp_block_expected);

    // B: arms aligned with an inline first `|` across match, guards, \match, try, select, match!.
    let match_inline = "def name :: i64 -> string = \\n ->\n    match n with | 0 -> \"zero\"\n                 | _ -> \"many\"\n";
    check_stable(match_inline, match_inline);
    let match_messy =
        "def name::i64->string=\\n ->\n  match n with |0->\"zero\"\n               |_->\"many\"\n";
    check_stable(match_messy, match_inline);

    let multi_inline = "\
def clamp :: i64 -> i64 = \\x -> | x < 0 -> 0
                                | x > 9 -> 9
                                | otherwise -> x

def flip :: i64 -> i64 = \\match | 0 -> 1
                                | _ -> 0

def add :: i64 -> i64 -> Result<i64, 'E> = \\x y ->
    try @checked x + y with | e is OverflowException -> e
                            | e -> e

def main :: unit -> i32 = \\() ->
    let a: Channel<i64> = Channel.make 1
    let b: Channel<i64> = Channel.make 1
    Channel.send b 5
    let got = select | recv x from a -> x
                     | recv y from b -> y
    do! IO.puts $\"{clamp 12} {flip 0} {Result.is_ok (add 1 2)} {got |> Maybe.or 0}\"
    0
";
    check_stable(multi_inline, multi_inline);

    let match_bang = "\
def f :: Maybe<i64> -> Maybe<i64> = \\m -> Maybe {
    match! m with | 1 -> return 10
                  | _ -> return 20
}
";
    check_stable(match_bang, match_bang);

    // C.1: statement deeper than block start but shallower than preceding loop body.
    let c1_layout = "\
def total :: i64 -> i64 = \\n ->
    let mut sum = 0
    for i in 1 ..= n do
            sum += i
        sum += 100
    sum
";
    let c1_layout_expected = "\
def total :: i64 -> i64 = \\n ->
    let mut sum = 0
    for i in 1 ..= n do
        sum += i
    sum += 100
    sum
";
    check_stable(c1_layout, c1_layout_expected);

    let c1_comp = "\
def total :: i64 -> Maybe<i64> = \\n -> Maybe {
    let mut sum = 0
    for i in 1 ..= n do
            sum += i
        sum += 100
    return sum
}
";
    let c1_comp_expected = "\
def total :: i64 -> Maybe<i64> = \\n -> Maybe {
    let mut sum = 0
    for i in 1 ..= n do
        sum += i
    sum += 100
    return sum
}
";
    check_stable(c1_comp, c1_comp_expected);

    let c1_brace = "\
def total :: i64 -> i64 = \\n -> {
    let mut sum = 0;
    for i in 1 ..= n do
            sum += i
        sum += 100
    sum
}
";
    let c1_brace_expected = "\
def total :: i64 -> i64 = \\n -> {
    let mut sum = 0;
    for i in 1 ..= n do
        sum += i
    sum += 100
    sum
}
";
    check_stable(c1_brace, c1_brace_expected);

    // C.2: multiline block comment before `do` and `->`.
    let c2 = "\
def main :: unit -> i32 = \\() ->
    let mut sum = 0
    for i in 1 ..= 3 /* both
ends */ do
        sum += i
    do! IO.puts $\"sum = {sum}\"
    0
";
    check_stable(c2, c2);

    // C.3: `else` / `elif` indented past `if` after a `let`-terminated branch (and `if let`).
    let c3 = "\
def pick :: bool -> i64 = \\c ->
    let mut r = 0
    if c then
        r = 1
        let _seen = r
      else
        r = 2
    r
";
    let c3_expected = "\
def pick :: bool -> i64 = \\c ->
    let mut r = 0
    if c then
        r = 1
        let _seen = r
    else
        r = 2
    r
";
    check_stable(c3, c3_expected);

    let c3_elif = "\
def pick :: bool -> i64 = \\c ->
    let mut r = 0
    if c then
        r = 1
        let _seen = r
      elif false then
        r = 3
      else
        r = 2
    r
";
    let c3_elif_expected = "\
def pick :: bool -> i64 = \\c ->
    let mut r = 0
    if c then
        r = 1
        let _seen = r
    elif false then
        r = 3
    else
        r = 2
    r
";
    check_stable(c3_elif, c3_elif_expected);

    let c3_if_let = "\
def pick :: Maybe<i64> -> i64 = \\m ->
    let mut r = 0
    if let Some v = m then
        r = v
        let _seen = r
      else
        r = 2
    r
";
    let c3_if_let_expected = "\
def pick :: Maybe<i64> -> i64 = \\m ->
    let mut r = 0
    if let Some v = m then
        r = v
        let _seen = r
    else
        r = 2
    r
";
    check_stable(c3_if_let, c3_if_let_expected);

    // C.4: consecutive prefix `~` keeps written whitespace so it never merges into `~~~`.
    let c4 = "let n = 5\nlet _s = $\"{~ ~ ~n}\"\n";
    check_stable(c4, c4);
}

#[test]
fn gd93_formats_postfix_keyword_members_and_and_bang_groups() {
    // Defect 1: keyword member names, nested type arguments (`>>`, `>>>`), scalar byte strings,
    // and function declarations keep `(` / `[` attached.
    for source in [
        "let a = Set.singleton 1\nlet b = Set.singleton 2\nlet c = Set.union(a, b)\nDebug.print (Set.len (ref c))\n",
        "def pick<'a> :: 'a -> 'a -> 'a = \\a _b -> a\nlet _x = pick::<Maybe<i64>>(Maybe.Some 3, 9)\nlet _y = pick::<Maybe<Maybe<i64>>>(Maybe.None, Maybe.None)\n",
        "let _z = Set.union(Set.singleton 2)(Set.singleton 1)\nlet _b = u8\"abc\"B[1]\nlet _r = ref Set.union(Set.singleton 1, Set.singleton 2)\n",
        "fn union(x: i64, y: i64) -> i64 {\n    x + y\n}\nlet _a = Arc.new(5)\nlet _c = Rc.new(5)\n",
    ] {
        assert_eq!(formatted_in(source, Edition::LATEST), source, "{source}");
    }

    // Spaced forms remain spaced.
    let spaced = "\
def pick<'a> :: 'a -> 'a = \\x -> x
def add :: i64 -> i64 -> i64 = \\x y -> x + y
def neg :: bool -> i64 = \\flag ->
    let r = match !flag with | true -> 1 | false -> 2
    r
let xs = new [i64](3, \\i -> i)
let r = Arc.new (5)
let c = Set.union (Set.singleton 1) (Set.singleton 2)
let twice = pick::<i64> >> (add 1)
Debug.print (pick::<Maybe<i64>> (Maybe.Some 3))
Debug.print (xs[1] + deref (Arc.get (ref r)) + Set.len (ref c) + twice 4)
Debug.print (neg true)
";
    assert_eq!(formatted_in(spaced, Edition::LATEST), spaced);
    assert_eq!(
        formatted_in("let _x = new[i64](3, \\i -> i)\n", Edition::LATEST),
        "let _x = new [i64](3, \\i -> i)\n"
    );
    assert_eq!(
        formatted_in("let _f = f >>(add 1)\n", Edition::LATEST),
        "let _f = f >> (add 1)\n"
    );

    // Defect 2: `and!` stays aligned with its `let!` group and keeps `!` attached.
    let both = "\
def both :: bool -> Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \\c a b ->
    if c then
        let! x = a
        and! y = b
        return x + y
    else
        Maybe.None
";
    assert_eq!(formatted_in(both, Edition::LATEST), both);

    let broken_and = "\
def both :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \\a b ->
    let! x = a
and ! y = b
    return x + y
";
    let fixed_and = "\
def both :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \\a b ->
    let! x = a
    and! y = b
    return x + y
";
    assert_eq!(formatted_in(broken_and, Edition::LATEST), fixed_and);

    let nested_and = "\
def nested :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \\a b ->
    let! x = Maybe {
        let! p = a
        and! q = b
        return p + q
    }
    and! y = b
    return x + y
";
    assert_eq!(formatted_in(nested_and, Edition::LATEST), nested_and);

    let checked_and = "\
def checked :: Maybe<i64> -> Maybe<i64> -> Maybe<i64> = \\a b ->
    @checked let! x = a
    and! y = b
    return x + y
";
    assert_eq!(formatted_in(checked_and, Edition::LATEST), checked_and);

    let comp_fixture = std::fs::read_to_string("tests/fixtures/computations/Main.tz").unwrap();
    let comp_formatted = formatted_in(&comp_fixture, Edition::LATEST);
    assert!(
        comp_formatted.contains("    and! second = Maybe.Some 21"),
        "{comp_formatted}"
    );
}
