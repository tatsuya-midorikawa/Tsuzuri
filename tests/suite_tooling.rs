// Consolidated tooling, LSP, MCP, KG, diagram, packages, test/bench runner, and suite-completeness guard.
#[path = "api_diff.rs"]
mod api_diff;
#[path = "bench.rs"]
mod bench;
#[path = "coverage.rs"]
mod coverage;
#[path = "diagram.rs"]
mod diagram;
#[path = "diagram_cli.rs"]
mod diagram_cli;
#[path = "diagram_syntax.rs"]
mod diagram_syntax;
#[path = "doc_tags.rs"]
mod doc_tags;
#[path = "docs.rs"]
mod docs;
#[path = "doctest.rs"]
mod doctest;
#[path = "find.rs"]
mod find;
#[path = "guide.rs"]
mod guide;
#[path = "kg.rs"]
mod kg;
#[path = "kg_brief.rs"]
mod kg_brief;
#[path = "kg_build.rs"]
mod kg_build;
#[path = "kg_impact.rs"]
mod kg_impact;
#[path = "kg_query.rs"]
mod kg_query;
#[path = "kg_std.rs"]
mod kg_std;
#[path = "lsp.rs"]
mod lsp;
#[path = "mcp.rs"]
mod mcp;
#[path = "mcp_knowledge.rs"]
mod mcp_knowledge;
#[path = "package_summary.rs"]
mod package_summary;
#[path = "packages.rs"]
mod packages;
#[path = "test_runner.rs"]
mod test_runner;
#[path = "time_passes.rs"]
mod time_passes;

mod suite_completeness {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    #[test]
    fn every_root_integration_test_file_belongs_to_exactly_one_target() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let tests_dir = manifest_dir.join("tests");
        let standalone: BTreeSet<&str> = ["fast_backend.rs", "fast_backend_ops.rs"]
            .into_iter()
            .collect();
        let mut suites = Vec::new();
        let mut all_files = BTreeSet::new();
        for entry in std::fs::read_dir(&tests_dir).unwrap() {
            let entry = entry.unwrap();
            if !entry.file_type().unwrap().is_file() {
                continue;
            }
            let name = entry.file_name().into_string().unwrap();
            if !name.ends_with(".rs") {
                continue;
            }
            if name.starts_with("suite_") {
                suites.push(name);
            } else {
                all_files.insert(name);
            }
        }
        suites.sort();
        let mut owner_of: BTreeMap<String, String> = BTreeMap::new();
        for &file in &standalone {
            owner_of.insert(file.to_owned(), format!("standalone:{file}"));
        }
        for suite in &suites {
            let text = std::fs::read_to_string(tests_dir.join(suite)).unwrap();
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("#[path = \"")
                    && let Some(target) = rest.strip_suffix("\"]")
                {
                    let prev = owner_of.insert(target.to_owned(), suite.clone());
                    assert!(
                        prev.is_none(),
                        "tests/{target} is included in both {prev:?} and {suite}"
                    );
                }
            }
        }
        let missing: Vec<_> = all_files
            .iter()
            .filter(|file| !owner_of.contains_key(*file))
            .collect();
        assert!(
            missing.is_empty(),
            "orphaned integration test file(s) in tests/ (with autotests = false, register each new tests/<name>.rs in one of tests/suite_*.rs): {missing:?}"
        );
    }
}
