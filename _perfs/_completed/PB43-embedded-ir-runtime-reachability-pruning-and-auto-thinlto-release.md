# PB43: 埋め込み .ll ランタイムの到達可能性剪定とリリースビルド（-O2/-O3）の適応的並列 ThinLTO 既定化

| 項目 | 内容 |
| --- | --- |
| ID | PB43 |
| 分類 | ビルド速度（`-O3` リリースビルドにおける `tool.clang` ボトルネックの抜本解消） |
| 優先度 | P0 |
| 規模 | L |
| 依存 | PB03, PB13, PB37, (PB41), (PB42) |
| 後続 | – |
| 関連 | PB01, PB15 |
| 状態 | done |
| 起票 | 2026-12-13（`clang -ftime-trace` による `-O3` 1,600.7 ms ボトルネック解剖に基づく起票、HEAD `f4245400`） |
| 承認 | リリース最適化ビルド（`--lto` 未指定時）における IR サイズ適応型並列 ThinLTO 自動選択および未使用内部ランタイム IR 剪定は承認済み |
| 改善する劣位 | ① `hello`（12 行）ですら `module.ll`（306.5 KB）の 77%（236.5 KB・139 関数）、合成 20 モジュールでも 242.6 KB（148 関数）の埋め込み `.ll` ランタイム（`@tz.string.*`, `@tz.utf8string.*`, `@tz.integer.*`, `tz_small_stats` 等）が未剪定のまま毎回 Clang `-O3` へ渡され、単体で 130〜560 ms を消費している。② `--lto` 未指定時の `-O3` 既定が常に単一モジュール `LtoMode::Full`（1 コア直列）であるため、合成 20 モジュールで 588 個の `internal` 関数が 30.8 KB の単一関数へ巨大インライン融合して `1,600.7 ms`（Go `605 ms`・Rust `1,037 ms`・C `464 ms` に劣後）、合成 200 モジュールで `11,883.8 ms` を要している |
| 手本にする既存実装 | IR シンボル走査: `src/runtime_cache.rs`（`RuntimeSymbols`）・`src/llvm_split.rs`。並列 ThinLTO 分割とバケット制御: `src/driver/units.rs`・`src/driver/lto.rs`（`PB13`, `PB37`） |
| 主な影響ファイル | `src/driver/prune.rs`, `src/driver.rs`, `src/driver/units.rs`, `src/driver/lto.rs`, `src/main.rs`, `tests/lto.rs`, `docs/architecture/02-build-cache-and-platform.md` |
| 計測対象 | `examples/hello`・合成 20 モジュール・合成 200 モジュールの `-O3` コールドビルド時間（`--no-cache` 含むおよびランタイムキャッシュ有効時）、生成バイナリサイズ、および横断ベンチマーク実行速度 |

## 実装者向け早見

- 範囲: ① `src/driver/prune.rs` を新設し、実行ファイル・WASM 出力時の LLVM IR テキストから未到達の `define internal` / `private` ランタイム関数・内部グローバル定数を $O(|IR|)$ で高速剪定する（`tz_small_stats` のような未使用ランタイム定義も含め、ルートから到達しない埋め込みランタイム定義を Clang 起動前に除去）。② `--lto` 未指定時の最適化ビルド（`-O2` / `-O3`）において、剪定後 IR サイズが閾値（例：`>= 192 KiB`）以上かつ対象プラットフォーム・リンカが ThinLTO 対応である場合に、自動的に並列 ThinLTO（CGU 分割＋マルチコア並列コンパイル）を選択する（明示 `--lto full` / `--lto thin` はそのまま動作を維持）。③ キャッシュミス時に複数の C/IR ランタイムオブジェクト（`native-c` と `report-darwin` 等）が発生する場合の Clang 起動や `probe_target_attributes` のメモ化を最適化する。
- 最初に読む: ① `src/driver.rs:4480-4600` および `5300-6350` ② `src/driver/units.rs:80-160` ③ `src/driver/lto.rs:95-145`。

## 目的

12 行の `hello` から数百モジュールの大規模プロジェクトまで、実行速度とバイナリサイズ（34.8 KB）を一切犠牲にすることなく `-O3` リリースビルドの `tool.clang` 所要時間を数分の一に短縮し、C・Go・Rust に匹敵・凌駕するリリースビルド速度を達成する。

## 着手条件と停止条件

### 着手条件
- `PB41`・`PB42` と同一レーンで `src/driver.rs` を順次更新し、コンフリクトを発生させないこと。

### 停止条件
- **S1**: IR 到達可能性剪定により、実際に呼び出される関数・vtable・静的定数・ホスト ABI エクスポート（`@main`, `@_start`, `@tz_*`, `@tsuzuri_*` の被参照定義）が誤って削除されリンクエラーが生じる場合。
- **S2**: 剪定や自動 ThinLTO 選択により、同一入力に対する出力バイナリの決定性が損なわれる場合（閾値判定は必ず剪定後 IR バイト長などホスト CPU 数に依存しない決定論的指標のみを用いること）。
- **S3**: Windows 非同梱環境で MSVC `link.exe` のみが存在し `lld-link` が存在しないホストで、自動 ThinLTO が発火してリンク失敗する場合（`has_lld_link_for_msvc` 等で確実に判定し、非対応環境では単一モジュールを維持すること）。

## 現状と計測

- `examples/hello` `-O3`: `module.ll` 306.5 KB（うち埋め込みランタイム 236.5 KB / 139 関数）、Clang `-c` 単体 `178.8 ms` → 未使用ランタイム除去時 **`47.1 ms`（3.80× 高速）**。
- `syn20` `-O3`: 単一モジュール `1,471.9 ms`（`tool.clang` `1,342.7 ms`）→ `--lto thin` 時 **`579.5 ms`**、さらに未使用ランタイム剪定併用で **300〜450 ms 台** が見込まれる。
- `syn200` `-O3`: 単一モジュール `11,182.5 ms` → `--lto thin` 時 **`1,561.6 ms`（7.16× 高速）**。

## 変えてはいけない意味

- `--emit llvm` / `--emit object` / `--emit shared` / `--emit bitcode` の外部公開シンボル契約を壊さないこと（剪定は実行ファイル `Emit::Executable` およびスタンドアロン `Emit::Wasm`、または確実に外部から参照されない `define internal` / `private` シンボル閉包に限定する）。
- 明示 `--lto full` 指定時は従来通り単一モジュール全体最適化を実行すること。

## 仕様

### 前提とする他チケットのインターフェース
- `PB13` / `PB37`: ThinLTO 分割・`thinlto_buckets`・`<cache>/thinlto/`。

### 後続に提供するインターフェース
- `driver::prune::prune_unreachable_internal_defs` と `LtoMode` の自動適応選択（または `--lto auto|full|thin`、既定 `auto`）。

## 設計

1. **高速 IR 内部定義剪定（`src/driver/prune.rs`）**:
   - IR テキストを行単位またはトップレベルブロック単位で 1 パス走査し、`define internal` / `define private` 関数ブロックおよび `internal` / `private` グローバル定数（`@tz.literal.*`, `@tz.static.*` 等、および実行ファイルで外部から参照されない `@tz_small_stats`）をインデックス化する。
   - 非 `internal`/`private` 定義（`@main`, エクスポート関数, `@llvm.global_ctors` 等）をルート集合とし、各ブロックが参照する `@symbol` 集合（`RuntimeSymbols` と同じ字句規則）に沿って BFS で到達閉包を求め、未到達の内部定義ブロックを除去し、さらに残った IR 中で未参照となった `declare` 行も整理する。処理時間は 1 MB の IR に対して数ミリ秒以内で完結する。
2. **`--lto` の `Auto` 既定化と `probe_target_attributes` のキャッシュ化**:
   - `LtoMode` に `Auto`（既定）を追加（または `lto_explicit: bool` で管理）し、`options.optimization` が `O2` または `O3`、かつ `units::thinlto_eligible` が真、かつ剪定後 IR サイズが閾値（例：`>= 192 * 1024` バイト）以上、かつリンカが ThinLTO をサポートする場合（同梱ランチャー、macOS Apple `ld` / `lld`、Linux `lld` / Gold / BFD plugin、Windows 同梱または `has_lld_link_for_msvc` 真）に ThinLTO 経路を使用する。
   - `lto::probe_target_attributes` は同一 `(clang_identity, flags)` に対してディスク（`<cache>/tools/`）またはプロセス内 `OnceLock`/`Mutex<HashMap>` にメモ化し、毎回 `probe.c` を Clang コンパイルする約 35 ms の固定費を解消する。

## 実装手順

1. **変更**: `src/driver/prune.rs`, `src/driver.rs`。**内容**: 内部定義の到達可能性剪定を実装・単体テストし、`driver.rs` の最適化・非デバッグ実行ファイル／WASM ビルド経路へ接続する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen`。
2. **変更**: `src/driver/lto.rs`, `src/driver/units.rs`, `src/driver.rs`, `src/main.rs`, `tests/lto.rs`, `docs/architecture/02-build-cache-and-platform.md`。**内容**: `probe_target_attributes` メモ化と `--lto auto`（既定）適応選択を実装し、決定性テスト・ヘルプ・文書を更新する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_codegen -E 'test(/lto/)'` および `node scripts/check-cli-docs.mjs`。

## テスト計画

- `src/driver/prune.rs` の単体テスト（相互再帰する内部関数、関数ポインタテーブル／vtable 経由の参照、クォート付きシンボル `@"..."`、文字列リテラル内の偽 `@foo` の非誤認、デッドな `@tz.string.*` の除去）。
- `tests/lto.rs` において、小規模（`hello`：単一モジュール選択）と中規模（20 モジュール相当：自動 ThinLTO 選択）の双方が決定論的に同一バイナリを生成し、明示 `--lto full` / `--lto thin` が機能することを検証する。

## ドキュメント

- `docs/architecture/02-build-cache-and-platform.md`（および `--lto` ヘルプを変更する場合は `docs/language/01-overview-and-declarations.md`）を更新する。

## 受け入れ条件

- [x] `examples/hello` の `-O3` ビルドで未到達の `@tz.string.*` / `@tz.integer.*` 内部関数が剪定され、`tool.clang` 時間が大幅に短縮されること。
- [x] 合成 20 モジュールおよび 200 モジュールの既定 `-O3` ビルド時間が現行（`1,600 ms` / `11,884 ms`）から劇的に短縮されること。
- [x] 生成バイナリの決定性と実行結果が全テストで保たれていること。

## 結果と実測

- **実装内容**:
  - `src/driver/prune.rs`: 最適化有効かつ非デバッグの standalone 実行ファイル・WebAssembly 出力経路において、外部可視定義・メタデータ・`@llvm.global_ctors`／`@llvm.used` をルート集合とし、コメント（`;`）および文字列リテラル（`"..."`）外の `@symbol`（クォート付き `@"..."` を含む）参照辺を BFS 走査して未到達の `define internal` / `define private` 関数、内部定数、未使用 `@tz_small_stats`（および対応 COMDAT）、ならびに孤立した `declare` 行を $O(|IR|)$ で高速剪定する `prune_unreachable_internal_defs`（および自動 ThinLTO 移行時の `strip_unroll_enable_hints_in_place`）を実装した。
  - `src/driver/lto.rs`: `probe_target_attributes` に `(resolved_clang, len, modified, flags)` をキーとするプロセス内メモ化を追加し、`--no-cache` や連続ビルド時の `probe.c` Clang 起動コストを解消した。
  - `src/driver.rs`, `src/driver/units.rs`, `src/main.rs`: `BuildOptions` に `lto_explicit` を追加し、`--lto` 未指定の `-O2` / `-O3` ビルドで剪定後 IR サイズ `>= 192 KiB`（`AUTO_THINLTO_MIN_BYTES`、CPU コア数非依存）かつ対象リンカが ThinLTO 対応（同梱ランチャー、macOS、LLD / `LLVMgold.so` を備える Linux、`lld-link` を備える Windows MSVC、wasm32 `wasm-ld`）である場合に自動的に並列 `LtoMode::Thin`（`<cache>/units/` + `<cache>/thinlto/`）を選択する機構を統合した。`examples/hello` 等の小規模プログラム（剪定後 `105.1 KB < 192 KiB`）は単一モジュールを維持し、明示 `--lto full` / `--lto thin` も完全に保持した。
- **実測結果（Release ビルド、既定 `-O3` 中央値）**:

| ワークロード / バリアント | 指標 | 変更前（Base） | 変更後（PB43） | 変化 |
| --- | --- | ---: | ---: | ---: |
| `examples/hello / build -O3` | 生成 `module.ll` サイズ / 関数数 | `314,328 B`（171 関数） | **`105,107 B`（82 関数）** | **`-66.6%`**（未到達 89 関数除去） |
| `examples/hello / build -O3` | ウォールタイム / バイナリサイズ | `396.9 ms` / `34,776 B` | **`292.1 ms`** / **`34,776 B`** | **`-26.4%`**（1.36× 高速化、サイズ完全維持） |
| `synthetic-20 / build -O3`（`--lto` 未指定） | ウォールタイム / `tool.clang` | `1,964.1 ms` / `1,373.8 ms` | **`1,158.5 ms`** / **`846.3 ms`** | **`-41.0%`** / **`-38.4%`**（1.70× 高速化） |
| `synthetic-20 / build -O3`（`--lto` 未指定） | 出力バイナリサイズ | `102,712 B` | **`87,688 B`** | **`-14.6%`** |
| `synthetic-200 / build -O3`（`--lto` 未指定） | ウォールタイム / `tool.clang` | `12,523.6 ms` / `11,095.2 ms` | **`2,615.9 ms`** / **`1,495.0 ms`** | **`-79.1%`**（4.79× 高速化） / **`-86.5%`**（7.42× 高速化） |
| `synthetic-200 / build -O3`（`--lto` 未指定） | 出力バイナリサイズ | `383,416 B` | **`276,312 B`** | **`-27.9%`** |

- **検証**: `cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --locked --lib -E 'test(/prune|lto_mode_separates/)'`、`cargo nextest run --locked --test suite_codegen -E 'test(/lto/)'`（26/26 通過、`TSUZURI_THREADS=1` 対 `8` 決定性確認を含む）、`node tests/llvm_handoff.mjs`、`node scripts/check-cli-docs.mjs`（4/4 通過）。

## 落とし穴

- 文字列定数 `c"... @tz.string.foo ..."` の中の `@` は `RuntimeSymbols` と同様にスキップして誤保持しないこと。一方、属性や `global_ctors`、vtable 定数初期化子内の `@func` は確実にルート／辺として辿ること。
- `BuildOptions` の `Debug` 文字列がキャッシュキーに使われるため、`LtoMode` の変更時はキャッシュキーの一意性と決定性を確認すること。

## 対象外

- フロントエンド AST レベルでの関数インライン複製（LLVM ThinLTO のサマリーベースインポートがモジュール横断インラインを担う）。
