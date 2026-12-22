# Development policy

Tsuzuri aims for maximum practical performance as well as safety and clarity.
This applies to the compiler, runtime, builtins, and every future standard-library API.
`docs/architecture.md` and `docs/language.md` define the contracts: read the sections you change (see Working agreement).

- Prefer typed LLVM operations and intrinsics over generic software dispatch when
  they preserve the language semantics. Equivalent builtin and operator forms
  must not accidentally select different performance paths.
- Design bulk operations for contiguous data, specialization, SIMD, and appropriate
  CPU parallelism or GPU backends. Choose by end-to-end cost, including allocation,
  dispatch, transfers, synchronization, and startup; using more hardware is not
  itself a performance result.
- Preserve overflow, rounding, NaN, signed zero, saturation, evaluation order,
  traps, ownership, and borrowing. Do not silently enable fast-math, reassociation,
  races, unsupported instructions, or double rounding to win a benchmark.
- Keep a correct portable path and make hardware requirements explicit. Automatic
  backend selection needs capability checks and a documented fallback; an
  explicitly requested unavailable backend must report an error.
- Add boundary and reference tests for optimized paths and fallbacks. Check native
  and WASM at `-O0` and `-O3` when numeric semantics or shared lowering changes.
  Keep intrinsic declarations deduplicated and generated IR deterministic.
- Measure matched workloads and inspect generated code before claiming SIMD,
  parallel, or GPU acceleration. Report actual support separately from planned
  support. Do not add speed pass/fail thresholds to shared CI runners.

Build and validation commands are in `README.md` (検証と性能測定). Reproducible performance
comparisons and their limitations are in `docs/benchmarks.md`.

## Working agreement

- Read what the change needs. `docs/architecture.md` and `docs/language.md` are references of over 1 MB each: list the
  headings with `grep -n '^#' <file>`, then read that range. A ticket in `_features/` or `_perfs/` starts from
  `node scripts/repo-kb.mjs brief <ID>` (including GUIDE-LITE and the ticket sections), and uses
  `_features/GUIDE.md` only for the sections the ticket cites.
  `_features/_completed/` and `_perfs/_completed/` are history that `.ignore` keeps out of searches; name the directory
  to search it (`rg E1005 _features/_completed`).
- One ticket or fix per branch and per pull request by default; when landing multiple independent tickets in one
  session, a batch-train pull request carrying one self-contained commit per ticket (`node scripts/repo-kb.mjs train`,
  see CI below) is also supported. Commit on your branch as you go; never commit to or push `main`. Push the branch when
  CI should see it, and no more often than that: a push cancels the running jobs of the PR. The `[skip ci]` pushes of the
  review rounds (see CI below) are the exception, because they start no run. Reuse persistent worktree
  directories (`git checkout -B <branch> origin/main`) instead of deleting and recreating worktrees so `target/` stays
  warm across tickets.
- Sessions in several worktrees share one machine. Wrap heavy commands in `node scripts/slot.mjs --` (for example
  `node scripts/slot.mjs -- cargo nextest run --locked --workspace`): it waits for one of the shared slots. Run a linux/amd64
  container only to check a change that needs one; CI has native x86-64 Linux.
- Keep scratch output under `target/scratch/<name>/` and delete it when the work is done.

## Standard library API conventions

These rules cover every public function of `std/` and every compiler builtin that a program can call. They keep
pipelines (`x |> M.f a`) and compositions (`M.f a >> M.g b`) working in every module, as in F#.
`tests/std_argument_order.rs` enforces them on the `def` lines of every `std/` file and on the schemes of the `Array`,
`Bytes`, `List`, `Vec`, `String` and `Utf8String` builtins: it fails for a function that breaks the rule and for a `std/`
file that its `MODULES` table does not classify. Record of the decision: `_features/GUIDE.md` D-59. User-facing text:
`tsuzuri-docs` (`docs/stdlib/conventions.md`).

- **The subject is the last argument.** The value that a function reads, transforms or updates (a collection, a
  string, a `Maybe` or `Result`, an `IO` action, a matrix or tensor view, an arena, a writer) is its last parameter.
  Everything else (keys, indices, counts, positions, callbacks, separators) comes before it, in the order that F# or
  .NET gives those arguments: `Map.insert key value map`, `String.sub first count text`, `Maybe.bind f maybe`.
  When several arguments are subjects (`append`, `zip`, `union`, `mul`), keep the F# order; when a function writes
  into one of them, the written one is last (`MatrixView.copy_from source target`).
- **Concise, non-descriptive names without module-name duplication (`_features/GUIDE.md` D-70).** Name public functions
  concisely in the style of the C standard library (`printf`, `stat`, `bsearch`) rather than verbose descriptive
  phrases (`calculate_total`, `distance_of`), and never repeat a concept or target type already named by the module in
  `Module.fn` (e.g., `Dir.make` not `Dir.mkdir`, `ByteWriter.u8` not `ByteWriter.write_byte`). Use `UPPER_SNAKE_CASE`
  for `const` declarations (`const def` functions stay `snake_case`), and follow the official Linux kernel coding style
  adapted for Tsuzuri (`def name :: Type = \args ->` + 4-space indented blocks, shallow nesting <= 3 levels).
- Constructors and functions without a subject (`empty`, `init`, `of_array`, `parse`) are not affected. A borrowing
  twin (`get_ref`, `foldr`) takes the same order as the function it mirrors.
- The subject is lent last, so an argument before it may read it (`Array.write 0 (v[1] * 10) v`); the pipeline form
  lends it first (`v |> Array.write 0 (v[1] * 10)` is `E1014`).
- When a function also takes a value of the subject's own type (a needle and a text: `String.find`,
  `Regex.replace_all`), the types cannot tell them apart. In `String`, `Utf8String` and `Regex`, name the last
  parameter `text` (`parts` for a list of texts); the test checks the name.
- **Exemptions are these four kinds and nothing else** (a `std/` file's exemption carries its reason in its `MODULES`
  row; a module that is only a compiler builtin has no file, so this list is its record):
  resource handles (`File`, `Net`, `Process`, `Atomic`, `Mutex`, `Channel`, `DataChannel`, `Rc`, `Arc`, `Owned`, `ObjC.Block`, and
  the handles of the tzroutine types: `WaitGroup`, `Once`, `OnceValue`, `RwMutex`, `Cond`, `Semaphore`, `SyncMap`,
  `Context`, `ErrGroup`, `Timer`, `Ticker`, `SendOnly`, `ReceiveOnly`: the handle comes first, like the receiver of a
  .NET method); numeric functions (`Int`, `Math`, `Simd`, `Char`: operand order of
  the formula); compiler protocol (the capitalised builder operations `Bind`, `Return`..., and the helpers that
  `src/derive.rs` calls); test and benchmark entry points (`Gen.for_all`, `Test.*`, `Bench.*`). A pure
  transformation is never exempt.
- A function that the compiler recognises by its name or position (`String.slice` in `src/llvm_strings.rs`, the
  builtins `Utf8String.decode_at`, `Array.__set`, `Array.update`, `Array.swap`, `Array.write`, `Array.swap_in` and
  `Array.split_at_mut`, which `Builtin::name` in `src/check/builtins.rs` lists) changes together with its hook: search `src/`
  for the name before you reorder, and run the compact-strings suites.
- New module or function: decide the subject first and write it last; add the file to `MODULES` (`subject(&["Type"])`,
  or an exemption with its reason); give the module page in `tsuzuri-docs` an "引数の順序" section and keep `conventions.md` true.

## Verification

Pick the cheapest tier that can show the change is right. Repeat T0 and T1 while you work and run T2 once before you
report the work done; T3 is CI. Do not run the whole suite before you start: the latest `ci.yml` run on `main`
(`gh run list --branch main --workflow ci.yml --limit 1`) is the baseline, and a failure that `main` does not have is yours.

| Tier | Run | Takes |
| --- | --- | --- |
| T0, every edit | `cargo fmt --all -- --check`, `cargo clippy --workspace --lib --bins -- -D warnings`, and the single targeted test of the modified area (README, 変更の種類別) | seconds |
| T1, every step | Targeted integration test binary (`cargo nextest run --locked --test <suite>`) and targeted Node suite (`node tests/<suite>.mjs target/debug/tsuzuri`) | 10 to 60 s |
| T2, before PR / done | `cargo clippy --workspace --all-targets -- -D warnings`, full `cargo nextest run --locked --workspace` (`cargo install --locked cargo-nextest`; without it `cargo test --locked --workspace`), the Node suites of the area on the dev binary (`cargo build`, then `node tests/<suite>.mjs target/debug/tsuzuri`), `node scripts/gen-docs.mjs --check`, `node scripts/check-cli-docs.mjs`, and `sh scripts/check-runtime-includes.sh` after a change in `src/runtime/` | 3 to 10 min |
| T3, CI | `ci.yml` (`lint` including `tests/platforms.mjs` suite-coverage check, 8 `rust` nextest slices, and 4 `suites` slices running every `tests/features.mjs` shard, WebAssembly `simd128` via `TSUZURI_TEST_WASM_SIMD=1` and `wasm_simd.mjs`, `wasm64` via `TSUZURI_TEST_WASM_TARGET=wasm64` and `wasm_heap.mjs wasm64`, and core E2E suites on `linux-x64`); plus `targets.yml`, `windows.yml`, and `vscode.yml` (release builds, all five hosts, cross-targets, fuzzers, sanitizers, benchmarks, and VSIX bundles) | CI |

The dev profile is `opt-level = 1` (`Cargo.toml`), so the Rust tests and the dev binary are fast enough: build
`--release` for a performance claim or a suite that needs it, not before every suite. `cargo test <name>` succeeds when
it runs 0 tests: check `running N tests`.

`node scripts/check-pr-ready.mjs` is the gate before a pull request: it reads the files the branch changes against
`origin/main` (`--base <ref>` for another base, `--list` to print the selection) and runs the static checks those files
call for (`repo-kb` build with no warnings and `verify`, GUIDE-LITE references, links into every changed or moved
Markdown file, and by area `cargo fmt`, `cargo clippy --all-targets`, the generated-docs and CLI-docs drift checks on a
fresh dev binary, the `vsc` type check, lint and unit tests, `tests/platforms.mjs` including `tests/features.mjs` CI coverage, the suite of a changed script).
It exits 1 when one of them fails. It does not run the Rust tests or the end-to-end suites, so it adds to T2 and does
not replace it. With `TSUZURI_BIN` set it uses that compiler instead of building the dev binary.

## CI

- A pull request gets `ci.yml` (parallel Linux jobs: `lint`, `build-tests` producing the `tsuzuri` dev binary and a `cargo nextest` archive, 8 parallel `rust` test slices, and 4 parallel `suites` slices reusing that dev binary across all `tests/features.mjs` shards, WebAssembly `simd128`, `wasm64`, and standalone E2E suites), `repo-kb.yml` on every change, `docs.yml` when it changes
  `docs/`, `README.md`, `src/`, `crates/`, `std/` or `benchmarks/`, and `spec.yml` when it changes `spec/`, `docs/` or `README.md` (the `paths` of each workflow are the full list). `targets.yml`, `windows.yml` and `vscode.yml` run after every merge to `main` that changes what they build or read and
  on a pull request with the matching scope label (`ci:targets`, `ci:windows`, `ci:vscode`, or the umbrella `ci:full` for cross-platform changes touching `src/runtime/`, `scripts/toolchain/`, caches, paths, child processes, line endings, or multiple hosts).
- Decouple PR review from CI execution to eliminate redundant CI runs and `cancel-in-progress` restarts:
  1. Complete implementation, local T2 verification, and a passing `node scripts/check-pr-ready.mjs` before opening a pull request; keep one ticket or fix per pull request (or one self-contained commit per ticket in a batch-train pull request).
  2. Push initial PR commits and review-fix commits with `[skip ci]` while resolving `copilot-pull-request-reviewer` feedback so GitHub Actions workflows do not run repeatedly during review rounds.
     Settle the review within three rounds. Fix a finding that shows a specification violation, a real defect or a regression risk (the kinds `.github/copilot-instructions.md` lists), in one batch per round. Decline a speculative or defensive request outside the ticket (a guard for a path a constant, a type or an earlier check already bounds; a rewrite of unchanged code) with a reply that states the reason, and resolve the thread. Do not add code only to quiet a comment: new code draws new comments. A valid finding of the third round is fixed before CI, without requesting a fourth round.
  3. Once all review comments are resolved, push one trigger commit without `[skip ci]` (and apply only the needed `ci:*` label) to execute GitHub Actions workflows.
  4. Never push trivial or cosmetic commits while a CI run is in progress: let active workflows finish so all platform failures surface in one batch, then push a single combined fix.
  5. Squash-merge a single-ticket PR with `gh pr merge <number> --squash` (merge a multi-ticket batch-train PR with `gh pr merge <number> --rebase` or `--merge` instead so per-ticket commits remain individually bisectable and revertible while starting only one post-merge run on `main`). The repository takes the title and the description of the pull request as the message of a squash commit (`squash_merge_commit_title: PR_TITLE`, `squash_merge_commit_message: PR_BODY`), and `--rebase` keeps the commit messages of the branch, so keep `[skip ci]` out of the PR title, PR description, and final branch commits: a `[skip ci]` anywhere in the head commit message on `main` stops every `push` workflow of that merge (G54). Then read `gh run list --commit <sha>`: when no run started, start each workflow whose `paths` the merge touches with `gh workflow run <file> --ref main`.
- **Batch-train pull requests (G70)** — when completing several independent tickets together to avoid N serial CI waits and N × 30 post-merge jobs on `main`:
  1. Plan with `node scripts/repo-kb.mjs train --limit <N> --lanes <K> [--no-macos] [--no-windows] [--open-prs] [--exclude <ID,...>]`: it selects ready `todo` tickets, prioritizes matching `ci.yml`-only scope within equal priority, and partitions them into file-disjoint connected-component lanes so overlapping files stay sequential in one warm worktree while disjoint lanes can run in parallel without merge conflicts.
  2. Defer shared synthesis hotspots (`docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `_features/README.md`, `_perfs/README.md`) out of parallel lanes: edit chapter sources (`docs/language/*.md`, `docs/architecture/*.md`, `std/tensor/*.part`) and move each completed ticket to `_completed/` per commit, then run `node scripts/gen-docs.mjs`, ledger updates, and `node scripts/repo-kb.mjs build` once on the integrated train branch.
  3. Optionally stack intermediate `[skip ci]` review PRs (`base: main <- train/wave-1`, then `base: train/wave-1 <- train/all` with `[skip ci]`) so each Copilot review inspects only its wave's diff; once reviews settle, retarget `gh pr edit <all> --base main` and close intermediate review PRs **before** pushing the CI trigger commit without `[skip ci]`, so `pull_request` `paths` filters evaluate the full `main...train/all` diff across all waves. Merge `train/all` with `--rebase` or `--merge`. If a single ticket causes a deep CI failure, eject its commit from the train (`git rebase --onto`) rather than blocking the healthy commits.
- Read CI yourself: `gh run list --branch <branch>`, `gh run watch <id> --exit-status`, `gh run view <id> --log-failed`.
  Do not ask a person to paste logs. A red job is blocking. Read `.github/instructions/ci.instructions.md` (the Windows,
  toolchain-bundle and VS Code lessons; it also applies when you edit workflows, `scripts/toolchain/`, `vsc/`,
  `tests/windows.*` or `src/cache.rs`) before you debug a CI failure.

## Language reference

The user-facing Japanese language reference lives in the companion repository
`tatsuya-midorikawa/tsuzuri-docs` (`docs/`, contents: `docs/index.md`). Inside this repository,
`docs/language.md` is the authoritative language specification. `node scripts/gen-docs.mjs` assembles it from
the chapters in `docs/language/*.md` (and `docs/architecture.md` from `docs/architecture/*.md`) and overwrites
a direct edit, so edit the chapter and regenerate. Every change that adds, changes, fixes, or removes
user-visible behavior updates the specification in the same pull request and keeps `tsuzuri-docs` synchronized.
This covers syntax, semantics, types,
builtins, `std` APIs, diagnostic codes and messages, CLI options, targets, host
interop, documented performance characteristics, and known limitations or bugs.

- In `tsuzuri-docs`, find every affected page by searching for the feature's names, keywords,
  diagnostic codes, and CLI flags, for example
  `grep -rnE "Int\.min|E1005|--emit" docs/`, and verify changed pages with
  `TSUZURI_BIN=<path/to/tsuzuri> TSUZURI_REPO=<path/to/tsuzuri-lang> node scripts/check-docs.mjs <changed pages>`.
- A block between `<!-- generated:NAME -->` and `<!-- /generated:NAME -->` (the diagnostic kinds, the
  complexity tables of the std collections, the benchmark tables) is made by `node scripts/gen-docs.mjs`:
  do not edit it by hand. After changing its source (`std/` tags, the diagnostic registry,
  `docs/benchmarks-data/*.json`), run `node scripts/gen-docs.mjs`; `node scripts/gen-docs.mjs --check` and
  `node scripts/check-cli-docs.mjs` (flags, commands, variables, codes, versions, and optionally `--reference-dir ../tsuzuri-docs`)
  run in `docs.yml`.
- Keep `docs/language.md` consistent in the same pull request. `README.md`
  states the quickstart, the feature list, the CLI synopsis and the validation
  commands: change it when the change makes one of those wrong. Pages
  are Japanese; see `_features/GUIDE.md` §8. If no page needs an update, say so
  in the PR description.

## For AI agents working on tickets

Run `node scripts/repo-kb.mjs brief <TICKET-ID>` before opening a whole ticket or GUIDE.md.
Use `--phase N` for another phase or `--max-chars N` for a longer pack. The pack includes the
ticket sections, cited decisions, public symbols, test commands, and GUIDE-LITE. Each
`[shortened` or `[omitted` line names the command for retrieving the missing text, for example
`node scripts/repo-kb.mjs section G22 spec`.

Other lookups: `ticket <ID>`, `decision D-45`, `files <path>`, `diag E1012`, `search <words>`, `train` (conflict-free batch-train lane planner).
The index under `target/repo-kb/` is refreshed when inputs change. Report contradictions rather
than improvising; `node scripts/check-guide-lite.mjs` detects stale references.
