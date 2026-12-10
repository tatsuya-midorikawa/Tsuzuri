# GA03: Windows ホストで `tests/bounds_checks.rs` の 2 件が、clang 22 の出力ファイルの改行（CRLF）で失敗する

| 項目 | 内容 |
| --- | --- |
| ID | GA03 |
| 優先度 | P3（clang 22 を入れた Windows の開発機で `cargo nextest run --workspace` が 2 件失敗する。製品の動作には影響しない。Linux の CI と、clang 21.1.8 を使う Windows の CI は通過している） |
| 規模 | S（`tests/bounds_checks.rs` の補助関数 1 か所） |
| 依存 | – |
| 後続 | – |
| 関連 | PR09・PR24・PR31（失敗する 2 件の検査を追加したチケット） |
| 状態 | done |
| 起票 | 2026-12-10（バッチトレイン 13 の統合の全体 nextest で発見。`main` の `1529da14` でも同じ 2 件が失敗するので、トレインの変更とは無関係。分離して起票） |
| 承認 | 不要（検査の補助関数だけを直す） |
| 主な影響ファイル | `tests/bounds_checks.rs` |

## 現状

- 再現（2026-12-10、win32-x64、`main` の `1529da14` と、バッチトレイン 13 の統合ブランチ。どちらも同じ結果）:

```text
cargo nextest run --locked --test suite_numeric bounds_checks::llvm_removes bounds_checks::wasm32_unifies
```

- 次の 2 件が、`tests\bounds_checks.rs:516:49` の `Option::unwrap()` で失敗する。`suite_numeric` のほかの `bounds_checks` の検査は通過する。
  - `bounds_checks::llvm_removes_the_checks_that_a_guarded_length_covers`
  - `bounds_checks::wasm32_unifies_scalar_vec_and_record_field_descriptor_loads`
- 失敗の位置は、補助関数 `function` の `ir[start..].find("\n}\n").unwrap()` である。失敗する 2 件だけが、`optimized_symbols` を通して、`clang -O3 -S -emit-llvm` が書いたファイルを `std::fs::read_to_string` で読んだ文字列を `function` へ渡す。
- 原因（2026-12-10 に実行で確認）: Windows の clang は、版によって `-S` の出力の改行が違う。同じ IR を `-O3 -S -emit-llvm` で出力し、バイトを数えた結果は次のとおりである。開発機の clang は 22.1.8 なので、ファイルの改行が CRLF になり、`"\n}\n"` が見つからない。コンパイラ自身が作る IR（LF）を渡すほかの検査は通過する。

| clang | ファイル（`-o file`） | 標準出力（`-o -`） |
| --- | --- | --- |
| 21.1.8（CI と、拡張機能に同梱の toolchain） | LF | CRLF |
| 22.1.8（開発機の `C:\Program Files\LLVM`） | CRLF | LF |

- Windows の CI は clang 21.1.8 なので、ファイルを読むこの 2 件は通過する。標準出力を読む `tests/features.mjs` の `bytesChecks` は、逆に CI でだけ失敗した（[G75](G75-windows-features-bytes-trap-symbol-mismatch.md) で正規化を入れた）。
- clang の出力（ファイルか標準出力）を、改行を含む形で照合するほかの検査があるかは確かめていない。

## 進め方

1. `optimized_symbols` が返す文字列の改行を LF に正規化する。
2. `tests/` と `scripts/` で、clang の出力（ファイルと標準出力）を読んで照合する箇所を調べ、改行に依存する箇所を同じ形に直す。
3. Windows ホストで、clang 21.1.8 と 22.1.8 の両方（`TSUZURI_CLANG`）で `cargo nextest run --locked --test suite_numeric bounds_checks` を実行する。

## 受け入れ条件

- [x] Windows ホストで、clang 21.1.8 と 22.1.8 の両方で `cargo nextest run --locked --test suite_numeric bounds_checks` が通過する。
- [ ] Linux と macOS の結果が変わらない（CI）。（CI で確定する。正規化は CR を含まない LF の出力を変えないので、論証上は不変。）

## 対象外

- 境界検査の除去そのもの（検査が見ている最適化の結果は、Linux の CI で確認されている）。

## 実装と検証（2026-12-11、バッチトレイン 15）

### 実装

- `tests/bounds_checks.rs`: `optimized_symbols` が、`clang -S` の出力ファイルを読んだ文字列の `\r\n` を `\n` に置き換えて返す。`function` と各検査は LF を前提とする照合のまま変えない（照合を緩めない）。IR とアセンブリは文字列定数の制御文字をエスケープして書くので、出力中の CR は行末にしか現れず、置き換えは内容を変えない。
- 手順 2 の調査: `tests/` と `scripts/` で clang を直接実行する検査のうち、出力（ファイルと標準出力）を改行に依存する形で照合する箇所は、上記のほかに `tests/inline_attributes.rs` の 1 か所だけだった。その `function_body` は本体の終わりを `\n}\n` で探し、見つからなければ残り全体を返すので、clang 22 の CRLF のファイルでは失敗せず、照合の範囲が後続の関数まで広がっていた（検査の空洞化）。同じ形で正規化した。ほかの箇所は `str::lines()`、`split("\n")` と `trim`、`"\n}"` や `.cfi_endproc` の探索、`contains` で照合しており、CRLF でも LF でも結果が同じである。標準出力を読む `tests/features.mjs` の `bytesChecks` は G75 で正規化済み。
- 言語・生成コード・診断は不変のため、`docs/language.md` と `Tsuzuri-Reference` に更新対象のページはない。

### 検証（Windows 11 x64、dev ビルド）

- 修正前（clang 22.1.8）: `cargo nextest run --locked --test suite_numeric bounds_checks::` が 22 件中 2 件失敗（`llvm_removes_the_checks_that_a_guarded_length_covers`・`wasm32_unifies_scalar_vec_and_record_field_descriptor_loads`。どちらも `tests\bounds_checks.rs:516:49` の `Option::unwrap()`）。
- 修正後: 同コマンドが、clang 22.1.8 で 22 件、`TSUZURI_CLANG` に clang 21.1.8 を指定して 22 件、すべて通過。`cargo nextest run --locked --test suite_numeric` が 209 件すべて通過。`cargo nextest run --locked --test suite_frontend inline_attributes::` が 3 件すべて通過（clang 22.1.8）。
- 未検証: Linux・macOS（CI で確定する）。
