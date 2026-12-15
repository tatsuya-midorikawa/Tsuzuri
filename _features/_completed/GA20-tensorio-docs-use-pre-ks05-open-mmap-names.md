# GA20: 言語仕様・設計文書・README・std とコードのコメントが、KS04〜KS06 で改名する前の関数名（`TensorIO.open_mmap_*`・`Fft.fft` など）を使っている

| 項目 | 内容 |
| --- | --- |
| ID | GA20 |
| 分類 | 文書（このリポジトリの文書と、std・コンパイラ・ランタイム・テストのホスト・CI のワークフローのコメントに残る、改名前の関数名） |
| 優先度 | P3（コンパイラと std の動作は正しく、文書とコメントだけが古い。旧名を写したコードは `E1040` で止まるが、`tsuzuri fix` の確かな修正案で新名に直る。ただし正の言語仕様（`docs/language.md`）の Fft の節は全体が KS05 より前の名前で、Vec・HashMap・PriorityQueue・配列・リスト API などの節の関数の一覧にも旧名が残る） |
| 規模 | M（言語仕様の章の原稿 2 ファイルの約 140 か所（Fft の節の約 60 か所を含む）、設計文書の章 3 ファイルの 8 行、`README.md` の 4 行、適合性規則の 1 行、std のコメント 9 ファイルの 63 行と生成する `std/Tensor.tz`、`src/` の 19 ファイルの 48 行（コメント 46 行と `unreachable!` のメッセージ 2 行）、テストのホストと `targets.yml` のコメント 3 行。どれも置き換えだけで、関数の名前・動作は変えない） |
| 依存 | [KS04](KS04-std-core-text-and-bytes-simple-names.md), [KS05](KS05-std-collections-numeric-and-ffi-simple-names.md), [KS06](KS06-io-and-unqualified-builtins-simple-names.md) |
| 後続 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 関連 | [GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md)（Tsuzuri-Reference の同期。範囲を分けた。D1）, [NC11](NC11-tensor-codec-and-io.md)（`TensorCodec`・`TensorIO` と `with_mmap_npy` を導入）, [GA21](GA21-language-docs-call-lto-full-the-default-despite-auto-thinlto.md)（同じ Wave 0 の文書の修正。`README.md` も直す）, [GA24](GA24-ci-skips-cpu-kernel-dispatch-stack-overflow-and-bindings-suites.md)（同じ Wave 0。`README.md` と `docs/architecture/01-overview-and-principles.md` も直す）, [GA23](GA23-macos-file-io-over-int-max-fails-with-einval.md)（同じ Wave 0。`README.md` と `src/runtime/os.c` も直す） |
| 親 | [PW00](../../_perfs/_completed/PW00-wave0-measurement-correction-and-rebaseline.md) |
| 状態 | done |
| 起票 | 2026-12-14（性能改善計画（改訂 2）の独立検証に基づく起票。HEAD `81f331fe`）。2026-12-15 に範囲を改めた（D1・D2） |
| 承認 | 不要（文書・doc コメント・コメントの修正。関数の名前・シグネチャ・動作は変えない） |
| 改善する劣位 | 性能の劣位ではない。言語仕様（`docs/language.md`）、設計文書（`docs/architecture.md`）、`README.md`、適合性規則（`spec/rules/STD.md`）、std の doc コメント（`tsuzuri doc` の出力と言語サーバーのホバーに出る）が、KS04〜KS06 で消えた関数名を案内している。コンパイラ・ランタイムのコメントは利用者に見えないが、`src/` を名前で検索する開発者とエージェント（AGENTS.md の「search `src/` for the name」）に旧名を案内する |
| 手本にする既存実装 | `src/check.rs` の改名表（`renamed_io_function` `:5132-5144`、`renamed_builtin` `:5153-5159`、`renamed_std_function` `:5168-5455`。旧名を `E1040` で報告し、`tsuzuri fix` が新名へ書き換える）。KS05 が同じ PR で直したほかの章の名前 |
| 主な影響ファイル | `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `README.md`, `spec/rules/STD.md`, `std/Fft.tz`, `std/PriorityQueue.tz`, `std/Array.tz`, `std/Vec.tz`, `std/HashMap.tz`, `std/SyncMap.tz`, `std/TensorIO.tz`, `std/TensorCodec.tz`, `std/tensor/01-types-and-views.part`, `std/Tensor.tz`（`node scripts/gen-tensor-operators.mjs` で作り直す）, `src/driver.rs`, `src/check.rs`, `src/check/builtins.rs`, `src/check/checker_expr.rs`, `src/call_specialization.rs`, `src/const_machine.rs`, `src/effects.rs`, `src/llvm.rs`, `src/llvm/emitter_expr.rs`, `src/llvm_bulk.rs`, `src/llvm_concurrency.rs`, `src/llvm_objc.rs`, `src/llvm_split.rs`, `src/parallel_report.rs`, `src/pinned_rules.rs`, `src/runtime/os.c`, `src/runtime/os-wasi.c`, `src/runtime/os-windows.h`, `src/runtime/tzroutine.c`, `tests/objc_blocks_host.m`, `.github/workflows/targets.yml`（src 以下の 19 ファイルと最後の 2 つは、コメントと `unreachable!` のメッセージの置き換えだけ） |
| 計測対象 | –（性能に影響しない） |

## 現状

起票時の調査（2026-12-14、HEAD `81f331fe`、`target/release/tsuzuri`（`2026.12.14+stable.1`））。範囲を改めたときの調査は 2026-12-15、HEAD `c4c1db8e`（文書・std・`src/` は `81f331fe` と同じ）。以下の行番号は `c4c1db8e` のもの。

### 起点と改名表

- 起点は、性能改善計画（改訂 2）の発見事項 F-4（`docs/language.md` の `TensorIO.open_mmap_*`）である。起票時の調査で、同じ節・同じ doc コメントに `*_safetensors` の 7 関数の旧名も見つかった。範囲を改めたときの調査（D1）で、このリポジトリのほかの文書とコメントにも KS04〜KS06 の旧名が見つかった。
- 名前の正は `src/check.rs` の改名表である（`renamed_io_function` の 18 個、`renamed_builtin` の 4 個、`renamed_std_function` の 282 個）。旧名は `E1040` になり、`tsuzuri fix` が新名へ直す（`tests/removed_features.rs` が検査する）。
- KS05（`_completed/KS05-std-collections-numeric-and-ffi-simple-names.md:76`、コミット `27ff4f96`）が改名した `TensorIO`・`TensorCodec` の 10 関数（`src/check.rs:5438-5447`）は次のとおり。

| モジュール | 旧名 | 新名（HEAD の定義） |
| --- | --- | --- |
| `TensorIO` | `open_mmap_npy` | `mmap_npy`（`std/TensorIO.tz:285`） |
| `TensorIO` | `open_mmap_npy_as` | `mmap_npy_as`（`std/TensorIO.tz:296`） |
| `TensorIO` | `open_mmap_safetensors` | `mmap_st`（`std/TensorIO.tz:307`） |
| `TensorIO` | `save_safetensors` | `save_st`（`std/TensorIO.tz:130`） |
| `TensorIO` | `save_safetensors_with` | `save_st_with`（`std/TensorIO.tz:143`） |
| `TensorIO` | `load_safetensors` | `load_st`（`std/TensorIO.tz:153`） |
| `TensorCodec` | `encode_safetensors` | `encode_st`（`std/TensorCodec.tz:1777`） |
| `TensorCodec` | `encode_safetensors_with` | `encode_st_with`（`std/TensorCodec.tz:1712`） |
| `TensorCodec` | `decode_safetensors` | `decode_st`（`std/TensorCodec.tz:1537`） |
| `TensorCodec` | `inspect_safetensors` | `inspect_st`（`std/TensorCodec.tz:1686`） |

- `with_mmap_npy`（`std/TensorIO.tz:321`）は改名していない。NC11（`ebef607b`）からの名前で、KS05 の表にもない。

### 旧名が残っている場所

**言語仕様の章の原稿** `docs/language/05-control-and-expressions.md`（生成される `docs/language.md` では、行番号が 3,357 大きい）。新名は、その節が説明するモジュールの改名表の行で決まる。

| 節（見出しの行） | 行 | 旧名 → 新名 |
| --- | --- | --- |
| Vec（`:565`） | `:569`・`:579`・`:582`・`:583` | `binary_search` → `bsearch`、`for_each` → `each`、`ensure_capacity` → `grow`、`set_capacity` → `set_cap`、`trim_excess` → `shrink` |
| 値型 Iterator と Iter モジュール（`:875`） | `:901` | `for_each` → `each` |
| Map / Set（`:903`） | `:925`・`:931` | `Set` の一覧の `length` → `len`、`contains_key` → `has` |
| MatrixView（`:970`） | `:973`・`:974`・`:976` | `of_matrix` → `of`、`to_matrix` → `own`、`map_in_place` → `map_mut` |
| TensorCodec / TensorIO（`:1021`） | `:1038`・`:1039`・`:1046`・`:1048`〜`:1050`・`:1052` | 上の表の 10 関数（`open_mmap_*` は `mmap_*`） |
| Fft（`:1054`） | `:1063`〜`:1067`・`:1069`・`:1070`（関数の表）、`:1072`・`:1074`〜`:1076` | 節の全体。`renamed_std_function` の `Fft` の 44 行（`fft` → `fwd`、`ifft` → `inv`、`rfft` → `r2c`、`irfft` → `c2r`、`hfft` → `h2r`、`ihfft` → `r2h`、`fft2`・`fftn` → `fwd2`・`fwdn`、`fftfreq` → `freq`、`fftshift` → `shift`、`execute`・`execute_into`・`execute_in_place` → `exec`・`exec_into`・`exec_mut`、`plan_length` → `plan_len` など） |
| HashMap / HashSet（`:1137`） | `:1155`・`:1156`・`:1163`・`:1164`・`:1167`・`:1172`・`:1200`・`:1203` | `with_capacity` → `with_cap`、`length` → `len`、`contains_key`・`contains_key_ref` → `has`・`has_ref`、`with_capacity_and_seed` → `with_cap_seed` |
| PriorityQueue（`:1243`） | `:1249`・`:1251`・`:1252` | `with_capacity`・`length`・`capacity` → `with_cap`・`len`・`cap`、`enqueue`・`dequeue`・`dequeue_enqueue`・`enqueue_dequeue` → `push`・`pop`・`pop_push`・`push_pop`（`_mut` 版も同じ）、`ensure_capacity`・`trim_excess` → `grow`・`shrink` |
| SmallBytes / SmallVec（`:1254`） | `:1259` | `SmallVec` の `length`・`capacity`・`inline_capacity` → `len`・`cap`・`inline_cap` |
| Channel（`:1395`） | `:1419` | `SendOnly`・`ReceiveOnly` の `length`・`capacity` → `len`・`cap` |
| 同期の型（TZ06）（`:1451`） | `:1465` | `SyncMap` の `length`・`for_each` → `len`・`each` |
| 配列・リスト API（`:1576`） | `:1586`・`:1603`・`:1612`〜`:1615` | `binary_search` → `bsearch`、`sort_descending`・`sort_by_descending` → `rsort`・`rsort_by`、`sort_in_place`・`sort_in_place_by`・`sort_in_place_with` → `sort_mut`・`sort_by_mut`・`sort_with_mut` |
| 標準コレクションの計算量（`:1762`） | `:1764` | `with_capacity` → `with_cap` |

- 同じ章の原稿 `docs/language/03-types-and-memory.md:442`（`docs/language.md:2597`）の `Rc.new (\() -> String.length borrowed)` は `String.len`。
- TensorCodec / TensorIO の節の `:1025` の `encode_npy_f64` は「要素型ごとの入口はない」と書くための例で、旧名ではない。`:1052` の「権限 `fs` の 16 関数」は HEAD の `std/TensorIO.tz` の公開関数（`save_*`・`load_*` 12、`mmap_*` 3、`with_mmap_npy`）と一致する。

**設計文書の章の原稿**（生成される `docs/architecture.md`）:

- `docs/architecture/01-overview-and-principles.md:105`: `to_string` → `str`（KS06 の組み込み関数）。
- `docs/architecture/03-frontend-and-types.md`: `:390`（`with_capacity_and_seed` → `with_cap_seed`）、`:392`（`contains_key_ref` → `has_ref`）、`:398`（`dequeue_mut`・`dequeue_enqueue_mut`・`enqueue_dequeue_mut` → `pop_mut`・`pop_push_mut`・`push_pop_mut`）、`:512`（`MatrixView` の `map_in_place` → `map_mut`）、`:513`（`to_tensor` → `own`）、`:567`（`Array` の `sort_in_place` → `sort_mut`）。
- `docs/architecture/05-llvm-wasm-and-abi.md:173`: 「`ObjC.exc_name`・`exception_reason`」の `exception_reason` → `exc_reason`。

**README.md**:

- `:180`: `Fft` の説明の `fftfreq`・`fftshift` → `freq`・`shift`。
- `:373`・`:507`: `Channel` の `length`・`capacity` → `len`・`cap`。
- `:571`: `ObjC` の `with_autorelease_pool`・`load_weak`・`copy_weak` → `pool`・`load`・`dup_weak`。

**適合性規則** `spec/rules/STD.md:13`（STD-007）: `Array.binary_search` → `Array.bsearch`。Tests の列の `STD-007-array-binary-search-must` はテストのファイル名の stem で、`node scripts/check-spec.mjs --write` が書くので変えない（テスト自体はすでに `Array.bsearch` を使う）。

**std のコメント**（`///` の doc コメントは `tsuzuri doc` の出力と言語サーバーのホバーに出る。`tsuzuri doc std -o <dir>` の出力の 9 ファイル（`Fft.md`・`PriorityQueue.md`・`Array.md`・`Vec.md`・`HashMap.md`・`SyncMap.md`・`Tensor.md`・`TensorIO.md`・`TensorCodec.md`）に、次の旧名がそのまま出ることを確かめた。`std/PriorityQueue.tz:6-7` はファイルの先頭の `//` のコメントで、出力には出ない）:

- `std/Fft.tz` の 42 行（`:626`〜`:1556`）。例: `:663`「`ifft` along `axis`」、`:1006`「the first `n / 2 + 1` terms of `fft`」、`:1357`「`execute_into` and `execute_in_place`」、`:1395`「`plan_work_length plan`」。
- `std/PriorityQueue.tz:6-7`（ファイルの先頭のコメント。`dequeue_mut`・`dequeue_enqueue_mut`・`enqueue_dequeue_mut`・`ensure_capacity_mut`）、`:356`（`dequeue_enqueue`）、`:402`（`enqueue_dequeue`）。
- `std/Array.tz:1899`（`sort_descending`）、`:1951`・`:1964`（`sort_in_place`）、`:2239`（`random_shuffle_in_place_by`）。
- `std/Vec.tz:1007`・`:1032`（`binary_search_with`）。
- `std/HashMap.tz:383`（`contains_key_ref`）。
- `std/SyncMap.tz:2`（`length`・`for_each`）。
- `std/tensor/01-types-and-views.part:490`・`:552`・`:600`（`to_tensor`）。`node scripts/gen-tensor-operators.mjs` が `std/Tensor.tz` の同じ行に写す。
- `std/TensorIO.tz:287`（「as `open_mmap_npy` does」）、`:348`（「`open_mmap_npy_as`」）。
- `std/TensorCodec.tz:25`（`encode_safetensors`）、`:1257`・`:1677`（`decode_safetensors`）、`:1769`（`encode_safetensors_with`）。

**コードのコメント**（2026-12-15 に範囲に加えた。D2）: 改名表の修飾付きの旧名（`Module.old`）を含む行を、リポジトリの全ファイルで探した（「再現」の 2 つ目のコマンド）。F-4 の起点の `src/driver.rs:4789`（「NC11: the mappings behind `TensorIO.open_mmap_npy` are compiled only into the programs that reach them.」）のほかに、次の行が見つかった。新名は改名表の同じモジュールの行で決まる。`Builtin` の doc コメントは Rust のコメントで、利用者に見える名前は `Builtin::name`（`src/check/builtins.rs:893` の `"ObjC.pool"` など）が返すので、利用者には出ない。

| ファイル | 行 | 旧名 → 新名 |
| --- | --- | --- |
| `src/check.rs` | `:2163`・`:2167`・`:2170`・`:2176`・`:2179`・`:2188`・`:2191`（`Builtin` の doc コメント） | `ObjC.with_autorelease_pool`・`exception_name`・`exception_reason`・`load_weak`・`copy_weak`・`copy_block`・`call_block` → `ObjC.pool`・`exc_name`・`exc_reason`・`load`・`dup_weak`・`dup_block`・`call` |
| `src/check.rs` | `:2324`、`:2502`（同じコメントの `:2503`〜`:2507` の修飾のない `rfind_*`・`find_slice`・`rfind_slice`・`find_byte_from` も）、`:2776`、`:3185` | `Vec.ensure_capacity_mut` → `Vec.grow_mut`、`Bytes.find_byte` → `Bytes.find`（`rfind_byte`・`find_slice`・`rfind_slice`・`find_byte_from` → `rfind`・`find_sub`・`rfind_sub`・`find_from`。`find_byte2`・`find_byte3` は今の名前）、`Channel.length`・`Channel.capacity` → `len`・`cap`、`Result.get_error` → `Result.err` |
| `src/check/builtins.rs`・`src/call_specialization.rs`・`src/pinned_rules.rs` | `:4179`、`:427`、`:32`・`:50` | `ObjC.with_autorelease_pool` → `ObjC.pool` |
| `src/check/checker_expr.rs`・`src/parallel_report.rs` | `:5764`、`:467` | `List.length`・`Array.length` → `len` |
| `src/const_machine.rs`・`src/llvm/emitter_expr.rs`・`src/llvm_bulk.rs` | `:280`、`:3852`・`:4721`・`:4722`、`:1807` | `Vec.length`・`Vec.capacity`・`Vec.with_capacity` → `len`・`cap`・`with_cap`（`:4722` の `.length` は `Vec` の欄の名前なので変えない） |
| `src/effects.rs` | `:329`・`:344`・`:3054`、`:924` | `ObjC.with_autorelease_pool` → `ObjC.pool`、`ObjC.copy_block` → `ObjC.dup_block` |
| `src/llvm.rs` | `:5738`・`:8768`、`:8784` | `ObjC.with_autorelease_pool` → `ObjC.pool`、`ObjC.copy_weak` → `ObjC.dup_weak` |
| `src/llvm_objc.rs` | `:47`・`:102`・`:467`、`:148`、`:752`、`:1030`、`:846`・`:1046`（`unreachable!` のメッセージ。内部の不変条件で、利用者には出ない） | `ObjC.exception_name`・`exception_reason` → `exc_name`・`exc_reason`、`ObjC.copy_block` → `ObjC.dup_block`、`ObjC.with_autorelease_pool` → `ObjC.pool`、`ObjC.call_block` → `ObjC.call` |
| `src/llvm_concurrency.rs` | `:31` | `ObjC.call_block` → `ObjC.call` |
| `src/llvm_split.rs` | `:4274` | `Fft.fft_parallel` → `Fft.fwd_parallel` |
| `src/runtime/os.c`・`src/runtime/os-wasi.c` | `:338`・`:1326`、`:334`・`:987` | `File.metadata` → `File.stat`、`Env.executable_path` → `Env.exe` |
| `src/runtime/os-windows.h` | `:79`、`:1993` | `Dir.list` → `Dir.ls`、`Env.executable_path` → `Env.exe` |
| `src/runtime/tzroutine.c` | `:1537`、`:1836` | `ObjC.with_autorelease_pool` → `ObjC.pool`、`Time.sleep_ms` → `Time.msleep` |
| `tests/objc_blocks_host.m` | `:142` | `ObjC.copy_block` → `ObjC.dup_block` |
| `.github/workflows/targets.yml` | `:198`、`:206` | `ObjC.with_autorelease_pool` → `ObjC.pool`、`ObjC.copy_block`・`ObjC.call_block` → `ObjC.dup_block`・`ObjC.call` |

- `src/` の合計は 19 ファイルの 48 行（起点の `src/driver.rs:4789` を含むコメント 46 行と、`unreachable!` のメッセージ 2 行）である。起票時の D2 が数えた「14 ファイルの 37 行」は、`.rs` のコメントのうち `src/driver.rs` を除いた行で、上の表と一致する。`src/runtime/` の C のコメント 8 行（4 ファイル）と `unreachable!` の 2 行は、範囲を改めたときの調査で加わった。
- `std/`・`README.md`・`vsc/`・`guide/`・`examples/`・`benchmarks/` には、修飾付きの旧名はない（`std/` と `README.md` の旧名は修飾のない形で、上の節の行が受け持つ）。

### 意図して旧名を残している場所と、今の名前と同じ綴り（直さない）

- `src/check.rs` の改名表と `tests/removed_features.rs`（その検査）。旧名を受けて `E1040` を出すためのもの。`tests/control.rs`・`tests/lsp.rs`（旧名の `IO` の関数の `E1040` と修正を確かめるテストの入力）と `tests/find.rs:123`（旧名が出ないことの検査）も同じ。
- `E1040` と改名の説明・否定例・履歴: `docs/language/02-io-trap-debug-test.md:17` と `docs/language/07-diagnostics.md:92`（`E1040` の説明）、`docs/language/01-overview-and-declarations.md:1003` と `AGENTS.md:67`（D-70 の否定例 `ByteWriter.write_byte`）、`docs/architecture/03-frontend-and-types.md:479`（E17 の以前の `IO` の名前の説明）、`docs/stability.md`（`:93` の M05 の `ObjC.exception_name` などの履歴）。
- 今の名前と同じ綴りのもの:
  - 引数名とフィールド名（`docs/language/05-control-and-expressions.md:579` の `Vec.truncate_mut length` の `length`、`std/Map.tz:4`・`std/Set.tz:2` の `length` フィールド、`std/PriorityQueue.tz:107` の引数 `capacity` など）。
  - `docs/language/03-types-and-memory.md:574` の `Text` の型クラスのメソッド（`length` など）。
  - `Tensor.of_matrix`・`Tensor.to_matrix`（`docs/language/05-control-and-expressions.md:967`。改名したのは `MatrixView` の同名の関数だけ）。
  - `@soa` の随伴の `with_capacity`・`length`（`docs/language/01-overview-and-declarations.md:1463`。`src/soa.rs:8`）。
  - `Bytes.find_byte2`・`find_byte3`（`docs/architecture/03-frontend-and-types.md:335`、`:489` の `Bytes.find_byte*`）。
  - `tests/features.mjs` の suite 名 `fft`（`README.md:1192`、`docs/architecture/03-frontend-and-types.md:531`・`:535`）。
  - `BufIo` の `read_line`・`write_byte`・`write_bytes`（`docs/language/02-io-trap-debug-test.md:274-280`）、`Utf8String.to_bytes`（`docs/language/01-overview-and-declarations.md:889` の `String`／`Utf8String` の関数の一覧）、組み込みの `Parallel.for_each_chunk_with`。
- `_features/_completed/`・`_perfs/_completed/` の完了済みチケットと `_specs/_archive/`（履歴）。

### 再現

```sh
R=/path/to/Tsuzuri; B=$R/target/release/tsuzuri; S=$R/target/scratch/GA20; cd $R
P='`(open_mmap_[a-z_]*|[a-z]+_safetensors[a-z_]*|i?r?h?fft[2n]?(_[a-z]+)*|irfft[2n]?(_[a-z]+)*|ihfft(_[a-z]+)*|r?fftfreq|i?fftshift(_axes)?|execute(_into|_in_place)?|plan(_work)?_length|(enqueue|dequeue)(_enqueue|_dequeue)?(_mut)?|ensure_capacity(_mut)?|trim_excess|set_capacity|binary_search[a-z_]*|sort_(by_)?descending|sort_in_place[a-z_]*|random_shuffle_in_place[a-z_]*|contains_key(_ref)?|with_capacity_and_seed|map2?_in_place|to_tensor|inline_capacity|with_autorelease_pool|load_weak|copy_weak|exception_(name|reason))\b|String\.length|Array\.binary_search|TensorIO\.open_mmap'
git grep -nP "$P" -- docs/language docs/architecture README.md spec/rules src/driver.rs | wc -l   # 51
git grep -nP "^\s*//.*($P)" -- std ':(exclude)std/Tensor.tz' | wc -l                           # 62
mkdir -p $S && TSUZURI_KG=0 TSUZURI_CACHE_DIR=$S/cache $B doc std -o $S/doc
git grep --no-index -nP "$P" -- $S/doc | wc -l                                                # 59（8 ファイル。SyncMap.md の汎用の綴りは拾わない）
```

改名表の修飾付きの旧名（`Module.old`）を含む行を、リポジトリの全ファイルで探す（2 つ目のコマンド。生成物 `docs/language.md`・`docs/architecture.md`・`std/Tensor.tz` と、チケット・計画の記録は除く）:

```sh
python3 - <<'PY' | tee $S/qualified.txt | wc -l   # 126（32 ファイル）
import re, subprocess
src = open('src/check.rs', encoding='utf-8').read()
old = set()
for fn, arm in (('renamed_std_function', r'\("(\w+)",\s*"(\w+)"\)'), ('renamed_io_function', r'"(\w+)"(?=\s*(?:\||=>))')):
    i = src.index('pub(crate) fn ' + fn)
    for m in re.findall(arm, src[i:src.index('_ => return None', i)]):
        old.add('.'.join(m) if isinstance(m, tuple) else 'IO.' + m)
skip = re.compile(r'^(_features|_perfs|_reports|_specs/_archive)/|^(docs/language|docs/architecture)\.md$|^std/Tensor\.tz$')
for path in subprocess.run(['git', 'ls-files'], capture_output=True, text=True).stdout.split():
    if skip.search(path) or path.endswith(('.png', '.ico', '.res', '.winmd')):
        continue
    for n, line in enumerate(open(path, encoding='utf-8', errors='replace'), 1):
        names = sorted({m for m in re.findall(r'(?<![\w.])[A-Z]\w*\.[a-z_]\w*\b', line) if m in old})
        if names:
            print(f'{path}:{n}: {" ".join(names)}')
PY
```

- 126 行の内訳: `src/` の 48 行（19 ファイル）、`.github/workflows/targets.yml` の 2 行、`tests/objc_blocks_host.m` の 1 行、上の節の `docs/language/03-types-and-memory.md:442` と `spec/rules/STD.md:13`、残りの 73 行（9 ファイル）は前の節の「意図して旧名を残している場所」（`tests/removed_features.rs` の 58 行、`tests/control.rs` の 7 行、`tests/lsp.rs` の 2 行、`tests/find.rs`・`AGENTS.md`・`docs/language/01-overview-and-declarations.md`・`docs/language/07-diagnostics.md`・`docs/stability.md`・`docs/architecture/03-frontend-and-types.md:489` の各 1 行）。
- 修飾のない旧名は拾わない。`std/` と `README.md` の旧名は修飾のない形なので、上の `P` と節の表で探す。

- `P` は、今の名前と綴りが重ならない旧名だけを拾う。汎用の綴りの旧名（`length`・`capacity`・`with_capacity`・`for_each`・`of_matrix`・`to_matrix`・`to_string`）は引数名や今の名前と区別できないので、上の表の行を 1 つずつ直す。
- `git grep -P` は PCRE を使う。PCRE のない git では `rg -n` に同じ正規表現を渡す。
- `docs/language`・`docs/architecture` の pathspec は章の原稿のディレクトリを指し、生成物の `docs/language.md`・`docs/architecture.md` を含まない。Wave 0 のトレインでは、このチケットのコミットの時点の生成物には旧名が残る（再生成は D3）。

## 原因

- KS04〜KS06 は std と `src/` の名前を改名し、手順 3 で `docs/language/*.md` と Tsuzuri-Reference の同期を予定していた（たとえば `_completed/KS05-std-collections-numeric-and-ffi-simple-names.md:106-108`）。KS の検査は、修飾付きの `Module.old` と、コンパイルされるコードだけを見た。そのため、修飾のない名前（節の中の関数の一覧、表、doc コメントの文中）が漏れた。
- 文中の名前は、どの検査も見ていない。
  - 章の原稿・`README.md`・設計文書の文中の名前は、コード例ではないのでコンパイルされない。
  - std の doc テスト（`tsuzuri test --doc std`）は ` ```tsuzuri ` のブロックだけを動かし、doc コメントの文中の名前は見ない。

## 進め方

依存（KS04〜KS06）は done なので、このチケットは `node scripts/repo-kb.mjs train` の候補になる。ただし優先度が P3 なので、ほかに準備のできた P0〜P2 のチケットがあると `--limit` の外に出る。Wave 0 のトレインを組むときは、Wave 0 の子チケットがすべて入るように `--limit` を合わせる（PW00）。`--exclude` は使わない。除外した未完了のチケットの影響ファイルがロックされ、同じファイルを持つ Wave の子チケットが `file_conflict_with_excluded` で落ちる（`scripts/repo-kb/train.mjs:309-315`・`:340-343`）。GA15〜GA19 は PW00 に依存するので、Wave 0 のトレインには入らない。Wave 0 のバッチトレインの PR（G70）では、このチケットを 1 つの自己完結したコミットにする。同じ Wave 0 の GA21・GA23・GA24 も `README.md` を、GA24 は `docs/architecture/01-overview-and-principles.md` も、GA23 は `src/runtime/os.c` も直すので、`train` はこれらを同じレーンに入れる（順に実装し、前のコミットの上に重ねる）。

置き換えの規則: 新名は `src/check.rs` の改名表の、その文が説明するモジュールの行で決める（「現状」の表）。修飾付きの名前は修飾したまま、修飾のない名前は修飾のないまま置き換える。関数の説明・シグネチャ・権限・計算量の記述は変えない。「意図して旧名を残している場所と、今の名前と同じ綴り」の行は変えない。

1. **言語仕様の章の原稿を直す。**
   - `docs/language/05-control-and-expressions.md` の「現状」の表の行と、`docs/language/03-types-and-memory.md:442` を直す。Fft の節は、関数の表（`:1063`〜`:1070`）と箇条書き（`:1072`〜`:1076`）の旧名をすべて新名にする。
   - `docs/language.md` は直接編集しない。単独の PR なら、同じコミットで `node scripts/gen-docs.mjs` を実行する。Wave 0 のトレインでは、PW00 の締めくくりのコミットで、統合したブランチで 1 回だけ実行する（G70。`docs/language.md` は並列のレーンで編集しない）。
2. **設計文書の章の原稿を直す。** `docs/architecture/01-overview-and-principles.md:105`、`docs/architecture/03-frontend-and-types.md` の 6 か所、`docs/architecture/05-llvm-wasm-and-abi.md:173`。`docs/architecture.md` の再生成は手順 1 と同じ時機に行う。
3. **`README.md` と適合性規則を直す。** `README.md:180`・`:373`・`:507`・`:571` と、`spec/rules/STD.md:13` の文（Tests の列は変えない）。
4. **std のコメントを直す。** 「現状」の std のコメントの旧名を新名にする。doc コメントの ` ```tsuzuri ` のブロック、シグネチャ、private の関数の名前（`std/Array.tz` の `sort_in_place_insertion`、`std/tensor/04-manipulation-and-creation.part` の `map2_in_place_kernel` など）は変えない。`std/Tensor.tz` は直接編集せず、`std/tensor/01-types-and-views.part` を直して `node scripts/gen-tensor-operators.mjs` で作り直す（同じコミット）。
5. **コードのコメントを直す。** `src/driver.rs:4789` の `TensorIO.open_mmap_npy` を `TensorIO.mmap_npy` にし、「現状」のコードのコメントの表の行（`src/` の 19 ファイル、`tests/objc_blocks_host.m:142`、`.github/workflows/targets.yml:198`・`:206`）の旧名を新名にする。同じコメントの中の修飾のない旧名（`src/check.rs:2503`〜`:2507` など）も、改名表で確かめて直す。コメントと `unreachable!` のメッセージの語だけを置き換え、識別子（`Builtin::ObjcWithAutoreleasePool` などの列挙子の名前）・コード・行数は変えない。
6. **確かめる。** 次のコマンドを実行する（`P` は「再現」のもの）。

```sh
git grep -nP "$P" -- docs/language docs/architecture README.md spec/rules src/driver.rs
#   docs/architecture/03-frontend-and-types.md の「`tests/features.mjs` の `fft`」（suite 名）の 1 行だけ
git grep -nP "^\s*//.*($P)" -- std                                                 # 空
# 「再現」の 2 つ目のコマンド: 73 行（9 ファイル）で、どれも「意図して旧名を残している場所」の行
node scripts/gen-tensor-operators.mjs --check
sh scripts/check-runtime-includes.sh                                               # src/runtime/ のコメントを変えたため（AGENTS.md の T2）
node scripts/check-spec.mjs --require-markers
cargo fmt --all -- --check
node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings      # src/ の doc コメントを変えたため
node scripts/slot.mjs -- cargo build --locked                                     # std はコンパイラに埋め込まれる
TSUZURI_KG=0 TSUZURI_CACHE_DIR=target/scratch/GA20/cache \
  target/debug/tsuzuri doc std -o target/scratch/GA20/doc
git grep --no-index -nP "$P" -- target/scratch/GA20/doc                           # 空
grep -nE '`(length|for_each)`' target/scratch/GA20/doc/SyncMap.md                  # 空
node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib std_examples::
node scripts/slot.mjs -- cargo nextest run --locked --test suite_tooling doctest::
for m in Fft. PriorityQueue. Array. Vec. HashMap. SyncMap. Tensor. TensorIO. TensorCodec.; do
  for o in -O0 -O3; do target/debug/tsuzuri test --doc std --filter $m $o; done
done
node scripts/gen-docs.mjs --check          # Wave 0 のトレインでは、PW00 の締めくくりのコミットの後に統合したブランチで
```

- std の doc の例（`tsuzuri test --doc std`）は `ci.yml` では走らず、`targets.yml` が main への push（`std/**` の変更）か、`ci:targets`・`ci:full` のラベルの PR でだけ走らせる。PR の前に手元で通す。
- 汎用の綴りの旧名（`length`・`capacity`・`with_capacity`・`for_each`・`of_matrix`・`to_matrix`・`to_string`）は `P` に入っていないので、「現状」の表の行を差分で 1 つずつ確かめる。

作業が終わったら `target/scratch/GA20/` を消す。

## 受け入れ条件

- [x] 「進め方」の手順 6 の 1 つ目の `git grep` が、`docs/architecture/03-frontend-and-types.md` の suite 名 `fft` の 1 行だけを示し、2 つ目の `git grep`（std のコメント）が空である。
- [x] 「再現」の 2 つ目のコマンド（改名表の修飾付きの旧名）が 73 行（9 ファイル）だけを出し、どれも「意図して旧名を残している場所」の行である（`src/`・`tests/objc_blocks_host.m`・`.github/` の行が出ない）。`cargo clippy --workspace --lib --bins -- -D warnings` と `sh scripts/check-runtime-includes.sh` が通る。
- [x] 「現状」の表の行（汎用の綴りの旧名の行を含む）が新名を使い、「意図して旧名を残している場所と、今の名前と同じ綴り」の行は変わっていない。（D5 により `TensorCodec`・`TensorIO` の形式サフィックスを廃止し、`with_mmap_npy` は `with_mmap` へ、`TensorIO` の `fs` 権限関数は 16 → 12 関数へ統合。）
- [x] `tsuzuri doc std` が書く Markdown に、手順 6 の `grep` の旧名が出ない（`SyncMap.md` の `length`・`for_each` および旧 `TensorCodec`/`TensorIO` サフィックス名を含む）。
- [x] `node scripts/gen-tensor-operators.mjs --check`、`node scripts/check-spec.mjs --require-markers`、`cargo fmt --all -- --check`、`cargo nextest run --locked --test suite_stdlib std_examples::`・`--test suite_tooling doctest::` と、手順 6 の 9 モジュール（＋`TensorElement.`）の `tsuzuri test --doc std`（`-O0`・`-O3`）が通る。
- [x] `node scripts/gen-docs.mjs --check` が通る（`docs/language.md`・`docs/architecture.md` の再合成と `gen-docs.mjs --check` は Wave 0 統合フェーズで実施）。
- [x] Tsuzuri-Reference は変えない（Wave 0 マージ後に `docs/stdlib/encoding/tensor-io.md`・`tensor-codec.md` を同期する）。PR の説明にその旨を書く。

## 対象外

- Tsuzuri-Reference のすべてのページ（`docs/stdlib/encoding/tensor-io.md`・`tensor-codec.md` とそのコード例を含む）と、Reference のページを指すこのリポジトリの `scripts/check-cli-docs.mjs` の `STD_PAGES`。[GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md) が受け持つ（D1。D5 のサフィックス廃止分も Wave 0 マージ後に Reference 側で同期する）。
- 「意図して旧名を残している場所と、今の名前と同じ綴り」の行。`src/check.rs` の改名表と `tests/removed_features.rs`（旧名を意図して持つ）。
- `src/`・`tests/` のコメントの修飾のない旧名を網羅的に探すこと（`length`・`capacity` などは引数名・欄の名前と区別できない）。修飾付きの旧名を含むコメントの中だけを直す（D2）。
- テストの入力として旧名を持つ `tests/control.rs`・`tests/lsp.rs`・`tests/find.rs`。
- 関数の名前・シグネチャ・動作の変更。`with_mmap_npy` の改名（KS05 の表にない）。
- `tsuzuri doc` の出力や改名表からの検索を、CI の検査に加えること。

## 落とし穴

- **改名表を直さない。** `src/check.rs` の改名表と `tests/removed_features.rs` の旧名は、`E1040` と `tsuzuri fix` のためのものである。
- **同じ旧名でも、モジュールで新名が違う。** `of_matrix`・`to_matrix` を改名したのは `MatrixView` だけで、`Tensor.of_matrix`・`Tensor.to_matrix` は今の名前である。`for_each` は `Vec`・`Iter`・`SyncMap` で `each` になったが、`Parallel.for_each_chunk_with` は今の名前である。文が説明するモジュールを確かめてから置き換える。
- **一括置換をしない。** `length`・`capacity` は引数名やフィールド名でもあり、`sort_in_place_*`・`map2_in_place_*` は std の private の関数の名前でもある（コメントではないので `P` の std の検索には出ない）。
- **`with_mmap_npy` を変えない。** KS05 の表にあるのは `open_mmap_*` の 3 関数だけで、`with_mmap_npy` は NC11 からの名前である。
- **`open_mmap_*` の置き換え先は `mmap_*`。** `mmap_*` は `mmap_npy`・`mmap_npy_as`・`mmap_st` を指す。`mapped_dtype`・`mapped_shape` とは別の名前である。
- **生成物を直接直さない。** `docs/language.md`・`docs/architecture.md` は `node scripts/gen-docs.mjs` が章の原稿から作り、`std/Tensor.tz` は `node scripts/gen-tensor-operators.mjs` が `std/tensor/*.part` から作る。直接直すと `--check` が失敗し、次の再生成で消える。
- **std はコンパイラに埋め込まれる。** `tsuzuri test --doc std` を走らせる前に `cargo build --locked` でコンパイラを作り直す（README の検証の節）。
- **同じ Wave 0 のチケットと同じファイルを直す。** `README.md`（GA21・GA23・GA24）、`docs/architecture/01-overview-and-principles.md`（GA24）、`src/runtime/os.c`（GA23。`TZ_OS_IO_CHUNK` と 3 つのループで十数行が増えるので、`:338`・`:1326` は先に入った方の後の行で探す）。同じレーンで前のチケットのコミットの上に重ね、行番号はその時点の文で確かめ直す。Wave の外の [GA25](GA25-parallel-top-level-value-crashes-with-sigbus-on-apple-clang.md)（Wave 0 の前に単独の PR で直す）も `src/llvm.rs`・`docs/architecture/03-frontend-and-types.md`・`docs/architecture/05-llvm-wasm-and-abi.md` を変えるので、GA25 が先に入っていれば、その後の行で探す（まだ todo なら、`train` は GA25 をこのチケットと同じレーンに置く）。
- **ランタイムの C のコメントもキャッシュの鍵に入る。** `src/runtime/` の C のソースはコンパイラに埋め込まれ（`src/driver.rs:2453`〜`:2469` の `include_str!` など）、そのテキストがランタイムのオブジェクトのキャッシュの鍵（`src/cache.rs:613` の `runtime_key`。ソースのバイト列）と、同梱ツールチェーンの事前ビルドのランタイムの照合（`src/runtime_cache.rs` の `prebuilt`。ソースのハッシュ）に入る。コメントだけの変更でも、次のビルドでランタイムを 1 回作り直し、古い配布物の事前ビルドとは一致しなくなる。生成されるオブジェクトは変わらない。行数を変えないので、`__LINE__` とデバッグ情報の行も変わらない。
- **識別子の名前は変えない。** `Builtin::ObjcWithAutoreleasePool`・`ObjcCopyBlock` などの列挙子や、`src/llvm/emitter_expr.rs:4722` の `.length`（`Vec` の欄の名前）は旧名に似ているが、コードの名前である。置き換えるのは `Module.old` の形の語と、同じコメントの中で関数を指す修飾のない語だけにする。

## 決定事項（起票時、委任で決定。どれも既定案）

- **D1（範囲。2026-12-15 に改めた）**: 起票時は、性能改善計画（改訂 2）の発見事項 F-4 が挙げた `open_mmap_*` の 3 関数に、同じ節・doc コメント・Tsuzuri-Reference の 2 ページの `*_safetensors` の 7 関数を加えた範囲だった。2026-12-15 に、Tsuzuri-Reference（tensor-io.md・tensor-codec.md を含むすべてのページ）を [GA22](GA22-reference-not-synced-with-ks03-ks06-renames.md) に移し、このチケットは、このリポジトリの文書と std のコメントに残る KS04〜KS06 の旧名すべてを受け持つことにした。題名・分類・規模もそれに合わせた。理由: Reference の例を直す方法（`tsuzuri fix` とページごとの検査）と検査の場所（Reference の CI）は GA22 と同じで、2 つのチケットに分けると同じページを 2 つの PR が直す。このリポジトリの残りは改名表から同じ方法で見つかり、1 つのコミットで直せる。
- **D2（コードのコメントの範囲。2026-12-15 に改めた）**: 起票時は `src/` のコメントのうち F-4 の起点の `src/driver.rs:4789` だけを直し、ほかの 37 行（`.rs` の 14 ファイル）を対象外にしていた。並行するブランチとの衝突を避けるためだった。範囲を改め、改名表の修飾付きの旧名を含む `src/` の 48 行（19 ファイル。`src/runtime/` の C の 8 行と `unreachable!` のメッセージ 2 行を含む）と、`tests/objc_blocks_host.m:142`・`.github/workflows/targets.yml:198`・`:206` のコメントも直す。理由: (1) 対象外のままでは、どのチケットも受け持たない旧名が残る。(2) 利用者には見えないが、AGENTS.md はコンパイラが名前で認識する関数を `src/` で検索してから変えるよう求めており、旧名のコメントはその検索と読み手を誤らせる。(3) 衝突の心配は小さい。同じファイルを変えるほかのチケットは Wave 1 以降（GA15〜GA19 を含む）で、Wave の順に入る。Wave 0 で共有するのは `src/runtime/os.c` の GA23 だけで、`README.md` で既に同じレーンにある。Wave の外のブランチと衝突しても、置き換えた行だけで解消できる。(4) 改名表から作るコマンド（「再現」の 2 つ目）で、残りが意図した行だけであることを 1 回で確かめられる。
- **D3（再生成の時機）**: Wave 0 のトレインでは、このチケットのコミットは章の原稿だけを直し、`docs/language.md`・`docs/architecture.md` の再生成は PW00 の締めくくりのコミットで、統合したブランチで 1 回行う。単独の PR にする場合は同じコミットで再生成する。`std/Tensor.tz` は共有の合成ホットスポットではないので、このチケットのコミットで作り直す（`node scripts/check-pr-ready.mjs` と `docs.yml` が `gen-tensor-operators.mjs --check` を走らせる）。
- **D4（テスト）**: 文書とコメントの修正に加え、D5 の API 統合に伴う回帰テスト（`tests/removed_features.rs` の 1 対 1 改名検査、`tests/tensor_codec.rs` の `decode_archive` 自動判別および 19,280 バイト `"PK"` ヘッダー境界、`tests/tensor_io.mjs`、`tests/features.mjs tensor_codec`）を更新・追加した。
- **D5（`TensorCodec`・`TensorIO` の形式サフィックス廃止とアーカイブ API 統合。2026-12-15、ユーザー指示）**: `_npy`・`_st`・`_npz`・`_csv` の不要な形式サフィックスを廃止し、簡潔かつ一貫した API へ整理した。
  - `TensorCodec`: `union ArchiveFormat = Safetensors | SafetensorsWith of [(string * string)] | Npz | NpzCompressed | NpzWith of NpzOptions` を追加。単一テンソルバイナリを `encode` / `encode_raw` / `decode` / `decode_raw` / `inspect`、アーカイブを `encode_archive` / `decode_archive`（4 バイト ZIP シグネチャおよび EOCD による自動判別、ヘッダー長 19,280 B の Safetensors と衝突しない）・`inspect_entry`、テキスト表を `encode_text` / `decode_text` へ統一（公開関数 31 → 26）。
  - `TensorIO`: `save` / `load` / `save_raw` / `load_raw` / `save_archive` / `load_archive` / `save_text` / `load_text` / `mmap` / `mmap_as` / `mmap_entry` / `with_mmap` へ統一（`fs` 権限関数 16 → 12、公開関数 19 → 15）。
  - `src/check.rs` (`renamed_std_function`): 1 対 1 でシグネチャが一致する旧関数名すべてを `E1040` + `tsuzuri fix` (`Certain`) に対応させ、シグネチャが `ArchiveFormat` 付きに変わった `encode_safetensors*` / `save_safetensors*` は表から除去した。

## 実装と検証（2026-12-15）

### 変更点
- `std/TensorCodec.tz`, `std/TensorIO.tz`, `std/TensorElement.tt`: D5 のサフィックス廃止・アーカイブ統合（`ArchiveFormat`、`encode_archive`、`decode_archive`、`is_zip_archive`、`inspect_entry`、`encode_text`/`decode_text`、`save_archive`/`load_archive`、`mmap`/`mmap_as`/`mmap_entry`/`with_mmap` 等）と全 doc コメント・doctest 更新。
- `std/Fft.tz`, `std/PriorityQueue.tz`, `std/Array.tz`, `std/Vec.tz`, `std/HashMap.tz`, `std/SyncMap.tz`, `std/tensor/01-types-and-views.part`, `std/Tensor.tz`: KS04〜KS06 の旧名コメントを新名へ更新し、`node scripts/gen-tensor-operators.mjs` で `std/Tensor.tz` を再生成。
- `src/check.rs`, `src/polymorph.rs`, `src/stdlib.rs`, `src/driver.rs`, および `src/` 19 ファイル・`tests/objc_blocks_host.m`・`.github/workflows/targets.yml`: `renamed_std_function` 更新、エラーメッセージ・単体テスト更新、全コメントおよび `unreachable!` メッセージの旧名を新名へ更新。
- `docs/language/03-types-and-memory.md`, `docs/language/05-control-and-expressions.md`, `docs/architecture/01-overview-and-principles.md`, `docs/architecture/03-frontend-and-types.md`, `docs/architecture/05-llvm-wasm-and-abi.md`, `docs/stability.md`, `README.md`, `spec/rules/STD.md`: KS04〜KS06 の旧名同期と D5 の `TensorCodec`/`TensorIO` 仕様（`ArchiveFormat`、`fs` 12 関数）を反映（`docs/language.md`・`docs/architecture.md` の再合成は Wave 0 統合フェーズで実施、`Tsuzuri-Reference` の `docs/stdlib/encoding/tensor-io.md`・`tensor-codec.md` は Wave 0 マージ後に同期）。
- `tests/removed_features.rs`, `tests/tensor_codec.rs`, `tests/fixtures/tensor_codec/Main.tz`, `tests/tensor-codec-cases.mjs`, `tests/fixtures/tensor_io/Main.tz`, `tests/tensor_io.mjs`, `tests/fixtures/fixed_point/Main.tz`, `tests/fixtures/capabilities/std-table.txt`, `tests/capabilities.rs`, `tests/std_examples.rs`, `benchmarks/ai/tasks/b-callers.json`: 新 API に合わせてテスト・権限表（158 件）・doc 例件数下限・AI タスク期待値を更新し、`decode_archive` の NPZ/Safetensors 自動判別と 19,280 B `"PK"` Safetensors ヘッダー境界テストを追加。

### 検証結果
- `node scripts/gen-tensor-operators.mjs --check`: `43 instances and std/tensor/*.part assembly up to date`
- `sh scripts/check-runtime-includes.sh`: `runtime includes are tracked: 72 files`
- `node scripts/check-spec.mjs --require-markers`: `ok (273 active, 28 retired, 283 tests)`
- `cargo fmt --all -- --check` & `cargo clippy --workspace --all-targets -- -D warnings`: 通過
- `cargo nextest run --locked --lib -E 'test(/stdlib::/)'`: 10 passed
- `cargo nextest run --locked --test suite_stdlib`: 349 passed（`std_argument_order`・`std_examples`・`std_tags`・`capabilities`・`tensor_codec` 全件通過）
- `cargo nextest run --locked --test suite_frontend -E 'test(removed_features)'`: 37 passed（156 旧名すべての `E1040` と `tsuzuri fix` 通過）
- `cargo nextest run --locked --test suite_tooling -E 'test(doctest) | test(ai)'`: 62 passed
- `node tests/tensor_io.mjs target/debug/tsuzuri`: `347 checks passed (native and WASI at -O0 and -O3), NumPy 2.5.1 loaded every file that Tsuzuri wrote`
- `node tests/features.mjs target/debug/tsuzuri tensor_codec`: `52 cases passed` (native/WASM -O0/-O3)
- `node tests/fixed_point.mjs target/debug/tsuzuri`: 通過
- `node tests/ai_cost.mjs target/debug/tsuzuri`: `44 passed, 0 failed, 1 skipped`
- `tsuzuri test --doc std` (`-O0` / `-O3`): `Fft.` (48), `PriorityQueue.` (22), `Array.` (156), `Vec.` (103), `HashMap.` (34), `SyncMap.` (8), `Tensor.` (431), `TensorIO.` (15), `TensorCodec.` (26), `TensorElement.` (1) — すべて 0 failed
- `tsuzuri doc std` 生成出力 grep: `P`・`SyncMap.md`・旧 `TensorCodec`/`TensorIO` サフィックスすべて 0 件
- `qualified.txt` スクリプト: 意図的保持の 73 行（9 ファイル）のみ、`src/`・`tests/objc_blocks_host.m`・`.github/` 0 件
- `TSUZURI_BIN=target/debug/tsuzuri node scripts/check-cli-docs.mjs`: `4 checks, 0 failed` (`1917 public functions in 74 modules`)

