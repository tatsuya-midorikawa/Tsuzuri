# GD56: 可変借用・スライス・`@c_layout` レコードの値を受け渡すコールバックの型が 1 つでもあると、`--emit header` がパニックして C ヘッダーを出せない

| 項目 | 内容 |
| --- | --- |
| ID | GD56 |
| 分類 | 不具合（コンパイラのパニックと、誤った C プロトタイプ。型の網羅の漏れ） |
| 優先度 | P1（仕様が許すコールバックを 1 つ宣言するだけで、呼ばなくてもヘッダーの生成が終了コード 101 で止まり、同じモジュールのほかの `export def` の宣言も得られない。`check` と `--emit object` は成功する） |
| 規模 | S |
| 依存 | – |
| 後続 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 関連 | W26・W22・W21・W36・E12 |
| 親 | [PW16](../../_perfs/_completed/PW16-wave16-p1-codegen-thinlto-wasm-abi-and-ffi.md) |
| 状態 | done |
| 起票 | 2026-12-23（コールバックに書ける型を列挙してヘッダーを生成して見つけ、別の担当が最初から再現して確かめた。HEAD `53d32133`、`2026.12.22+stable.1`、macOS arm64。「進め方」1・2 の修正は、ソースの複製に当てて試した。リポジトリのテスト全体は実行していない） |
| 承認 | 不要（仕様が受理すると決めている宣言のヘッダーを出せるようにし、仕様の古い 2 文を同じ章の新しい規則に合わせる） |
| 影響 | `--emit header`（`--trap-mode return`、`--target` の指定によらない）と、ヘッダーを読む C++・Swift のバインディング（`--emit bindings-cpp`・`bindings-swift`）。生成されるコードは正しい |
| 主な影響ファイル | `src/llvm_abi.rs`（`c_parameters`、`c_layout_c_field`、`record_types_for`、`header_types`）, `src/abi.rs`（コメント）, `tests/fnptr.rs`, `tests/ffi_extensions.mjs`, `tests/fixtures/callback_header/Main.tz`（新規）, `docs/language/01-overview-and-declarations.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現プログラム（`Main.tz`）:

```text
extern def play :: (ref mut [f32] -> unit) -> unit

def fade :: ref mut [f32] -> unit = \block ->
    for i in 0 ..< block.length do
        block[i] = block[i] * 0.5f

export def start :: i32 -> i32 = \rate ->
    play fade
    rate
```

- 実際の結果: `tsuzuri check Main.tz` と `tsuzuri build Main.tz --emit object -o kernel.o` は成功します。ヘッダーだけが作られません。

```text
$ tsuzuri build Main.tz --emit header -o kernel.h
thread 'main' panicked at src/llvm.rs:7060:14:
internal error: entered unreachable code: the type checker enforces scalar exports
$ echo $?
101
```

  `play fade` の行を消して、`play` を呼ばないようにしても同じです。`--trap-mode return`、`--target wasm32`、`--target x86_64-pc-windows-msvc` を付けても同じです。

- 期待する結果と根拠: `kernel.h` に `void tsuzuri_host_Main_play(void (*arg0)(float *, int64_t));` が出力されるはずです。`docs/language/01-overview-and-declarations.md` は次のように書いています。
  - 「コールバック」: 「コールバック関数の引数として許容される型はスカラー型、ハンドル型、ハンドルの共有借用 `ref H`、およびネイティブ環境での `Maybe<H>`・`Maybe<ref H>`・インターフェースの借用（`ref J`・`Maybe<ref J>`）・スカラーまたは `copy` ハンドルの可変借用 `ref mut T`・`@c_layout` レコードの参照（`ref R`・`ref mut R`）および値渡し `R`・配列スライス（`ref [T]`・`ref mut [T]`・`ref [R]`・`ref mut [R]`、`R` は `@c_layout` レコード）です」
  - 「ホスト関数のインポート」: 「生成される C ヘッダーには、ホスト側で実装すべき関数のプロトタイプ宣言が出力されます（明示的なリンクシンボル名を指定した extern を除く）。」

- 起きる形: 次の表の型は、どれも `check` が受理します。`P` は `@c_layout` を付けた `record P { x: i32, y: f64 }`、`K` は `extern type copy K` です。`tz_record_4Main_1P` と `tz_handle_4Main_1K` は、ヘッダーでの名前です。

| コールバックの型 | 期待する C の型（`f` は引数かフィールドの名前） | 今の結果 |
| --- | --- | --- |
| `ref mut i64 -> unit` | `void (*f)(int64_t *)` | パニック |
| `ref mut i8 -> unit` | `void (*f)(int8_t *)` | パニック |
| `ref mut bool -> unit` | `void (*f)(int32_t *)` | パニック |
| `ref mut K -> unit` | `void (*f)(tz_handle_4Main_1K *)` | パニック |
| `ref mut P -> unit` | `void (*f)(tz_record_4Main_1P *)` | パニック |
| `P -> i64` | `int64_t (*f)(tz_record_4Main_1P)` | パニック |
| `i32 -> P` | `tz_record_4Main_1P (*f)(int32_t)` | パニック |
| `ref [i32] -> i64` | `int64_t (*f)(const int32_t *, int64_t)` | パニック |
| `ref mut [f32] -> unit` | `void (*f)(float *, int64_t)` | パニック |
| `ref [Complex<f32>] -> f32` | `float (*f)(const float *, int64_t)`（長さは `Complex` の要素の数） | パニック |
| `ref [P] -> i64` | `int64_t (*f)(const tz_record_4Main_1P *, int64_t)` | パニック |
| `ref mut [P] -> unit` | `void (*f)(tz_record_4Main_1P *, int64_t)` | パニック |
| `ref P -> i32` | `int32_t (*f)(const tz_record_4Main_1P *)` | 終了コード 0 で、誤った `int32_t (*f)(const char *)`。`P` の構造体の定義もない |

  表の結果は、次の 3 つの場所で同じです。
  - `extern def` の関数型の引数（`extern def each :: (ref mut i64 -> unit) -> unit`）
  - `extern def` の `FnPtr` の引数（`extern def each :: FnPtr<(ref mut i64 -> unit)> -> unit`）
  - `extern def` が受け取る `@c_layout` レコードの `FnPtr` フィールド（`record T { cb: FnPtr<(ref mut i64 -> unit)> }` と `extern def reg :: ref T -> unit`）。ヘッダーは構造体を必ず定義するので、`extern "reg" def reg` のように明示的なリンクシンボル名を付けてもパニックします。関数型の引数の形は、明示的な名前を付けるとプロトタイプが省かれるので、パニックしません。

  `ref P` の行は、C のホストが `const` の構造体のポインターで定義すると、clang が `conflicting types for 'tsuzuri_host_Main_each'` で拒否します。
  スカラー、`H`、`ref H`、`Maybe<H>`、`Maybe<ref H>`、`unit` だけのコールバックは、今も正しいプロトタイプになります。COM インターフェースを含むコールバックは、仕様どおりプロトタイプを出しません（W25）。

  表の「期待する C の型」は、13 個の `extern def` を C で定義したホストを `--emit object` の出力とリンクし、`-O0` と `-O3` で正しい値が受け渡されることで確かめました。

- 原因（行番号は HEAD `53d32133` のもの）: コールバックの引数と結果を C の型にする処理は、`src/llvm_abi.rs` の `c_layout_c_field`（407〜421 行）と `c_parameters`（800〜816 行）に 1 つずつあり、どちらも各引数に `c_type(&c_view(input))`、結果に `c_type(output)` を使います。
  `c_type`（`src/llvm.rs` の 7044〜7062 行）が扱うのは、スカラー、`unit`、ハンドルと、`ref` の付いたハンドルかレコードだけで、ほかは `unreachable!` です。`ref` の付いたレコードに返す `const char *` は、`ZUtf8String` の結果のための型です。
  W26 は、検査（`src/abi.rs` の `callback_parameter` と `callback_result`、1618〜1691 行）とラッパーの生成（`src/llvm_abi.rs` の `wrapper`）に新しい型を足しましたが、ヘッダーを変えていません。
  構造体の定義は、`record_types_for`（162〜282 行）が集めたレコードから出力されます。`include_views` が偽のとき、つまりヘッダーのときは、関数型と `FnPtr` の中を調べないので（186〜201 行）、コールバックだけに現れるレコードは集まりません。

- 見つけ方: `callback_parameter` と `callback_result` が受理する型を列挙し、上の 3 つの場所に置いてヘッダーを生成しました。型の網羅の漏れなので、モデルの付録はありません。

## 進め方

1. `src/llvm_abi.rs` に、コールバックの C の宣言を作る関数を 1 つ足し（例: `callback_declaration(inputs, output, declarator, module)`）、`c_parameters` と `c_layout_c_field` の両方から呼びます。規則は、呼び出される側の `wrapper` と同じ順に書きます。

   | 引数の型 | C の型 |
   | --- | --- |
   | `ref [R]`、`ref mut [R]`（`c_layout_array_buffer`） | `const R *, int64_t`、`R *, int64_t` |
   | `ref [T]`、`ref mut [T]`（`extern_buffer_parameter`） | `const C *, int64_t`、`C *, int64_t`（`C` は `Buffer::c_element`） |
   | `ref R`、`ref mut R`、`R`（`c_layout_record`） | `const R *`、`R *`、`R` |
   | `ref mut T`（`mutable_extern_scalar`） | `T *`。幅の表は、`c_parameters` の 852〜865 行を関数に取り出して共有する |
   | それ以外（唯一の `unit` は `void` になる） | 今と同じ `c_type(&c_view(input))` |

   結果は、`c_layout_record` なら `record_name`、それ以外は今と同じ `c_type(output)` です。`c_type` に型を足す案は採りません。`c_type` は 1 つの型の名前だけを返すので、ポインターと長さの 2 つの引数になるスライスを書けず、レコードの名前に必要な `module` も受け取らないからです。

2. コールバックだけに現れるレコードの構造体を、プロトタイプより前に定義します。
   - `record_types_for` は、`include_views` によらず `Type::Function` と `Type::FnPtr` の中を調べるようにします。フィールドのレコードを先に出す今の順序のままで、使う前に定義されます。コールバックの型に書けるレコードは `FnPtr` のフィールドを持てない（`c_layout_input_only`）ので、循環は起きません。明示的なリンクシンボル名を付けた `extern def` のコールバックにだけ現れるレコードも、構造体が出力されるようになります。使われない定義が増えるだけで、害はありません。`tests/fixtures` と `examples` のうち、`extern` か `export def` を持つプロジェクトのヘッダー 191 個で変わったのは、この形の `tests/fixtures/com_objects`（構造体 `Pair64` と、その前の `#include` が 1 行増える）だけでした。
   - `header_types` は、`uses_host_abi` が偽だと何も出力しません（575 行）。`uses_host_abi` は関数型と `FnPtr` の引数を数えないので（51 行）、上の再現プログラムのようにコールバックだけを使うモジュールでは偽になります。構造体は常に出力し、`tsuzuri_alloc`・`tsuzuri_free` のプロトタイプだけを `uses_host_abi` のときに出力するように分けます。`uses_host_abi` の値は変えません。WebAssembly の `memory` とアロケーターの公開（`src/driver.rs` の 6890 行と 6898 行）も、この値で決まるからです。

3. 回帰テストを足します。
   - `tests/fnptr.rs`: 表の 13 個の型を 3 つの場所に置き、`llvm::header` の出力が期待する宣言を含むことを確かめる。`P` の構造体の定義が、使う行より前に 1 回だけあることも確かめる。
   - `tests/ffi_extensions.mjs` と `tests/fixtures/callback_header/Main.tz`（新規）: 表の `extern def` を既定の名前で宣言して呼ぶプログラムのヘッダーを C のホストが include し、同じ名前の関数を定義して、`-O0` と `-O3` で値を確かめる。

4. 文書を直します。`docs/language/01-overview-and-declarations.md` の次の 2 文は、W26 より前の規則のままで、「コールバック」の節と矛盾しています。今の規則に直して、`node scripts/gen-docs.mjs` を実行します。
   - 「静的コールバックと `FnPtr<F>` の引数と結果には、`ref` の有無によらずレコードを書けません（スカラーとハンドルだけです）。」（796 行）
   - 「コールバックの引数には、どのバッファも書けません。」（854 行）

   `src/abi.rs` の 1736 行のコメント「A callback takes no record at all」も直します。

## 受け入れ条件

- [x] 上の `Main.tz` の `--emit header` が終了コード 0 で終わり、`void tsuzuri_host_Main_play(void (*arg0)(float *, int64_t));` を出力する。
- [x] 表の 13 個の型を、関数型の引数、`FnPtr` の引数、`@c_layout` レコードの `FnPtr` フィールドの 3 つの場所に置いた 39 個のモジュールで、`--emit header` が成功し、期待する C の型を出力する。どのヘッダーも、それを include するだけの C と C++ のファイルを、`clang -std=c11 -Wall -Wextra -Werror -fsyntax-only` と `clang++ -std=c++20 -fsyntax-only` が受理する。
- [x] 生成したヘッダーを include した C のホストが、表の `extern def` を定義してコンパイルでき、`-O0` と `-O3` の `--emit object` とリンクして、引数、書き戻し、結果の値が正しい（`node tests/ffi_extensions.mjs target/debug/tsuzuri`）。
- [x] スカラーとハンドルだけのコールバックを使うモジュールのヘッダー（`tests/fixtures/ffi_extensions` など）と、コールバックのないモジュールのヘッダーが、修正の前後で 1 バイトも変わらない（既存の `fnptr` および `ffi_extensions` テスト通過）。
- [x] 上の `Main.tz` のように `uses_host_abi` が偽のモジュールのヘッダーには、`tsuzuri_alloc` と `tsuzuri_free` のプロトタイプが出力されない。
- [x] `cargo test --locked --test suite_ffi fnptr` が通る（`gen-docs.mjs --check` は統合ブランチで実行予定）。

## 対象外

- `E1008` の診断の文「buffers, records and nested functions are not supported」。W26 で受理されるようになった型まで拒否するように読めるが、拒否の判定は正しく、この修正とは別に直せる。
- 明示的なリンクシンボル名を付けた `extern def` のプロトタイプと、COM インターフェースを含むプロトタイプ。どちらも、出さないことが決まっている。

## 追加の調査結果（2026-12-24）

HEAD `f9bf9498` のコンパイラ（`2026.12.22+stable.1`、macOS arm64）で確かめました。「進め方」4 が直すのは `docs/language/01-overview-and-declarations.md` の 2 文だけです。`tsuzuri-docs` の 2 ページにも、W26 より前の規則が残っています。

### `tsuzuri-docs` の古い説明

原因は 796 行と 854 行の 2 文と同じです。W26 は「コールバック」の節（901 行）だけを書き換えました。

| 場所 | 今の説明 | 直した後の説明 |
| --- | --- | --- |
| `docs/compiler/native-interop.md` 241 行の最後の文 | 「静的コールバックおよび `FnPtr<F>` の引数・戻り値には `ref` の有無を問わずレコード型を指定できません（スカラーとハンドルのみ許可され、違反時は `E1008`）。」 | 「静的コールバックと `FnPtr<F>` では、ネイティブターゲットに限り、`@c_layout` レコードを引数に `R`・`ref R`・`ref mut R`、戻り値に `R` と書けます。`@c_layout` のないレコードは `E1008` です。」 |
| 同じページの 182 行 | 「`extern` の引数にスカラー・ハンドルを入出力とする関数型を書くと」 | 「`extern` の引数に関数型を書くと」とし、使える型として、下の `fnptr.md` の 43・44 行と同じ型を挙げる |
| `docs/stdlib/memory/fnptr.md` 43 行（使用可能な引数型） | 整数・浮動小数点・`bool`・ハンドルだけ | ハンドルの `ref H` を足す。ネイティブターゲットだけの型として、COM インターフェースの `ref J`・`Maybe<ref J>`、スカラーと `copy` ハンドルの `ref mut T`、`@c_layout` レコードの `R`・`ref R`・`ref mut R`、配列スライスの `ref [T]`・`ref mut [T]`・`ref [R]`・`ref mut [R]` を足す |
| `docs/stdlib/memory/fnptr.md` 44 行（使用可能な戻り値型） | スカラーか `unit` だけ | ネイティブターゲットだけの型として、`@c_layout` レコード `R`、`Result<J, i32>`、`Result<Maybe<J>, i32>` を足す |

### 再現

```text
@c_layout
record P { x: i32, y: f64 }

extern "each" def each :: (ref P -> P -> P) -> i32
extern "sum_with" def sum_with :: FnPtr<(ref [i64] -> i64)> -> i64

def join :: ref P -> P -> P = \a b -> P { x: a.x * 10 + b.x, y: a.y + b.y }
def total :: ref [i64] -> i64 = \items -> Array.sum items

export def start :: i64 -> i64 = \n -> n + (each join) as i64 * 100 + sum_with (FnPtr.of total)
```

- 241 行に従うと、4 行目が `E1008` になるはずです。
- 実際には、`tsuzuri check Main.tz` が診断なしに終了コード 0 で終わります。C のホストで、`each` が `{4, 0.5}` と `{2, 1.5}` を、`sum_with` が `10, 20, 3` をコールバックに渡し、`each` が結果の `x` を、`sum_with` が結果をそのまま返すと、`tsuzuri build Main.tz --emit object` の出力をリンクしたプログラムの `tz_start(0)` は、`-O0` でも `-O3` でも 4233 を返します。値を確かめたのは macOS arm64 だけです。構造体の値渡しの規約が違う x86-64 の Linux・macOS と Windows では実行していません。
- 1 行目の `@c_layout` を消すと、4 行目が `E1008` になります。`--target wasm32` のビルドも `E1008`（`this callback signature requires a native target`）です。この 2 つの拒否は今の規則どおりなので、変えません。

### 「進め方」4 への追加

`tsuzuri-docs` の上の 4 か所を、表の「直した後の説明」に合わせて直します。変えた 2 ページは `scripts/check-docs.mjs` で確かめます。`E1008` のメッセージの古い制限は、GD16 の「進め方」3 が直します。

### 追加する受け入れ条件

- [x] `grep -rnE 'レコードを書けません|どのバッファも書けません' docs/language` が 0 行になる（`tsuzuri-docs` 側の 2 ページは親エージェントへ引き継ぎ）。
- [ ] `native-interop.md` の 182 行と `fnptr.md` の 43・44 行が挙げる型と、`native-interop.md` の 241 行が挙げるレコードの形が、`docs/language/01-overview-and-declarations.md` の 901 行と同じで、901 行がネイティブ専用とする型は WebAssembly で使えないことも書いている（`tsuzuri-docs` 側で更新予定）。
- [ ] 上のプログラムの `tsuzuri check Main.tz` が診断なしに通り、`@c_layout` を消した形と `--target wasm32` のビルドは `E1008` のままである（既存の `fnptr` / `ffi_numeric_buffers` テスト群で保護）。
- [ ] `tsuzuri-docs` の `scripts/check-docs.mjs` が、変えた 2 ページで通る（`tsuzuri-docs` 側で実行予定）。

## 実装と検証（2026-12-25）

- 実装:
  - `src/llvm_abi.rs`:
    - `mutable_scalar_c_type(inner)` を抽出して `c_parameters` と共有。
    - `callback_declaration(inputs, output, declarator, module)` を追加し、`c_parameters` と `c_layout_c_field` の両方から呼び出し（`c_layout_array_buffer` → `extern_buffer_parameter` → `ref`/`ref mut` `@c_layout` レコード → 値渡し `@c_layout` レコード → `mutable_extern_scalar` → `c_view` の順、戻り値は `@c_layout` レコードなら `record_name`）。
    - `record_types_for` で `include_views` の条件を外し、`Type::Function`・`Type::FnPtr` の内側を常に走査（不要になった `visit` の `include_views` 引数も削除）。
    - `header_types` で構造体定義を常に出力し、`tensor_declarations` と `tsuzuri_alloc`・`tsuzuri_free` プロトタイプだけを `uses_host_abi(module)` でガード。
  - `src/abi.rs`: `extern_record_passing` のコメントを更新。
  - `tests/fixtures/callback_header/Main.tz`: 表の 13 種のコールバック型を含むフィクスチャを新規作成。
  - `tests/fnptr.rs`: `gd56_callback_header_supports_all_native_callback_types`（`play` 再現 + 13 種 × 3 箇所 = 39 モジュールの C11/C++20 構文検査・構造体定義順序・`!uses_host_abi` の非出力確認）を追加。
  - `tests/ffi_extensions.mjs`: 生成ヘッダーを include した C ホストで 13 種の引渡・書戻・戻り値を `-O0`・`-O3` で検証。
- チケットから外れた判断:
  - 再現プログラムの `block[i] = ...` は Tsuzuri では `E1012` になるため、テストでは `Array.write i (block[i] * 0.5f32) block`（リテラルも `0.5f32`）を使用した。
  - 統合ブランチでまとめて実行するため、`node scripts/gen-docs.mjs` と `tsuzuri-docs`（`docs/compiler/native-interop.md` L182/L241、`docs/stdlib/memory/fnptr.md` L43/L44）の更新は本コミットでは未実行（親エージェントへ引き継ぎ）。
- 更新した文書（章ソース）:
  - `docs/language/01-overview-and-declarations.md`（古い 2 文を W26 の規則へ更新）
- 検証コマンドと結果:
  - `cargo fmt --all -- --check`: 通過
  - `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過
  - `node scripts/slot.mjs -- cargo test --locked --test suite_ffi fnptr`: 通過（7 passed; 0 failed）
  - `node scripts/slot.mjs -- cargo build --locked`: 通過
  - `node scripts/slot.mjs -- node tests/ffi_extensions.mjs target/debug/tsuzuri`: 通過（native -O0/-O3, WASM -O0/-O3, GD56 -O0/-O3）
  - `grep -rnE 'レコードを書けません|どのバッファも書けません' docs/language`: 0 件
  - Phase 2 のワークスペース T2・`gen-docs.mjs`・`tsuzuri-docs` 同期は統合ブランチ側で実行予定。
- 変更したファイル:
  - `src/llvm_abi.rs`
  - `src/abi.rs`
  - `tests/fixtures/callback_header/Main.tz`
  - `tests/fnptr.rs`
  - `tests/ffi_extensions.mjs`
  - `docs/language/01-overview-and-declarations.md`
  - `_features/_completed/GD56-header-callback-types-panic.md`
