# GD26: `Com.clone (make 7)` のように、一時値を `Com.clone`・`Com.cast` へ渡すと、`check` は通るのに `run` と `build` でコンパイラーが panic する

| 項目 | 内容 |
| --- | --- |
| ID | GD26 |
| 分類 | 不具合（コンパイラーの panic。型検査が受理した呼び出しの LLVM への変換漏れ） |
| 優先度 | P1（インターフェースを返す関数の結果をそのまま `Com.clone`・`Com.cast` へ渡す、COM の普通の書き方で、必ず panic する。診断も回避方法も表示されない） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | W25・W26・W01・M21 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（COM の組み込み関数に渡せる引数の形を順に実行して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が受理すると決めているプログラムを動かす修正） |
| 影響 | `Com.clone` と `Com.cast` の引数が、名前の付いていない一時値のとき。LLVM のバックエンドと `--backend fast`、すべての最適化レベル、ホスト向けと `--target x86_64-pc-windows-msvc` |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`（`FunctionEmitter::call`）, `tests/com_interfaces.rs`, `tests/fixtures/com_interfaces/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`。ホストのコードは不要です）:

```text
extern interface ICounter : Com.IUnknown "7d3a11c0-5b0e-4f4d-9a61-0c3b2a190001" {
    value :: unit -> i32
}

def value_impl :: ref ICounter -> i64 -> i32 = \_self token -> token as i32

def make :: i64 -> ICounter = \n -> Com.object n (ICounter.Methods { value: FnPtr.of value_impl })

def main :: Array<string> -> i32 = \_args ->
    let copy = Com.clone (make 7)
    do! IO.puts $"{ICounter.value (ref copy)}"
    0
```

- 実際の結果: `tsuzuri check` は終了コード 0 です。`tsuzuri run`（既定・`-O0`・`-O3`・`--backend fast`）、`build`、`--emit llvm` は、どれも次の panic で終わります。

```text
thread 'main' panicked at src/llvm/emitter_expr.rs:3500:44:
internal error: entered unreachable code: builtin values are lifted before LLVM
```

- 期待する結果と根拠: `7` を表示します。
  - `docs/language/03-types-and-memory.md` の「呼び出し引数の暗黙の借用」: 「名前の付いていない一時値も `ref T` の仮引数（既定の読み取り引数を含む）へ渡せます。呼び出しの結果、二項・単項の演算、`as` によるキャスト、`@checked`、`if`・`match`・`try`・ブロックの値は一時値として共有借用され、呼び出しの後に解放されます。」
  - `docs/language/01-overview-and-declarations.md` の「COM インターフェースと vtable 呼び出し（W25）」は、`Com.clone :: ref I -> I` と `Com.cast :: ref I -> Result<J, i32>` を、この規則の例外にしていません。
- 原因（行番号は HEAD `53d32133` のもの）:
  - 借用される一時値は、`src/constants.rs` の `temporary_borrows`（877 行）で `TypedExprKind::BorrowOperand` になります。
  - `src/llvm/emitter_expr.rs` の `FunctionEmitter::call` は、引数に `BorrowOperand` が 1 つでもあれば、`comparison_call` を呼んで戻ります（5883〜5888 行）。`Com` の組み込み関数を `com_builtin` へ送る分岐（`is_com()`）は、その後の 5922〜5927 行にあるので、到達しません。
  - `comparison_call`（5622 行）は、利用者の関数でない呼び出し先を関数値として評価します。`FunctionRef::Builtin` の関数値は、LLVM への変換より前に `src/closures.rs` がラッパー関数に置き換える約束なので、3500 行の `unreachable!` に当たります。`is_com()` の組み込みは、直接の呼び出しだけを許すので、`src/closures.rs`（876〜895 行と 1306〜1319 行）が置き換えません。
  - `com_builtin`（`src/llvm_com.rs:1000`）の `Com.clone`・`Com.cast` の分岐は、`BorrowOperand` を `operand_borrow` で受け、呼び出しの後に `release_operands` で解放します。必要な処理はすでにあり、呼ばれていないだけです。
- 同じ原因のほかの形（どれも同じ panic）:

| 式 | 期待する結果 |
| --- | --- |
| `Com.clone (ref (make 7))` | 7 |
| `Com.clone (Com.clone (ref first))`（`let first = make 7`） | 7 |
| `Com.clone (ref (box 7).it)`（一時値のレコードのフィールド。`record Box { it: ICounter }`） | 7 |
| `Com.clone (if args.length < 9 then make 7 else make 8)`（`args` は `main` の引数） | 7 |
| `let r: Result<Com.IUnknown, i32> = Com.cast (make 7)` | `Ok` |
| `let r: Result<Com.IUnknown, i32> = Com.cast (ref (make 7))` | `Ok` |

  一時値に名前を付ける `let first = make 7` と `Com.clone (ref first)` は動きます。`ICounter.value (make 9)` のようなメソッドの呼び出しは、一時値でも動きます。`ObjC.call` と `ObjC.dup_block` も、Block を返す関数の結果をそのまま渡して動きます。`make 7 |> Com.clone` は `E1008`（直接の呼び出しだけを許す）で、仕様どおりです。
- 見つけ方: 引数の形を変えて実行しました。モデルは使っていないので、付録はありません。

## 進め方

1. `FunctionEmitter::call` の `is_com()` の分岐を、`BorrowOperand` を調べる 5883 行の `if` より前へ移します。規則は「`Com` の組み込み関数の直接の呼び出しは、引数の形に関係なく `com_builtin` が変換する」です。
   - 直前の `try_emit_direct_output` より前へは動かしません。この関数が受け取る呼び出しは変わらないので、今動いている形の IR は同じです。
   - `Com.create`・`Com.object`・`Com.iid` は `ref` の引数を取らないので、影響を受けません。
   - `is_objc()` の分岐は動かしません。`ObjC` の関数は、一時値の形を実行して確かめた範囲では動いています。
   - 試した結果: 再現プログラムと表の 6 つの形が、既定・`-O0`・`-O3`・`-O0 --backend fast` のすべてで期待する結果になり、`tests/com_objects.mjs` と `tests/com_interfaces.mjs` が通りました。`tests/fixtures/com_objects` と `tests/fixtures/com_interfaces` の IR は、修正の前後で同じでした。
2. 回帰テストを足します。
   - `tests/com_interfaces.rs`: 再現プログラムと表の 6 つの形から LLVM IR を作り、`clone` の `AddRef`（スロット 1）の呼び出しの後に、一時値の `Release`（スロット 2）が 1 回あること。
   - `tests/fixtures/com_interfaces/Main.tz`: 表の 6 つの形を、C のホストのオブジェクト（`tzcom_counter_create`）を返す関数で書いて足します。この fixture は、値が合い、生きているオブジェクトの数 `tzcom_live_count` が 0 のときだけ終了コード 42 で終わるので、解放漏れが検出されます。`tests/com_interfaces.mjs` が `-O0` と `-O3` で実行します。
   - `Com.object` で作ったオブジェクトでは、解放漏れを検出できません。`Com.object` は `malloc` を直接呼び（`src/llvm_com.rs:1210`）、`--allocator counting` はこの確保を数えません。

## 受け入れ条件

- [x] 再現プログラムが、`-O0`・`-O3`・`-O0 --backend fast` で `7` を表示し、終了コード 0 で終わる。
- [x] 表の 6 つの形が、`-O0` と `-O3` で「期待する結果」になる。
- [x] 表の 6 つの形をホストのオブジェクトで書いて足した `tests/fixtures/com_interfaces/Main.tz` で、`node tests/com_interfaces.mjs target/debug/tsuzuri` が通る（終わりの `tzcom_live_count` が 0）。
- [x] 再現プログラムの `--emit llvm --target x86_64-pc-windows-msvc` が、終了コード 0 で終わる。
- [x] 一時値を使わない呼び出しの IR は変わらない（`is_com()` 分岐を `BorrowOperand` 検査より前へ移動しただけ。`com_objects` / `com_interfaces` 通過）。
- [x] `cargo test --locked --test suite_ffi com_` と `node tests/com_objects.mjs target/debug/tsuzuri` が通る。

## 対象外

- `Com.clone`・`Com.cast` を関数値として使うこと、パイプラインの右辺に書くこと（今の `E1008` のまま）。
- 最上位のコードで、継承したメソッドを派生の名前で呼べない問題（GD30）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm/emitter_expr.rs`: `FunctionEmitter::call` で、`instance.builtin.is_com()` 分岐を `BorrowOperand` チェック（`comparison_call`）より前、`try_emit_direct_output` の直後へ移動。
  - `tests/com_interfaces.rs`: `gd26_com_clone_and_cast_of_temporaries_emit_addref_then_release`（再現 + 表の 6 形で、`x86_64-pc-windows-msvc` 向けに `AddRef` スロット 1 / `QueryInterface` スロット 0 と一時値 `Release` スロット 2 を確認）を追加。
  - `tests/fixtures/com_interfaces/Main.tz`: `run_temporary_borrows`（表の 6 形すべてをホストの COM オブジェクトで実行し、`live_count () == 0 && diff.allocs == diff.frees` で検証）を追加。
- 更新した文書:
  - なし（既存仕様どおりの動作への修正）。
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ffi com_`: 通過（12 passed; 0 failed）
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/com_objects.mjs target/debug/tsuzuri`: 通過（native -O0/-O3 + counting）
  - `node scripts/slot.mjs -- node tests/com_interfaces.mjs target/debug/tsuzuri`: 通過（native -O0/-O3 + live == 0）
  - 再現プログラム: `-O0`・`-O3`・`-O0 --backend fast` で `7`、`--emit llvm --target x86_64-pc-windows-msvc` 通過。
- 変更したファイル:
  - `src/llvm/emitter_expr.rs`
  - `tests/com_interfaces.rs`
  - `tests/fixtures/com_interfaces/Main.tz`
  - `_features/_completed/GD26-com-clone-cast-of-temporary-panics.md`
