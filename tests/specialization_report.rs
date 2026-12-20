//! `tsuzuri check --report specialization` (PR73 Phase 1) and the `W2001` tool notice on
//! `build`, `run`, and `test` when callback specializations are refused (PR73 Phase 2).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
        .current_dir(directory)
        .args(arguments)
        .env("TSUZURI_KG", "0")
        .output()
        .unwrap()
}

fn project(name: &str, source: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("Main.tz"), source).unwrap();
    directory
}

fn over_budget_source(calls: usize) -> String {
    let mut source = String::from(
        "def apply :: own (i64 -> i64) -> i64 -> i64\n\
         fn apply body value = body value\n\
         def probe :: i64 -> i64\n\
         fn probe offset = {\n\
         let values = [offset];\n\
         let mut total = 0;\n",
    );
    for value in 0..calls {
        writeln!(
            source,
            "total = total + apply (\\x -> x + values[0]) {value};"
        )
        .unwrap();
    }
    source.push_str("total\n}\nexport def main_val :: i64 -> i64\nfn main_val x = probe x\n");
    source
}

fn over_budget_executable(calls: usize) -> String {
    let mut source = String::from(
        "def apply :: own (i64 -> i64) -> i64 -> i64\n\
         fn apply body value = body value\n\
         def probe :: i64 -> i64\n\
         fn probe offset = {\n\
         let values = [offset];\n\
         let mut total = 0;\n",
    );
    for value in 0..calls {
        writeln!(
            source,
            "total = total + apply (\\x -> x + values[0]) {value};"
        )
        .unwrap();
    }
    source.push_str("total\n}\nprobe 1\n");
    source
}

#[test]
fn reports_per_function_refusals_in_text_and_json() {
    let directory = project("spec_report_over", &over_budget_source(300));
    let text_out = run(
        &directory,
        &["check", "Main.tz", "--report", "specialization"],
    );
    assert!(
        text_out.status.success(),
        "{}",
        String::from_utf8_lossy(&text_out.stderr)
    );
    assert!(
        text_out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&text_out.stderr)
    );
    let text = String::from_utf8(text_out.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines[0].starts_with("specialization report: ")
            && lines[0].ends_with("44 refused calls (limits: 256 per function, 16384 per program)"),
        "{text}"
    );
    assert!(
        lines[1].ends_with(
            "Main.tz:4:4: refused: 44 calls in Main.probe to Main.apply keep closure calls (function limit)"
        ),
        "{text}"
    );

    let json_out = run(
        &directory,
        &["check", "Main.tz", "--report", "specialization", "--json"],
    );
    assert!(
        json_out.status.success(),
        "{}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    let json_text = String::from_utf8(json_out.stdout).unwrap();
    let json_lines: Vec<&str> = json_text.lines().collect();
    assert_eq!(json_lines.len(), 2, "{json_text}");
    let header: serde_json::Value = serde_json::from_str(json_lines[0]).unwrap();
    assert_eq!(header["schema"], "tz-report-specialization/1");
    assert_eq!(header["refused"], 44);
    assert_eq!(header["function_limit"], 256);
    assert_eq!(header["program_limit"], 16384);
    assert!(header["workers"].as_u64().unwrap() >= 256);
    let entry: serde_json::Value = serde_json::from_str(json_lines[1]).unwrap();
    assert_eq!(entry["kind"], "refused");
    assert_eq!(entry["function"], "Main.probe");
    assert_eq!(entry["callee"], "Main.apply");
    assert_eq!(entry["count"], 44);
    assert_eq!(entry["limit"], "function");
    assert_eq!(entry["span"]["line"], 4);
    assert_eq!(entry["span"]["column"], 4);
    assert!(entry["span"]["start"].is_u64());
    assert!(entry["span"]["end"].is_u64());
    assert!(entry["span"]["end_line"].is_u64());
    assert!(entry["span"]["end_column"].is_u64());
}

#[test]
fn reports_zero_refusals_within_budget() {
    let source = "def apply :: (i64 -> i64) -> i64 -> i64\n\
                  fn apply body value = body value\n\
                  def probe :: i64 -> i64\n\
                  fn probe x = apply (\\v -> v + 1) x\n";
    let directory = project("spec_report_within", source);
    let output = run(
        &directory,
        &["check", "Main.tz", "--report", "specialization"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(
        lines[0].ends_with("0 refused calls (limits: 256 per function, 16384 per program)"),
        "{text}"
    );
}

#[test]
fn specialization_report_flag_validation() {
    let directory = project("spec_report_flags", "def ok :: i64 -> i64\nfn ok x = x\n");
    for (arguments, message) in [
        (
            vec!["build", "Main.tz", "--report", "specialization"],
            "--report is only valid with check",
        ),
        (
            vec![
                "check",
                "Main.tz",
                "--report",
                "specialization",
                "--report",
                "specialization",
            ],
            "report specialization specified more than once",
        ),
        (
            vec![
                "check",
                "Main.tz",
                "--report",
                "parallel",
                "--report",
                "specialization",
            ],
            "only one --report may be specified",
        ),
        (
            vec![
                "check",
                "Main.tz",
                "--contracts",
                "prove",
                "--report",
                "specialization",
                "--json",
            ],
            "--report specialization cannot be combined with --contracts prove",
        ),
    ] {
        let output = run(&directory, &arguments);
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(output.stdout.is_empty(), "{arguments:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{arguments:?}\n{stderr}");
        assert!(stderr.contains("E2000"), "{arguments:?}\n{stderr}");
    }
}

#[test]
fn build_run_and_test_emit_w2001_notice_only_on_refusal() {
    let expected = "callback specialization budget refused 44 calls, which keep closure calls; run 'tsuzuri check --report specialization' for the list";

    let over_dir = project("spec_notice_over", &over_budget_executable(300));
    let out_ll = over_dir.join("out.ll");
    let build_text = run(
        &over_dir,
        &[
            "build",
            "Main.tz",
            "--emit",
            "llvm",
            "--no-cache",
            "-o",
            out_ll.to_str().unwrap(),
        ],
    );
    assert!(
        build_text.status.success(),
        "{}",
        String::from_utf8_lossy(&build_text.stderr)
    );
    let stderr = String::from_utf8(build_text.stderr).unwrap();
    let notice_lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(notice_lines, [expected], "{stderr}");

    let build_json = run(
        &over_dir,
        &[
            "build",
            "Main.tz",
            "--emit",
            "llvm",
            "--no-cache",
            "--json",
            "-o",
            out_ll.to_str().unwrap(),
        ],
    );
    assert!(
        build_json.status.success(),
        "{}",
        String::from_utf8_lossy(&build_json.stderr)
    );
    let json_stderr = String::from_utf8(build_json.stderr).unwrap();
    let json_lines: Vec<&str> = json_stderr.lines().collect();
    assert_eq!(json_lines.len(), 1, "{json_stderr}");
    let notice: serde_json::Value = serde_json::from_str(json_lines[0]).unwrap();
    assert_eq!(notice["severity"], "warning");
    assert_eq!(notice["code"], "W2001");
    assert_eq!(notice["kind"], "tool_notice");
    assert_eq!(notice["message"], expected);

    let run_out = run(&over_dir, &["run", "Main.tz", "--no-cache"]);
    assert!(
        run_out.status.success(),
        "{}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    let run_stderr = String::from_utf8(run_out.stderr).unwrap();
    assert_eq!(
        run_stderr.lines().collect::<Vec<_>>(),
        [expected],
        "{run_stderr}"
    );

    let mut test_source = over_budget_source(300);
    test_source.push_str("test \"probe runs\" = assert (probe 1 > 0)\n");
    let test_dir = project("spec_notice_test", &test_source);
    let test_out = run(&test_dir, &["test", "Main.tz"]);
    assert!(
        test_out.status.success(),
        "{}",
        String::from_utf8_lossy(&test_out.stderr)
    );
    let test_stderr = String::from_utf8(test_out.stderr).unwrap();
    assert_eq!(
        test_stderr.lines().collect::<Vec<_>>(),
        [expected],
        "{test_stderr}"
    );

    let within_dir = project(
        "spec_notice_within",
        "def apply :: (i64 -> i64) -> i64 -> i64\n\
         fn apply body value = body value\n\
         apply (\\v -> v + 1) 41\n",
    );
    let within_ll = within_dir.join("out.ll");
    let within_out = run(
        &within_dir,
        &[
            "build",
            "Main.tz",
            "--emit",
            "llvm",
            "--no-cache",
            "-o",
            within_ll.to_str().unwrap(),
        ],
    );
    assert!(
        within_out.status.success(),
        "{}",
        String::from_utf8_lossy(&within_out.stderr)
    );
    assert!(
        within_out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&within_out.stderr)
    );

    let cache_dir = over_dir.join("cache");
    let cached_ll = over_dir.join("cached.ll");
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_tsuzuri"))
            .current_dir(&over_dir)
            .args([
                "build",
                "Main.tz",
                "--emit",
                "llvm",
                "-o",
                cached_ll.to_str().unwrap(),
            ])
            .env("TSUZURI_KG", "0")
            .env("TSUZURI_CACHE_DIR", &cache_dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(stderr.lines().collect::<Vec<_>>(), [expected], "{stderr}");
    }
}
