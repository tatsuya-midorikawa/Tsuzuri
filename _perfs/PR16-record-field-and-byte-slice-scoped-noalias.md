# PR16: `ref mut` レコード内所有配列フィールドとバイト書き込みの Scoped `noalias` 拡張

| 項目 | 内容 |
| --- | --- |
| ID | PR16 |
| 分類 | 実行速度（所有権に基づく LLVM エイリアス解析強化・LICM／LoadCombine 促進） |
| 優先度 | P1（C の `uint8_t*` エイリアス制約を Tsuzuri の所有権証明で超え、状態構造体＋出力バッファのホットループを高速化する） |
| 規模 | M |
| 依存 | [PR01](_completed/PR01-ownership-facts.md), [A13](../_features/_completed/A13-exclusive-borrow-fields.md), [A31](../_features/_completed/A31-in-place-writes-keep-stored-borrows.md), [A39](../_features/_completed/A39-field-exclusive-borrow.md) |
| 後続 | – |
| 関連 | [PR10](_completed/PR10-bounds-check-assert-mask-and-field-length.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-deflate` を参考にした DEFLATE 実装の `CompressFast`・`Inflate` 逆アセンブルと `src/llvm_facts.rs` 精査から起票） |
| 承認 | 不要（型・所有権・借用から 100% 静的に証明済みの非エイリアス事実のみを LLVM メタデータとして付与する内部最適化） |
| 改善する劣位 | `src/llvm_facts.rs` が直接のスカラー参照／スライス引数にしか `noalias` スコープを付けず、`ubyte` ストアに TBAA も付かないため、`out: ref mut [ubyte..]` への書き込みのたびに `st: ref mut State` 内の配列記述子や所有配列要素・`input` が書き換わりうると LLVM に誤認される |
| 主な影響ファイル | `src/llvm_facts.rs`, `tests/ownership_facts.rs`（または既存 PR01 テスト）, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/control`、状態レコード（複数配列フィールド保持）を更新しながらバイトスライスへ書き出す圧縮・シリアライズカーネル（native `-O3`・WASM `-O3`） |

## 目的

[PR01](_completed/PR01-ownership-facts.md) が導入した `src/llvm_facts.rs` の Scoped `noalias`（`!alias.scope` / `!noalias`）を拡張し、以下を LLVM に伝達する。

1. `ref mut Record` / `ref Record` 引数自体のスロット記憶域と、`ubyte` スライス等を含む他引数のバッファ記憶域が互いに素であること。
2. 借用や共有所有を含まないレコードが一意所有する各 `[T]` / `Vec<T>` フィールドの要素バッファ同士、および他引数のスライス／参照先が互いに素であること。

これにより、C 言語では `char*`（`uint8_t*`）のエイリアス特例と構造体フィールド `restrict` 非対応のせいで阻害されやすい **ベースポインタのループ外ホイスト（LICM）** や **ストア越しのロード結合・レジスタ保持** を引き出す。

## 現状

- `src/llvm_facts.rs` を調査した結果、次の 2 つの制限が重なっている：
  1. `tbaa_scalar`（348 行）は `"i16" | "i32" | "i64" | "i128" | "float" | "double"` のみに TBAA を付け、バイト（`i8` / `ubyte`）アクセスは無タグ（omnipotent byte）としている。
  2. `provenance`（394〜420 行）は関数引数のうち「直接のスカラー参照 `ref T`」または「直接のスカラースライス `ref [T]` / `ref mut [T..]`」だけを `roots` に登録し、**`Type::Record` への参照（例: `st: ref mut FastState`）や、そのフィールドから読み出した所有配列 `%tz.array` のデータポインタは一切追跡していない**。
- このため、たとえば `fn compress_chunk (input: ref [ubyte]) (out: ref mut [ubyte..]) (st: ref mut FastState)` において：
  - `out` と `input` の間には `noalias` スコープが付くものの、`out` と `*st`（`%tz.array` 記述子 `{ ptr, i64 }` が格納されたレコード本体）の間にも、`out` と `st.tab` / `st.freqs_litlen` / `st.freqs_offset` の間にもスコープが付かない。
  - 結果として、`out` へ `i8`（または `align 1` の `i64`）を 1 回ストアするたびに、LLVM は「`*st` 内の `st.tab` の `{ ptr, i64 }` 構造体が上書きされたかもしれない」「`st.tab` の要素が書き換わったかもしれない」と仮定せざるを得ず、ループ内で記述子ポインタの再ロードが発生する。

## 仕様（案）

`AGENTS.md` および `_perfs/README.md` の原則（「**最適化は型・所有権・借用・不変性から証明できる事実だけに基づける。根拠のない `noalias` などを付けない**」）を厳守し、100% 健全な条件に限定する：

- **1. 対象となるレコード参照引数の健全性条件**:
  - 関数引数 `p_i` が `ref Record` または `ref mut Record` であり、`parameter_facts` と同じく **`!target.carries_loans(&types)` かつ `!types.reaches(target, |ty| hidden(ty, module))`**（すなわち `Rc` / `Arc` / `Arena` / 不透明ハンドル / 関数値 / `Once` / `dyn` / 格納借用を一切含まない純粋な木構造の値）を満たす場合に限る。
  - さらに、その関数内で `st.field = new_array` のように配列フィールド自体が別配列へ差し替えられる場合（または `&mut st.field` が関数外へ渡されて再確保されうる場合）は、差し替え前後でポインタが変わるため保守的に対象フィールドのバッファ追跡から除外する（要素書き込み `st.field[k] = v` のみでバッファポインタが不変のフィールドに限定）。
- **2. 付与する互いに素なメモリ領域（Scope Nodes）**:
  - 条件を満たす関数呼び出しの開始時点で、以下の領域は Tsuzuri の所有権・型安全性（生ポインタキャスト・`transmute` なし、排他借用の非重複）により **実行中を通じて完全に互いに素**である：
    1. 各スカラー参照／スライス引数のデータ領域（既存の `Argument(i)` / `Buffer(i)`）。
    2. 条件を満たす `ref [mut] Record` 引数 `p_r` のレコード構造体スロット自体（`RecordStorage(r)` — どの `[ubyte]` スライスも Tsuzuri ではレコード構造体のメモリを指し得ない！）。
    3. `p_r`（`exclusive`、または `frozen`）が直接所有する各配列 `[T]`（スカラー要素かつフィールド再代入なし）のヒープデータ領域 `FieldBuffer(r, field_slot)`（Tsuzuri の `[T]` は固有の所有ヒープバッファであり、`st.freqs_litlen` と `st.freqs_offset` が同一メモリを指すことは型・所有権上あり得ない！ただし長さ `0` の空配列同士でも `@tz.alloc` は別アドレスを返し、静的空リテラルは書き込み不能な読み取り専用である点を確認し、`mut` 書き込みが起きる所有バッファまたは排他アクセスとの組にのみスコープを張る）。
- **3. 予算と決定性**:
  - `llvm_facts.rs` の既存 `BUDGET`（200,000）および `DeferredOp`（並列 IR 生成 PB10 / PB22 との整合）を維持し、スコープ数が増えすぎる巨大構造体では上限（例: 関数あたり最大 16〜32 スコープ）で安全に打ち切る。

## 設計

1. `src/llvm_facts.rs` の `Origin` と `Root` に `RecordSlot(usize)` および単一フィールド経路から取り出された不変配列データポインタ `FieldBuffer(usize, usize)` を追加する。
2. フィールドスロットにストア（`getelementptr` → `store %tz.array`）が行われる場合は当該フィールドを除外し、読み取り専用の `%tz.array` 記述子から `extractvalue ..., 0` されたデータポインタのみを `FieldBuffer` へ伝播する。
3. 生成された `!alias.scope` / `!noalias` の下での LLVM `-O3` の LICM（ループ外へのベースポインタ・長さの完全ホイスト）を確認する。

## テスト計画

- `input: ref [ubyte]`・`out: ref mut [ubyte..]`・`st: ref mut State`（`tab: [i16u]`, `freqs1: [i32u]`, `freqs2: [i32u]`）を受け取るループ関数の `--emit llvm` で、`out` ストアと `*st` 記述子ロードと `st.tab` / `st.freqs*` アクセスに互いに素な `!alias.scope` / `!noalias` が付与され、ARM64 / x86-64 `-O3` アセンブリでループ内の記述子再ロードが 0 回になることを検証する。
- **健全性テスト（必須）**:
  - `Rc` / `Arc` で同じ配列を共有しうる型や、借用フィールドを持つレコード（`carries_loans == true`）には絶対に誤った `noalias` が付かないこと！
  - ループ途中で `st.tab = new_tab` と配列フィールド自体を差し替える関数で古いポインタと新しいポインタの扱いが壊れないこと（ASan + `-O3` 実行検証）。

## 受け入れ条件

- [ ] 純粋所有レコード引数 `ref [mut] Record` の構造体スロットおよび再代入されない所有スカラー配列フィールド群に対して健全な Scoped `noalias` が付与される。
- [ ] `out: ref mut [ubyte..]` への書き込みを含むループで、`st.tab` 等の記述子再ロードが `-O3` でループ外へホイストされる。
- [ ] `Rc` / `Arc`・格納借用・フィールド差し替えを含む全安全性テスト（native / WASM、`-O0` / `-O3`、ASan）が通過し、IR 出力が決定的である。

## 対象外

- 共有所有（`Rc` / `Arc`）や `Arena` ハンドル内部の動的エイリアス解析。
