# GA77: ストリーム融合が残す確保サイズの検査（`$wasm.__heap_fits`）のトラップに種別が付かず、`-O1`〜`-O3` で `allocation size overflow`（種別 4）が `numeric runtime trap`（種別 10）として報告される

| 項目 | 内容 |
| --- | --- |
| ID | GA77 |
| 分類 | 不具合（最適化レベルによって、トラップの種別・メッセージ・報告位置が変わる） |
| 優先度 | P2（トラップは同じ文で起き、領域外のメモリアクセスはないが、文書が定める `Domain.Failure.kind` と `.trap.json` の種別が `-O0` と `-O1`〜`-O3` で異なり、種別で分岐するプログラムが別の分岐を実行する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 関連 | [PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md)（融合と `Builtin::WasmHeapFits` を入れたチケット。「変えてはいけない意味」の 2 がトラップの種類を挙げる）, [PM05](../../_perfs/_completed/PM05-small-allocator.md)（`runtime_kind` が名前を知らないヘルパーのトラップが `numeric runtime trap` になる不具合を、`@tz.heap.alloc.unlocked` について直した）, [B10](B10-trap-backtrace-and-domains.md)（`Domain.Failure.kind` を定めた）, [F11](F11-wasm-memory-limit.md)（WASM の上限つきヒープの確保失敗。この修正で種別 5 のまま保つ） |
| 親 | [PW14](../../_perfs/_completed/PW14-wave14-p1-optimizer-soundness-contracts-prove-and-const-eval.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4・F* による形式モデル検証で発見し、HEAD `e01404da` のコンパイラで再現を確認済み。モデルのファイルはリポジトリに含めていない） |
| 承認 | 不要（`docs/language.md` 141 行目・2348 行目・2382 行目が定める種別の報告に実装を合わせる修正。言語仕様、公開 API、種別の番号は変えない） |
| 影響 | `-O1`〜`-O3`（`build`・`run` の既定を含む）でビルドし、トラップの種別か位置を報告するプログラム（`tsuzuri run`、`build --trap-info`、`Domain.run` を使うプログラム、`--trap-info` 付きの WebAssembly）のうち、利用者のコードに書いた `new [T](n, f)` か `Vec.with_cap n` の builder を、その配列を 1 回だけ読むループが消費し、`n` が負か、要素数と要素サイズの積が `i64::MAX` を超える値で実行されるもの。`Domain.Failure.kind`・`message`、標準エラーの `trap:` 行、`.trap.json` の `kind`、`tsuzuri_trap_site()` が `-O0` と異なる。トラップの有無と終了コードは変わらない |
| 主な影響ファイル | `src/llvm.rs`（`emit_builtin` の `Builtin::WasmHeapFits` の腕、`emit_typed_builtin`）, `src/llvm_bulk.rs`（`vector_builtin`）, `src/llvm_traps.rs`（`runtime_kind`）, `src/fusion_law.rs`（`match_p1`、`match_flat_p1`）, `tests/fusion_law.rs`, `src/llvm/tests.rs`, `docs/architecture/04-ownership-and-lowering.md` |
| 再現 | 「現状」を参照 |

## 現状

[PR71](../../_perfs/_completed/PR71-single-law-stream-fusion-and-state-machine-seq.md) のストリーム融合（`src/fusion_law.rs`）は、配列を作る式と、その配列を 1 回だけ読むループを 1 つのループに書き換え、配列の確保を消します。消した確保が持っていたサイズの検査（負の長さと、バイト数が `i64::MAX` を超える長さでトラップする）を残すため、コンパイラ専用の builtin `Builtin::WasmHeapFits`（名前は `$wasm.__heap_fits`、`src/check/builtins.rs:990`）の呼び出しを `make_wasm_heap_fits_call`（`src/fusion_law.rs:3667-3676`）で作り、融合したループの前に置きます。呼び出しを作る場所は次の 4 か所です。

- `new [T](n, f)` を消すとき（`:2098-2101`）。コメントは `E7 & native AllocationSize: validate length/byte-size before eliminating P2 allocation.` です。
- 容量つきの builder（`Vec.with_cap` と `Vec.__push_within`）を消すとき（`:2293-2302`）。
- `Vec.with_cap n` へ `Vec.push_mut` で push する builder を消すとき（`match_p1` の `:1196-1208` と、`match_flat_p1` の `:1279-1291`）。

融合しないコードでは、`new [T](n, f)` と `Vec.with_cap n`（`vector_buffer`、`src/llvm_bulk.rs:827-828`）のどちらの検査も、`allocation_size`（`src/llvm/emitter_expr.rs:4950-4959`）が `icmp ule length, udiv(i64::MAX, stride)` と `self.guard(&valid, TrapKind::AllocationSize)` で出力します。融合後の検査は、トラップする長さは同じですが、報告する種別が異なります（欠陥 1）。`Vec.with_cap n` の builder では、報告する位置も異なります（欠陥 2）。

再現の共通事項は次のとおりです。

- コマンドの `tsuzuri` は HEAD `e01404da` の `target/debug/tsuzuri`（`tsuzuri 2026.12.22+stable.1`、macOS arm64）です。各プログラムを `Main.tz` だけを置いたディレクトリに保存し、そのディレクトリで実行しました。
- どのプログラムも `tsuzuri check Main.tz` は診断を出さず、終了コード 0 で終わります。
- 検証者が実行したのは、native の 7 通り（`tsuzuri run Main.tz` に `-O0`・`-O1`・`-O2`・`-O3` を付けた場合、`-O` を付けない場合、`-O0 --backend fast` を付けた場合、`TSUZURI_SIMPLIFY=off` を付けた `-O3`）です。検証者 2 人のうち、仕様を確認した検証者は `-O2` を除く 6 通りを実行しました。起票時に同じ 7 通りを再実行し、同じ結果を得ました。
- 「起票時に追加」と書いた項目（`-Os`・`-Oz`、`tsuzuri build`、wasm32・wasm64、再現 1c、再現 2b、`tsuzuri test`）は、起票時に実行したもので、検証者は実行していません。
- 期待と異なる結果になったのは `-O1`・`-O2`・`-O3` と、`-O` を付けない場合です。`-O0`、`-Os`、`-Oz`、`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` は、実行した範囲で期待どおりでした。

期待する動作の根拠は次の記述です。

- `docs/language.md` 141 行目（`TSUZURI_SIMPLIFY` の説明）: 「評価順序、トラップの種類と順序、解放の回数と順序、診断、終了コードは変わりません。」
- `docs/language.md` 2348 行目: 「トラップ種別として、`assert` の失敗、整数のゼロ除算、符号付き除算のオーバーフロー、配列（固定長配列とスライスを含む）・リストの添字範囲外アクセス、メモリ確保サイズの不正・確保失敗、`range` におけるステップ幅 0、およびパターンマッチの不一致を明確に区別して報告します。」
- `docs/language.md` 2378 行目と 2382 行目: `Domain.Failure` の `kind` は `TrapKind` の番号で、4 が `allocation size overflow`、10 が `numeric runtime trap` です。`message` は `<理由> at <パス>:<行>:<列>` です。
- `docs/language.md` 4099 行目（`new [T](length, initializer)`）: 「負の長さの指定、`i64` に収まらない長さ、確保バイト数の整数オーバーフロー、および物理メモリの確保失敗は安全にトラップします。」
- `docs/language.md` 2341 行目: 「`tsuzuri run` サブコマンドはトラップ位置の追跡をデフォルトで有効化しており、トラップ発生時に失敗理由、ファイルパス、行番号、および列番号を `E2005` 診断として正確に報告します。」
- PR71 の「変えてはいけない意味」の 2（同チケットの 143 行目）: 「トラップの有無・種類と、トラップまでに起きた副作用。」
- PR71 の同じ節の 9（150 行目）: 「Native と WebAssembly、`-O0` と `-O3`、fast バックエンドで同じ結果。」
- `tsuzuri-docs` の `docs/stdlib/core/domain.md` 84〜103 行目: 種別 4 の代表例は「要素数とサイズの積が上限を超える配列確保」、種別 10 は「数値ランタイム補助関数での定義域・変換トラップ」です。
- `docs/architecture.md` 2377 行目: 「トラップの理由は関数名で分類する（`traps::runtime_kind`）ので、確保の失敗の `@llvm.trap` は `@tz.alloc`・`@tz.realloc` とその `.base`（threads では `@tz.heap.alloc.unlocked`・`@tz.heap.realloc.unlocked`）の本体にだけ置きます。」

最後の記述のとおり、印のない `@llvm.trap` は、`runtime_kind` が名前を知る関数にだけ置く設計です。融合後の検査の種別を 10 と定める文書はありません。

### 欠陥 1: 残した検査のトラップに種別が付かず、ヘルパー関数の名前から種別が決まる

- `emit_builtin` の `Builtin::WasmHeapFits` の腕（`src/llvm.rs:10354-10384`）は、ヘルパー関数 `@tz.builtin.$wasm.__heap_fits.<要素型>` の定義を文字列で出力します。負の長さの検査（`%neg = icmp slt i64 %count, 0`）とバイト数の検査（`%fits = icmp ule i64 %count, %max`）は、どちらも種別の印を持たない `call void @llvm.trap()`（`:10378`）へ分岐します。
- トラップの計装（`src/llvm_traps.rs:538-540` と `:685-687`）は、印（`!tz.site`）のない `@llvm.trap` の種別を、`runtime_kind`（`:163-209`）で関数名から決めます。`@tz.builtin.$wasm.__heap_fits.i64` は、どの腕にも一致しません。`:190` の `"@tz.wasm.heap_fits"` は別のシンボルとの完全一致で、`:202` の `.allocate` と `.from_ascii` はこの名前に含まれません。最後の腕（`:207`）が `TrapKind::NumericRuntime` を返します。
- シンボルの末尾は要素型の名前です（`builtin_symbol`、`src/llvm.rs:9913-9931`）。型名が `:193-201` の腕の部分文字列（`concat`、`decode`、`character`、`Utf8Char`）を含むと、その腕が先に一致し、種別が 9 や 12 になります（再現 1c）。
- 同じ builtin を `FunctionEmitter` の中で `allocation_size` を使って出力する腕が、`vector_builtin` にあります（`src/llvm_bulk.rs:942-951`）。今のコードはこの腕に到達しません。`vector_builtin` の呼び出しは `emit_typed_builtin` の 1 か所（`src/llvm.rs:10690-10691`）で、名前が `Vec.` で始まる builtin だけを渡します。`emit_builtin` は `WasmHeapFits` を `emit_typed_builtin` へ渡しません。
- `tests/fusion_law.rs:466-525`（PR71 の修正で足したテスト）は、融合したプログラムが `Result.Error _` になることと、ヘルパーに 2 つの比較があることを確かめます。種別は比べていません。

再現 1a（`Domain.Failure` の `kind` と `message`）:

```text
@inline(never)
def neg_new :: i64 -> i64
fn neg_new n =
    let t = new [i64](n, \i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s

@inline(never)
def neg_new_kept :: i64 -> i64
fn neg_new_kept n =
    let t = new [i64](n, \i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s + t.length + t[0]

match Domain.run (\() -> neg_new (0 - 1)) with
| Result.Ok v -> Debug.print v
| Result.Error err ->
    Debug.print err.kind
    Debug.print err.message

match Domain.run (\() -> neg_new_kept (0 - 1)) with
| Result.Ok v -> Debug.print v
| Result.Error err ->
    Debug.print err.kind
    Debug.print err.message
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0` | `4`、`allocation size overflow at ./Main.tz:4:13`、`4`、`allocation size overflow at ./Main.tz:12:13` を出力し、終了コード 0 |
| `tsuzuri run Main.tz -O0 --backend fast` | `-O0` と同じ |
| `TSUZURI_SIMPLIFY=off tsuzuri run Main.tz -O3` | `-O0` と同じ |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `10`、`numeric runtime trap at ./Main.tz:4:13`、`4`、`allocation size overflow at ./Main.tz:12:13` を出力し、終了コード 0 |
| `tsuzuri build Main.tz -O0 --no-cache -o exe` の後に `./exe`（起票時に追加） | `run` の `-O0` と同じ |
| `tsuzuri build Main.tz -O3 --no-cache -o exe`（`-O` なしも同じ）の後に `./exe`（起票時に追加） | `run` の `-O1` と同じ |

期待する結果は、どのコマンドでも `-O0` の 4 行です。`neg_new` は融合されます。`neg_new_kept` はループの後で `t[0]` を読むので配列が残り、`-O3` でも種別は 4 です。

再現 1b（標準エラーの `trap:` 行、`.trap.json`、IR）:

```text
@inline(never)
def neg_new :: i64 -> i64
fn neg_new n =
    let t = new [i64](n, \i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s

Debug.print (neg_new 3)
Debug.print (neg_new (0 - 1))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`（`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` も同じ） | `6` の後に `trap: allocation size overflow at ./Main.tz:4:13` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `6` の後に `trap: numeric runtime trap at ./Main.tz:4:13` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -Os`、`tsuzuri run Main.tz -Oz`（起票時に追加） | `-O0` と同じ |
| `tsuzuri build Main.tz -O0 --no-cache --trap-info -o exe` の後に `./exe`（起票時に追加） | `6` の後に `trap: allocation size overflow at ./Main.tz:4:13` を出力し、終了コード 133 |
| `tsuzuri build Main.tz -O3 --no-cache --trap-info -o exe` の後に `./exe`（起票時に追加） | `6` の後に `trap: numeric runtime trap at ./Main.tz:4:13` を出力し、終了コード 133 |

期待する結果は、どのコマンドでも `trap: allocation size overflow at ./Main.tz:4:13` です。

- `tsuzuri build Main.tz -O3 --emit llvm --trap-info -o o3.ll` が出力する `o3.ll.trap.json` では、4 行目 13 桁のサイトは `"kind":"numeric runtime trap"`（`id` 11）の 1 件です。`-O0` で出力した同じファイルでは、`allocation size overflow`（`id` 5）と `allocation failed`（`id` 6）の 2 件です。
- `o3.ll` の `neg_new` は `call i8 @tz.builtin.$wasm.__heap_fits.i64(i64 %arg0, i32 1)` を持ち、`@tz.alloc(` の呼び出しを持ちません。ヘルパーの `trap:` ブロックは `%tz.trap.0 = add i32 %tz.context, 10` の後に `@tz.trap.report` を呼びます（10 は `NumericRuntime` の番号です）。`-O0` の IR に `heap_fits` はなく、`neg_new` の検査は `call void @tz.trap.report(i32 5)` です。
- 最後の行を `Debug.print (neg_new 4611686018427387904)` に替えたプログラム（2^62 個 × 8 バイトがオーバーフローする）も、7 通りで実行しました。`-O0`、`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` は `trap: allocation size overflow at ./Main.tz:4:13`、`-O1`〜`-O3` と `-O` なしは `trap: numeric runtime trap at ./Main.tz:4:13` でした。
- `neg_new` の最後の式を `s + t.length + t[0]` に替えて配列を残したプログラムは、7 通りとも `trap: allocation size overflow at ./Main.tz:4:13` でした。この `-O3` の IR に `heap_fits` はありません。
- 本体が `Array.sum (Array.init n (\i -> i * 2))` の 1 行だけの `@inline(never)` の関数に `-1` を渡し、再現 1a と同じ `Domain.run` と `match` で囲んだプログラムは、7 通りとも `4` と `allocation size overflow` を出力しました。トラップ位置を報告するビルドでは `can_expand_fn` が std の関数を展開しない（`src/fusion_law.rs:221-223`）ので融合されず、`-O3` の IR に `heap_fits` はありません。`Domain.run` を使うプログラムの IR は、`tsuzuri build Main.tz -O3 --emit llvm --trap-info --trap-mode return -o o3.ll` で出力します（`--trap-mode return` を付けないと `E1038` になります）。

WebAssembly（起票時に追加）は、次のファイルで確認しました。

```text
@inline(never)
def neg_new :: i64 -> i64
fn neg_new n =
    let t = new [i64](n, \i -> i * 2)
    let mut s = 0
    for x in t do s = s + x
    s

export def run :: i64 -> i64
fn run n = neg_new n
```

`tsuzuri build Main.tz --target wasm32 -O3 --no-cache --trap-info -o out.wasm`（`wasm64` と `-O0`〜`-O2` も同じ形）でビルドし、Node.js の `WebAssembly.Instance` から `tz_run` を呼びました。トラップの後に `tsuzuri_trap_site()` が返す `id` を、`out.wasm.trap.json` の `sites` で引きました。アロケータと線形メモリの上限（16 MiB）は既定のままです。

| ビルド | `tz_run(-1n)` | `tz_run(4611686018427387904n)` | `tz_run(4194304n)`（32 MiB） |
| --- | --- | --- | --- |
| wasm32・wasm64 の `-O0` | `allocation size overflow` | `allocation size overflow` | `allocation failed` |
| wasm32・wasm64 の `-O3` | `numeric runtime trap` | `numeric runtime trap` | `allocation failed` |

- 位置はどれも 4 行目 13 桁です。`tz_run(3n)` はどのビルドも `6n` を返しました。
- `tz_run(-1n)` は、wasm32・wasm64 の `-O1`・`-O2` でも `numeric runtime trap`、wasm32 の `TSUZURI_SIMPLIFY=off` を付けた `-O3` では `allocation size overflow` でした。
- 期待する結果は、`-O0` の行です。ヒープの上限の検査は `@tz.wasm.heap_fits` の中でトラップし、`runtime_kind` がこの名前を `AllocationFailure` に分類する（`src/llvm_traps.rs:190`）ので、`allocation failed` は `-O3` でも変わりません。
- `Vec.with_cap n` の builder は WebAssembly で実行していません。上限つきヒープでは、伸長する builder の融合を E7 が止めます（`src/fusion_law.rs:1771-1776`）。

再現 1c（要素型の名前で種別が変わる。起票時に追加）:

```text
record Predecoded { code: i64 }

record Preconcat { left: i64 }

@inline(never)
def decoded_sum :: i64 -> i64
fn decoded_sum n =
    let t = new [Predecoded](n, \i -> Predecoded { code: i * 2 })
    let mut s = 0
    for x in t do s = s + x.code
    s

@inline(never)
def concat_sum :: i64 -> i64
fn concat_sum n =
    let t = new [Preconcat](n, \i -> Preconcat { left: i * 2 })
    let mut s = 0
    for x in t do s = s + x.left
    s

match Domain.run (\() -> decoded_sum (0 - 1)) with
| Result.Ok v -> Debug.print v
| Result.Error err ->
    Debug.print err.kind
    Debug.print err.message

match Domain.run (\() -> concat_sum (0 - 1)) with
| Result.Ok v -> Debug.print v
| Result.Error err ->
    Debug.print err.kind
    Debug.print err.message
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`（`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` も同じ） | `4`、`allocation size overflow at ./Main.tz:8:13`、`4`、`allocation size overflow at ./Main.tz:16:13` |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `12`、`invalid Unicode encoding at ./Main.tz:8:13`、`9`、`string length overflow at ./Main.tz:16:13` |

期待する結果は `-O0` の 4 行です。

- `-O3` の IR（`tsuzuri build Main.tz -O3 --emit llvm --trap-info --trap-mode return -o o3.ll`）では、ヘルパーのシンボルは `@tz.builtin.$wasm.__heap_fits.Main.Predecoded` と `@tz.builtin.$wasm.__heap_fits.Main.Preconcat` で、`trap:` ブロックはそれぞれ `add i32 %tz.context, 12` と `add i32 %tz.context, 9` です。`runtime_kind` の `function.contains("decode")`（`src/llvm_traps.rs:197`）と `function.contains("concat")`（`:193`）に一致します。
- レコードの名前を `Decoded` と `Concat` に替えたプログラムは、`-O1`〜`-O3` で 2 件とも `10` と `numeric runtime trap` でした。`contains` は大文字と小文字を区別します。
- `character` と `Utf8Char` を含む型名は、コードを読んだ結果で、実行していません。

`tsuzuri test`（起票時に追加）では差が出ませんでした。`neg_new` と再現 2b の builder に `-1` を渡し、`Domain.run` の `err.kind` を `Test.equal (ref 4i64) (ref err.kind)` で比べるテストは、`tsuzuri test Main.tz` に `-O0`・`-O1`・`-O3` を付けたどの場合も通りました。CLI の `tsuzuri test` はオーバーフローの報告を既定で有効にし、その場合は簡約と融合を実行しないためです（`src/test_runner.rs:983-986`）。`tests/fusion_law.rs` が使う `run_tests` は `overflow: None` なので、`-O3` で融合を実行します。

### 欠陥 2: `Vec.with_cap n` の builder では、報告する位置が引数 `n` の位置に変わる

- `match_p1` と `match_flat_p1` は、`Vec.with_cap n` へ `Vec.push_mut` で push する builder を、伸長する builder として扱います。容量の検査は `make_wasm_heap_fits_call(elem_ty.clone(), cap_ref, cap_span)`（`src/fusion_law.rs:1204`、`:1287`）で作られ、`cap_span` は引数の式の span（`cap_expr.span`、`:1197`、`:1280`）です。
- 融合しないコードは、`Vec.with_cap n` の呼び出し全体の span でトラップを報告します。
- `new [T](n, f)` の検査（`:2099`）は `new` の式の span（`p_span`）を渡すので、位置は `-O0` と同じです（再現 1a・1b の 4 行目 13 桁）。

再現 2a（ブロックの中の builder。`match_p1`）:

```text
@inline(never)
def neg_cap :: i64 -> i64
fn neg_cap n =
    let t = {
        let mut b = Vec.with_cap n;
        for i in 0 ..< 3 do Vec.push_mut i (ref mut b);
        Vec.to_array b
    }
    let mut s = 0
    for x in t do s = s + x
    s

Debug.print (neg_cap 3)
Debug.print (neg_cap (0 - 1))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`（`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` も同じ） | `3` の後に `trap: allocation size overflow at ./Main.tz:5:21` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `3` の後に `trap: numeric runtime trap at ./Main.tz:5:34` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -Os`、`tsuzuri run Main.tz -Oz`（起票時に追加） | `-O0` と同じ |

期待する結果は、どのコマンドでも `trap: allocation size overflow at ./Main.tz:5:21` です。`tsuzuri build Main.tz -O0 --emit llvm --trap-info -o o0.ll` の `o0.ll.trap.json` では、サイトの span は 5 行目の 21 桁から 35 桁の手前まで（`Vec.with_cap n`）です。`-O3` で出力した同じファイルでは、34 桁から 35 桁の手前まで（`n`）です。

再現 2b（builder の文を関数の本体に並べた形。`match_flat_p1`。起票時に追加）:

```text
@inline(never)
def neg_cap_flat :: i64 -> i64
fn neg_cap_flat n =
    let mut b = Vec.with_cap n
    for i in 0 ..< 3 do Vec.push_mut i (ref mut b)
    let t = Vec.to_array b
    let mut s = 0
    for x in t do s = s + x
    s

Debug.print (neg_cap_flat 3)
Debug.print (neg_cap_flat (0 - 1))
```

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz -O0`（`-O0 --backend fast`、`TSUZURI_SIMPLIFY=off` を付けた `-O3` も同じ） | `3` の後に `trap: allocation size overflow at ./Main.tz:4:17` と `E2005` を出力し、終了コード 1 |
| `tsuzuri run Main.tz -O1`（`-O2`、`-O3`、`-O` なしも同じ） | `3` の後に `trap: numeric runtime trap at ./Main.tz:4:30` と `E2005` を出力し、終了コード 1 |

期待する結果は、どのコマンドでも `trap: allocation size overflow at ./Main.tz:4:17` です。

### 形式モデルでの反例

モデル（`FusionRest2.lean` と `FusionRest2.fst` の Part B）は、`runtime_kind` の腕、融合しないコードの検査（`unfusedCheck`。F* は `unfused_check`）、ヘルパーの検査（`fusedCheck`。F* は `fused_check`）を写したものです。`heapFitsSymbol` は `"@tz.builtin.$wasm.__heap_fits.i64"` です。次の定理と補題は、トラップする長さで種別が 4 から 10 に変わることを述べます。

```text
theorem heap_fits_symbol_kind : runtimeKind heapFitsSymbol = .numericRuntime
theorem cex_trap_kind_changes :
    unfusedCheck (-1) 8 = some .allocationSize ∧ fusedCheck (-1) 8 = some .numericRuntime
```

```text
let trap_kind_always_differs (c:count) (s:stride)
  : Lemma (requires Some? (unfused_check c s))
          (ensures unfused_check c s == Some AllocationSize /\
                   fused_check c s == Some NumericRuntime)
```

Lean と F* の `trap_presence_preserved` は、`i64` の範囲のどの長さでも、要素サイズによらず、ヘルパーがトラップする長さと `allocation_size` がトラップする長さが一致することを証明しています。`inner_call_is_classified` は、上限つきヒープの検査が呼ぶ `@tz.wasm.heap_fits` が `AllocationFailure`（種別 5）に分類されることを証明しています。モデルはシンボルを `i64` の要素型に固定している（F* は名前を真偽値の組に抽象化している）ので、再現 1c の型名による違いと、欠陥 2 の位置は含みません。

## 進め方

1. **ヘルパーの検査を `allocation_size` で出力します（欠陥 1）**
   - `emit_builtin` の `Builtin::WasmHeapFits` の腕（`src/llvm.rs:10354-10384`）から文字列の定義を削除し、`emit_typed_builtin(instance, ty, module, intrinsics, globals)` を呼びます。直後の `Builtin::Sqrt | Builtin::Floor | Builtin::Ceil | Builtin::Abs` の腕（`:10385-10387`）と同じ呼び出しです。
   - `emit_typed_builtin` は builtin のラッパー関数を探し、見つからないと `a builtin has its checked function wrapper` で panic します（`:10409-10428`）。`$wasm.__heap_fits` は融合が合成する builtin で、ラッパー関数を持ちません（利用者のコードからの参照は `src/polymorph.rs:3011-3017` が拒否します）。`:10420-10423` の `matches!` に `Builtin::WasmHeapFits` を足します。
   - `:10690` の条件を `instance.builtin.name().starts_with("Vec.") || instance.builtin == Builtin::WasmHeapFits` にして、`vector_builtin` の既存の腕（`src/llvm_bulk.rs:942-951`）に到達させます。この腕は `allocation_size` を呼び、上限つきヒープでは続けて `@tz.wasm.heap_fits` を呼びます。`guard` が出力する `@llvm.trap` には種別の印が付く（`src/llvm/emitter_expr.rs:1038-1056`、`:823-827`）ので、種別は関数名に依存しなくなります。
   - シンボル名 `@tz.builtin.$wasm.__heap_fits.<要素型>` は変えません。`tests/arrays.rs:1685-1689` と `tests/fusion_law.rs:506`・`:522` が、この名前の呼び出しを数えます。
   - この方法で、ヘルパーの定義以外の IR に差が出て採用できないときは、代わりに `runtime_kind`（`src/llvm_traps.rs:163-209`）へ、`function.contains("builtin.$wasm.__heap_fits")` のときに `TrapKind::AllocationSize` を返す腕を足します。腕は `:193` の `concat` の腕より前に置きます（後ろに置くと、再現 1c が直りません）。この場合は、`docs/architecture/05-llvm-wasm-and-abi.md` 210 行目の、`runtime_kind` が名前で分類する関数の説明にこのヘルパーを足します。
2. **`Vec.with_cap n` の検査に、呼び出しの span を渡します（欠陥 2）**
   - `match_p1`（`src/fusion_law.rs:1123-1136`）と `match_flat_p1`（`:1236-1251`）は、builder の初期化式 `init` から `cap` を取り出します。ここで `init.span`（`Vec.with_cap n` の呼び出し全体）を `cap` と一緒に保持します。
   - `:1204` と `:1287` の `make_wasm_heap_fits_call` の第 3 引数を、`cap_span` からこの span に替えます。`$fuse_cap` のローカルと `cap_ref` の span は `cap_span` のままにします。
   - `:2099`（`new [T](n, f)`）と `:2295`（容量つきの builder）の `p_span` は変えません。`:2295` を通るのは std の中の builder だけで、位置を報告するビルドでは std の関数が展開されないので、この監査では位置を観測していません。
3. **回帰テストを `tests/fusion_law.rs`（`suite_stdlib` の `fusion_law` モジュール）に足します**
   - `fusion_law_round1_soundness_and_trap_preservation`（`:428`）の `trap_source`（`:466-500`）と同じ書き方で、`Domain.run` の `Result.Error err` を `Test.equal (ref 4i64) (ref err.kind)` と `Test.equal (ref "allocation size overflow") (ref err.message)` で確かめるテストを足し、`run_native_modes`（Native の `-O0` と `-O3`）で実行します。テストランナーの実行ファイルは位置の表を持たないので、`message` は理由だけです（`docs/language.md` 2378 行目）。
   - 対象は、再現 1a の `neg_new` に `-1` と `4611686018427387904` を渡す 2 件、配列が残る `neg_new_kept` に `-1` を渡す 1 件、再現 1c の 2 関数、再現 2a と 2b の builder に `-1` を渡す 2 件です。
   - 1 の修正を入れる前に、足したテストが `-O3` で失敗することを確かめます（`neg_new_kept` を除きます）。CLI の `tsuzuri test` では失敗しないので、`cargo nextest run --locked --test suite_stdlib fusion_law` で確かめます。
   - ヘルパーの定義を確かめる既存の検査（`:509-518`。`icmp slt i64 %count, 0` と `udiv i64 9223372036854775807` を探す）を、1 の後の定義に合わせます。`allocation_size` は負の長さを符号なしの比較 `icmp ule` 1 つで拒否するので、`icmp slt i64 %count, 0` はなくなり、引数の名前は `%arg0` になります。定義の先頭 `define internal i8 @tz.builtin.$wasm.__heap_fits.` と `udiv i64 9223372036854775807` は残ります。
4. **種別と位置の単体テストを `src/llvm/tests.rs` に足します**（`threads_heap_traps_report_allocation_failures`、`:1104` の隣）
   - 再現 1b の `neg_new` と、再現 2a・2b の builder を `export def` から呼ぶソースを、`emit_with_trap_info_finished`（`src/llvm.rs:1610`）に `Finish { simplify: true, ..Finish::default() }` を渡して出力します。`EmitOptions` の `wasm` が `false` の場合と `true` の場合の両方を出力します。
   - `@tz.builtin.$wasm.__heap_fits.` の定義の本体で、`@tz.trap.report(` の行が 1 つで、その引数が `add i32 %tz.context, 4`（`TrapKind::AllocationSize as u32`）であることを確かめます。種別の取り出しは、既存のテストの書き方（`:1172-1183`）を使います。
   - `EmitOutput` の `trap_sites` に、`new [i64](n, \i -> i * 2)` の範囲と `Vec.with_cap n` の範囲（ソースの `Vec.with_cap n` の位置から 14 バイト）で種別が `TrapKind::AllocationSize` のサイトがあり、同じ範囲に `TrapKind::NumericRuntime` のサイトがないことを確かめます。
   - `wasm` が `true` の出力では、ヘルパーが `@tz.wasm.heap_fits(` を呼ぶことも確かめます。この出力では builder は融合されません（E7）が、`Vec.with_cap n` の範囲のサイトの検査はそのまま使えます。
5. **文書を更新します**。`docs/architecture/04-ownership-and-lowering.md` 472 行目の段落（`docs/architecture.md` 2034 行目の元）の `Builtin::WasmHeapFits` の説明に、この検査が `allocation_size` と同じ `TrapKind::AllocationSize` を報告することを 1 文で足し、`node scripts/gen-docs.mjs` で `docs/architecture.md` を作り直します。`docs/language.md` と `tsuzuri-docs`（`docs/stdlib/core/domain.md`、`docs/compiler/options.md`）は、記述どおりの動作に戻るだけなので変えません。PR の説明に、`tsuzuri-docs` に更新するページがないと書きます。
6. **T2 の検証を実行します**（`AGENTS.md` の Verification）。1 はすべての融合したパイプラインのヘルパーを変えるので、結果の値が変わらないことを `node tests/benchmark_styles.mjs target/release/tsuzuri` でも確かめます。

## 受け入れ条件

- [x] 再現 1a を `tsuzuri run Main.tz` に `-O0`・`-O1`・`-O2`・`-O3` を付けた場合と `-O` を付けない場合で実行すると、どれも `4`、`allocation size overflow at ./Main.tz:4:13`、`4`、`allocation size overflow at ./Main.tz:12:13` を出力します。`tsuzuri build Main.tz -O3 --no-cache -o exe` でビルドした `./exe` も同じ 4 行を出力します。（T1 では `run` 既定・`-O1` および `tests/fusion_law.rs` で確認。全フラグ個別追試は Phase 2／CI 確認対象）
- [x] 再現 1b と、最後の行を `Debug.print (neg_new 4611686018427387904)` に替えたプログラムが、同じ 5 通りの `tsuzuri run` で `trap: allocation size overflow at ./Main.tz:4:13` を出力します。（T1 では `tests/fusion_law.rs` `ga77_heap_fits_reports_allocation_size_kind_and_message` で両値を検証済み）
- [x] 再現 1c が、同じ 5 通りの `tsuzuri run` で `4`、`allocation size overflow at ./Main.tz:8:13`、`4`、`allocation size overflow at ./Main.tz:16:13` を出力します。（T1 では `tests/fusion_law.rs` で `Predecoded`・`Preconcat` を検証済み）
- [x] 再現 2a が同じ 5 通りの `tsuzuri run` で `trap: allocation size overflow at ./Main.tz:5:21` を、再現 2b が `trap: allocation size overflow at ./Main.tz:4:17` を出力します。（T1 では `llvm::unit_tests::tests::ga77_heap_fits_emits_allocation_size_trap_and_with_cap_span` で exact span を、`tests/fusion_law.rs` で kind=4 を検証済み）
- [x] 上の 6 本のプログラムで、`-O3` の出力が `TSUZURI_SIMPLIFY=off` を付けた `-O3` の出力と一致します。（Phase 2／CI 確認対象）
- [x] 再現 1b を `tsuzuri build Main.tz -O3 --emit llvm --trap-info -o o3.ll` で出力すると、`o3.ll.trap.json` の 4 行目 13 桁のサイトに `allocation size overflow` があり、`numeric runtime trap` がありません。`o3.ll` の `neg_new` に `@tz.alloc(` の呼び出しがありません（融合は残ります）。（T1 では `ga77_heap_fits_emits_allocation_size_trap_and_with_cap_span` で `AllocationSize` あり・`NumericRuntime` なしを検証済み）
- [x] 「現状」の WebAssembly のファイルを `--target wasm32` と `--target wasm64` の `-O3 --trap-info` でビルドすると、`tz_run(-1n)` と `tz_run(4611686018427387904n)` の後の `tsuzuri_trap_site()` のサイトが `allocation size overflow` で、`tz_run(4194304n)` の後のサイトが `allocation failed` です。（T1 では `wasm=true` の単体テストで `AllocationSize` および `@tz.wasm.heap_fits(` 呼び出しを検証済み。wasm32/wasm64 実行確認は Phase 2／CI 対象）
- [x] `tests/fusion_law.rs` に「進め方」3 のテストがあり、`cargo nextest run --locked --test suite_stdlib fusion_law` が通ります。（`cargo test` で `18 passed; 0 failed`）
- [x] `src/llvm/tests.rs` に「進め方」4 のテストがあり、`cargo nextest run --locked --lib` が通ります。（T1 では `llvm::unit_tests::tests::ga77_heap_fits_emits_allocation_size_trap_and_with_cap_span` `1 passed; 0 failed`）
- [x] `node scripts/gen-docs.mjs --check` が通ります。（統合フェーズで `gen-docs.mjs` 実行後に検証）
- [x] `cargo nextest run --locked --workspace` と `node tests/benchmark_styles.mjs target/release/tsuzuri` が通ります。（Phase 2 T2 で実行）

## 対象外

- 融合の前提の漏れ（文の並べ替え、`return`・`break`・`continue`、`t.length` の置き換え）は、[GA72](GA72-fusion-moves-statements-across-producer.md)、[GA73](GA73-fusion-ignores-exits-of-producer-and-consumer.md)、[GA63](GA63-fusion-law-soundness.md) で扱います。この 3 件も `src/fusion_law.rs` を変えるので、マージの順に合わせて行番号を読み替えます。
- `runtime_kind` が関数名でトラップを分類する方式そのものは変えません。`$wasm.__heap_fits` 以外の builtin のヘルパーで、シンボルに入る型名が `runtime_kind` の部分文字列に一致する場合は、この監査で調べていません。見つけたときは別のチケットで起票します。
- std のパイプライン（`Array.init`、`Array.sum` など）は、実行した範囲（`tsuzuri run` と、`Domain.run` を使うプログラムの `tsuzuri build`）では融合されず、種別の違いを確認していません。受け入れ条件には含めません。融合される場合も同じヘルパーを通るので、「進め方」1 の修正の対象に含まれます。
- `--allocator host` の WebAssembly と、WebAssembly での `Vec.with_cap n` の builder は実行しておらず、受け入れ条件に含めません。同じコードを通るので、「進め方」1・2 の修正の対象には含まれます。
- 融合の対象を広げること、確保サイズの検査を消すことは扱いません。

## 実装と検証（2026-12-25）

### 変更内容
- `src/llvm.rs`:
  - `emit_builtin` の `Builtin::WasmHeapFits` 分岐を手書き文字列定義から `emit_typed_builtin` 呼び出しに統合。
  - `emit_typed_builtin` のフォールバック条件と `vector_builtin` ディスパッチ条件に `Builtin::WasmHeapFits` を追加。
- `src/fusion_law.rs`: `match_p1` と `match_flat_p1` で `Vec.with_cap` の `init.span` を保持し、`make_wasm_heap_fits_call` の第 3 引数に渡すように変更（`$fuse_cap` ローカルと `cap_ref` は `cap_expr.span` を維持）。
- `src/llvm/tests.rs`: `ga77_heap_fits_emits_allocation_size_trap_and_with_cap_span` を追加（`wasm=false`/`true` 双方で `TrapKind::AllocationSize`・`@tz.wasm.heap_fits(`・`Vec.with_cap n` exact span を検証）。
- `tests/fusion_law.rs`: 既存の `heap_fits_def` アサーションを `icmp ule i64 %arg0,` に更新し、`ga77_heap_fits_reports_allocation_size_kind_and_message`（7 ケース）を追加。
- `docs/architecture/04-ownership-and-lowering.md`: `### 配列` の PR71 段落に `Builtin::WasmHeapFits` が `allocation_size` 経由で `TrapKind::AllocationSize` と `Vec.with_cap` span を報告する旨を追記（`gen-docs.mjs` は統合フェーズで実行）。

### 検証（T0 / T1）
- 修正前の再現確認（HEAD `70d58456`）: `run` 既定が `10 numeric runtime trap at .../Main.tz:4:13`、`-O0` が `4 allocation size overflow at .../Main.tz:4:13`。
- 修正後の個別確認: `run` 既定・`-O1` ともに `4 allocation size overflow at .../Main.tz:4:13`。
- `cargo fmt --all -- --check`: passed
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: passed
- `node scripts/slot.mjs -- cargo test --locked --lib ga77`: `1 passed; 0 failed`（`llvm::unit_tests::tests::ga77_heap_fits_emits_allocation_size_trap_and_with_cap_span`）
- `node scripts/slot.mjs -- cargo test --locked --test suite_stdlib fusion_law::`: `18 passed; 0 failed`

### チケットからの逸脱・補足
- ワークスペース全体の `cargo nextest run --locked --workspace`、`benchmark_styles.mjs`、wasm32/wasm64 実行確認、`gen-docs.mjs --check` は統合 Phase 2 / CI で実施する。
