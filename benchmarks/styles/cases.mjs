// Paired style benchmark definitions (PX08).
// Each group pairs an imperative reference formulation with functional formulations of the same computation.
// `measures` lists the Wave 7 tickets expected to improve a formulation; an empty list is a control or unassigned.

export const GROUPS = Object.freeze([
  {
    program: "reduce",
    group: "reduce",
    reference: { variant: "imp-for", mode: 1 },
    formulations: [
      { variant: "imp-foreach", mode: 2, measures: [] },
      { variant: "fold", mode: 3, measures: [] },
      { variant: "rec", mode: 4, measures: ["PR69"] },
      { variant: "let-rec", mode: 5, measures: ["PR69"] },
      { variant: "user-fold-rec", mode: 6, measures: ["PR69"] },
      { variant: "user-fold-loop", mode: 7, measures: [] },
      { variant: "pipeline-fold", mode: 8, measures: [] },
      { variant: "pipeline-sum", mode: 9, measures: ["PR71"] },
      { variant: "let-callbacks", mode: 10, measures: ["PR70"] },
      { variant: "compose", mode: 11, measures: ["PR70"] },
      { variant: "iter-slice-fold", mode: 12, measures: [] },
      { variant: "range-fold", mode: 13, measures: [] },
      { variant: "iter-chain", mode: 14, measures: ["PR71"] },
      { variant: "iter-slice-chain", mode: 15, measures: ["PR71"] },
    ],
  },
  {
    program: "arrays",
    group: "dot",
    reference: { variant: "imp-dot", mode: 1 },
    formulations: [
      { variant: "fold2", mode: 2, measures: [] },
      { variant: "map2-sum", mode: 3, measures: ["PR71"] },
      { variant: "zip-fold", mode: 4, measures: ["PR71"] },
      { variant: "let-rec", mode: 5, measures: [] },
    ],
  },
  {
    program: "arrays",
    group: "build",
    reference: { variant: "imp-build", mode: 10 },
    formulations: [
      { variant: "mapi", mode: 11, measures: [] },
      { variant: "init", mode: 12, measures: [] },
      { variant: "map-mapi", mode: 13, measures: ["PR71"] },
    ],
  },
  {
    program: "arrays",
    group: "filter-build",
    reference: { variant: "imp-filter", mode: 20 },
    formulations: [
      { variant: "filter-map", mode: 21, measures: ["PR71"] },
      { variant: "choose", mode: 22, measures: [] },
    ],
  },
  {
    program: "arrays",
    group: "scan",
    reference: { variant: "imp-scan", mode: 30 },
    formulations: [{ variant: "scan", mode: 31, measures: ["PR71"] }],
  },
  {
    program: "arrays",
    group: "count",
    reference: { variant: "imp-count", mode: 40 },
    formulations: [{ variant: "map-count", mode: 41, measures: ["PR71"] }],
  },
  {
    program: "arrays",
    group: "max",
    reference: { variant: "imp-max", mode: 50 },
    formulations: [
      { variant: "map-max", mode: 51, measures: ["PR71"] },
      { variant: "map-fold-max", mode: 52, measures: [] },
    ],
  },
  {
    program: "option",
    group: "option-chain",
    reference: { variant: "imp-opt", mode: 1 },
    formulations: [
      { variant: "maybe-match", mode: 2, measures: ["PR67"] },
      { variant: "maybe-bind", mode: 3, measures: ["PR67", "PR70"] },
      { variant: "maybe-ce", mode: 4, measures: ["PR67", "PR70"] },
      { variant: "user-bind", mode: 5, measures: ["PR67", "PR70"] },
      { variant: "user-map-bind", mode: 6, measures: ["PR67", "PR70"] },
    ],
  },
  {
    program: "option",
    group: "closures",
    reference: { variant: "imp-affine", mode: 10 },
    formulations: [
      { variant: "capture", mode: 11, measures: [] },
      { variant: "partial", mode: 12, measures: [] },
      { variant: "returned", mode: 13, measures: [] },
      { variant: "passed", mode: 14, measures: [] },
      { variant: "record-fn", mode: 15, measures: [] },
      { variant: "compose", mode: 16, measures: ["PR70"] },
    ],
  },
  {
    program: "state",
    group: "stats",
    reference: { variant: "imp-stats", mode: 1 },
    formulations: [
      { variant: "record-literal", mode: 2, measures: [] },
      { variant: "record-with", mode: 3, measures: [] },
      { variant: "tuple", mode: 4, measures: [] },
    ],
  },
  {
    program: "state",
    group: "wide",
    reference: { variant: "imp-wide", mode: 10 },
    formulations: [
      { variant: "record-literal", mode: 11, measures: [] },
      { variant: "let-rec", mode: 12, measures: [] },
    ],
  },
  {
    program: "state",
    group: "sum-recursion",
    reference: { variant: "imp-sum", mode: 20 },
    formulations: [
      { variant: "nontail", mode: 21, measures: [] },
      { variant: "divide-conquer", mode: 22, measures: [] },
    ],
  },
  {
    program: "state",
    group: "machine",
    reference: { variant: "imp-machine", mode: 30 },
    formulations: [{ variant: "mutual-tail", mode: 31, measures: [] }],
  },
  {
    program: "state",
    group: "dispatch",
    reference: { variant: "imp-dispatch", mode: 40 },
    formulations: [{ variant: "rec", mode: 41, measures: ["PR69"] }],
  },
  {
    program: "collections",
    group: "list-reduce",
    reference: { variant: "imp-list", mode: 1 },
    formulations: [
      { variant: "fold", mode: 2, measures: [] },
      { variant: "pipeline", mode: 3, measures: ["PR71"] },
    ],
  },
  {
    program: "collections",
    group: "bsearch",
    reference: { variant: "imp-probe", mode: 10 },
    formulations: [{ variant: "rec", mode: 11, measures: [] }],
  },
  {
    program: "collections",
    group: "class-generic",
    reference: { variant: "imp-area", mode: 20 },
    formulations: [{ variant: "class-foldr", mode: 21, measures: [] }],
  },
  {
    program: "collections",
    group: "grid",
    reference: { variant: "imp-grid", mode: 30 },
    formulations: [{ variant: "mapir-mapi-sum", mode: 31, measures: ["PR71"] }],
  },
  {
    program: "builders",
    group: "state-builder",
    reference: { variant: "imp-state", mode: 1 },
    formulations: [
      { variant: "direct", mode: 2, measures: [] },
      { variant: "state-ce", mode: 3, measures: ["PR70"] },
    ],
  },
  {
    program: "builders",
    group: "option-builder",
    reference: { variant: "imp-opt", mode: 12 },
    formulations: [
      { variant: "std-ce", mode: 10, measures: ["PR67", "PR70"] },
      { variant: "user-ce", mode: 11, measures: ["PR70"] },
    ],
  },
  {
    program: "builders",
    group: "seq",
    reference: { variant: "imp-sum", mode: 20 },
    formulations: [{ variant: "seq-map-filter", mode: 21, measures: ["PR71"] }],
  },
  {
    program: "list-map",
    group: "list-map",
    reference: { variant: "imp-for", mode: 1 },
    formulations: [
      { variant: "map-fold", mode: 2, measures: ["PR71"] },
      { variant: "mapi-fold", mode: 3, measures: ["PR71"] },
      { variant: "fold", mode: 4, measures: [] },
    ],
  },
  {
    program: "list-scaling",
    group: "list-scaling",
    reference: { variant: "imp-for", mode: 1 },
    formulations: [
      { variant: "pattern", mode: 2, measures: ["PR68"], maxN: 32_000 },
      { variant: "tail", mode: 3, measures: [] },
      { variant: "ref-pattern", mode: 4, measures: ["PR69"] },
      { variant: "fold", mode: 5, measures: [] },
    ],
  },
  {
    program: "budget",
    group: "budget-first",
    reference: { variant: "imp", mode: 1 },
    formulations: [{ variant: "first", mode: 2, measures: [] }],
  },
  {
    program: "budget",
    group: "budget-last",
    reference: { variant: "imp", mode: 3 },
    formulations: [{ variant: "last", mode: 4, measures: ["PR73"] }],
  },
  {
    program: "budget",
    group: "budget-deep",
    reference: { variant: "imp", mode: 3 },
    formulations: [{ variant: "last", mode: 4, measures: ["PR73"] }],
  },
]);

// Run sizes for one group at `opt` ("O3" or "O0") and `quick` (boolean). Returns an array of `{ n, reps, visits }`,
// or an empty array when the group is skipped in quick mode.
export function groupSizes(group, opt, quick) {
  if (group === "list-scaling") {
    const lengths = quick ? [100, 200, 400] : [8_000, 16_000, 32_000, 1_000_000];
    return lengths.map((n) => ({ n, reps: null, visits: n }));
  }
  if (group === "budget-first" || group === "budget-last") {
    if (quick) return [{ n: 1_000, reps: 2, visits: 2_000 }];
    return [{ n: 100_000, reps: 100, visits: 10_000_000 }];
  }
  if (group === "budget-deep") {
    if (quick) return [];
    return [{ n: 1_000_000, reps: 1, visits: 1_000_000 }];
  }
  const n = quick ? 1_000 : 1_000_000;
  const reps = quick ? 2 : opt === "O3" ? 20 : 5;
  const visits = group === "bsearch" ? 200_000 * reps : n * reps;
  return [{ n, reps, visits }];
}

export function budgetKernels(quick) {
  return quick ? 40 : 1_100;
}

// The source of the generated program `budget`: `kernels` functions that each pass a lambda of their own to one
// recursive higher-order fold, so that each asks for a callback specialisation of its own.
export function budgetSource(kernels) {
  const lines = [
    "// Paired styles (PX08), generated by benchmarks/styles/cases.mjs: more callback specialisations than the budget.",
    `// Usage: budget MODE N REPS (MODE 0 only builds the input; 1 and 2 use the first kernel, 3 and 4 the last of ${kernels}).`,
    "",
    "def mix :: own i64 -> i64 = \\i -> (i ^ (Bits.ushr i 7)) * 6364136223846793005 + 1442695040888963407",
    "",
    "def imp :: own i64 -> ref [i64] -> i64 = \\c xs ->",
    "    let mut total = 0",
    "    for v in xs do",
    "        if (v & 1) == 0 then total = total + v * 3 + c",
    "    total",
    "",
    "def rec my_fold :: own ('s -> i64 -> 's) -> own 's -> own i64 -> ref [i64] -> 's = \\f acc i xs ->",
    "    if i >= xs.length then acc else my_fold f (f acc xs[i]) (i + 1) xs",
    "",
  ];
  for (let k = 0; k < kernels; ++k) {
    lines.push(
      `def k${k} :: ref [i64] -> i64 = \\xs ->`,
      `    my_fold (\\acc v -> if (v & 1) == 0 then acc + v * 3 + ${k} else acc) 0 0 xs`,
      "",
    );
  }
  lines.push("def touch :: ref [i64] -> i64 = \\xs ->", "    let mut total = 0");
  for (let k = 0; k < kernels; ++k) lines.push(`    total = total + k${k} xs`);
  lines.push(
    "    total",
    "",
    "def run :: own i64 -> ref [i64] -> i64 = \\mode xs ->",
    "    match mode with",
    "    | 0 -> 0",
    "    | 1 -> imp 0 xs",
    "    | 2 -> k0 xs",
    `    | 3 -> imp ${kernels - 1} xs`,
    `    | 4 -> k${kernels - 1} xs`,
    "    | _ -> -1",
    "",
    "def main :: unit -> i32 = \\() ->",
    "    let! args_res = Env.args ()",
    "    match args_res with",
    "    | Result.Error _ -> 2",
    "    | Result.Ok args ->",
    "        let m: Maybe<i64> = Parse.parse (ref args[0])",
    "        let n: Maybe<i64> = Parse.parse (ref args[1])",
    "        let r: Maybe<i64> = Parse.parse (ref args[2])",
    "        let mode = Maybe.get m",
    "        let count = Maybe.get n",
    "        let reps = Maybe.get r",
    "        let xs = new [i64](count, \\i -> mix i)",
    "        let one = new [i64](1, \\i -> mix i)",
    "        let mut total = touch (ref one)",
    "        for _ in 0 ..< reps do total = total + run mode (ref xs)",
    "        do! IO.puts total",
    "        0",
  );
  return `${lines.join("\n")}\n`;
}
