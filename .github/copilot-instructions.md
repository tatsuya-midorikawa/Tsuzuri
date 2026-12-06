# Tsuzuri: instructions for code changes and pull request reviews

Tsuzuri is a compiled language (compiler in Rust, LLVM back end, native and WebAssembly targets, a VS Code
extension in `vsc/`). `AGENTS.md` holds the development policy, `docs/language.md` and `docs/architecture.md` are
the contracts, and `.github/instructions/ci.instructions.md` holds the CI and toolchain lessons. Read those instead
of guessing; this file only states what decides a review.

## Invariants of every change

- Semantics are preserved: overflow, rounding, NaN, signed zero, saturation, evaluation order, traps, ownership and
  borrowing. No fast-math, reassociation, data race or unsupported instruction to win speed.
- Five hosts are supported and must behave alike: `darwin-arm64`, `linux-x64`, `linux-arm64`, `win32-x64`,
  `win32-arm64`, plus the WebAssembly target. A hardware-specific path has a capability check and a portable fallback.
- Output is deterministic: generated IR, generated documentation blocks, `repo-kb` indexes, diagnostics order.
- A change is minimal and complete: one ticket or fix per pull request (or a batch-train pull request carrying one
  self-contained commit per ticket with matching CI scope, merged via `--rebase` or `--merge` so per-ticket history
  stays bisectable), the root cause fixed with the smallest clear diff, a regression test for it, and `docs/language.md`
  updated when user-visible behaviour changes.
- A pull request that finishes a ticket moves it to `_completed/` with state `done` and ticks its acceptance boxes
  in the same pull request, before CI has run: CI is started once, after the review is settled.

## What a review reports

Report every finding of these kinds in the first review, each with the concrete input or scenario that fails and
what goes wrong, one comment per root cause:

1. Logic errors, and behaviour that contradicts `docs/language.md`, `docs/architecture.md` or the ticket of the
   pull request.
2. Memory safety and soundness: use after free, a borrow that outlives its owner, data races, resource leaks,
   missed cancellation or cleanup on an error path.
3. Boundary conditions: integer overflow, off-by-one, empty or maximal input, UTF-8 and UTF-16 boundaries, path
   normalization (separators, case, Windows verbatim paths, line endings).
4. Divergence between the supported hosts or between native and WebAssembly, and anything that breaks determinism.
5. Security: untrusted input reaching a shell, a path or an unchecked index; secrets in logs or caches.
6. Tests: a changed behaviour or an optimized path without a boundary or reference test, and tests that depend on
   timing, ordering, the network or the machine.
7. A user-visible change without the matching update of `docs/language.md`.

When unsure whether something is a real defect of one of these kinds, report it and say what you could not verify.

## What a review does not report

Only these, and only when no defect of the kinds above is shown:

- Defensive code or a new abstraction for a path that is unreachable, or whose bound or invariant a constant, a
  type or an earlier check already establishes. If you believe the invariant fails, show the input that breaks it;
  that is then a finding of kind 1 to 3.
- Rewrites, renames or refactoring of code that the pull request does not change, and style that `rustfmt`,
  `clippy -D warnings` or `eslint` accept.
- Requirements the ticket does not have (configuration, extension points, generality for a future caller).
- A ticket marked `done`, or an acceptance box ticked, before CI has run (see the invariants).
- Batching several independent tickets into one batch-train pull request when each ticket has its own self-contained
  commit and meets its ticket contract (evaluate each commit against its own ticket).
- A point already answered in a resolved thread, unless there is new evidence.

When writing code, follow the same rules: no speculative guards, options or layers, and no edits outside the task.
