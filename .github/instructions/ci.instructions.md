---
description: "Use when changing GitHub Actions workflows, the bundled toolchain (Zig, LLVM, clang, scripts/toolchain), the VS Code extension packaging, build caches or path handling, or when debugging a CI failure on Windows, macOS or Linux. Lessons from the Windows and VS Code workflow failures."
applyTo: [".github/**", "scripts/toolchain/**", "vsc/**", "tests/windows.*", "src/cache.rs"]
---
# CI and toolchain distribution

Lessons from the PR #3 and #4 VS Code workflow failures, and from the Windows gate (G10):

- Treat a red CI job as blocking. A failed step skips every later step on that runner, so PR #3's failing Windows
  archive smoke hid the Windows integration, VSIX, and installed-extension steps. Compare with earlier runs
  (`gh run list`) to separate inherited failures from new ones.
- Which workflow runs when: `ci.yml` (fast gate) on every pull request that touches code, tests or what the tests embed or
  read (`benchmarks/`, `guide/`, `docs/`), `docs.yml` on documentation and drift checks (the user language reference lives in `Tsuzuri-Reference`); `targets.yml`, `windows.yml` and `vscode.yml` on every push to
  `main` that changes what they build or read (their `paths`) and, on a pull request, with the workflow-specific label (`ci:targets`, `ci:windows`, `ci:vscode`) or the umbrella label `ci:full`.
  Prefer the narrowest `ci:*` label matching the host/subsystem changed, use `[skip ci]` commits while iterating on PR review comments before triggering CI, and never push minor commits that cancel an active long-running gate before all jobs report. Watch the first post-merge run of the full gates on `main`: a squash commit whose message contains `[skip ci]` starts no `push` workflow, so keep it out of the title and the description of the pull request (the repository takes them as the message of the squash commit) and check `gh run list --commit <sha>` (`AGENTS.md`, CI, step 5).
- Of the workflow files, only `.github/workflows/ci.yml` is in the `paths` of `ci.yml`: a pull request that edits another
  workflow does not start the Rust tests. `vscode.yml`, `targets.yml` and `windows.yml` are checked with their scope
  label, `docs.yml` by its own `paths`, and `tests/platforms.mjs` (which reads the host matrices) also runs in `vscode.yml`.
- `vscode.yml` restores the PGO-optimized release compiler and the Clang launcher (`target/vsc-prebuilt`) from a cache and hands them to
  `npm run toolchain` with `TSUZURI_PREBUILT_TOOLCHAIN_BINS`, which then skips `scripts/build-pgo.mjs` (`TSUZURI_PGO=1`) and the launcher's
  `rustc` (G49, PB25). The key is the whole contract: the host, the hash of `rustc -vV`, `RUSTFLAGS` and the runner image version, and `hashFiles` of every
  input of the two builds (`Cargo.*`, `src/**`, `crates/**`, `std/**` and `guide/**`, which the compiler embeds,
  `scripts/toolchain/**`, `scripts/build-pgo.mjs` and its training inputs in `benchmarks/`, `examples/**` and
  `tests/fixtures/**`, the workflow itself). Never give it `restore-keys`: an inexact hit would bundle a compiler of
  other sources. A new input of the build (another embedded directory, a build script, a flag) goes into the key in
  the same change; `tests/platforms.mjs` checks the inputs it knows. Only the two binaries are cached: the handbook, the
  licenses, the prebuilt runtime, the bundle manifest, `--verify` and every test run each time, and a `vsc-v*` tag builds
  both from source with PGO. A pull request reads the cache of `main` (saved by the run after the merge) and its own.
- Each host's checks are split into parallel jobs (`rust (1..8)` and `suites (1..4)` reusing `build-tests` artifacts in `ci.yml`; `matrix.group` in `targets.yml` and `windows.yml`), so a
  run takes about as long as its longest job. A new step goes into the group whose length it fits, with that group in its
  `if:`; the Rust tests run in slices of `cargo nextest run --partition slice:N/M`. A merge to `main` starts about 30
  jobs (for multi-ticket sessions, batch-train PRs merged via `--rebase` or `--merge` amortize both PR CI and those ~30 post-merge jobs across the whole batch while keeping one commit per ticket; G70). The account runs at most 5 jobs at a time on macOS, and that is the limit that makes jobs wait: on 2026-12-05
  from 02:00 to 12:30 UTC up to 39 jobs ran at once in all, while all 5 macOS runners were busy 45% of the time, and
  `targets.yml` had 87% of their job-minutes (G65). A minute added to a darwin-arm64 job is a minute of those five
  runners, which every run of every workflow on macOS waits for. `tests/platforms.mjs` reads each workflow's
  `- os:`/`host:` lines, so a host has exactly one `include` entry and the groups are a matrix dimension.
- In `targets.yml`, `windows.yml` and `vscode.yml`, a push to `main` gets a concurrency group per commit (G65). With one
  group per branch, the run of a merge waited for the run of the previous merge (up to an hour), the re-run of a failed
  job held back every later merge, and GitHub cancelled the pending run that a newer merge replaced, so that merge went
  untested. A run that GitHub cancelled that way has no jobs (`gh api .../runs/<id>/jobs` gives `total_count` 0).
- Fetch pinned third-party archives with `download()` in `scripts/toolchain/bundle.mjs`: it tries each source in order,
  verifies the pinned SHA-256, skips a source silent for 30 seconds, and makes up to three passes because GitHub release
  downloads also return transient 5xx errors. Do not depend on one origin with a total timeout; ziglang.org is a single
  server, so Zig comes from shuffled community mirrors first. Refresh that snapshot when bumping Zig.
- On Windows, extract and create archives with libarchive's `System32\tar.exe` (`systemTar()` in
  `scripts/toolchain/bundle.mjs`), not PowerShell's `Expand-Archive`, and move or hard-link large trees instead of copying
  them. `Expand-Archive` took about 6 minutes for Zig's 19,500 files on `windows-2022`. Git for Windows puts a GNU tar first
  on `PATH`, and that tar cannot read or write zip archives.
- `fs::canonicalize` returns verbatim `\\?\` paths on Windows. Use `cache::real_path` for paths shown to users or
  passed to child tools, and normalize expected paths in tests the same way.
- Type-check Windows code from other hosts with `cargo check --all-targets --target x86_64-pc-windows-msvc` (and
  `aarch64-pc-windows-msvc`) using a rustup toolchain with those targets. Windows behavior is verified only by a green
  Windows CI job.
- `gh run view <run> --log-failed` shows failed steps. Logs of finished jobs in a running workflow come from
  `gh api repos/<owner>/<repo>/actions/jobs/<job>/logs`.
- The bundled Windows x64 toolchain compiles C with `zig cc`, which defines `NDEBUG` from `-O1` up, unlike clang
  elsewhere. A C test host that calls the code under test inside `assert(...)` then skips the call, and later steps see
  a state that never happened (a C host test died with `0xC000001D` at `-O1` and passed at `-O0`). Start such
  hosts with `#undef NDEBUG`, and read a pass of an optimized run as meaningful only if its checks were compiled in.
- `windows.yml` is the Windows gate (G10). Its job `gate` runs every step but the Rust tests; W3 runs them with
  `cargo nextest` in jobs of their own (three slices on `windows-2022`, two on `windows-11-arm`). The first Windows run of a
  step is rarely the last: dispatch the workflow on your branch with `fast` set (`gh workflow run windows.yml --ref <branch>
  -f fast=true`), which skips W3 and reads every other step in about 10 minutes, and merge the fixes back. The log
  of a running job cannot be read. `cargo test`, which runs a binary's tests as threads of one process, stays on
  linux-arm64 in `targets.yml`.
- Defender's real-time protection is off on `windows-2022` (actions/runner-images turns it off) and on on
  `windows-11-arm`. Excluding the work directories there changed no step time (PR #109: the release build 7.4 minutes
  against a median of 7.1 over 24 runs, the toolchain bundle 10.8 against 10.6), so the workflows leave Defender alone.
- To debug a Windows-only failure without 25-minute loops, push a throwaway branch whose workflow runs `on: push` for
  that branch only, cache `vsc/toolchain` with `actions/cache` (about 4 minutes per loop once cached), print what the
  failing program does (progress lines, an unhandled-exception filter that prints the code and address), and delete the
  branch, its runs, and its cache afterwards.
- A failure that follows one CPU model can follow the VM instead. Some `windows-2022` VMs enable AMX
  (`GetEnabledXStateFeatures` gives `0x608e7`, not `0xe7`; 8 of 204 VMs on 2026-12-03: 6 of the 23 on the Xeon Platinum
  8573C and both on the Xeon 6973P-C): an exception's `CONTEXT` takes 11,567 bytes there, and a stack overflow on a
  thread or fiber without `SetThreadStackGuarantee` ends with `0xC0000005` instead of `0xC00000FD` every time (TZ16).
  `tests/tzroutine_runtime.c` prints the XState of the machine and the exit code of a child that ended unexpectedly;
  print both before guessing at a timing problem.
- A test that waits for a counter of the running scheduler and then reads it again fails now and then on every host
  (TZ16: `donor`, 2% of the Windows x64 runs, 0.5% of the Linux arm64 ThreadSanitizer runs): check the value that ended
  the wait.
- A VS Code integration test must not keep a `TextDocument` across its steps. VS Code closes a document that an extension
  opened and that no editor shows three minutes after the `openTextDocument` that loaded it, a second `openTextDocument`
  of the document while it is open does not renew that time, and `save()` of the closed object fails with
  `Document has been closed` (G55: `windows-2022` is the only host that takes three minutes to get there). Keep the URI and
  take the document from it at each use (`replaceText` and `save` in `vsc/src/test/extension.test.ts`).
- A VS Code integration test that waits for an event on a file or folder it creates inside a new folder must create
  each folder level and wait for the watcher to report it before creating anything inside (`createWatched` in
  `vsc/src/test/extension.test.ts`). On Linux the watcher (`@parcel/watcher`, inotify) starts watching a new folder when
  it handles that folder's creation event, and it does not list the folder's contents, so a file or subfolder created
  inside it before that is never watched or reported (G61: `mkdir -p extra/demo` missed the deletion of `demo/Main.tz`
  in a third of the runs under load; G58: `mkdir(g42-delayed-1)` immediately followed by `writeFile(Main.tz)` missed the
  file's creation event on Linux arm64).
- A VS Code integration test that needs a document to stay open (the extension takes the roots of its language servers
  and tests from the open documents) must show it in an editor that is not a preview (`opened` in
  `vsc/src/test/extension.test.ts`). `vscode.open` opens a preview, and VS Code keeps it when the next file opens only if
  a code editor has the keyboard focus; otherwise the next file replaces it, and the document closes at once when the
  extension host already knew it, because `openTextDocument` then takes no reference of its own (G60: a window in the
  background on a developer's Mac).
- A Rust test that runs clang or git must also pass with the MSVC toolchain: there is no `-lm` (LNK1181) and no
  compiler-rt (`__udivti3`; append `src/runtime/wasm.ll` as `windows_abi` does), `link.exe` writes its errors to stdout,
  a trap ends the process with `0xC000001D` instead of a signal, a C stdout is in text mode (CRLF), diagnostics spell
  paths with backslashes, and Git for Windows cannot read a configuration file that a verbatim path (`\\?\`) names.
- A macOS test that a signal ends with no stderr section in nextest's output (`SIGABRT`, G57) wrote its reason only to
  the crash report: libmalloc, for one, prints the error that it aborts on to stderr only when stderr is a terminal
  (the Rust tests of darwin-arm64 set `MallocDebugReport=crash`, which prints it anyway). After a failed step,
  every macOS job of `targets.yml` prints the reason (`asi`), the sender of the signal (`termination.byProc`) and the
  crashed thread of each report of a cargo test binary or of the compiler (`tsuzuri`, G64) in the step
  `Crash reports of the Rust test binaries and the compiler (G57, G64)`, and
  uploads the reports as the artifact `crash-reports-<host>-<group>` (`gh run download <run> -n
  crash-reports-darwin-arm64-tests-1`). That step passes, so `gh run view --log-failed` leaves it out: read it with
  `gh run view <run> --job <job> --log`. The report hides the path of the executable and does not name the test; match
  its timestamp with nextest's line.
- A test whose `tsuzuri` child process fails with an empty stderr (G64) probably saw a compiler that a signal ended: a
  diagnostic and a panic both write to stderr. `ir_scan::emit` (`tests/common/ir_scan.rs`) names the exit status in its
  message (`signal: 6 (SIGABRT)`); the other tests print only stderr, so read the compiler's crash report of the step
  above.
- After a rerun, `gh run view --job <job> --log-failed` returned the log of the second attempt for the job id of the
  failed first attempt (run 48888790366, G64): read the first attempt with
  `gh api repos/{owner}/{repo}/actions/jobs/<job>/logs`, and list the jobs of an attempt with
  `gh api repos/{owner}/{repo}/actions/runs/<run>/attempts/<n>/jobs`.
