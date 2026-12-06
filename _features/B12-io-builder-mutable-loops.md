# B12: `IO { ... }` コンピュテーション式内の `while` / `for` における可変ローカル更新の解禁

| 項目 | 内容 |
| --- | --- |
| ID | B12 |
| 優先度 | P2（ソケットやファイルのストリーミング読み書きループを、不自然な末尾再帰 `IO.bind` なしで自然に記述できる） |
| 規模 | M |
| 依存 | [B05](_completed/B05-computation-expression-extensions.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md) |
| 後続 | – |
| 関連 | [B03](_completed/B03-break-continue.md), [B11](B11-function-early-return.md), [PR03](../_perfs/_completed/PR03-zero-cost-abstractions.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-redis` を参考にした Redis 実装の `Execute.tz` 検証から起票） |
| 承認 | 要確認（標準の `IO` ビルダーに対する直接ループ下降の意味論と、カスタム `.tc` ビルダーとの境界の確定） |
| 改善する劣位 | `IO { ... }` ブロック内で `let mut` 変数（デコーダ状態や `Vec` バッファ）を更新しながら `while ... do let! chunk = Net.read ...` を書くと、`IO.While` のクロージャ展開により `E1012`／`E1014` で拒否され、末尾再帰の `IO.bind` チェーンへの書き換えを強いられる |
| 主な影響ファイル | `src/computation.rs`, `src/check/checker_expr.rs`, `src/ownership/checker_body.rs`, `src/llvm_control.rs`, `std/IO.tc`, `tests/computations.rs`, `tests/computations.mjs`, `docs/language.md`, `docs/architecture.md` |

## 目的

`IO<'a>` を構築する `IO { ... }` ブロック（および `main` 等の直接エフェクト文脈と同等の単一実行アクション本体）の中で、`let mut` で宣言した可変ローカル変数（`Copy` 型だけでなく `Vec<T>` や状態レコード等の非 `Copy` 型も含む）を `while` / `for` ループ内で読み書き・ムーブ再代入しながら `let!` / `do!` や `break` / `continue` を自然に書けるようにする。

## 現状

- `main` 関数直下では `while ... do { let! x = Net.read ...; state = next }` がそのままネイティブ制御フローとしてコンパイルできる。
- しかし `IO<Result<T, E>>` を返すライブラリ関数（今回の `Execute.read_responses`）で `IO { let mut decoder = ...; let mut responses = Vec.with_capacity n; while ... do { let! r = Net.read ...; ... }; return ... }` と書くと、`src/computation.rs` が `IO.While (\() -> guard) (IO { body })` へ脱糖するため、`guard` クロージャと `body` クロージャが同じ局所変数を捕捉・変更しようとして `E1012`（use of moved value）および `E1014`（mutable access inside non-mut binding / conflicting capture）でコンパイルエラーになった。
- その結果、7 引数を引き回す末尾再帰関数 `read_loop`＋`IO.bind` チェーンに書き直す必要があった。

## 仕様（案）

- **対象範囲**:
  - 標準ライブラリの `std::IO` ビルダー（`IO { body }`）は、`IO { work: \() -> <direct body> }` という 1 つの遅延サンク（呼ばれるたびに先頭からローカルを生成し、内部の `let!` / `do!` は `action.work ()` を順次実行する構造）と意味論的に完全に等価である（[PR03](../_perfs/_completed/PR03-zero-cost-abstractions.md) のゼロコスト展開とも整合）。
  - `std::IO` の `IO { ... }` 本体を、個別の `IO.Bind` / `IO.While` / `IO.For` / `IO.Combine` クロージャの木ではなく、**外側の 1 つの `\() -> ...` サンク内の直接制御フロー**（`main` 内の直接 `let!` / `do!` と同じ下降＋`return expr` でサンクの値を返す形）として型検査・所有権検査・LLVM 下降する。
  - これにより、`IO { ... }` 内で以下が自動的に成立する：
    1. `let mut` ローカル（非 `Copy` の `Vec`・`Decoder` 含む）の `while` / `for` 内での更新・`ref mut` 借用。
    2. `IO { ... }` 内の `while` / `for` での `break` / `continue`（[W02](_completed/W02-break-in-do-function.md) と統一）。
    3. 同じ `IO<'a>` 値を複数回実行した場合でも、`let mut` はサンク呼び出しごとのフレームローカルなので呼び出し間で状態が漏れない。
- **カスタム `.tc` ビルダー・`Maybe`・`Result`・`Seq` の扱い**:
  - 多重再開や短絡停止などの独自制御を持つ利用者定義 `.tc` ビルダー（および `Seq` 等）は従来のビルダーメソッド展開をそのまま維持し、意味論を一切変えない。
  - 名前空間シャドーイングにより `IO` が標準 `std::IO` 以外を指す場合も従来どおりカスタムビルダーとして扱う（[E18](_completed/E18-removed-names-resolve-std-modules.md) と同じ解決確認）。

## 設計

1. `src/computation.rs` / `src/check/checker_expr.rs` で、ビルダーが `std::IO` に解決される `IO { ... }` 式を検出し、1 つのサンク関数本体内の直接 `IO` 実行モード（`return expr` はブロック結果／サンク早期リターン、`use` は `IO.Using` スコープ維持）として展開する。
2. `src/ownership/checker_body.rs` で、外側の環境から `IO { ... }` サンクが捕捉する変数の規則（`Capture<'a>` / 再実行可能性: 外側の非 `Copy` 変数をサンク内でムーブ消費する場合は 1 回実行でない限り既存のクロージャ捕捉規則で検査されること！）を厳密に保つ。**重要**: `IO { ... }` の*内側*で宣言した `let mut` は毎回新しく作られるため自由にムーブ・再代入できるが、*外側*から捕捉した変数の安全性検査は緩めない。
3. `docs/language.md`・`Tsuzuri-Reference` の `IO` コンピュテーション式の節を更新する。

## テスト計画

- `IO { ... }` 内で `let mut vec = Vec.empty()`・`let mut state = ...` を宣言し、`while` / `for` ループ内で `let!`（`Net` / `File` / `IO.pure`）・`ref mut` 更新・`break` / `continue` を行うテストを native・WASM の `-O0`・`-O3` で検証する。
- 構築した `let action = IO { let mut acc = Vec.empty(); ... }` を **2 回続けて実行**したとき、各実行が独立した `acc` を持ちメモリ破壊・状態共有が起きないことを検証する（ASan 含む）。
- **安全性テスト（必須）**: `IO { ... }` の*外側*にある非 `Copy` 変数を捕捉してサンク内でムーブし、その `IO` アクションを 2 回実行しようとする不正コードが所有権検査で確実に拒否されることを確認する。
- `use x = ...`（`IO.Using`）やカスタム `.tc` ビルダーの既存テストがすべて変わらず通ることを確認する。

## 受け入れ条件

- [ ] 標準 `IO { ... }` 内の `while` / `for` ループで、内部の `let mut` 変数（`Copy`・非 `Copy` とも）を更新・`ref mut` 借用しながら `let!` / `do!` / `break` / `continue` が書ける。
- [ ] 構築した `IO` 値の複数回実行安全性および外側捕捉変数の所有権検査・A31 借用規則が完全に保たれる。
- [ ] カスタム `.tc`・`Maybe`・`Result`・`use` の既存動作が変わらない。
- [ ] `docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 任意のユーザー定義 `.tc` ビルダーに対するクロージャなし可変ループ変換。
