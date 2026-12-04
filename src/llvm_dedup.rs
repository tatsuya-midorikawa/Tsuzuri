//! Identical generated functions of one module (PB15). The codegen units of a `-O0` build merge them while they are
//! renamed (`plan`); a build that hands Clang one module at `-O1` and above kept every copy, and Clang optimized each.
//!
//! - A candidate is an `internal` or `private` function whose name holds a serial number (`tz.fn.$lambda.10`,
//!   `tz.fn.Map.put.$mono.3`, `tz.fn.$builtin.Vec.push.7`, `tz.specialized.4`, and their `tz.apply.`/`tz.env.`
//!   helpers). A function that the user named, a public wrapper, and a function whose address the host receives
//!   (`tz.callback.`, `tz.objc.`) are never merged.
//! - Two candidates are the same function when their names are equal but for the serial numbers, as the units name
//!   them (`without_serials`), and their texts are equal once every name is the canonical one: their own name, the
//!   names of the functions they call (callees first, a strongly connected component as a whole), the constants
//!   without a significant address by content, and the attribute groups and metadata nodes by content
//!   (`Builder::hash_text`, as the units compare them). Nothing in the language can tell such functions apart: a
//!   function value cannot be compared. The name is a part of it so that a trap backtrace, which prints
//!   `Set.locate` for `tz.fn.Set.locate.$mono.3`, never names a function of another name.
//! - The copy that is seen first stays where it is, the definitions of the others are removed, and every reference
//!   to them names the one that stays. An adapter `tz.apply.<symbol>.<index>` keeps the name of the function
//!   `tz.fn.<symbol>` that it calls, which is how the debugger finds the function of a function value.
//!
//! A text without two equal candidates is returned as it is (`None`), and so is a text that `parse` does not know.

use std::collections::hash_map::Entry;
use std::ops::ControlFlow;

use super::{
    Builder, Class, FastMap, FastSet, Function, Hashing, Naming, Parsed, Symbol, adapter_function,
    classify, function_edges, parse, push_name, scan, strongly_connected, without_serials,
};
use crate::cache::Sha256;

/// The functions whose address a host may keep and compare (D2).
const HOST_ADDRESSED: [&str; 3] = ["tz.callback.", "tz.objc.", "tz.com."];

fn candidate(function: &Function<'_>, modules: &FastSet<&str>) -> bool {
    function.linkage.local
        && !HOST_ADDRESSED
            .iter()
            .any(|prefix| function.name.starts_with(prefix))
        && classify(function.name, modules) == Naming::Unstable
}

/// A 64-bit key of the words it is given. Every bit of a word reaches the whole key before the next word is added:
/// in the hash of the tables (`Fx`), a difference in the last byte of one word and one in the first byte of the next
/// cancel often, and lambdas that differ in one constant met in one key.
#[derive(Clone, Copy, Default)]
struct Key(u64);

impl Key {
    fn word(&mut self, word: u64) {
        let mixed = (self.0 ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = mixed ^ (mixed >> 32);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        let mut words = bytes.chunks_exact(8);
        for word in &mut words {
            self.word(u64::from_le_bytes(
                word.try_into().expect("a chunk of 8 bytes"),
            ));
        }
        let rest = words.remainder();
        let mut last = [0u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        // The length of the rest is in the byte that the rest cannot reach.
        self.word(u64::from_le_bytes(last) | ((rest.len() as u64) << 56));
    }
}

/// A hash of `text` without the names that two copies of one function spell differently (symbols, attribute
/// groups, metadata nodes), from `seed`: equal for equal functions, and cheap enough to read every candidate with.
fn skeleton(seed: u64, text: &str) -> u64 {
    let bytes = text.as_bytes();
    let mut key = Key(seed);
    let mut last = 0;
    scan(text, |token| {
        if token.class != Class::Local {
            key.bytes(&bytes[last..token.start]);
            last = token.end;
        }
    });
    key.bytes(&bytes[last..]);
    key.0
}

/// A hash of the functions that `function` names, in the order of its text, from `seed`: itself, a function that
/// may be equal to another one by the skeleton they share (`skeletons`), and any other function by its name. Equal
/// functions name equal functions, so it is equal for them; an adapter of a function that has no equal is alone.
fn callees(
    parsed: &Parsed<'_>,
    function: &Function<'_>,
    seed: u64,
    skeletons: &FastMap<usize, u64>,
) -> u64 {
    let mut key = Key(seed);
    scan(function.text, |token| {
        if token.class != Class::Symbol {
            return;
        }
        let Some(&Symbol::Function(id)) = parsed.symbols.get(token.name) else {
            return;
        };
        if token.name == function.name {
            key.word(1);
        } else if let Some(&skeleton) = skeletons.get(&id) {
            key.word(2);
            key.word(skeleton);
        } else {
            key.word(3);
            key.bytes(token.name.as_bytes());
        }
    });
    key.0
}

/// The entries of `ids` whose key another entry has too, with their keys.
fn shared(ids: &[usize], keys: &[u64]) -> (Vec<usize>, Vec<u64>) {
    let mut copies: FastMap<u64, u32> = FastMap::default();
    for &key in keys {
        *copies.entry(key).or_default() += 1;
    }
    ids.iter()
        .zip(keys)
        .filter(|&(_, key)| copies[key] > 1)
        .map(|(&id, &key)| (id, key))
        .unzip()
}

/// `produce` for every index, on the workers of the build.
fn in_order<T: Send + Clone + Default>(
    count: usize,
    produce: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let workers = if count < 64 {
        1
    } else {
        crate::parallel::active().workers(count, 16)
    };
    let mut items = vec![T::default(); count];
    crate::parallel::ordered_for_each(count, workers, 32, None, produce, |index, item| {
        items[index] = item.get();
        ControlFlow::Continue(())
    });
    items
}

/// Writes `text` with the names of `names` replaced.
fn rename(text: &str, names: &FastMap<&str, &str>, out: &mut String) {
    let mut last = 0;
    scan(text, |token| {
        if token.class == Class::Symbol
            && let Some(name) = names.get(token.name)
        {
            out.push_str(&text[last..token.start]);
            push_name(out, '@', name);
            last = token.end;
        }
    });
    out.push_str(&text[last..]);
}

/// `ir` with one definition for the generated functions that are equal, or `None` when it has no two such
/// functions (the text is then the output, byte for byte). The result depends on `ir` alone.
pub fn deduplicate_generated_functions(ir: &str) -> Option<String> {
    let parsed = parse(ir).ok()?;
    let count = parsed.functions.len();
    let modules = FastSet::default();
    // The candidates that may have an equal, by three keys that equal functions share, each read only for the
    // candidates that the one before left: the name without serial numbers, the text without names, and the
    // functions that the text names. A program without equal generated functions pays for these alone.
    let names = in_order(count, |id| {
        let function = &parsed.functions[id];
        candidate(function, &modules).then(|| {
            let mut key = Key::default();
            key.bytes(without_serials(function.name).as_bytes());
            key.0
        })
    });
    let (candidates, names): (Vec<usize>, Vec<u64>) = names
        .iter()
        .enumerate()
        .filter_map(|(id, name)| name.map(|name| (id, name)))
        .unzip();
    let (named, names) = shared(&candidates, &names);
    let skeletons = in_order(named.len(), |index| {
        skeleton(names[index], parsed.functions[named[index]].text)
    });
    let (shaped, skeletons) = shared(&named, &skeletons);
    let classes: FastMap<usize, u64> = shaped
        .iter()
        .copied()
        .zip(skeletons.iter().copied())
        .collect();
    let refined = in_order(shaped.len(), |index| {
        callees(
            &parsed,
            &parsed.functions[shaped[index]],
            skeletons[index],
            &classes,
        )
    });
    let (compared, _) = shared(&shaped, &refined);
    if compared.is_empty() {
        return None;
    }
    let nodes: FastMap<usize, usize> = compared
        .iter()
        .enumerate()
        .map(|(node, &id)| (id, node))
        .collect();
    let edges = in_order(compared.len(), |node| {
        function_edges(&parsed, parsed.functions[compared[node]].text, &nodes)
    });

    // The function that defines each function, and the name that a hash text gives a merged function: the name of
    // the one that stays.
    let mut canonical: Vec<usize> = (0..count).collect();
    let mut renamed: Vec<Option<String>> = vec![None; count];
    let mut first: FastMap<[u8; 32], Vec<usize>> = FastMap::default();
    for component in strongly_connected(&edges) {
        let members: Vec<usize> = component.iter().map(|&node| compared[node]).collect();
        let placeholders: Vec<String> = (0..members.len()).map(|n| format!("tz.scc.{n}")).collect();
        let mut hash = Sha256::new();
        for &member in &members {
            let hashing = Hashing {
                members: &members,
                placeholders: &placeholders,
                current: member,
            };
            let text = Builder::new(&parsed, &renamed, Some(hashing), None).hash_text(member);
            hash.update(without_serials(parsed.functions[member].name).as_bytes());
            hash.update(&[0]);
            hash.update(text.as_bytes());
            hash.update(&[0]);
        }
        match first.entry(hash.finalize()) {
            Entry::Occupied(kept) => {
                for (&member, &kept) in members.iter().zip(kept.get()) {
                    canonical[member] = kept;
                    renamed[member] = Some(parsed.functions[kept].name.to_owned());
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(members);
            }
        }
    }
    if canonical.iter().enumerate().all(|(id, &kept)| id == kept) {
        return None;
    }

    // An adapter that stays is named after the function that stays for the one it calls, which is a `tz.fn.`
    // function as the one it replaces is. The adapter of that function, when it has one, is equal to it and was
    // merged into it; any other owner of the name is a text that this pass does not understand, and it is left alone.
    let mut adapters: FastMap<usize, String> = FastMap::default();
    let mut taken: FastSet<String> = FastSet::default();
    for id in 0..count {
        if canonical[id] != id {
            continue;
        }
        let Some((index, _, callee)) = adapter_function(&parsed, parsed.functions[id].name) else {
            continue;
        };
        if canonical[callee] == callee {
            continue;
        }
        let symbol = parsed.functions[canonical[callee]]
            .name
            .strip_prefix("tz.fn.")?;
        let name = format!("tz.apply.{symbol}.{index}");
        match parsed.symbols.get(name.as_str()) {
            None => {}
            Some(&Symbol::Function(owner)) if canonical[owner] == id => {}
            Some(_) => return None,
        }
        if !taken.insert(name.clone()) {
            return None;
        }
        adapters.insert(id, name);
    }
    let final_name = |id: usize| {
        adapters
            .get(&id)
            .map_or(parsed.functions[id].name, String::as_str)
    };
    let mut names: FastMap<&str, &str> = FastMap::default();
    for (function, &kept) in parsed.functions.iter().zip(&canonical) {
        let name = final_name(kept);
        if name != function.name {
            names.insert(function.name, name);
        }
    }

    let mut out = String::with_capacity(ir.len());
    let mut cursor = 0;
    for (id, function) in parsed.functions.iter().enumerate() {
        if canonical[id] == id {
            continue;
        }
        // The functions are in the order of the text, and each is a part of it.
        let start = function.text.as_ptr() as usize - ir.as_ptr() as usize;
        rename(&ir[cursor..start], &names, &mut out);
        cursor = start + function.text.len();
        // The line break of the definition and the empty line that separates it from the next one.
        for _ in 0..2 {
            if ir.as_bytes().get(cursor) == Some(&b'\n') {
                cursor += 1;
            }
        }
    }
    rename(&ir[cursor..], &names, &mut out);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::deduplicate_generated_functions;

    const HEAD: &str = "source_filename = \"tsuzuri\"\n%tz.closure.desc = type { ptr, ptr, ptr }\n\ndeclare void @tz.trap(i32)\n\n";

    /// The names of the functions that `ir` defines, in its order.
    fn defined(ir: &str) -> Vec<&str> {
        ir.lines()
            .filter_map(|line| line.strip_prefix("define "))
            .map(|rest| {
                let start = rest.find('@').expect("a definition has a name") + 1;
                let length = rest[start..]
                    .find('(')
                    .expect("a definition has parameters");
                &rest[start..start + length]
            })
            .collect()
    }

    /// A lambda that reads a literal and loops: the copies differ in their own name, the name of the literal, the
    /// number of the attribute group and the number of the loop's metadata node.
    fn lambda(name: &str, literal: u32, group: u32, node: u32) -> String {
        format!(
            "define internal i64 @tz.fn.$lambda.{name}(i64 %arg0) #{group} {{\nentry:\n  %v0 = load i16, ptr @tz.literal.{literal}\n  %v1 = zext i16 %v0 to i64\n  br label %loop, !llvm.loop !{node}\nloop:\n  %v2 = add i64 %arg0, %v1\n  ret i64 %v2\n}}\n\n"
        )
    }

    fn adapter(symbol: &str, callee: &str) -> String {
        format!(
            "define internal i64 @tz.apply.$lambda.{symbol}.0(ptr %argument, ptr %env, i1 %borrow) #1 {{\nentry:\n  %v0 = load i64, ptr %argument\n  %v1 = call i64 @tz.fn.$lambda.{callee}(i64 %v0)\n  ret i64 %v1\n}}\n\n"
        )
    }

    const TAIL: &str = "attributes #0 = { nounwind }\nattributes #1 = { nounwind }\n!0 = distinct !{!0, !1}\n!1 = !{!\"llvm.loop.mustprogress\"}\n!2 = distinct !{!2, !1}\n";

    #[test]
    fn equal_lambdas_become_one_definition_and_the_adapter_follows_its_function() {
        let globals = |adapter: &str| {
            format!(
                "@tz.literal.1 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n@tz.literal.2 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n@tz.desc.$lambda.2.0 = internal unnamed_addr constant %tz.closure.desc {{ ptr @tz.apply.$lambda.{adapter}.0, ptr null, ptr null }}\n\n"
            )
        };
        let run = |second: &str| {
            format!(
                "define i64 @tz_run(i64 %arg0) {{\nentry:\n  %v0 = call i64 @tz.fn.$lambda.1(i64 %arg0)\n  %v1 = call i64 @tz.fn.$lambda.{second}(i64 %v0)\n  %v2 = load ptr, ptr @tz.desc.$lambda.2.0\n  ret i64 %v1\n}}\n\n"
            )
        };
        let input = [
            HEAD,
            &globals("2"),
            &lambda("1", 1, 0, 0),
            &lambda("2", 2, 1, 2),
            &adapter("2", "2"),
            &run("2"),
            TAIL,
        ]
        .concat();
        // The second lambda is gone, and its adapter, the only one, has the name of the lambda that stays.
        let expected = [
            HEAD,
            &globals("1"),
            &lambda("1", 1, 0, 0),
            &adapter("1", "1"),
            &run("1"),
            TAIL,
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal lambdas");
        assert_eq!(merged, expected);
        assert_eq!(
            deduplicate_generated_functions(&input),
            Some(merged.clone())
        );
        assert_eq!(deduplicate_generated_functions(&merged), None);
    }

    #[test]
    fn a_literal_with_other_content_keeps_the_copies_apart() {
        let input = [
            HEAD,
            "@tz.literal.1 = private unnamed_addr constant [2 x i16] [i16 97, i16 98]\n@tz.literal.2 = private unnamed_addr constant [2 x i16] [i16 97, i16 99]\n\n",
            &lambda("1", 1, 0, 0),
            &lambda("2", 2, 1, 2),
            TAIL,
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
    }

    fn parity(name: &str, serial: u32, other: &str, other_serial: u32, zero: bool) -> String {
        format!(
            "define internal i1 @tz.fn.Main.{name}.$mono.{serial}(i64 %n) {{\nentry:\n  %z = icmp eq i64 %n, 0\n  br i1 %z, label %yes, label %no\nyes:\n  ret i1 {zero}\nno:\n  %m = sub i64 %n, 1\n  %r = call i1 @tz.fn.Main.{other}.$mono.{other_serial}(i64 %m)\n  ret i1 %r\n}}\n\n"
        )
    }

    #[test]
    fn equal_copies_of_mutually_recursive_functions_are_merged_together() {
        let input = [
            HEAD,
            &parity("even", 1, "odd", 2, true),
            &parity("odd", 2, "even", 1, false),
            &parity("even", 3, "odd", 4, true),
            &parity("odd", 4, "even", 3, false),
            "define i1 @tz_check(i64 %n) {\nentry:\n  %a = call i1 @tz.fn.Main.even.$mono.1(i64 %n)\n  %b = call i1 @tz.fn.Main.odd.$mono.4(i64 %n)\n  %c = xor i1 %a, %b\n  ret i1 %c\n}\n",
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal pairs");
        assert_eq!(
            defined(&merged),
            [
                "tz.fn.Main.even.$mono.1",
                "tz.fn.Main.odd.$mono.2",
                "tz_check"
            ]
        );
        assert!(
            merged.contains("%b = call i1 @tz.fn.Main.odd.$mono.2(i64 %n)"),
            "{merged}"
        );
        assert!(
            !merged.contains("$mono.3") && !merged.contains("$mono.4"),
            "{merged}"
        );
    }

    /// Two functions `first` and `second` with one text: `linkage` and `body` are theirs alike.
    fn pair(linkage: &str, first: &str, second: &str) -> String {
        let one = |name: &str| {
            format!(
                "define {linkage}i64 @{name}(i64 %arg0) #0 {{\nentry:\n  %v0 = add i64 %arg0, 1\n  ret i64 %v0\n}}\n\n"
            )
        };
        one(first) + &one(second)
    }

    #[test]
    fn host_addressed_public_and_user_functions_and_other_trap_sites_stay_apart() {
        let trapping = |serial: u32, site: u32| {
            format!(
                "define internal void @tz.fn.$lambda.{serial}() #0 {{\nentry:\n  call void @tz.trap(i32 {site})\n  unreachable\n}}\n\n"
            )
        };
        let grouped = |serial: u32, group: u32| {
            format!(
                "define internal i64 @tz.specialized.{serial}(i64 %arg0) #{group} {{\nentry:\n  ret i64 %arg0\n}}\n\n"
            )
        };
        let input = [
            HEAD,
            // The host may compare the addresses of its callbacks (D2).
            &pair(
                "internal ",
                "tz.callback.Main.step.$mono.5",
                "tz.callback.Main.step.$mono.6",
            ),
            &pair("internal ", "tz.objc.imp.7", "tz.objc.imp.8"),
            // A public symbol, with a serial number or not, is what the host links against.
            &pair("", "tz_alpha", "tz_beta"),
            &pair("", "tz.fn.$lambda.9", "tz.fn.$lambda.10"),
            // The user named these two.
            &pair("internal ", "tz.fn.Main.one", "tz.fn.Main.two"),
            // `--trap-info`: the site of a trap is a part of the text.
            &trapping(11, 3),
            &trapping(12, 4),
            // Equal texts under attribute groups that are not equal.
            &grouped(13, 0),
            &grouped(14, 1),
            "attributes #0 = { nounwind }\nattributes #1 = { nounwind memory(none) }\n",
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
    }

    #[test]
    fn equal_texts_under_other_names_stay_apart() {
        // A trap backtrace prints `Map.locate` and `Set.locate`: neither may stand for the other.
        let input = [
            HEAD,
            &pair(
                "internal ",
                "tz.fn.Map.locate.$mono.1",
                "tz.fn.Set.locate.$mono.2",
            ),
            "attributes #0 = { nounwind }\n",
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
        // The same two texts under one name are one function.
        let input = [
            HEAD,
            &pair(
                "internal ",
                "tz.fn.Map.locate.$mono.1",
                "tz.fn.Map.locate.$mono.2",
            ),
            "attributes #0 = { nounwind }\n",
        ]
        .concat();
        let merged = deduplicate_generated_functions(&input).expect("two equal instances");
        assert_eq!(defined(&merged), ["tz.fn.Map.locate.$mono.1"]);
    }

    #[test]
    fn a_text_that_the_parser_does_not_know_is_left_alone() {
        let input = [
            HEAD,
            "@llvm.used = appending global [1 x ptr] [ptr @tz.fn.$lambda.1]\n\n",
            &pair("internal ", "tz.fn.$lambda.1", "tz.fn.$lambda.2"),
            "attributes #0 = { nounwind }\n",
        ]
        .concat();
        assert_eq!(deduplicate_generated_functions(&input), None);
    }
}
