# PM12: 非エスケープ小定数長配列（`new [T](N, ...)`・`Array.zero_create N`）の関数フレーム `alloca` 自動昇格（`PM06` 拡張）

| 項目 | 内容 |
| --- | --- |
| ID | PM12 |
| 分類 | メモリ・実行速度（関数内で完結する一時作業配列のヒープ確保・解放の完全除去） |
| 優先度 | P2（`Array.zero_create 160` 等のリクエスト／ループ単位スクラッチバッファで毎秒数万回の `malloc`/`free` をゼロにする） |
| 規模 | M |
| 依存 | [PM06](_completed/PM06-allocation-elimination.md), [PM09](_completed/PM09-stack-and-tail-calls.md), ([PR13](PR13-zero-init-array-calloc-and-memset.md)) |
| 後続 | – |
| 関連 | [A16](../_features/_completed/A16-fixed-arrays.md), [A41](../_features/A41-fixed-array-mutable-slice.md), [C17](../_features/C17-bump-arena-scoped-allocator.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` の `Datastar.tz` SSE チャンク組み立てにおける一時 `Array.zero_create 160` のアロケーション分析から起票） |
| 承認 | 不要（観測される意味・長さ・境界トラップ・Drop 順序を変えない `src/llvm_escape.rs` / `src/llvm_frame.rs` の最適化拡張） |
| 改善する劣位 | [PM06](_completed/PM06-allocation-elimination.md) が配列リテラル `[a, b, c]`・文字列連結・捕捉環境のみをスタック化し、`new [T](N, ...)` / `Array.zero_create N` / `Array.create N v` を対象外としたため、定数長の非エスケープ作業配列が毎回ヒープ確保される |
| 主な影響ファイル | `src/llvm_escape.rs`, `src/llvm_frame.rs`, `src/llvm_bulk.rs`, `src/llvm.rs`, `tests/storage.rs`, `tests/primitives.mjs`, `docs/architecture.md`, `docs/benchmarks.md` |
| 計測対象 | 関数内で `Array.zero_create 160` や `Array.create 64 0` を作って読み書きし結果を消費するワークロードの `alloc_calls`（目標: `0`）・`alloc_bytes`・実行時間（native / WASM） |

## 目的

[PM06](_completed/PM06-allocation-elimination.md)（およびスタックフレームのライフタイム再利用を入れた [PM09](_completed/PM09-stack-and-tail-calls.md)）では、配列リテラル `[e1, e2, ...]` にはすでにフレーム `alloca` 記憶域（`Frame`）の仕組みが存在する一方、`new [T](N, init)`（およびそれを呼ぶ標準ライブラリの `Array.zero_create N`・`Array.create N value`・`Array.init N f`）は D2 で対象外として残されていた。

本チケットでは、**長さがコンパイル時非負定数 `N`（または小さい定数上限内）で、関数外へエスケープしない動的配列生成** を既存の `PM06` フレーム記憶域へ統合し、利用者が `[T; N]` へ型を書き換えなくても（既存の `ref [T]` / `ref mut [T..]` API のまま）ヒープ確保 **0 回** で実行できるようにする。

## 現状と計測

- `roux-webserver` 検証の `tsuzuri-std` 版（`Datastar.tz`）では、988 バイトの SSE フレームを組み立てる際、整数フォーマット用の一時作業領域として `let mut num_buf = Array.zero_create 160` を確保していた。この配列は関数内で排他スライスとして書き込まれ、`String.from_utf8` / 出力バッファへコピーされた直後に関数末尾で破棄されるにもかかわらず、毎リクエスト `@tz.alloc(176)` + `@tz.free` が発生していた（60,000 req/s 時に毎秒 60,000 回のヒープ確保／解放！）。
- また `std/Array.tz` の `Array.zero_create n`・`Array.create n v`・`Array.init n f` は内部で `new ['a](n, ...)` に展開されるが、呼び出し元で定数 `160` を渡しても `Array.zero_create` という関数境界を挟むと定数長 `160` が `new` まで届かないか、届いても `llvm_escape.rs` が `TypedExprKind::NewArray` を常にヒープ確保にしている。

## 仕様（案）

### スタック昇格の条件（すべてを満たす場合のみ）

1. **非エスケープ性**: `src/llvm_escape.rs` の既存の逃避解析（戻り値への流出、外部／未知関数への所有渡し、クロージャや `tzroutine` への所有移動、再代入でヒープ値と混ざりうる経路の検査 — ただし `PM06` の `relocate` 対応範囲内は既存の `Frame` 機構と同じ規則に従う）により、関数フレーム内で寿命が完結することが証明されていること。
   - **排他スライス `ref mut arr[a..b]` との併用**: `Array.write` や `Bytes.store_*`・`D20` の `write_i64_ascii` のために排他スライス `ref mut [T..]` を取る使い方が最頻出であるため、`ref mut` スライス自体が外へ逃げない（A31 の格納借用を残さない平たい要素の書き込み等）場合はヒープへ降格させずスタック `alloca` のまま in-place 書き込みできるようにする！
2. **コンパイル時定数長とサイズ上限**:
   - 長さ式がコンパイル時定数 `N`（`0 <= N`、負数定数は既存の `AllocationSize` トラップをそのまま維持するため昇格しない！）に解決できること。`Array.zero_create C` / `Array.create C v` のような薄い標準ラッパー呼び出しについても、定数引数 `C` を認識して昇格対象に含める。
   - 1 配列あたりのデータ領域＋ヘッダサイズが **最大 1 KiB**（`PM06` の局所環境上限と同じ）、かつ **1 関数あたりの追加スタック領域合計予算 4 KiB**（`PM06` の既存予算と共有）を超えないこと。
3. **再帰・コルーチン安全**:
   - `PM06` と同様、再帰 SCC に属する関数ではスタックフレーム肥大化を防ぐためヒープ経路を維持する。
   - ループ内で宣言された非エスケープ配列を入口 `alloca` に置く場合、各反復の開始時（`Array.zero_create` なら `@llvm.memset` 0 初期化、非 `Copy` 要素なら前回反復末の確実な `Drop`）および [PM09](_completed/PM09-stack-and-tail-calls.md) の `@llvm.lifetime.start` / `end` を厳密に保ち、前回反復のゴミデータが決して見えないようにする。

### 変えてはいけない意味

- `N < 0` のときの `TrapKind::AllocationSize` トラップ。
- `new [T](N, f)` で初期化関数 `f` が `0, 1, ..., N - 1` の順に呼ばれる評価順序と、`f` 内でトラップ／早期脱出した際の構築済み要素 `[0, i)` のみの `Drop`。
- 要素の `Drop.drop` 実行順序とタイミング。

## テスト計画

- `tests/storage.rs` に、`Array.zero_create 160`・`Array.create 32 7`・`new [i64](16, \i -> i * 2)` を作り、`Array.write` / 排他スライス経由で書き換えて合計や文字列を作って返す関数で、`Alloc.count` / tracked allocator のヒープ確保が **`0` 回**になることを検証するテストを追加する。
- ループ内で `let mut buf = Array.zero_create 64` を毎反復使うテストで、前の反復で書き込んだ非ゼロ値が次の反復で確実に `0` にリセットされていることを native / WASM × `-O0` / `-O3` で検証する。
- 1 KiB 超（例: `Array.zero_create 4096`）、合計 4 KiB 予算超過、再帰関数内、戻り値として外へ返すケース、負数長 `Array.zero_create (-1)` がすべて安全にヒープ経路または `AllocationSize` トラップになることを検証する（ASan fake-stack 含む）。

## 受け入れ条件

- [ ] 1 KiB 以下・非再帰・非エスケープの `new [T](N, ...)`・`Array.zero_create N`・`Array.create N v`（排他スライス書き込みを含む）でヒープ確保が `0` 回になる。
- [ ] ループ内でのゼロ再初期化・要素 `Drop`・4 KiB 関数フレーム上限・ASan fake-stack 検査がすべて通過する。
- [ ] 生成 IR が決定的であり、小バッファを使う SSE／フォーマッタ処理で確保回数と実行時間が改善する。

## 対象外

- 実行時まで長さが不明な動的サイズ配列の `alloca`（VLA はスタックオーバーフロー制御が困難なため行わず、[C17](../_features/C17-bump-arena-scoped-allocator.md) の `BumpArena` で扱う）。
