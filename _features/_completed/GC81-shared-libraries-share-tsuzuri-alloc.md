# GC81: `--emit shared` の共有ライブラリを、ほかの Tsuzuri の実行ファイルかライブラリと同じプロセスで使うと、メモリの確保が相手の `tsuzuri_alloc` に解決され、異常終了かメモリの漏れになる

| 項目 | 内容 |
| --- | --- |
| ID | GC81 |
| 分類 | 不具合（メモリ安全性。公開アロケータのシンボルの解決の誤り） |
| 優先度 | P1（オプションを付けない実行ファイルと共有ライブラリの組み合わせで、`File.read_all` を 1 回呼ぶだけで異常終了する。`--trap-mode return` のライブラリ 2 つでは、トラップで解放されるはずのメモリが残る） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | E13・E14・W05・F13・PM15 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルとの照合のために共有ライブラリ 2 つを実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（`docs/language/06-numerics-recursion-abi.md` が書いているとおり、共有ライブラリに自分の状態を持たせる修正） |
| 影響 | macOS の `--emit shared`（`--backend fast` は共有ライブラリを出力できない）。ライブラリは `-O0` と `-O3` で、使う側の実行ファイルは `--backend fast` でも同じ。Linux は、リンクした `.so` の再配置だけを調べ、実行では確かめていない。Windows の DLL は、すでに強い定義を使うので対象にならない（ソースを読んで確かめ、実行はしていない） |
| 主な影響ファイル | `src/llvm.rs`（`with_exported_allocator`）, `src/driver.rs`（`with_exported_allocator` の呼び出し、`link_shared`）, `src/llvm/tests.rs`, `tests/host_bindings.mjs`, `tests/small_allocator.mjs`, `docs/language/06-numerics-recursion-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム: 共有ライブラリ `size/Main.tz`、それを使う実行ファイル `app/Main.tz`、2 つをつなぐ C の `glue.c`。`note.txt` は `hello` と改行の 6 バイトです。

```text
export def size :: ref string -> i64
fn size path =
    let! read = File.read_all (strdup path)
    match read with
    | Result.Ok bytes -> bytes.length
    | Result.Error _ -> -1
```

```text
extern "file_size" def file_size :: ref string -> i64

def main :: unit -> i32 = \() ->
    let! read = File.read_all "note.txt"
    let own = match read with
        | Result.Ok bytes -> bytes.length
        | Result.Error _ -> -1
    for i in 0 ..< 5 do
        do! IO.puts $"call {i}: library {file_size "note.txt"}, program {own}"
    0
```

```c
long long tz_size(const unsigned short *path, long long length);

long long file_size(const unsigned short *path, long long length) { return tz_size(path, length); }
```

```sh
tsuzuri build size --emit shared -o libsize.dylib
clang -std=c11 -O1 -c glue.c -o glue.o
tsuzuri build app --link glue.o -l size -L . --rpath @executable_path/ -o app.bin
./app.bin
```

- 実際の結果: 何も出力せずに SIGABRT で終わります（終了コード 134）。`app` を `-O0`・`-O3`・`--backend fast` でビルドしても同じです。`app` を `--allocator system` でビルドすると、次の期待する結果になります。
- 期待する結果: 終了コード 0 で、次の 5 行を出力します。

```text
call 0: library 6, program 6
call 1: library 6, program 6
call 2: library 6, program 6
call 3: library 6, program 6
call 4: library 6, program 6
```

- 根拠: `docs/language/06-numerics-recursion-abi.md` の「ホスト提供の allocator」は「共有ライブラリは自分の状態を持ちます」と書いています。同じ段落は、`tsuzuri_free` がほかのライブラリに解決される場合があることを ELF の制限として書いていますが、これはホストが呼ぶ `tsuzuri_free` の話です。ライブラリ自身の確保と解放が入れ替わるとは書いていません。

- 原因（行番号は HEAD `53d32133` のもの）:
  - 公開の `tsuzuri_alloc` と `tsuzuri_free` は、複数の object を 1 つのホストにリンクできるように `define weak` で出されます（`src/llvm_abi.rs` の 1077 行と 1096 行）。`link_shared`（`src/driver.rs` の 7172〜7181 行）は、この 2 つを弱い定義のまま dylib から export します。
  - macOS の dyld は、export された弱い定義を、プロセスの中で最初に見つかった 1 つにまとめます。`dyld_info -fixups libsize.dylib` は、`bind <weak-def-coalesce>/_tsuzuri_alloc` と `bind <weak-def-coalesce>/_tsuzuri_free` を表示します。
  - このため、`libsize.dylib` の中の C のランタイム（`src/runtime/os.c`）が呼ぶ `tsuzuri_alloc` は、`app.bin` の定義に解決されます。実行ファイルの既定の allocator は `small`、共有ライブラリの既定は `system` です。`File.read_all` の結果は `small` のブロックになり、ライブラリの生成コードは、それを自分の内部の `@tz.free`（libc の `free`）で解放します。
  - Windows では、W05 の `with_exported_allocator`（`src/llvm.rs` の 614〜632 行）が、共有ライブラリの 2 つの名前を強い定義に変えます。呼び出し（`src/driver.rs` の 4893 行）は `platform.windows()` の中にあり、ほかの OS では使われません。

- 同じ原因のほかの形:
  - C のホストが 2 つのライブラリをリンクする形。`one_size` と `two_size`（どちらも上の `size` と同じ本体）を別々のライブラリにし、`-lone -ltwo` の順でリンクします。`one` を `--allocator small` か `counting` で、`two` を既定でビルドすると、`one 6` を出力した後、`tz_two_size` の中で SIGABRT で終わります。どちらも `system` なら `one 6` と `two 6` です。
  - `--trap-mode return` のライブラリ 2 つの形。両方の `size` を `bytes.length / divisor` に変え、20,000 バイトのファイルと除数 0 で、`tsuzuri_try_<name>` を 1,000 回ずつ呼びます。先にリンクしたライブラリに残るのは 0 KB ですが、後のライブラリには 20,000 KB が残ります。リンクの順を入れ替えると逆になります。後のライブラリのファイルの内容が、先のライブラリの `tsuzuri_alloc` で確保され、自分の境界に記録されないためです。
  - `--trap-mode return` のライブラリの関数が、ホストの関数を通して、別のライブラリの `File.read_all` を使う関数を呼び、その後でトラップする形。`--trap-mode return` のライブラリが文字列か配列を返す `export` も持ち（公開の `tsuzuri_alloc` が出力される条件）、先にリンクされていると、相手のブロックが自分の境界に記録され、二重解放で SIGABRT になります。

- 見つけ方: `--trap-mode return` の追跡表のモデルと実際のランタイムを照合するために、ライブラリを 2 つにして実行して見つけました。モデルはランタイムが 1 つの場合だけを写していて、この不具合は現れません。

## 進め方

1. すべての native の `--emit shared` で、`tsuzuri_alloc`・`tsuzuri_free`・`tsuzuri_free_tensor_<t>` を強い定義にします。
   - `with_exported_allocator` に、`dllexport` を付けるかどうかを渡します。Windows は今と同じ `define dllexport`、ほかは `define` です。`tsuzuri_trap_hooks` は hidden なので、変えません。
   - `src/driver.rs` の呼び出しを `platform.windows()` の外に出し、`options.emit == Emit::Shared` のすべてで呼びます。`--emit object`・`llvm` は変えません。複数の object を 1 つのホストにリンクするために、弱い定義が必要です。
   - macOS では、強い定義への参照はリンク時に同じ dylib の中へ解決されます。この変更を当てたコンパイラの dylib では、2 つの `bind` が消え、`app.bin` と「同じ原因のほかの形」の 3 つが、どちらのリンクの順でも期待どおりに動きました。`tests/host_bindings.mjs` と `tests/small_allocator.mjs` も通りました。
2. ELF では、強い定義にしても、参照がシンボル名で解決されます。`link_shared` の ELF の引数（7185〜7199 行）に `-Wl,-Bsymbolic` を足します。x86-64 の `.so` を `ld.lld` でリンクして調べると、名前で解決される再配置（`R_X86_64_JUMP_SLOT`）は、弱い定義でも強い定義でも 2 つあり、`-Bsymbolic` を付けると 0 になりました。
3. 回帰テストを足します。
   - `tests/host_bindings.mjs` の 2 つのライブラリのテスト: 2 つに `File.read_all` を使う `export` を足し、片方を `--allocator small`、もう片方を既定でビルドして、両方の順でリンクします。`--trap-mode return` の 2 つでは、トラップを 1,000 回起こした後の使用中のメモリを比べます。
   - 上の `app` と `size` の組（既定の実行ファイルと既定の共有ライブラリ）を実行します。
   - `src/llvm/tests.rs` の `windows_shared_libraries_define_the_allocator_strongly` に、`dllexport` のない形を足します。
4. 文書を直します。
   - `docs/language/06-numerics-recursion-abi.md` の、ホストが呼ぶ `tsuzuri_free` の制限は、macOS でも同じです。C のホストが 2 つのライブラリをリンクすると、ホストの `tsuzuri_free` は、リンク行で先にあるライブラリに解決されます。「ELF で」を macOS と ELF に変え、`dlsym` で各ライブラリの `tsuzuri_free` を取り出す方法を書きます。`node scripts/gen-docs.mjs` を実行し、`tsuzuri-docs/docs/compiler/native-interop.md` も合わせます。
   - `tests/small_allocator.mjs` の 495 行のコメント「A shared library has its own allocator (its symbols are hidden)」は、export される 2 つの名前には当てはまらないので直します。

## 受け入れ条件

- [x] `./app.bin` が、実行ファイルの `-O0`・`-O3`・`--backend fast` と既定のオプション、ライブラリの `-O0` と `-O3` で、`call 0: library 6, program 6` から始まる 5 行を出力し、終了コード 0 で終わる。
- [x] 2 つのライブラリのホストが、`one` の `--allocator` が `system`・`small`・`counting` のどれでも、両方のリンクの順で `one 6` と `two 6` を出力し、終了コード 0 で終わる。
- [x] `--trap-mode return` のライブラリ 2 つで、トラップを 1,000 回ずつ起こした後に残るメモリが、両方のリンクの順で、それぞれ 100 KB 未満である。
- [x] `--trap-mode return` のライブラリの関数が、ホストの関数を通して別のライブラリの `size` を呼んだ後でトラップすると、文字列を返す `export` を足しても、両方のリンクの順で、ステータス 1 が返り、終了コード 0 で終わる。
- [x] macOS で、`dyld_info -fixups libsize.dylib` に `weak-def-coalesce>/_tsuzuri_` が現れない（Linux 向けの `readelf -r` 検査も `tests/host_bindings.mjs` に追加済み。Linux CI で実行予定）。
- [x] `--emit object` の IR では、2 つの名前が `define weak` のままで、2 つの object をリンクするテスト（`node tests/small_allocator.mjs target/debug/tsuzuri`）が通る。

## 対象外

- C のホストが呼ぶ `tsuzuri_free` を、ブロックを確保したライブラリに自動でつなぐこと。名前が同じなので、ホストが `dlsym` で選びます。
- `--trap-mode return` の追跡表に解放済みのブロックが残る不具合（GC80）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm.rs`: `with_exported_allocator(ir, dllexport)` に `dllexport: bool` を追加し、Windows の共有ライブラリは `define dllexport`、POSIX の共有ライブラリは `define` として `tsuzuri_alloc`・`tsuzuri_free`・`tsuzuri_free_tensor_*` を強定義化。
  - `src/driver.rs`: `with_exported_allocator` を `platform.windows()` の外に出し、`options.emit == Emit::Shared && options.target == Target::Native` のすべてで実行。`link_shared` の ELF 分岐に `-Wl,-Bsymbolic` を追加。
  - `src/llvm/tests.rs`: `windows_shared_libraries_define_the_allocator_strongly` に `dllexport: false` の検証を追加。
  - `tests/small_allocator.mjs`: 共有ライブラリのコメント（495 行）を強定義・ローカル解決に合わせて更新。
  - `tests/host_bindings.mjs`: `!isWindows` に GC81 回帰テスト（`size` + `app`、`dyld_info -fixups` / `readelf -r` 検証、`one` × `two` の `system`/`small`/`counting` × 両リンク順、`--trap-mode return` 2 ライブラリ × 1,000 回トラップのヒープ差分 `< 100 KB`、文字列 export を含む `cross` ライブラリ → `size` 呼び出し後のトラップ × 両リンク順）を追加。
- チケットから外れた判断:
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` と `tsuzuri-docs`（`docs/compiler/native-interop.md`）の更新は本コミットでは未実行（章ソースのみ更新）。
  - Linux の `readelf -r` および 4 条件の実機実行は Linux CI 側へ委ねる。
- 更新した文書（章ソース）:
  - `docs/language/06-numerics-recursion-abi.md`
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --lib llvm::unit_tests`: 通過（57 passed; 0 failed）
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/host_bindings.mjs target/debug/tsuzuri`: 通過（終了コード 0）
  - `node scripts/slot.mjs -- node tests/small_allocator.mjs target/debug/tsuzuri`: 通過（`small allocator: ok`、O0/O3/asan-ubsan/tsan 含む）
  - Phase 2 のワークスペース T2・`gen-docs.mjs`・Linux CI は統合ブランチで実行予定。
- 変更したファイル:
  - `src/llvm.rs`
  - `src/driver.rs`
  - `src/llvm/tests.rs`
  - `tests/host_bindings.mjs`
  - `tests/small_allocator.mjs`
  - `docs/language/06-numerics-recursion-abi.md`
  - `_features/_completed/GC81-shared-libraries-share-tsuzuri-alloc.md`
