//! G26 (D-60): the knowledge graph of a program, its nodes, edges and property tables.

use std::path::Path;

use tsuzuri::kg::{self, KgModel};

fn sources_of(directory: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(at) = pending.pop() {
        for entry in std::fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| matches!(extension.to_str(), Some("tz" | "tt" | "tc")))
            {
                let relative = path
                    .strip_prefix(directory)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                found.push((relative, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn example(name: &str) -> KgModel {
    let sources = sources_of(&root().join("examples").join(name));
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    kg::collect_sources(&borrowed).unwrap_or_else(|errors| panic!("{name}: {errors:?}"))
}

fn kg_basic() -> KgModel {
    let project = tsuzuri::driver::Project::load(&root().join("tests/fixtures/kg_basic")).unwrap();
    kg::collect(&project).unwrap()
}

fn text(write: impl FnOnce(&mut Vec<u8>) -> std::io::Result<()>) -> String {
    let mut out = Vec::new();
    write(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn golden(name: &str, file: &str) -> String {
    std::fs::read_to_string(root().join("tests/golden/kg").join(name).join(file)).unwrap()
}

fn rows(text: &str) -> Vec<serde_json::Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn sources(model: Result<KgModel, tsuzuri::diagnostic::DiagnosticSet>) -> KgModel {
    // A model, or the diagnostics of the failed analysis.
    model.unwrap_or_else(|errors| panic!("{errors:?}"))
}

fn one(main: &str) -> KgModel {
    sources(kg::collect_sources(&[("Main.tz", main)]))
}

fn facts_of(model: &KgModel, module: &str, id: &str) -> serde_json::Value {
    rows(&text(|o| model.write_facts(module, o)))
        .into_iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("no facts row for {id}"))
}

fn kinds_at(sites: &serde_json::Value) -> Vec<(String, usize, usize)> {
    sites
        .as_array()
        .unwrap()
        .iter()
        .map(|site| {
            (
                site["kind"]
                    .as_str()
                    .or(site["event"].as_str())
                    .unwrap()
                    .to_owned(),
                site["span"]["line"].as_u64().unwrap() as usize,
                site["span"]["column"].as_u64().unwrap() as usize,
            )
        })
        .collect()
}

// Phase 1: nodes.

#[test]
fn nodes_of_examples_point_match_the_golden_file() {
    let model = example("point");
    assert_eq!(
        text(|o| model.write_nodes(o)),
        golden("point", "nodes.jsonl")
    );
}

#[test]
fn nodes_of_examples_polymorphism_match_the_golden_file() {
    let model = example("polymorphism");
    assert_eq!(
        text(|o| model.write_nodes(o)),
        golden("polymorphism", "nodes.jsonl")
    );
}

#[test]
fn index_and_index_mut_instances_appear_in_kg_with_distinct_identities() {
    let model = kg::collect_sources(&[(
        "Main.tz",
        "\
record Grid { value: i64 }
instance Index<Grid, i64, i64> {
    fn index k self = self.value + deref k
}
instance Index<Grid, string, i64> {
    fn index k self = self.value + k.length
}
instance IndexMut<Grid, i64, i64> {
    fn index_mut k v self = self.value = deref k + v
}
0
",
    )])
    .unwrap();
    let nodes = rows(&text(|o| model.write_nodes(o)));
    let ids: Vec<&str> = nodes
        .iter()
        .map(|node| node["id"].as_str().unwrap())
        .collect();
    for expected in [
        "instance:Index<Main.Grid, i64, i64>",
        "instance:Index<Main.Grid, i64, i64>.index",
        "instance:Index<Main.Grid, string, i64>",
        "instance:Index<Main.Grid, string, i64>.index",
        "instance:IndexMut<Main.Grid, i64, i64>",
        "instance:IndexMut<Main.Grid, i64, i64>.index_mut",
    ] {
        assert!(ids.contains(&expected), "missing {expected} in {ids:?}");
    }
    let edges = rows(&text(|o| model.write_edges(o)));
    assert!(edges.iter().any(|e| {
        e["rel"] == "instance_of"
            && e["from"] == "instance:Index<Main.Grid, string, i64>"
            && e["to"] == "Index"
    }));
    assert!(edges.iter().any(|e| {
        e["rel"] == "instance_of"
            && e["from"] == "instance:IndexMut<Main.Grid, i64, i64>"
            && e["to"] == "IndexMut"
    }));
}

#[test]
fn kg_basic_nodes_cover_every_kind() {
    let nodes = rows(&text(|o| kg_basic().write_nodes(o)));
    let mut kinds = std::collections::BTreeMap::new();
    for node in &nodes {
        *kinds
            .entry(node["kind"].as_str().unwrap().to_owned())
            .or_insert(0) += 1;
    }
    let expected = [
        ("alias", 1),
        ("bench", 1),
        ("case", 2),
        ("class", 1),
        ("const", 1),
        ("def", 23),
        ("extern", 1),
        ("field", 5),
        ("handle", 1),
        ("instance", 1),
        ("method", 2),
        ("module", 4),
        ("record", 2),
        ("test", 1),
        ("union", 1),
    ];
    let expected: std::collections::BTreeMap<String, i32> = expected
        .iter()
        .map(|(kind, count)| ((*kind).to_owned(), *count))
        .collect();
    assert_eq!(kinds, expected);
    assert_eq!(nodes.len(), 47);
    let defs = |module: &str| {
        nodes
            .iter()
            .filter(|node| node["kind"] == "def" && node["module"] == module)
            .count()
    };
    assert_eq!(defs("Acme::Kg::Geometry::Metrics"), 1);
    assert_eq!(defs("Acme::Kg::Main"), 18);
    assert_eq!(defs("Acme::Kg::Shapes"), 4);
    let metrics = nodes
        .iter()
        .find(|node| node["id"] == "Acme::Kg::Geometry::Metrics.norm1")
        .unwrap();
    assert_eq!(metrics["doc"], "The sum of the absolute coordinates.");
    assert_eq!(metrics["export"], true);
}

#[test]
fn nodes_are_sorted_unique_and_deterministic() {
    let files = sources_of(&root().join("examples/polymorphism"));
    let forward: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let backward: Vec<(&str, &str)> = forward.iter().rev().copied().collect();
    let first = sources(kg::collect_sources(&forward));
    let second = sources(kg::collect_sources(&forward));
    let reversed = sources(kg::collect_sources(&backward));
    let write = |model: &KgModel| {
        (
            text(|o| model.write_nodes(o)),
            text(|o| model.write_edges(o)),
            model
                .fact_modules()
                .iter()
                .map(|module| text(|o| model.write_facts(module, o)))
                .collect::<Vec<_>>(),
            model
                .layout_modules()
                .iter()
                .map(|module| text(|o| model.write_layout(module, o)))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(write(&first), write(&second));
    let ids: Vec<String> = rows(&text(|o| first.write_nodes(o)))
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(ids, sorted);
    // The sources' order changes their indices, not the rows.
    assert_eq!(write(&first), write(&reversed));
}

#[test]
fn duplicate_test_names_get_suffixes() {
    let model = one(
        "def one :: unit -> i64 = \\_ -> 1\n\ntest \"same\" = assert (one () == 1)\n\ntest \"same\" = assert (one () == 1)\n\nbench \"same\" = \\n -> n\n",
    );
    let ids: Vec<String> = rows(&text(|o| model.write_tests(o)))
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        ids,
        ["bench:Main.same", "test:Main.same", "test:Main.same#2"]
    );
    let edges = text(|o| model.write_edges(o));
    assert!(edges.contains("\"from\":\"test:Main.same#2\""), "{edges}");
}

/// With `def main`, the entry is `main` itself: no `$entry` node, and `main` keeps its calls.
#[test]
fn def_main_is_not_an_entry_node() {
    let model = one(
        "def helper :: i64 -> i64 = \\n -> n + 1\n\ndef main :: unit -> i32 = \\() ->\n    let value = helper 1\n    0\n",
    );
    let nodes = text(|o| model.write_nodes(o));
    assert!(!nodes.contains("$entry"), "{nodes}");
    let calls: Vec<String> = rows(&text(|o| model.write_edges(o)))
        .into_iter()
        .filter(|edge| edge["rel"] == "calls")
        .map(|edge| {
            format!(
                "{} -> {}",
                edge["from"].as_str().unwrap(),
                edge["to"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(calls, ["Main.main -> Main.helper"]);
}

#[test]
fn collect_fails_on_a_type_error() {
    let errors = kg::collect_sources(&[("Main.tz", "let x: i64 = \"a\"\nx\n")]).unwrap_err();
    assert_eq!(errors.first().unwrap().code, "E1003");
}

// Phase 2: edges and tests.

#[test]
fn edges_of_examples_point_match_the_golden_file() {
    let model = example("point");
    assert_eq!(
        text(|o| model.write_edges(o)),
        golden("point", "edges.jsonl")
    );
}

#[test]
fn kg_basic_edges_have_every_rel() {
    let edges = rows(&text(|o| kg_basic().write_edges(o)));
    let count = |rel: &str| edges.iter().filter(|edge| edge["rel"] == rel).count();
    assert_eq!(count("contains"), 43);
    assert_eq!(count("calls"), 24);
    assert_eq!(count("implements"), 2);
    assert_eq!(count("instance_of"), 1);
    assert_eq!(count("imports"), 1);
    assert_eq!(count("tested_by"), 1);
    assert!(count("uses_type") > 0);
    let from = |name: &str| {
        edges
            .iter()
            .filter(|edge| edge["rel"] == "calls" && edge["from"] == name)
            .count()
    };
    for (name, calls) in [
        ("Acme::Kg::Geometry::Metrics.norm1", 2),
        ("Acme::Kg::Main.sum_to", 1),
        ("Acme::Kg::Main.fib", 2),
        ("Acme::Kg::Main.describe", 2),
        ("Acme::Kg::Main.copies", 3),
        ("Acme::Kg::Main.ownership", 3),
        ("Acme::Kg::Main.traced", 1),
        ("test:Acme::Kg::Main.total adds", 2),
        ("bench:Acme::Kg::Main.total of three", 1),
    ] {
        assert_eq!(from(name), calls, "{name}");
    }
    let implements: Vec<_> = edges
        .iter()
        .filter(|edge| edge["rel"] == "implements")
        .map(|edge| (edge["from"].as_str().unwrap(), edge["to"].as_str().unwrap()))
        .collect();
    assert_eq!(
        implements,
        [
            ("Acme::Kg::Shapes.Point", "Acme::Kg::Traits.Sized"),
            ("Acme::Kg::Shapes.Point", "Eq")
        ]
    );
    let tested: Vec<_> = edges
        .iter()
        .filter(|edge| edge["rel"] == "tested_by")
        .map(|edge| (edge["from"].as_str().unwrap(), edge["to"].as_str().unwrap()))
        .collect();
    assert_eq!(
        tested,
        [("Acme::Kg::Main.total", "test:Acme::Kg::Main.total adds")]
    );
}

#[test]
fn contains_edges_form_a_forest_rooted_at_modules() {
    for model in [example("point"), example("polymorphism"), kg_basic()] {
        let nodes = rows(&text(|o| model.write_nodes(o)));
        let edges = rows(&text(|o| model.write_edges(o)));
        let ids: std::collections::BTreeSet<&str> = nodes
            .iter()
            .map(|node| node["id"].as_str().unwrap())
            .collect();
        let mut parents = std::collections::BTreeMap::new();
        for edge in edges.iter().filter(|edge| edge["rel"] == "contains") {
            let (from, to) = (edge["from"].as_str().unwrap(), edge["to"].as_str().unwrap());
            assert!(ids.contains(from) && ids.contains(to));
            assert!(parents.insert(to, from).is_none(), "{to} has two parents");
        }
        for node in &nodes {
            let id = node["id"].as_str().unwrap();
            assert_eq!(node["kind"] == "module", !parents.contains_key(id), "{id}");
            // Following parents ends at the node's module.
            let mut at = id;
            for _ in 0..8 {
                match parents.get(at) {
                    Some(parent) => at = parent,
                    None => break,
                }
            }
            assert_eq!(at, node["module"].as_str().unwrap(), "{id}");
        }
        for edge in &edges {
            if edge["rel"] != "implements" {
                assert!(ids.contains(edge["from"].as_str().unwrap()), "{edge}");
            }
        }
    }
}

#[test]
fn calls_args_conv_cases() {
    let model = one(concat!(
        "def add_to :: ref mut i64 -> i64 -> unit = \\target amount -> { deref target = deref target + amount; }\n",
        "def peek :: ref string -> i64 = \\text -> text.length\n",
        "def consume :: own string -> i64 = \\text -> text.length\n",
        "def apply :: (i64 -> i64) -> i64 = \\f -> f 1\n",
        "def inc :: i64 -> i64 = \\n -> n + 1\n",
        "def run :: i64 -> i64 = \\n ->\n",
        "    let mut total = n\n",
        "    add_to (ref mut total) 1\n",
        "    let label = \"a\" + \"b\"\n",
        "    let seen = peek (ref label)\n",
        "    let owned = consume label\n",
        "    total + seen + owned + apply inc + Int.max 1 2\n",
    ));
    let calls: Vec<(String, Vec<String>)> = rows(&text(|o| model.write_edges(o)))
        .into_iter()
        .filter(|edge| edge["rel"] == "calls" && edge["from"] == "Main.run")
        .map(|edge| {
            (
                edge["to"].as_str().unwrap().to_owned(),
                edge["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|arg| arg.as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect();
    let find = |to: &str| {
        calls
            .iter()
            .find(|(target, _)| target == to)
            .unwrap_or_else(|| panic!("no call of {to} in {calls:?}"))
            .1
            .clone()
    };
    assert_eq!(find("Main.add_to"), ["ref_mut", "copy"]);
    assert_eq!(find("Main.peek"), ["ref"]);
    assert_eq!(find("Main.consume"), ["own"]);
    // Edition 2027 reads a function-typed parameter by default, so the checker lends `inc`.
    assert_eq!(find("Main.apply"), ["ref"]);
    // A function used as a value is a call without arguments.
    assert_eq!(find("Main.inc"), Vec::<String>::new());
    assert_eq!(find("Int.max"), ["copy", "copy"]);
}

#[test]
fn tested_by_depth_and_cap() {
    let mut chain = String::new();
    for index in 1..=9 {
        if index == 9 {
            chain.push_str("def f9 :: i64 -> i64 = \\n -> n\n");
        } else {
            chain.push_str(&format!(
                "def f{index} :: i64 -> i64 = \\n -> f{} n\n",
                index + 1
            ));
        }
    }
    chain.push_str("test \"chain\" = assert (f1 1 == 1)\n");
    let model = one(&chain);
    let mut tested: Vec<String> = rows(&text(|o| model.write_edges(o)))
        .into_iter()
        .filter(|edge| edge["rel"] == "tested_by")
        .map(|edge| edge["from"].as_str().unwrap().to_owned())
        .collect();
    tested.sort();
    let expected: Vec<String> = (1..=8).map(|index| format!("Main.f{index}")).collect();
    assert_eq!(tested, expected);
    let mut many = String::new();
    let mut body = String::from("{ ");
    for index in 0..250 {
        many.push_str(&format!("def g{index} :: i64 -> i64 = \\n -> n\n"));
        body.push_str(&format!("let a{index} = g{index} 1; "));
    }
    many.push_str(&format!("test \"many\" = {body}assert (a249 == 1) }}\n"));
    let model = one(&many);
    let tested = rows(&text(|o| model.write_edges(o)))
        .into_iter()
        .filter(|edge| edge["rel"] == "tested_by")
        .count();
    assert_eq!(tested, 200);
}

#[test]
fn tests_jsonl_lists_tests_and_benches() {
    let tests = rows(&text(|o| kg_basic().write_tests(o)));
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0]["id"], "bench:Acme::Kg::Main.total of three");
    assert_eq!(tests[0]["kind"], "bench");
    assert_eq!(tests[0]["index"], 0);
    assert_eq!(tests[1]["id"], "test:Acme::Kg::Main.total adds");
    assert_eq!(tests[1]["kind"], "test");
    assert_eq!(tests[1]["module"], "Acme::Kg::Main");
    assert_eq!(tests[1]["name"], "total adds");
    assert_eq!(tests[1]["index"], 0);
    assert_eq!(text(|o| example("point").write_tests(o)), "");
}

// Phase 3: facts and effects.

#[test]
fn effects_debug_with_via() {
    let model = kg_basic();
    let traced = facts_of(&model, "Main", "Acme::Kg::Main.traced");
    assert_eq!(traced["effects"], serde_json::json!(["debug"]));
    let site = &traced["effect_sites"][0];
    assert_eq!(site["effect"], "debug");
    assert_eq!(site["via"], serde_json::json!(["Debug.print"]));
    assert_eq!(
        (&site["span"]["line"], &site["span"]["column"]),
        (&81.into(), &5.into())
    );
    assert_eq!(traced["effect_sites"].as_array().unwrap().len(), 1);
}

#[test]
fn effects_are_transitive_through_user_functions() {
    let model = one(concat!(
        "def b :: i64 -> unit = \\n -> Debug.print (ref n)\n",
        "def a :: i64 -> unit = \\n -> b n\n",
    ));
    let a = facts_of(&model, "Main", "Main.a");
    assert_eq!(a["effects"], serde_json::json!(["debug"]));
    assert_eq!(
        a["effect_sites"][0]["via"],
        serde_json::json!(["Main.b", "Debug.print"])
    );
}

/// Destroying an array or a record that holds a value with a user `Drop` runs it.
#[test]
fn user_drop_is_found_inside_stored_types() {
    let model = one(concat!(
        "record Res { id: i64 }\n",
        "instance Drop<Res> {\n",
        "    fn drop _value = ()\n",
        "}\n",
        "record Wrapper { inner: Res }\n",
        "def all :: own [Res] -> [Res]\n",
        "fn all values = values\n",
        "def wrapped :: own Wrapper -> Wrapper\n",
        "fn wrapped value = value\n",
        "def plain :: own [i64] -> [i64]\n",
        "fn plain values = values\n",
    ));
    for name in ["Main.all", "Main.wrapped"] {
        let row = facts_of(&model, "Main", name);
        assert_eq!(row["effects"], serde_json::json!(["user_drop"]), "{name}");
    }
    let row = facts_of(&model, "Main", "Main.plain");
    assert_eq!(row["effects"], serde_json::json!([]));
}

#[test]
fn effects_complete_is_false_without_a_20_summary() {
    let model = kg_basic();
    for module in model.fact_modules() {
        for row in rows(&text(|o| model.write_facts(module, o))) {
            assert_eq!(row["effects_complete"], false);
            assert_eq!(row["alloc_complete"], false);
        }
    }
    assert_eq!(model.fact_keys(), kg::model::FACT_KEYS);
}

#[test]
fn facts_rows_exist_for_every_function_like_node() {
    let model = kg_basic();
    assert_eq!(model.fact_modules(), ["Geometry.Metrics", "Main", "Shapes"]);
    let count = |module: &str| rows(&text(|o| model.write_facts(module, o))).len();
    assert_eq!(count("Geometry.Metrics"), 1);
    assert_eq!(count("Main"), 20);
    assert_eq!(count("Shapes"), 6);
    assert_eq!(count("Traits"), 0);
    let row = rows(&text(|o| model.write_facts("Main", o))).remove(0);
    let keys: Vec<&str> = row
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut expected = kg::model::FACT_KEYS.to_vec();
    expected.sort();
    let mut keys = keys;
    keys.sort();
    assert_eq!(keys, expected);
}

// Phase 4: sites, recursion and loops.

#[test]
fn copy_sites_match_copies_sites() {
    let project = tsuzuri::driver::Project::load(&root().join("tests/fixtures/kg_basic")).unwrap();
    let module = project.analyze_all().unwrap();
    let copies = tsuzuri::copies::sites(&module);
    let model = kg::collect(&project).unwrap();
    let row = facts_of(&model, "Main", "Acme::Kg::Main.copies");
    let sites = row["copy_sites"].as_array().unwrap();
    assert_eq!(sites.len(), 1);
    assert_eq!(sites.len(), copies.len());
    assert_eq!(sites[0]["span"]["start"], copies[0].span.start);
    assert_eq!(
        (&sites[0]["span"]["line"], &sites[0]["span"]["column"]),
        (&54.into(), &17.into())
    );
    assert_eq!(sites[0]["type"], "[i64]");
    assert_eq!(sites[0]["kind"], "local");
    assert_eq!(sites[0]["cost"], "length");
}

#[test]
fn gd90_copy_sites_omit_forwarded_self_tail_carrier() {
    let dir = std::env::temp_dir().join(format!("tz-gd90-kg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Main.tz"),
        "record Ops { step: i64 -> i64, table: [i64] }\n\n\
def consume :: own Ops -> i64 -> i64 = \\o n -> o.table[0] + n\n\n\
def rec h :: own Ops -> i64 -> i64 -> i64\n\
fn rec h ops acc n = if n == 0 then acc else h ops (acc + 1) (n - 1)\n\n\
def rec k :: own Ops -> i64 -> i64 -> i64\n\
fn rec k ops acc n = if n == 0 then acc else k ops (acc + consume ops n) (n - 1)\n\n\
def ops_of :: i64 -> Ops = \\seed -> Ops { step: \\x -> x + seed, table: [seed, 2] }\n\n\
Debug.print (h (ops_of 1) 0 5)\n\
Debug.print (k (ops_of 1) 0 5)\n",
    )
    .unwrap();
    let project = tsuzuri::driver::Project::load(&dir.join("Main.tz")).unwrap();
    let model = kg::collect(&project).unwrap();
    let h_row = facts_of(&model, "Main", "Main.h");
    let h_sites = h_row["copy_sites"].as_array().unwrap();
    assert!(h_sites.is_empty(), "h must have no copy_sites: {h_sites:?}");
    let k_row = facts_of(&model, "Main", "Main.k");
    let k_sites = k_row["copy_sites"].as_array().unwrap();
    assert_eq!(k_sites.len(), 1, "k must have 1 copy_site: {k_sites:?}");
    assert_eq!(
        (&k_sites[0]["span"]["line"], &k_sites[0]["span"]["column"]),
        (&9.into(), &67.into())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recursion_classes() {
    let model = kg_basic();
    let recursion = |name: &str| {
        facts_of(&model, "Main", &format!("Acme::Kg::Main.{name}"))["recursion"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(recursion("sum_to"), "self_tail");
    assert_eq!(recursion("fib"), "self");
    assert_eq!(recursion("is_even"), "mutual");
    assert_eq!(recursion("is_odd"), "mutual");
    assert_eq!(recursion("total"), "none");

    let shared = one(
        "def rec forwarded :: ref [i64] -> own i64 -> own i64 -> i64\nfn rec forwarded xs i acc = if i >= xs.length then acc else forwarded xs (i + 1) (acc + xs[i])\ndef rec rebound :: ref [i64] -> own i64 -> i64\nfn rec rebound xs n = if n == 0 then xs.length else { let local = [n]; rebound (ref local) (n - 1) }\ndef rec exclusive :: ref mut i64 -> own i64 -> i64\nfn rec exclusive p n = if n == 0 then deref p else exclusive p (n - 1)\ndef rec hof :: own (i64 -> i64 -> i64) -> own i64 -> own i64 -> i64\nfn rec hof f acc n = if n == 0 then acc else hof f (f acc n) (n - 1)\n",
    );
    assert_eq!(
        facts_of(&shared, "Main", "Main.forwarded")["recursion"],
        "self_tail"
    );
    assert_eq!(
        facts_of(&shared, "Main", "Main.rebound")["recursion"],
        "self"
    );
    assert_eq!(
        facts_of(&shared, "Main", "Main.exclusive")["recursion"],
        "self_tail"
    );
    assert_eq!(
        facts_of(&shared, "Main", "Main.hof")["recursion"],
        "self_tail"
    );
}

#[test]
fn loops_kinds() {
    let model = kg_basic();
    let countdown = facts_of(&model, "Main", "Acme::Kg::Main.countdown");
    assert_eq!(kinds_at(&countdown["loops"]), [("while".to_owned(), 34, 5)]);
    let total = facts_of(&model, "Main", "Acme::Kg::Main.total");
    assert_eq!(kinds_at(&total["loops"]), [("for_range".to_owned(), 6, 5)]);
    let model = one(
        "def each :: [i64] -> i64 = \\values ->\n    let mut sum = 0\n    for value in values do\n        sum = sum + value\n    sum\n",
    );
    let each = facts_of(&model, "Main", "Main.each");
    assert_eq!(kinds_at(&each["loops"]), [("for_each".to_owned(), 3, 5)]);
}

#[test]
fn trap_sites_proven_by_asserts_and_masks() {
    // PR10: the knowledge graph records the verdicts that remove the emitter's checks.
    let model = one(
        "def lookup :: ref [i64] -> i64 -> i64 = \\table h ->\n    assert (table.length >= 16)\n    table[h & 15] + table[h & 31]\n",
    );
    let traps: Vec<_> = facts_of(&model, "Main", "Main.lookup")["trap_sites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|site| {
            (
                site["kind"].as_str().unwrap().to_owned(),
                site["proven"].as_bool().unwrap(),
                site["span"]["line"].as_u64().unwrap(),
                site["span"]["column"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        traps,
        [
            ("assert".into(), false, 2, 5),
            ("bounds_check".into(), true, 3, 5),
            ("bounds_check".into(), false, 3, 21)
        ]
    );
}

#[test]
fn gd80_ensures_after_early_return_is_not_proven() {
    let model = one(
        "def choose :: i64 -> i64 = \\n ->\n    @ensures \\out -> [7, 8, 9, 11][out] == 7\n    if n > 50 then return n\n    0\n",
    );
    let traps: Vec<_> = facts_of(&model, "Main", "Main.choose")["trap_sites"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|site| site["kind"].as_str() == Some("bounds_check"))
        .map(|site| site["proven"].as_bool().unwrap())
        .collect();
    assert_eq!(traps, [false]);
}

#[test]
fn trap_sites_proven_by_slack_windows() {
    // PR15: an index and a slice at a moving position, proven by the window of the condition.
    let model = one(
        "def scan :: ref [i64] -> i64 -> i64 = \\data step ->\n    let mut pos = 0\n    let mut total = 0\n    while pos >= 0 && pos <= data.length - 4 do\n        total = total + data[pos + 3] + (ref data[pos ..< pos + 4]).length + data[pos + 4]\n        pos = pos + step\n    total\n",
    );
    let traps: Vec<_> = facts_of(&model, "Main", "Main.scan")["trap_sites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|site| {
            (
                site["kind"].as_str().unwrap().to_owned(),
                site["proven"].as_bool().unwrap(),
                site["span"]["line"].as_u64().unwrap(),
                site["span"]["column"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        traps,
        [
            ("bounds_check".into(), true, 5, 25),
            ("bounds_check".into(), true, 5, 41),
            ("bounds_check".into(), false, 5, 78)
        ]
    );
}

#[test]
fn trap_sites_proven_and_unproven() {
    let model = kg_basic();
    let traps = |name: &str| {
        facts_of(&model, "Main", name)["trap_sites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|site| {
                (
                    site["kind"].as_str().unwrap().to_owned(),
                    site["proven"].as_bool().unwrap(),
                    site["span"]["line"].as_u64().unwrap(),
                    site["span"]["column"].as_u64().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let total = traps("Acme::Kg::Main.total");
    assert!(
        total.contains(&("bounds_check".into(), true, 7, 21)),
        "{total:?}"
    );
    // The range's step is the literal 1, so it is never zero.
    assert!(
        total.contains(&("range_step_zero".into(), true, 6, 5)),
        "{total:?}"
    );
    assert_eq!(
        traps("Acme::Kg::Main.at"),
        [("bounds_check".into(), false, 11, 22)]
    );
    assert_eq!(
        traps("Acme::Kg::Main.ratio"),
        [
            ("integer_division_by_zero".into(), false, 14, 23),
            ("integer_division_overflow".into(), false, 14, 23)
        ]
    );
    assert_eq!(
        traps("test:Acme::Kg::Main.total adds"),
        [("assert".into(), false, 84, 21)]
    );
    assert_eq!(traps("Acme::Kg::Main.sum_to"), []);
    // A pipe into `assert` is the same call.
    let model = one("test \"piped\" = 1 + 1 == 2 |> assert\n");
    let piped = facts_of(&model, "Main", "test:Main.piped");
    assert_eq!(piped["trap_sites"].as_array().unwrap().len(), 1, "{piped}");
    assert_eq!(piped["trap_sites"][0]["kind"], "assert");
    let model = one("def half :: i64 -> i64 = \\n -> n / 2\n");
    let half = facts_of(&model, "Main", "Main.half");
    let proven: Vec<bool> = half["trap_sites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|site| site["proven"].as_bool().unwrap())
        .collect();
    assert_eq!(proven, [true, true]);
}

#[test]
fn alloc_sites_new() {
    let model = kg_basic();
    let filled = facts_of(&model, "Main", "Acme::Kg::Main.filled");
    assert_eq!(
        kinds_at(&filled["alloc_sites"]),
        [("new_array".to_owned(), 47, 18)]
    );
    let copies = facts_of(&model, "Main", "Acme::Kg::Main.copies");
    assert_eq!(copies["alloc_sites"], serde_json::json!([]));
}

#[test]
fn arrays_truncate_at_100() {
    let mut body = String::new();
    for index in 0..150 {
        body.push_str(&format!("    assert (n != {index})\n"));
    }
    let model = one(&format!("def many :: i64 -> unit = \\n ->\n{body}    ()\n"));
    let many = facts_of(&model, "Main", "Main.many");
    assert_eq!(many["trap_sites"].as_array().unwrap().len(), 100);
    assert_eq!(many["truncated"], serde_json::json!({"trap_sites": 50}));
}

#[test]
fn deep_expressions_do_not_overflow_the_stack() {
    let mut expression = String::from("n");
    for _ in 0..120 {
        expression = format!("({expression} + 1)");
    }
    let model = one(&format!("def deep :: i64 -> i64 = \\n -> {expression}\n"));
    let deep = facts_of(&model, "Main", "Main.deep");
    assert_eq!(deep["recursion"], "none");
}

// Phase 5: ownership events.

#[test]
fn ownership_events_for_kg_basic() {
    let model = kg_basic();
    let events = |name: &str| {
        facts_of(&model, "Main", name)["ownership"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| {
                (
                    event["var"].as_str().unwrap().to_owned(),
                    event["event"].as_str().unwrap().to_owned(),
                    event["to"].as_str().map(str::to_owned),
                    event["span"]["line"].as_u64().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let main = |name: &str| Some(format!("Acme::Kg::Main.{name}"));
    assert_eq!(
        events("Acme::Kg::Main.ownership"),
        [
            ("total".into(), "borrow_mut".into(), main("add_to"), 72),
            ("label".into(), "borrow".into(), main("peek_twice"), 74),
            ("text".into(), "move".into(), main("consume"), 76),
            ("label".into(), "drop".into(), None, 77),
        ]
    );
    assert_eq!(
        events("Acme::Kg::Main.peek_twice"),
        [
            ("text".into(), "reborrow".into(), main("peek"), 64),
            ("text".into(), "reborrow".into(), main("peek"), 64),
        ]
    );
    let row = facts_of(&model, "Main", "Acme::Kg::Main.ownership");
    let drop = row["ownership"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["event"] == "drop")
        .unwrap();
    assert_eq!(drop["span"]["start"], drop["span"]["end"]);
    assert_eq!(drop["span"]["column"], 25);
    assert!(events("Acme::Kg::Main.copies").contains(&("values".into(), "copy".into(), None, 54)));
}

/// `text |> consume` gives `text` to `consume`, as `consume text` does.
#[test]
fn piped_arguments_have_their_target() {
    let model = one(concat!(
        "def consume :: own string -> i64\n",
        "fn consume text = text.length\n",
        "def direct :: own string -> i64\n",
        "fn direct text = consume text\n",
        "def piped :: own string -> i64\n",
        "fn piped text = text |> consume\n",
    ));
    for name in ["Main.direct", "Main.piped"] {
        let row = facts_of(&model, "Main", name);
        let moves: Vec<_> = row["ownership"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|event| event["event"] == "move")
            .map(|event| (event["var"].clone(), event["to"].clone()))
            .collect();
        assert_eq!(
            moves,
            [("text".into(), "Main.consume".into())],
            "{name}: {row}"
        );
    }
}

/// A generic function that needs its type variable to be Copy copies an array of it: the use is
/// no move.
#[test]
fn copies_of_generic_arrays_are_no_moves() {
    let model = one(concat!(
        "def dup :: own ['a] -> (['a] * ['a])\n",
        "fn dup values = (values, values)\n",
    ));
    let row = facts_of(&model, "Main", "Main.dup");
    let moves: Vec<_> = row["ownership"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["event"] == "move")
        .collect();
    assert_eq!(moves, Vec::<&serde_json::Value>::new(), "{row}");
}

#[test]
fn generic_function_events_use_the_abstract_body() {
    let model = kg_basic();
    let twice = facts_of(&model, "Shapes", "Acme::Kg::Shapes.twice");
    assert_eq!(twice["ownership"], serde_json::json!([]));
}

// Phase 6: layouts and specializations.

#[test]
fn layout_of_packed_reorders() {
    let model = kg_basic();
    assert_eq!(model.layout_modules(), ["Shapes"]);
    let layouts = rows(&text(|o| model.write_layout("Shapes", o)));
    let packed = layouts
        .iter()
        .find(|row| row["id"] == "Acme::Kg::Shapes.Packed")
        .unwrap();
    assert_eq!(packed["size"], serde_json::json!([16, 16]));
    assert_eq!(packed["align"], serde_json::json!([8, 8]));
    assert_eq!(packed["reordered"], true);
    let slots: Vec<(&str, u64)> = packed["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| {
            (
                field["name"].as_str().unwrap(),
                field["slot"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(slots, [("a", 1), ("n", 0), ("b", 2)]);
}

#[test]
fn layout_union_kinds() {
    let model = kg_basic();
    let layouts = text(|o| model.write_layout("Shapes", o));
    let expected = concat!(
        "{\"id\":\"Acme::Kg::Shapes.Packed\",\"kind\":\"record\",\"type\":\"Shapes.Packed\",\"size\":[16,16],\"align\":[8,8],\"fields\":[{\"name\":\"a\",\"type\":\"i8\",\"slot\":1},{\"name\":\"n\",\"type\":\"i64\",\"slot\":0},{\"name\":\"b\",\"type\":\"i8\",\"slot\":2}],\"reordered\":true,\"drop_flag\":false}\n",
        "{\"id\":\"Acme::Kg::Shapes.Point\",\"kind\":\"record\",\"type\":\"Shapes.Point\",\"size\":[16,16],\"align\":[8,8],\"fields\":[{\"name\":\"x\",\"type\":\"f64\",\"slot\":0},{\"name\":\"y\",\"type\":\"f64\",\"slot\":1}],\"reordered\":false,\"drop_flag\":false}\n",
        "{\"id\":\"Acme::Kg::Shapes.Shape\",\"kind\":\"union\",\"type\":\"Shapes.Shape\",\"size\":[16,16],\"align\":[8,8],\"layout\":\"common\",\"tag_bytes\":1,\"niche\":null,\"cases\":[{\"name\":\"Circle\",\"payload\":\"f64\"},{\"name\":\"Empty\",\"payload\":null}],\"drop_flag\":false}\n",
    );
    assert_eq!(layouts, expected);
}

#[test]
fn layout_recursive_union_tag_bytes_match_ir() {
    let source = r#"union Tree = Leaf | Node of Tree * Tree
union Expr = Lit of i64 | Add of Expr * Expr | Neg of Expr
union Even = EZero | ESucc of Odd
union Odd = OSucc of Even

export def use_all :: own i64 -> i64
fn use_all x =
    let _t = Node (Leaf, Leaf)
    let _e = Add (Lit x, Neg (Lit 2))
    let _m = ESucc (OSucc EZero)
    x
"#;
    let model = one(source);
    let layouts = rows(&text(|o| model.write_layout("Main", o)));
    let find = |id: &str| {
        layouts
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("missing layout row {id}: {layouts:?}"))
    };
    let tree = find("Main.Tree");
    assert_eq!(tree["layout"], "node");
    assert_eq!(tree["tag_bytes"], serde_json::Value::Null);
    assert_eq!(tree["size"], serde_json::json!([4, 8]));

    let expr = find("Main.Expr");
    assert_eq!(expr["layout"], "node");
    assert_eq!(expr["tag_bytes"], 4);

    let even = find("Main.Even");
    assert_eq!(even["layout"], "node");
    assert_eq!(even["tag_bytes"], 4);
}

/// F15 Phase 4: the entries of `check --report parallel`, in the row of the function that holds the call.
#[test]
fn facts_rows_carry_parallel_entries() {
    let source = include_str!("fixtures/parallel_report/basic/Main.tz");
    let model = one(source);
    // Positions from the source, so that the expectations do not depend on its line endings.
    let at = |text: &str| source.find(text).unwrap_or_else(|| panic!("{text}"));
    let doubled = "Parallel.map (\\value -> value * 2) values";
    let shown = "Parallel.map (\\value -> Debug.trace value) values";
    let entries = |id: &str| -> Vec<(String, String, bool, usize, usize)> {
        facts_of(&model, "Main", id)["parallel"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["kind"].as_str().unwrap().to_owned(),
                    entry["call"].as_str().unwrap().to_owned(),
                    entry["parallel_safe"].as_bool().unwrap(),
                    entry["span"]["start"].as_u64().unwrap() as usize,
                    entry["span"]["end"].as_u64().unwrap() as usize,
                )
            })
            .collect()
    };
    let entry = |kind: &str, call: &str, safe: bool, start: usize, end: usize| {
        (kind.to_owned(), call.to_owned(), safe, start, end)
    };
    assert_eq!(
        entries("Main.pure_total"),
        [
            entry(
                "suggestion",
                "Array.map",
                true,
                at("Array.map square"),
                at("Array.map square") + 9
            ),
            entry(
                "suggestion",
                "Array.sum",
                true,
                at("Array.sum"),
                at("Array.sum") + 9
            ),
        ]
    );
    assert_eq!(
        entries("Main.doubled"),
        [entry(
            "site",
            "Parallel.map",
            true,
            at(doubled),
            at(doubled) + doubled.len()
        )]
    );
    assert_eq!(
        entries("Main.shown"),
        [entry(
            "site",
            "Parallel.map",
            false,
            at(shown),
            at(shown) + shown.len()
        )]
    );
    let shown = facts_of(&model, "Main", "Main.shown");
    assert_eq!(
        shown["parallel"][0]["reason"],
        "the callback reaches 'Debug.__print_string' (effect: debug)"
    );
    assert_eq!(shown["parallel"][0]["span"]["path"], "Main.tz");
    for id in ["Main.square", "Main.traced"] {
        assert_eq!(entries(id), [], "{id}");
    }
    // The key comes after `specializations` and before `truncated`, and a row without entries has `[]`.
    let line = text(|o| model.write_facts("Main", o));
    let square = line
        .lines()
        .find(|line| line.contains("\"id\":\"Main.square\""))
        .unwrap();
    assert!(
        square.contains(",\"specializations\":0,\"parallel\":[],\"truncated\":{}}"),
        "{square}"
    );
}

#[test]
fn specializations_count() {
    let model = kg_basic();
    let count = |module: &str, id: &str| facts_of(&model, module, id)["specializations"].clone();
    assert_eq!(count("Shapes", "Acme::Kg::Shapes.twice"), 2);
    assert_eq!(count("Shapes", "Acme::Kg::Shapes.area"), 0);
    assert_eq!(count("Main", "Acme::Kg::Main.total"), 0);
}

#[test]
#[ignore = "a measurement tool: writes the graphs to target/kg-dump"]
fn dump_kg_for_inspection() {
    let out = root().join("target/kg-dump");
    for (name, model) in [
        ("point", example("point")),
        ("polymorphism", example("polymorphism")),
        ("kg_basic", kg_basic()),
    ] {
        let directory = out.join(name);
        std::fs::create_dir_all(directory.join("facts")).unwrap();
        std::fs::create_dir_all(directory.join("layout")).unwrap();
        std::fs::write(
            directory.join("nodes.jsonl"),
            text(|o| model.write_nodes(o)),
        )
        .unwrap();
        std::fs::write(
            directory.join("edges.jsonl"),
            text(|o| model.write_edges(o)),
        )
        .unwrap();
        std::fs::write(
            directory.join("tests.jsonl"),
            text(|o| model.write_tests(o)),
        )
        .unwrap();
        for module in model.fact_modules() {
            std::fs::write(
                directory.join(format!("facts/{module}.jsonl")),
                text(|o| model.write_facts(module, o)),
            )
            .unwrap();
        }
        for module in model.layout_modules() {
            std::fs::write(
                directory.join(format!("layout/{module}.jsonl")),
                text(|o| model.write_layout(module, o)),
            )
            .unwrap();
        }
    }
}

/// Appendix J2: the cost of the knowledge graph over a plain analysis, for every project of
/// `tests/fixtures`, `examples` and `benchmarks` (medians of 5). A measurement, not a threshold:
/// `cargo test --locked --release --test kg -- --ignored --nocapture measure`.
#[test]
#[ignore = "a measurement tool"]
fn measure_kg_cost_for_shipped_projects() {
    let mut projects = Vec::new();
    for directory in ["tests/fixtures", "examples", "benchmarks"] {
        let Ok(entries) = std::fs::read_dir(root().join(directory)) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.join("Main.tz").is_file() || path.join("Tsuzuri.toml").is_file() {
                projects.push(path);
            }
        }
    }
    projects.sort();
    let median = |mut values: Vec<f64>| {
        values.sort_by(f64::total_cmp);
        values[values.len() / 2]
    };
    let mut rows = Vec::new();
    for path in projects {
        let Ok(project) = tsuzuri::driver::Project::load(&path) else {
            continue;
        };
        if project.analyze_all().is_err() {
            continue;
        }
        let time = |work: &dyn Fn()| {
            median(
                (0..5)
                    .map(|_| {
                        let start = std::time::Instant::now();
                        work();
                        start.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect(),
            )
        };
        let check = time(&|| {
            project.analyze_all().unwrap();
        });
        let collect = time(&|| {
            kg::collect(&project).unwrap();
        });
        rows.push((
            path.strip_prefix(root()).unwrap().display().to_string(),
            check,
            collect,
        ));
    }
    let mut ratios: Vec<f64> = Vec::new();
    for (name, check, collect) in &rows {
        let ratio = (collect - check) / check;
        ratios.push(ratio);
        eprintln!("{name}\tcheck {check:.1} ms\tkg {collect:.1} ms\tratio {ratio:.2}");
    }
    let mut sorted = ratios.clone();
    sorted.sort_by(f64::total_cmp);
    eprintln!(
        "projects {}  ratio median {:.2}  max {:.2}",
        rows.len(),
        sorted[sorted.len() / 2],
        sorted[sorted.len() - 1]
    );
    let mut slowest = rows.clone();
    slowest.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (name, check, collect) in slowest.iter().take(5) {
        eprintln!("slowest check: {name}\tcheck {check:.1} ms\tkg {collect:.1} ms");
    }
}

/// TZ04: a select synchronizes (also for its callers), what `recv _` receives is dropped there,
/// and a send arm passes its value.
#[test]
fn select_records_its_channel_operations() {
    let model = one(concat!(
        "record Res { id: i64 }\n",
        "instance Drop<Res> {\n",
        "    fn drop _value = ()\n",
        "}\n",
        "def wait :: ref Channel<string> -> i64\n",
        "fn wait ch =\n",
        "    select\n",
        "    | recv _ from ch -> 1\n",
        "    | default -> 0\n",
        "def caller :: ref Channel<string> -> i64\n",
        "fn caller ch = wait ch\n",
        "def drain :: ref Channel<Res> -> i64\n",
        "fn drain ch =\n",
        "    select\n",
        "    | recv _ from ch -> 1\n",
        "    | default -> 0\n",
        "def give :: ref Channel<string> -> own string -> i64\n",
        "fn give ch text =\n",
        "    select\n",
        "    | send text to ch -> 1\n",
        "    | default -> 0\n",
    ));
    for name in ["Main.wait", "Main.give"] {
        let row = facts_of(&model, "Main", name);
        assert_eq!(row["effects"], serde_json::json!(["atomic"]), "{name}");
    }
    // The caller has the effect through the call (and `user_drop` from the channel that its
    // argument names, as any call that passes a reference on).
    let row = facts_of(&model, "Main", "Main.caller");
    assert!(
        row["effects"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("atomic")),
        "{row}"
    );
    let row = facts_of(&model, "Main", "Main.drain");
    assert_eq!(row["effects"], serde_json::json!(["atomic", "user_drop"]));
    let sends: Vec<serde_json::Value> = rows(&text(|o| model.write_edges(o)))
        .into_iter()
        .filter(|edge| edge["rel"] == "calls" && edge["from"] == "Main.give")
        .map(|edge| edge["args"].clone())
        .collect();
    // The channel is a reference passed on (a copy of it), and the value moves.
    assert_eq!(sends, [serde_json::json!(["copy", "own"])]);
}

fn same_underlying_file(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(a), Ok(b)) = (std::fs::metadata(left), std::fs::metadata(right)) else {
            return false;
        };
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(windows)]
    {
        same_file::is_same_file(left, right).unwrap_or(false)
    }
}

/// PB29 Phase 1: `publish` hard-links files whose SHA-256 matches the previous `manifest.json`,
/// rewrites changed files as fresh inodes without mutating old handles, repairs corrupted files
/// when `reuse = false` (`--force`), and preserves G27 open-reader safety on Windows and Unix.
#[test]
fn publish_reuses_unchanged_files_by_hardlink_and_preserves_open_readers() {
    use std::io::Read;
    use tsuzuri::kg::manifest::{Manifest, SCHEMA, compiler};
    use tsuzuri::kg::store::KgData;
    use tsuzuri::kg::write::{Files, MANIFEST, publish, publish_with};

    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "kg-publish-hardlink-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&scratch).unwrap();
    let dir = scratch.join("kg");
    let make_files = |main_fact: &str| {
        use tsuzuri::kg::manifest::ModuleEntry;
        let mut files = Files::default();
        files.put(
            "nodes.jsonl",
            concat!(
                "{\"id\":\"Main\",\"kind\":\"module\",\"module\":\"Main\",\"name\":\"Main\",\"signature\":\"module Main\",\"params\":[],\"result\":null,\"public\":true,\"export\":false,\"pure\":false,\"doc\":null,\"deprecated\":null,\"origin\":\"project\",\"span\":{\"path\":\"Main.tz\",\"start\":0,\"end\":0,\"line\":1,\"column\":1}}\n",
                "{\"id\":\"Main.main\",\"kind\":\"def\",\"module\":\"Main\",\"name\":\"main\",\"signature\":\"def main :: unit -> i32\",\"params\":[],\"result\":\"i32\",\"public\":true,\"export\":false,\"pure\":false,\"doc\":null,\"deprecated\":null,\"origin\":\"project\",\"span\":{\"path\":\"Main.tz\",\"start\":0,\"end\":4,\"line\":1,\"column\":1}}\n",
                "{\"id\":\"Sdk::A\",\"kind\":\"module\",\"module\":\"Sdk::A\",\"name\":\"A\",\"signature\":\"module Sdk::A\",\"params\":[],\"result\":null,\"public\":true,\"export\":false,\"pure\":false,\"doc\":null,\"deprecated\":null,\"origin\":\"dependency:sdk\",\"span\":{\"path\":\"../sdk/A.tz\",\"start\":0,\"end\":0,\"line\":1,\"column\":1}}\n",
                "{\"id\":\"Sdk::A.f\",\"kind\":\"def\",\"module\":\"Sdk::A\",\"name\":\"f\",\"signature\":\"def f :: i64 -> i64\",\"params\":[],\"result\":\"i64\",\"public\":true,\"export\":false,\"pure\":false,\"doc\":null,\"deprecated\":null,\"origin\":\"dependency:sdk\",\"span\":{\"path\":\"../sdk/A.tz\",\"start\":0,\"end\":1,\"line\":1,\"column\":1}}\n"
            )
            .as_bytes()
            .to_vec(),
        );
        files.put("edges.jsonl", Vec::new());
        files.put("tests.jsonl", Vec::new());
        files.put("diag.jsonl", Vec::new());
        files.put(
            "facts/Sdk.A.jsonl",
            b"{\"id\":\"Sdk::A.f\",\"effects\":[],\"effect_sites\":[],\"effects_complete\":false,\"copy_sites\":[],\"alloc_sites\":[],\"alloc_complete\":false,\"trap_sites\":[],\"ownership\":[],\"recursion\":\"none\",\"loops\":[],\"specializations\":0,\"parallel\":[],\"truncated\":{}}\n".to_vec(),
        );
        files.put("facts/Main.jsonl", main_fact.as_bytes().to_vec());
        let digests = files
            .0
            .iter()
            .map(|(p, b)| (p.clone(), tsuzuri::kg::input::digest(b)))
            .collect();
        let manifest = Manifest {
            schema: SCHEMA.to_owned(),
            compiler: compiler(),
            edition: "2026".into(),
            project: "app".into(),
            version: Some("0.1.0".into()),
            complete: true,
            source_hash: tsuzuri::kg::input::digest(main_fact.as_bytes()),
            manifests: None,
            target: None,
            counts: vec![("modules".into(), 2), ("nodes".into(), 4)],
            modules: vec![
                ModuleEntry {
                    name: "Main".into(),
                    key: "Main".into(),
                    origin: "project".into(),
                    path: "Main.tz".into(),
                    source: "00".into(),
                    declarations: Some(String::new()),
                },
                ModuleEntry {
                    name: "Sdk::A".into(),
                    key: "Sdk.A".into(),
                    origin: "dependency:sdk".into(),
                    path: "../sdk/A.tz".into(),
                    source: "11".into(),
                    declarations: Some(String::new()),
                },
            ],
            files: digests,
        };
        files.put(MANIFEST, manifest.render().into_bytes());
        files
    };

    let v1 = "{\"id\":\"Main.main\",\"effects\":[],\"effect_sites\":[],\"effects_complete\":false,\"copy_sites\":[],\"alloc_sites\":[],\"alloc_complete\":false,\"trap_sites\":[],\"ownership\":[],\"recursion\":\"none\",\"loops\":[],\"specializations\":0,\"parallel\":[],\"truncated\":{}}\n";
    let v2 = "{\"id\":\"Main.main\",\"effects\":[\"io\"],\"effect_sites\":[],\"effects_complete\":false,\"copy_sites\":[],\"alloc_sites\":[],\"alloc_complete\":false,\"trap_sites\":[],\"ownership\":[],\"recursion\":\"none\",\"loops\":[],\"specializations\":0,\"parallel\":[],\"truncated\":{}}\n";
    publish(&dir, &make_files(v1), "stamp-1").unwrap();

    // Probe links outside `dir` hold no open file handles inside `dir` during `publish`.
    let probe_unchanged = scratch.join("probe-sdk.jsonl");
    let probe_changed = scratch.join("probe-main.jsonl");
    std::fs::hard_link(dir.join("facts/Sdk.A.jsonl"), &probe_unchanged).unwrap();
    std::fs::hard_link(dir.join("facts/Main.jsonl"), &probe_changed).unwrap();

    // Open a lazy `KgData` reader before replacement.
    let opened = KgData::open(&dir).unwrap();
    publish(&dir, &make_files(v2), "stamp-1").unwrap();

    assert!(
        same_underlying_file(&probe_unchanged, &dir.join("facts/Sdk.A.jsonl")),
        "unchanged file with matching digest should be hard-linked"
    );
    assert!(
        !same_underlying_file(&probe_changed, &dir.join("facts/Main.jsonl")),
        "changed file must be written as a new inode without mutating the old one"
    );
    assert_eq!(std::fs::read_to_string(&probe_changed).unwrap(), v1);
    assert_eq!(
        std::fs::read_to_string(dir.join("facts/Main.jsonl")).unwrap(),
        v2
    );
    // Lazy reader sees unchanged `Sdk.A` intact, and detects replacement when reading `Main`.
    assert!(opened.fact("Sdk::A.f").is_some());
    assert!(opened.intact().is_ok());
    assert!(opened.fact("Main.main").is_none());
    assert!(opened.intact().is_err());

    // Open file handle behavior during `publish`: on Unix, `rename` replaces cleanly while the
    // open handle keeps reading `v2`; on Windows, if an open handle inside `dir` blocks directory
    // rename, `publish` fails cleanly leaving `dir` intact, and succeeds once closed.
    let mut reader = std::fs::File::open(dir.join("facts/Main.jsonl")).unwrap();
    let v3 = "{\"id\":\"Main.main\",\"effects\":[\"io\",\"alloc\"],\"effect_sites\":[],\"effects_complete\":false,\"copy_sites\":[],\"alloc_sites\":[],\"alloc_complete\":false,\"trap_sites\":[],\"ownership\":[],\"recursion\":\"none\",\"loops\":[],\"specializations\":0,\"parallel\":[],\"truncated\":{}}\n";
    match publish(&dir, &make_files(v3), "stamp-1") {
        Ok(_) => {
            let mut old_text = String::new();
            reader.read_to_string(&mut old_text).unwrap();
            assert_eq!(old_text, v2);
            drop(reader);
        }
        Err(_) => {
            // Old directory remained completely intact.
            assert!(KgData::open(&dir).unwrap().read_all().is_ok());
            drop(reader);
            publish(&dir, &make_files(v3), "stamp-1").unwrap();
        }
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("facts/Main.jsonl")).unwrap(),
        v3
    );

    // Corrupting a file on disk and publishing with `reuse = false` (`--force`) repairs it instead
    // of hard-linking the corrupted bytes.
    std::fs::remove_file(&probe_unchanged).unwrap();
    std::fs::write(dir.join("facts/Sdk.A.jsonl"), b"corrupted\n").unwrap();
    assert!(KgData::open(&dir).unwrap().read_all().is_err());
    publish_with(&dir, &make_files(v3), "stamp-1", false).unwrap();
    assert!(KgData::open(&dir).unwrap().read_all().is_ok());

    let _ = std::fs::remove_dir_all(&scratch);
}

/// PB29 Phase 1: dependency-package brief cards (`brief/L1/*` and `brief/L2/*`) whose rows, facts
/// and incident edges did not change are reused across root edits while cards whose incident edges
/// changed are regenerated identically to a fresh build.
#[test]
fn brief_cards_reuse_unchanged_dependency_cards_and_update_incident_edges() {
    use tsuzuri::AnalysisReduction;
    use tsuzuri::check::contracts::ContractMode;
    use tsuzuri::driver::{AnalysisKind, Project};
    use tsuzuri::kg::settings::KgSettings;

    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "kg-brief-reuse-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let sdk = scratch.join("sdk");
    let app = scratch.join("app");
    std::fs::create_dir_all(&sdk).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        sdk.join("Tsuzuri.toml"),
        "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        sdk.join("Keep.tz"),
        "def untouched :: i64 -> i64 = \\x -> x + 1\n",
    )
    .unwrap();
    std::fs::write(
        sdk.join("Target.tz"),
        "def ping :: i64 -> i64 = \\x -> x * 2\n",
    )
    .unwrap();
    std::fs::write(
        app.join("Tsuzuri.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nsdk = { path = \"../sdk\" }\n",
    )
    .unwrap();
    std::fs::write(
        app.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts \"a\"\n    0\n",
    )
    .unwrap();

    let build_into = |kg_dir: &Path| {
        let mut proj = Project::load(&app).unwrap();
        let settings = KgSettings::explicit(Some(kg_dir.to_path_buf()));
        let plan = kg::build::plan(&settings, &proj, false).unwrap();
        let (res, pending) = kg::build::analyze(
            &mut proj,
            false,
            AnalysisKind::Tests,
            plan,
            ContractMode::Check,
            AnalysisReduction::None,
        );
        let module = res.unwrap();
        assert_eq!(
            kg::build::complete(pending.unwrap(), &proj, Ok(&module)),
            None
        );
    };

    let reused_dir = scratch.join("kg-reused");
    build_into(&reused_dir);
    let probe_keep_l1 = scratch.join("probe-keep-l1.md");
    let probe_target_l1 = scratch.join("probe-target-l1.md");
    std::fs::hard_link(reused_dir.join("brief/L1/Sdk.Keep.md"), &probe_keep_l1).unwrap();
    std::fs::hard_link(reused_dir.join("brief/L1/Sdk.Target.md"), &probe_target_l1).unwrap();

    // Edit `Main.tz` to call `Sdk::Target.ping`, leaving `Sdk::Keep` untouched.
    std::fs::write(
        app.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    do! IO.puts (str (Sdk::Target.ping 3))\n    0\n",
    )
    .unwrap();
    build_into(&reused_dir);
    let fresh_dir = scratch.join("kg-fresh");
    build_into(&fresh_dir);

    assert!(
        same_underlying_file(&probe_keep_l1, &reused_dir.join("brief/L1/Sdk.Keep.md")),
        "untouched dependency L1 card should be reused without rewriting"
    );
    assert!(
        !same_underlying_file(&probe_target_l1, &reused_dir.join("brief/L1/Sdk.Target.md")),
        "dependency module gaining an incoming call from Main must regenerate its L1 card"
    );
    for rel in [
        "brief/L0.md",
        "brief/L1/Main.md",
        "brief/L1/Sdk.Keep.md",
        "brief/L1/Sdk.Target.md",
        "brief/L2/Sdk.Keep.untouched.md",
        "brief/L2/Sdk.Target.ping.md",
    ] {
        assert_eq!(
            std::fs::read_to_string(reused_dir.join(rel)).unwrap(),
            std::fs::read_to_string(fresh_dir.join(rel)).unwrap(),
            "mismatch in {rel}"
        );
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn remove_tree_skips_symlinked_root_and_std_force_repairs_corrupted_file() {
    let scratch = std::env::temp_dir().join(format!(
        "tsuzuri-kg-pb29-review-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let real_target = scratch.join("real-target");
    std::fs::create_dir_all(&real_target).unwrap();
    let precious = real_target.join("precious.txt");
    std::fs::write(&precious, "keep-me").unwrap();
    let symlink_root = scratch.join("linked-root");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&real_target, &symlink_root).is_ok();
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_dir(&real_target, &symlink_root).is_ok();
    if linked {
        kg::write::remove_tree(&symlink_root);
        assert_eq!(
            std::fs::read_to_string(&precious).unwrap(),
            "keep-me",
            "remove_tree must not follow a symlinked root directory"
        );
    }

    let cache_dir = scratch.join("std-cache");
    let bin = env!("CARGO_BIN_EXE_tsuzuri");
    let first = std::process::Command::new(bin)
        .args(["kg", "build", "--std"])
        .env("TSUZURI_CACHE_DIR", &cache_dir)
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let std_root = cache_dir.join("kg-std");
    let gen_dir = std::fs::read_dir(&std_root)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.is_dir())
        .expect("std KG generation directory");
    let nodes_file = gen_dir.join("nodes.jsonl");
    let original = std::fs::read(&nodes_file).unwrap();
    assert!(!original.is_empty());
    let corrupted = vec![b'X'; original.len()];
    assert_ne!(corrupted, original);
    std::fs::write(&nodes_file, &corrupted).unwrap();

    let forced = std::process::Command::new(bin)
        .args(["kg", "build", "--std", "--force"])
        .env("TSUZURI_CACHE_DIR", &cache_dir)
        .output()
        .unwrap();
    assert!(
        forced.status.success(),
        "{}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert_eq!(
        std::fs::read(&nodes_file).unwrap(),
        original,
        "kg build --std --force must overwrite same-length corrupted files rather than hard-linking them"
    );

    let _ = std::fs::remove_dir_all(&scratch);
}

/// PB35 Phase 1: concurrent multi-thread `publish` stress test with concurrent readers ensures
/// no panics, no torn writes, valid marker/manifest, and no leftover `.tsuzuri-*` lock/temp files.
#[test]
fn concurrent_publish_stress_preserves_valid_graph() {
    use std::collections::BTreeMap;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use tsuzuri::kg::manifest::{Freshness, Manifest, ModuleEntry, SCHEMA, compiler};
    use tsuzuri::kg::store::KgData;
    use tsuzuri::kg::write::{Files, MANIFEST, MARKER, publish};

    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "kg-publish-stress-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    let dir = scratch.join("kg");

    let make_revision = |rev: usize| -> Files {
        let mut files = Files::default();
        let node = format!(
            "{{\"id\":\"Main.f{rev}\",\"kind\":\"def\",\"module\":\"Main\",\"name\":\"f{rev}\",\"signature\":\"f{rev} :: i64 -> i64\",\"params\":[{{\"name\":\"x\",\"type\":\"i64\",\"conv\":\"copy\"}}],\"result\":\"i64\",\"public\":true,\"export\":false,\"pure\":true,\"doc\":null,\"deprecated\":null,\"origin\":\"project\",\"span\":{{\"path\":\"Main.tz\",\"start\":0,\"end\":1,\"line\":1,\"column\":1}}}}\n"
        );
        let fact = format!(
            "{{\"id\":\"Main.f{rev}\",\"effects\":[],\"effect_sites\":[],\"effects_complete\":true,\"copy_sites\":[],\"alloc_sites\":[],\"alloc_complete\":true,\"trap_sites\":[],\"ownership\":[],\"recursion\":\"none\",\"loops\":[],\"specializations\":0,\"parallel\":[],\"truncated\":{{}}}}\n"
        );
        files.put("nodes.jsonl", node.into_bytes());
        files.put("edges.jsonl", Vec::new());
        files.put("tests.jsonl", Vec::new());
        files.put("diag.jsonl", Vec::new());
        files.put("facts/Main.jsonl", fact.into_bytes());
        // Vary the set of auxiliary files across revisions to exercise additions and deletions.
        if rev % 2 == 0 {
            files.put(
                format!("brief/L2/Main.even{}.md", rev % 4),
                format!("# rev {rev}\n").into_bytes(),
            );
        } else {
            files.put(
                format!("brief/L2/Main.odd{}.md", rev % 4),
                format!("# rev {rev}\n").into_bytes(),
            );
        }
        let digests: BTreeMap<String, String> = files
            .0
            .iter()
            .map(|(path, bytes)| (path.clone(), kg::input::digest(bytes)))
            .collect();
        let manifest = Manifest {
            schema: SCHEMA.into(),
            compiler: compiler(),
            edition: "2028".into(),
            project: "stress".into(),
            version: None,
            complete: true,
            source_hash: format!("{rev:064x}"),
            manifests: None,
            target: None,
            counts: vec![
                ("modules".into(), 1),
                ("nodes".into(), 1),
                ("errors".into(), 0),
                ("warnings".into(), 0),
            ],
            modules: vec![ModuleEntry {
                name: "Main".into(),
                key: "Main".into(),
                origin: "project".into(),
                path: "Main.tz".into(),
                source: format!("{rev:064x}"),
                declarations: Some(String::new()),
            }],
            files: digests,
        };
        files.put(MANIFEST, manifest.render().into_bytes());
        files
    };

    publish(&dir, &make_revision(0), "stamp-stress").unwrap();
    let done = Arc::new(AtomicBool::new(false));

    std::thread::scope(|scope| {
        let mut writers = Vec::new();
        for tid in 0..6 {
            let dir = &dir;
            let make_revision = &make_revision;
            writers.push(scope.spawn(move || {
                for step in 0..10 {
                    let rev = tid * 100 + step + 1;
                    let files = make_revision(rev);
                    publish(dir, &files, "stamp-stress")
                        .unwrap_or_else(|err| panic!("writer {tid} step {step} failed: {err:?}"));
                }
            }));
        }
        let mut readers = Vec::new();
        for _ in 0..2 {
            let dir = &dir;
            let done = Arc::clone(&done);
            readers.push(scope.spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    match KgData::open(dir) {
                        Ok(data) => {
                            let _ = data.read_all();
                        }
                        Err(Freshness::Replaced | Freshness::Missing | Freshness::Broken(_)) => {}
                        Err(other) => {
                            panic!("unexpected reader error under concurrent publish: {other:?}")
                        }
                    }
                }
            }));
        }
        let writer_results: Vec<_> = writers.into_iter().map(|writer| writer.join()).collect();
        done.store(true, Ordering::Release);
        let reader_results: Vec<_> = readers.into_iter().map(|reader| reader.join()).collect();
        for result in writer_results {
            if let Err(payload) = result {
                std::panic::resume_unwind(payload);
            }
        }
        for result in reader_results {
            if let Err(payload) = result {
                std::panic::resume_unwind(payload);
            }
        }
    });

    let final_data = KgData::open(&dir).expect("final KG must be openable");
    final_data
        .read_all()
        .expect("final KG must verify all listed files");
    let marker = std::fs::read_to_string(dir.join(MARKER)).unwrap();
    assert!(marker.starts_with("generated by tsuzuri kg\n"));
    assert!(
        !marker.contains("state updating"),
        "final marker left in updating state: {marker}"
    );
    let parent_leftovers: Vec<_> = std::fs::read_dir(&scratch)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tsuzuri-"))
        .collect();
    assert!(parent_leftovers.is_empty(), "{parent_leftovers:?}");
    let dir_leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tsuzuri-tmp-"))
        .collect();
    assert!(dir_leftovers.is_empty(), "{dir_leftovers:?}");

    let _ = std::fs::remove_dir_all(&scratch);
}

/// GA12: Windows refuses to rename a directory while a file below it is open, even one opened
/// with `FILE_SHARE_DELETE` like a reader's (`ERROR_ACCESS_DENIED`), or while the directory itself
/// is open without `FILE_SHARE_DELETE` (`ERROR_SHARING_VIOLATION`). A publish that replaces the
/// directory retries both for a bounded time: a handle that stays open for the whole call (the
/// rename cannot tell it from a missing permission) ends in `E2001` and leaves the published graph
/// in place. The handle is closed only after `publish_with` returns, so the retry can end only at
/// its limit: the call returns (a retry without a bound would never return), and not before a
/// second has passed (the old retry gave up after about 15 ms and did not retry
/// `ERROR_SHARING_VIOLATION`). A slow machine can only make the call take longer.
#[cfg(windows)]
#[test]
fn publish_reports_a_directory_rename_that_stays_denied() {
    use std::os::windows::fs::OpenOptionsExt;
    use tsuzuri::kg::write::{Files, MARKER, publish, publish_with};

    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    fn denied(name: &str, hold: impl Fn(&Path) -> std::fs::File) {
        let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "kg-publish-denied-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let dir = scratch.join("kg");
        let revision = |nodes: &str| {
            let mut files = Files::default();
            files.put("nodes.jsonl", nodes.as_bytes().to_vec());
            files
        };
        publish(&dir, &revision("{\"rev\":0}\n"), "stamp-denied").unwrap();
        let marker = std::fs::read_to_string(dir.join(MARKER)).unwrap();

        // `reuse = false` skips the in-place update, which replaces files and never renames `dir`.
        let held = hold(&dir);
        let started = std::time::Instant::now();
        let result = publish_with(&dir, &revision("{\"rev\":1}\n"), "stamp-denied", false);
        let elapsed = started.elapsed();
        drop(held);
        let error = result.expect_err(name);
        assert_eq!(error.code, "E2001", "{name}: {}", error.message);
        assert!(
            error.message.contains("cannot replace"),
            "{name}: {}",
            error.message
        );
        assert!(
            elapsed >= std::time::Duration::from_secs(1),
            "{name}: the rename was given up after {elapsed:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(MARKER)).unwrap(),
            marker,
            "{name}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("nodes.jsonl")).unwrap(),
            "{\"rev\":0}\n",
            "{name}"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&scratch)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".tsuzuri-"))
            .collect();
        assert!(leftovers.is_empty(), "{name}: {leftovers:?}");

        // Once the handle is closed, the same publish replaces the directory.
        publish_with(&dir, &revision("{\"rev\":1}\n"), "stamp-denied", false).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("nodes.jsonl")).unwrap(),
            "{\"rev\":1}\n",
            "{name}"
        );

        let _ = std::fs::remove_dir_all(&scratch);
    }

    // ERROR_ACCESS_DENIED: a file below the directory, opened the way a reader opens it.
    denied("file", |dir| {
        std::fs::File::open(dir.join("nodes.jsonl")).unwrap()
    });
    // ERROR_SHARING_VIOLATION: the directory itself, opened without FILE_SHARE_DELETE.
    denied("directory", |dir| {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)
            .unwrap()
    });
}

#[cfg(unix)]
#[test]
fn pb35_in_place_publish_refuses_symlinked_facts_directory_and_falls_back_cleanly() {
    use std::collections::BTreeMap;
    use tsuzuri::kg::manifest::{Manifest, SCHEMA, compiler};
    use tsuzuri::kg::write::{Files, MANIFEST, publish};

    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "kg-publish-symlink-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&scratch);
    let outside = scratch.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let sentinel = outside.join("Old.jsonl");
    std::fs::write(&sentinel, "do-not-touch").unwrap();

    let make_files = |fact_path: &str, body: &str| -> Files {
        let mut files = Files::default();
        files.put("nodes.jsonl", Vec::new());
        files.put("edges.jsonl", Vec::new());
        files.put("tests.jsonl", Vec::new());
        files.put("diag.jsonl", Vec::new());
        files.put(fact_path, body.as_bytes().to_vec());
        let digests: BTreeMap<String, String> = files
            .0
            .iter()
            .map(|(path, bytes)| (path.clone(), kg::input::digest(bytes)))
            .collect();
        let manifest = Manifest {
            schema: SCHEMA.into(),
            compiler: compiler(),
            edition: "2028".into(),
            project: "symlink-test".into(),
            version: None,
            complete: true,
            source_hash: kg::input::digest(body.as_bytes()),
            manifests: None,
            target: None,
            counts: Vec::new(),
            modules: Vec::new(),
            files: digests,
        };
        files.put(MANIFEST, manifest.render().into_bytes());
        files
    };

    let dir = scratch.join("kg");
    let v1 = make_files("facts/Old.jsonl", "{\"id\":\"v1\"}\n");
    let v2 = make_files("facts/New.jsonl", "{\"id\":\"v2\"}\n");
    publish(&dir, &v1, "stamp-symlink").unwrap();

    let facts_dir = dir.join("facts");
    assert!(facts_dir.is_dir());
    std::fs::remove_dir_all(&facts_dir).unwrap();
    std::os::unix::fs::symlink(&outside, &facts_dir).unwrap();

    // Incremental publish must detect the symlinked `facts/` directory, refuse to delete
    // `outside/Old.jsonl` or write `outside/New.jsonl`, and fall back to atomic staged swap.
    publish(&dir, &v2, "stamp-symlink").unwrap();
    assert_eq!(std::fs::read_to_string(&sentinel).unwrap(), "do-not-touch");
    assert!(
        !outside.join("New.jsonl").exists(),
        "must not write through symlinked facts/ outside KG"
    );
    let facts_meta = std::fs::symlink_metadata(&facts_dir).unwrap();
    assert!(facts_meta.is_dir() && !facts_meta.file_type().is_symlink());
    assert!(facts_dir.join("New.jsonl").is_file());

    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn layout_pm28_reports_byte_range_niche_and_tag_in_padding() {
    let model = one(r#"
record Flagged { flag: bool, x: i32 }
union MultiNullary = | A | B | C | D of Flagged
union OnePassTrans = | OpDead | OpStep of i64 * i32u
let a: MultiNullary = D (Flagged { flag: true, x: 1i32 })
let b: OnePassTrans = OpStep (1, 2i32u)
0
"#);
    let layouts = rows(&text(|o| model.write_layout("Main", o)));
    let find = |ty: &str| {
        layouts
            .iter()
            .find(|row| row["type"] == ty)
            .unwrap_or_else(|| panic!("missing layout row {ty}: {layouts:?}"))
    };
    let mn = find("Main.MultiNullary");
    assert_eq!(mn["layout"], "niche");
    assert_eq!(mn["niche"], "byte_range");
    assert_eq!(mn["size"], serde_json::json!([8, 8]));
    let op = find("Main.OnePassTrans");
    assert_eq!(op["layout"], "tag_in_padding");
    assert_eq!(op["niche"], serde_json::Value::Null);
    assert_eq!(op["size"], serde_json::json!([16, 16]));
}

#[test]
fn gb62_uses_type_records_do_body_let_annotation() {
    let scratch = std::env::temp_dir().join(format!("tsuzuri-kg-gb62-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let lib = scratch.join("lib");
    let shop = scratch.join("shop");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(&shop).unwrap();
    std::fs::write(
        lib.join("Tsuzuri.toml"),
        "[package]\nname = \"lib\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        lib.join("Store.tz"),
        "namespace Lib\nrecord Item { price: i64 }\ndef make :: i64 -> Item = \\n -> Item { price: n }\n",
    )
    .unwrap();
    std::fs::write(
        shop.join("Tsuzuri.toml"),
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n[dependencies]\nlib = { path = \"../lib\" }\n",
    )
    .unwrap();
    std::fs::write(
        shop.join("Main.tz"),
        "def main :: unit -> i32 = \\() ->\n    let item: Lib::Store.Item = Lib::Store.make 7\n    do! IO.puts item.price\n    0\n",
    )
    .unwrap();
    let project = tsuzuri::driver::Project::load(&shop).unwrap();
    let model = kg::collect(&project).unwrap();
    let edges = rows(&text(|o| model.write_edges(o)));
    let uses_item: Vec<_> = edges
        .iter()
        .filter(|edge| {
            edge["rel"] == "uses_type"
                && edge["from"] == "Shop::Main.main"
                && edge["to"] == "Lib::Store.Item"
        })
        .collect();
    assert_eq!(uses_item.len(), 1, "{edges:?}");
    let _ = std::fs::remove_dir_all(&scratch);
}

fn write_gc88_project(root: &std::path::Path, extra_size_record: bool) {
    std::fs::create_dir_all(root).unwrap();
    let files: &[(&str, &str)] = &[
        (
            "Tsuzuri.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\n",
        ),
        ("Main.tz", "def main :: unit -> i32 = \\() -> 0\n"),
        (
            "Calc.tz",
            "\
def plus :: i64 -> i64 -> i64 = \\a b -> a + b

def same :: i64 -> i64 -> bool = \\a b -> a == b

def bye :: i64 -> unit = \\n -> assert (n == 1)

def double :: i64 -> i64 = \\n -> n * 2
",
        ),
        ("Side.tz", "def sides :: i64 -> i64 = \\n -> n * 4\n"),
        (
            "Money.tz",
            "\
record Money { n: i64 }

instance Add<Money> { fn add a b = Money { n: Calc.plus a.n b.n } }

instance Eq<Money> {
    fn eq a b = Calc.same a.n b.n
    fn ne a b = not (Calc.same a.n b.n)
}

instance Drop<Money> { fn drop _m = Calc.bye 1 }
",
        ),
        (
            "Shape.tt",
            "\
class Shape<'a> {
    def edge :: ref 'a -> i64
    def twice :: ref 'a -> i64 = \\s -> Calc.double (Shape.edge s)
}
",
        ),
        (
            "Sq.tz",
            "\
record Sq { side: i64 }

instance Shape<Sq> { fn edge s = Side.sides s.side }

def make :: unit -> dyn Shape = \\() -> Dyn.of (Sq { side: 3 })
",
        ),
        (
            "Point.tz",
            "record Point { x: i64 }\n\ndef size :: Point -> i64 = \\p -> p.x\n",
        ),
        (
            "Next.tz",
            "def next :: 'T -> i64\n    @'T : #size = \\v -> 'T.size v + 1\n",
        ),
        (
            "T.tz",
            "\
test \"operator\" =
    let m = Money { n: 1 } + Money { n: 2 }
    assert (m.n == 3)

test \"tuple\" = assert ((Money { n: 1 }, 5) == (Money { n: 1 }, 5))

test \"maybe\" = assert (Some (Money { n: 1 }) == Some (Money { n: 1 }))

test \"default\" = assert (Shape.twice (ref Sq { side: 3 }) == 24)

test \"member\" = assert (Next.next (Point { x: 3 }) == 4)

test \"dyn\" =
    let d = Sq.make ()
    assert (Shape.edge d == 12)
",
        ),
    ];
    for (name, body) in files {
        std::fs::write(root.join(name), body).unwrap();
    }
    if extra_size_record {
        std::fs::write(
            root.join("Other.tz"),
            "record Other { x: i64 }\n\ndef size :: Other -> i64 = \\o -> o.x\n",
        )
        .unwrap();
    }
}

#[test]
fn gc88_calls_and_tested_by_cover_implicit_paths_and_keep_member_precision() {
    let scratch = std::env::temp_dir().join(format!("tsuzuri-kg-gc88-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    write_gc88_project(&scratch, true);
    let project = tsuzuri::driver::Project::load(&scratch).unwrap();
    let model = kg::collect(&project).unwrap();
    let edges = rows(&text(|o| model.write_edges(o)));

    let calls_from = |from: &str| -> std::collections::BTreeSet<String> {
        edges
            .iter()
            .filter(|e| e["rel"] == "calls" && e["from"] == from)
            .map(|e| e["to"].as_str().unwrap().to_owned())
            .collect()
    };
    let next_calls = calls_from("P::Next.next");
    assert!(next_calls.contains("P::Point.size"), "{next_calls:?}");
    assert!(next_calls.contains("P::Other.size"), "{next_calls:?}");
    let twice_calls = calls_from("P::Shape.Shape.twice");
    assert!(twice_calls.contains("P::Calc.double"), "{twice_calls:?}");
    assert!(
        twice_calls.contains("P::Shape.Shape.edge"),
        "{twice_calls:?}"
    );
    // Operators, Eq, and Drop remain excluded from `calls` (G26 D7).
    let op_calls = calls_from("test:P::T.operator");
    assert!(
        !op_calls.iter().any(|to| to.contains("Money")),
        "{op_calls:?}"
    );

    let tests_for = |from: &str| -> Vec<String> {
        let mut found: Vec<String> = edges
            .iter()
            .filter(|e| e["rel"] == "tested_by" && e["from"] == from)
            .map(|e| e["to"].as_str().unwrap().to_owned())
            .collect();
        found.sort();
        found
    };
    for (id, expected) in [
        ("P::Calc.plus", &["test:P::T.operator"][..]),
        ("P::Calc.same", &["test:P::T.maybe", "test:P::T.tuple"][..]),
        (
            "P::Calc.bye",
            &["test:P::T.maybe", "test:P::T.operator", "test:P::T.tuple"][..],
        ),
        (
            "P::Calc.double",
            &["test:P::T.default", "test:P::T.dyn"][..],
        ),
        (
            "P::Shape.Shape.twice",
            &["test:P::T.default", "test:P::T.dyn"][..],
        ),
        ("P::Side.sides", &["test:P::T.default", "test:P::T.dyn"][..]),
        ("P::Point.size", &["test:P::T.member"][..]),
        ("P::Other.size", &[][..]),
    ] {
        assert_eq!(tests_for(id), expected, "{id}");
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn gb60_return_drop_span_is_point_at_end_and_preserves_early_return_and_break_loop() {
    let source = "\
def look :: ref string -> i64 = \\s -> s.length

def tail :: unit -> i64 = \\() ->
    let s = \"a\" + \"b\"
    return look s

def early :: i64 -> i64 = \\k ->
    let s = \"a\" + \"b\"
    if k > 0 then
        return look s
    look s

def loop_break :: unit -> i64 = \\() ->
    let mut n = 0
    while true do
        let s = \"a\" + \"b\"
        n = n + look s
        break
    n
";
    let model = one(source);
    let facts = rows(&text(|o| model.write_facts("Main", o)));
    let events_of = |id: &str| -> Vec<serde_json::Value> {
        let row = facts
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("missing facts for {id}: {facts:?}"));
        let mut events: Vec<serde_json::Value> = row["ownership"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| !e["var"].as_str().unwrap_or("").starts_with('$'))
            .cloned()
            .collect();
        events.sort_by_key(|e| {
            (
                e["span"]["line"].as_u64().unwrap(),
                e["span"]["column"].as_u64().unwrap(),
            )
        });
        events
    };
    let kinds = |events: &[serde_json::Value]| -> Vec<String> {
        events
            .iter()
            .map(|e| e["event"].as_str().unwrap().to_owned())
            .collect()
    };

    let tail = events_of("Main.tail");
    assert_eq!(kinds(&tail), ["borrow", "drop"], "{tail:?}");
    assert_eq!(tail[1]["span"]["start"], tail[1]["span"]["end"], "{tail:?}");

    let early = events_of("Main.early");
    assert_eq!(
        kinds(&early),
        ["borrow", "drop", "borrow", "drop"],
        "{early:?}"
    );

    let loop_break = events_of("Main.loop_break");
    assert_eq!(kinds(&loop_break), ["borrow", "drop"], "{loop_break:?}");
}
