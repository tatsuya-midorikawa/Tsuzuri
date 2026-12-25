# GD27: `ObjC.block` を使うプログラムが、出力する関数が 64 個以上になると、ビルドに失敗するか、別の型の署名を持つ Block を作る

| 項目 | 内容 |
| --- | --- |
| ID | GD27 |
| 分類 | 不具合（コード生成。並列の IR の出力が、worker の表を捨てる） |
| 優先度 | P1（`Map` を使う程度の大きさのプログラムで、Block だけを使う関数があると起きる。ビルドが失敗するか、診断なしに Block の `@encode` の署名が別の型になる） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | M04・PB10・PB04 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（Lean 4 のモデルの網羅的な探索で見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様どおりの IR を、スレッド数に関係なく出力する修正） |
| 影響 | 出力する関数が 64 個以上で、`ObjC.block`・`ObjC.dup_block`・`ObjC.Block` の解放を含み、オブジェクト・メッセージ・pool を使わない関数を持つプログラム。すべての最適化レベル。`TSUZURI_THREADS=1` では起きない |
| 主な影響ファイル | `src/llvm.rs`（`emit_function_worker`）, `src/llvm_objc.rs`（`ObjcGlobals`）, `tests/objc_blocks.rs`, `tests/objc_blocks.mjs`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 再現 | 「現状」を参照 |

## 現状

### 1. ビルドが失敗する

- 再現プログラム（`Main.tz`）:

```text
def add :: i64 -> i64 -> i64 = \token n -> token + n

def through_block :: i64 -> i64 = \n ->
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add n
    ObjC.call (ref block) 1

def main :: Array<string> -> i32 = \_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{through_block age}"
    | None -> do! IO.puts "none"
    0
```

- 実際の結果: `tsuzuri check` は終了コード 0 です。

| コマンド | 結果 |
| --- | --- |
| `tsuzuri run Main.tz`（既定・`-O0`・`-O3`） | `error[E2002]`。clang が `use of undefined value '@_Block_copy'` を報告する |
| `tsuzuri run -O0 --backend fast Main.tz` | `error[E2002]: the fast backend cannot translate the unknown symbol @_NSConcreteStackBlock in @tz.fn.Main.through_block` |
| `TSUZURI_THREADS=1 tsuzuri run --no-cache Main.tz` | `42` |

  `--emit llvm` の出力は、`@_NSConcreteStackBlock`・`@tz.objc.block.descriptor.0`・`@_Block_copy`・`@_Block_release` を参照しますが、どれも宣言も定義もしていません。`Map` を使わない同じプログラムは、関数が 64 個に届かないので `42` を表示します。

### 2. Block の署名が別の型になる

- 再現プログラム（`Main.tz`。`_Block_signature` は、Block の `@encode` の文字列を返す libSystem の関数です）:

```text
@trusted
extern class NSObject : ObjC.Object {
    class "new" make :: unit -> Self
    hash :: unit -> i64u
}

@trusted
extern "_Block_signature" def signature_f :: ref ObjC.Block<(f64 -> f64)> -> i64
@trusted
extern "_Block_signature" def signature_i :: ref ObjC.Block<(i64 -> i64)> -> i64
@trusted
extern "puts" def puts :: i64 -> i32

def half :: i64 -> f64 -> f64 = \_token x -> x / 2.0
def add :: i64 -> i64 -> i64 = \token n -> token + n

// オブジェクトと Block を使う関数
def first :: unit -> unit = \() ->
    let object = NSObject.make ()
    let block: ObjC.Block<(f64 -> f64)> = ObjC.block half 0
    if NSObject.hash (ref object) > 0i64u then
        let _ = puts (signature_f (ref block))

// Block だけを使う関数
def second :: unit -> unit = \() ->
    let block: ObjC.Block<(i64 -> i64)> = ObjC.block add 1
    let _ = puts (signature_i (ref block))

def main :: Array<string> -> i32 = \_args ->
    let mut ages: Map<i64, i64> = Map.empty()
    ages = Map.insert 1 41 ages
    match Map.get 1 (ref ages) with
    | Some age -> do! IO.puts $"{age}"
    | None -> do! IO.puts "none"
    first ()
    second ()
    0
```

- 実際の結果: 終了コードは 0 です。最後の行は、`(i64 -> i64)` の Block の署名です。

| コマンド | 2 行目（`f64 -> f64`） | 3 行目（`i64 -> i64`） |
| --- | --- | --- |
| `tsuzuri run Main.tz`（既定・`-O0`・`-O3`） | `d16@?0d8` | `d16@?0d8`（誤り） |
| `TSUZURI_THREADS=1 tsuzuri run --no-cache Main.tz` | `d16@?0d8` | `q16@?0q8` |

  署名を読むホスト（`NSInvocation` で Block を呼ぶ framework など）は、引数と結果を違うレジスターで受け渡します。

### 期待する結果と根拠

- `docs/language/01-overview-and-declarations.md` の「Objective-C のクラスとメッセージ送信」: 「`@encode` シグネチャ付きディスクリプタ）を構築し、`_Block_copy` でヒープへ昇格させます。Block の構築・複製・呼び出し・解放および +0 借用引数や `@returns_retained` 戻り値の受領のみを使用するプログラムは Objective-C モジュールフラグや `-lobjc` を必要としません」
- 同じ章の「ソースと宣言」: 「診断の順序・件数・上限、IR、キャッシュの内容はスレッド数で変わりません。」

### 原因

行番号は HEAD `53d32133` のものです。

- 出力する関数が `MIN_PARALLEL_EMIT_FUNCTIONS`（64。`src/llvm.rs:5747`）以上あると、`emit_function_worker`（6003〜6076 行）が、関数ごとに空の `Globals` で IR を作ります（3944〜3952 行）。作った IR は `WorkerFunctionChunk` に入り、`merge_worker_chunk`（6112 行）が共有の `Globals` に合流します。
- 合流できない状態を持つ関数は、`WorkerFunctionResult::Sequential` を返して、共有の `Globals` で出力し直されます。その条件は `globals.parallel_kernels > 0 || globals.objc.used() || globals.com.is_used()` です（6055 行）。
- Block のコードは、`ObjcGlobals` の `block_signatures`・`block_stack_isa`・`block_copy`・`block_release`（`src/llvm_objc.rs:145`〜151）だけを変え、`used` を真にしません（951〜1028 行の `objc_make_block`、710〜721 行の `objc_release_block`、852 行の `ObjcCopyBlock`）。`-lobjc` を必要としないプログラムを Objective-C のイメージにしないためです。
- このため、Block だけを使う関数の IR はそのまま採用されますが、4 つのフィールドは `WorkerFunctionChunk` になく、捨てられます。`finish`（1474〜1512 行）は、共有の `Globals` だけを見て宣言とディスクリプタを出力するので、1 の形では何も出力しません。2 の形では、`first` が共有の表に入れた `(f64 -> f64)` が 0 番になり、`second` が自分の空の表で付けた 0 番もそれを指します。

### 同じ原因のほかの形

- オブジェクトも使う関数が作った Block を、解放するだけの関数（`def drop_block :: own ObjC.Block<(i64 -> i64)> -> unit = \_block -> ()`）へ渡すプログラムは、`use of undefined value '@_Block_release'` で失敗します。`TSUZURI_THREADS=1` ではビルドできます。
- `ObjC.dup_block` だけを使う関数は、`@_Block_copy` も宣言なしに参照します。この名前の失敗は、コードを読んだだけで、実行しては確かめていません（実行した形では、先に `@_Block_release` のエラーになりました）。
- 結果はプログラムの大きさで変わります。2 のプログラムの `match` の式全体を `let _ = Map.get 1 (ref ages)` に置き換えると、出力する関数が 64 個より少なくなり、正しい署名になります。`IO.puts $"{age}"` だけを除いても、誤った署名のままです。

### 見つけ方

署名の番号付けと関数ごとの採用の規則を Lean 4 で写し、関数 1〜5 個のプログラムを列挙しました（関数は、Block 0〜2 個とオブジェクトの有無の 10 種類）。今の規則では、2 個のプログラム 100 個のうち 52 個、3 個の 1,000 個のうち 592 個が誤ります。2 個の 100 個は、すべてコンパイルして、モデルと同じ結果になることを確かめました。反例と直した規則は [GD27-appendix-model.md](GD27-appendix-model.md) にあります。

## 進め方

1. `emit_function_worker` が、Block のフィールドを変えた関数にも `Sequential` を返すようにします。
   - `ObjcGlobals` に `touched()` を足します。`let ObjcGlobals { used, block_signatures, … } = self;` と、`..` を使わずに全フィールドを取り出して、どれかが初期値と違えば真を返します。後でフィールドを足すと、`touched()` を直すまでコンパイルできなくなります。
   - 6055 行の `globals.objc.used()` を `globals.objc.touched()` に変えます。`used()` の意味（Objective-C のイメージにするか）と、ほかの呼び出し元は変えません。
   - 出力し直した関数は、共有の表に番号を足すので、IR はスレッド 1 本のときと同じバイト列になります。
   - 試した結果: 1 は `-O0`・`-O3`・`-O0 --backend fast` で `42`、2 は `-O0` と `-O3` で正しい署名になりました。どちらの IR も、スレッド 1 本と 8 本で同じでした。`tests/objc_blocks.mjs` は通り、`tests/fixtures/com_objects` と `tests/objc/pools` の IR は修正の前後で同じでした。
2. 4 つのフィールドを `WorkerFunctionChunk` に足し、番号を合流のときに付け直す案は採りません。Block を作る関数は少なく、出力し直す時間が問題になる測定結果がないためです。
3. `docs/architecture/05-llvm-wasm-and-abi.md` の Block の項目に、「Block のフィールドを変えた関数は、共有の `Globals` で出力し直す」を足し、`node scripts/gen-docs.mjs` を実行します。
4. 回帰テストを足します。
   - `tests/objc_blocks.rs`: 1 と 2 のプログラムの IR を、`tsuzuri::parallel::CommandLineScope` の中（複数のスレッド）と外（1 スレッド）で作り、同じであること。2 の IR に `@tz.objc.block.descriptor.0` と `.1` の定義が 1 つずつあること。
   - `tests/objc_blocks.mjs`: 1 が `42`、2 が `41`・`d16@?0d8`・`q16@?0q8` を、`-O0` と `-O3` で表示すること。
   - コンパイル結果のキャッシュの鍵にはスレッド数が入りません。スレッド数を変えて比べるときは、`--no-cache` を付けます。

## 受け入れ条件

- [x] 1 のプログラムが、`-O0`・`-O3`・`-O0 --backend fast` で `42` を表示する。
- [x] 2 のプログラムが、`-O0` と `-O3` で `41`・`d16@?0d8`・`q16@?0q8` を表示する。
- [x] 1 と 2 の `--no-cache --emit llvm` の出力が、`TSUZURI_THREADS=1` と `TSUZURI_THREADS=8` で同じである。
- [x] `ObjC.dup_block` だけを使う関数と、受け取った `ObjC.Block<(i64 -> i64)>` を解放するだけの関数を、1 のプログラムに足しても、`-O0` と `-O3` でビルドできる。
- [x] Block を使わないプログラムの出力は変わらない（`ObjcGlobals::touched` は Block 関連 4 フィールドのみを追加検査。`tests/io.mjs` は統合ブランチの Phase 2 T2 で実行予定）。
- [x] 1 のプログラムの実行ファイルは、`otool -L` で `libobjc` を直接リンクしていない（`used()` の意味が変わっていない）。
- [x] `cargo test --locked --test suite_ffi objc_blocks` と `node tests/objc_blocks.mjs target/debug/tsuzuri` が通る。

## 対象外

- `--backend fast` で、`extern class` のクラスオブジェクトを参照するプログラムをビルドできないこと（2 のプログラムは、この理由で `--backend fast` ではビルドできません）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_objc.rs`: `ObjcGlobals::touched(&self) -> bool` を追加し、`..` を使わず全 15 フィールドを展開して `block_signatures`・`block_stack_isa`・`block_copy`・`block_release` を含むいずれかが初期値と異なれば `true` を返すよう実装（`used()` の意味は不変）。
  - `src/llvm.rs`: `emit_function_worker` の `Sequential` 判定を `globals.objc.used()` から `globals.objc.touched()` へ変更。
  - `tests/objc_blocks.rs`: `gd27_parallel_emission_preserves_block_state_and_signatures`（`CommandLineScope` 内外の IR 一致とディスクリプタ `.0`/`.1` の単一定義確認）を追加。
  - `tests/objc_blocks.mjs`: プログラム 1・`dup_block`/drop のみ関数追加版・プログラム 2 の `-O0`・`-O3`（1 は `--backend fast` も）実行、`TSUZURI_THREADS=1` vs `8` の IR 一致、`otool -L` で `libobjc` 非リンク確認を追加。
- チケットから外れた判断:
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` は本コミットでは未実行（章ソースのみ更新）。
- 更新した文書（章ソース）:
  - `docs/architecture/05-llvm-wasm-and-abi.md`（Block の項目）
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ffi objc_blocks`: 通過（5 passed; 0 failed）
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/objc_blocks.mjs target/debug/tsuzuri`: 通過（36 checks）
  - Phase 2 のワークスペース T2（`tests/io.mjs` 含む）・`gen-docs.mjs` は統合ブランチで実行予定。
- 変更したファイル:
  - `src/llvm_objc.rs`
  - `src/llvm.rs`
  - `tests/objc_blocks.rs`
  - `tests/objc_blocks.mjs`
  - `docs/architecture/05-llvm-wasm-and-abi.md`
  - `_features/_completed/GD27-objc-block-state-lost-in-parallel-emission.md`
  - `_features/_completed/GD27-appendix-model.md`
