# PB23: macOS ローカル `-g` デバッグビルドにおける debug map（`LC_OSO`）活用と `dsymutil` の遅延・省略

| 項目 | 内容 |
| --- | --- |
| ID | PB23 |
| 分類 | ビルド速度（macOS 上の `-g` デバッグビルド・テストランナー生成の高速化） |
| 優先度 | P2 |
| 規模 | M（オブジェクト永続配置時の debug map 直接デバッグ経路と、配布／明示時のみの `dsymutil` 実行の分離） |
| 依存 | [G16](../_features/_completed/G16-debugger-experience.md), [PB07](_completed/PB07-incremental-codegen.md) |
| 後続 | – |
| 関連 | [M15](../_features/_completed/M15-macos-app-bundle.md), [PB09](_completed/PB09-fast-backend-unit-cache.md), [PB12](_completed/PB12-test-bench-runner-incremental-cache.md) |
| 状態 | todo |
| 起票 | 2026-11-30（PB09〜PB16 に続く追加ビルド律速調査に基づく起票） |
| 承認 | 要承認: D1（macOS の `-g` ビルドで `<output>.dwarf` サイドカーを常に毎回生成するか、ローカル開発向けオプション／`run -g`／`test -g` で debug map 方式を許すかの利用者向け仕様。D-55 への登録有無を含む） |
| 改善する劣位 | `src/driver.rs:6400-6476` において、macOS の `-g`（`--debug-info`）ビルドは毎回リンク後に外部ツール `dsymutil --flat` を起動し、全オブジェクトの全 DWARF セクションを解析・重複除去・再リンクして単一の `<output>.dwarf` を書き出している。PB07 / PB09 でコード生成とリンク（Apple `ld` で約 80 ms）を高速化しても、大規模プロジェクトの `-g` 周回では **`dsymutil` が毎回全 unit の DWARF を読み直す処理が数秒かかり、リンク段階の新たな支配要因** になる |
| 手本にする既存実装 | macOS の DWARF sidecar 生成と LLDB 検証: `src/driver.rs`（`dwarf_sidecar`・`staged_dwarf`）、`tests/debug_info.mjs`、`tests/debugger.mjs`（`scripts/lldb/tsuzuri_lldb.py`）。macOS `.app` バンドルの dSYM 扱い: `src/app_bundle.rs`（M15）。unit キャッシュ: `src/driver/units.rs`（PB07） |
| 主な影響ファイル | `src/driver.rs`, `src/driver/units.rs`, `src/cache.rs`, `src/main.rs`, `tests/debug_info.mjs`, `tests/debugger.mjs`, `docs/language.md`, `docs/architecture.md`, `docs/benchmarks.md`, `_perfs/README.md` |
| 計測対象 | macOS 上の合成 200・1,000 モジュールおよび `examples/` における `build -O0 -g`（初回および 1 モジュール編集後の再ビルド、`PB07` / `PB09` 併用時を含む）の `tool.clang`・`tool.dsymutil`・全体壁時計時間、ならびに LLDB のブレークポイント停止・変数表示応答時間 |

## 実装者向け早見

- 背景（macOS Mach-O のデバッグアーキテクチャ）:
  - Linux（ELF）ではリンカーが DWARF セクションを実行ファイルへ連結するが、macOS の Apple `ld` は **DWARF を一切コピーせず、各 `.o` ファイルの絶対パスとタイムスタンプだけを Mach-O シンボルテーブルの `N_OSO`（debug map）エントリとして一瞬で記録する**。
  - LLDB は実行ファイルに `.dwarf` / `.dSYM` が無くても、この `N_OSO` が指す `.o` ファイルがディスク上に残っていれば、**ブレークポイントやフレーム検査で必要になったモジュールの `.o` だけからオンデマンドで DWARF を直接読み取る**（macOS 上の Clang・Rust・Swift・Go のローカルデバッグビルドが速い最大の理由）。
  - 現行 Tsuzuri が毎回 `dsymutil --flat` を必須にしていた理由は、`module.o` や `u00000.o` を **ビルド完了と同時に消える一時ディレクトリ（`TemporaryDirectory`）** に書いていたため、そのままではビルド後に `.o` が消えて LLDB が DWARF を見つけられなかったからである！
- 解決の核心:
  - オブジェクトを消えないキャッシュ領域（`<cache>/units/` または単一モジュール用の `<cache>/debug-objects/`）の固定パスからリンクすれば、`dsymutil` を 1 度も走らせなくても LLDB（および VS Code の CodeLLDB / lldb-dap + `tsuzuri_lldb.py`）がそのまま完全な型・変数・行情報でデバッグできる！
  - 一方、他マシンへバイナリを持ち出す配布ビルドや `--emit app`、あるいは `<output>.dwarf` を明示的に求める用途では従来どおり `dsymutil` が必要になるため、モード選択（D1）を明確に設計する。
- 最初に読む: ① `src/driver.rs:5312-5345`・`6400-6476`（`dwarf_sidecar` と `dsymutil` 呼び出し） ② `src/app_bundle.rs`（`.app` バンドルと dSYM） ③ `tests/debugger.mjs`・`scripts/lldb/tsuzuri_lldb.py`。

## 目的

macOS 上でのデバッグ情報付きビルド（`-g`）から毎回の全量 `dsymutil` DWARF リンク待ちを取り除き、1,000 モジュール規模の `-g` 編集〜デバッグ再開ループを `-g` なしビルドと同等の速度（リンク数十 ms のみ）に引き上げる。

## 着手条件と停止条件

### 着手条件

- `G16` と `PB07` が `done` であること。
- D1（既定の挙動とフラグ／環境変数設計）の承認を得ていること（手順 1 の `dsymutil` 所要時間の定量計測と LLDB 動作確認は承認前に行ってよい）。

### 停止条件

- **S1**: `dsymutil` を省いた debug map バイナリに対して、`tests/debugger.mjs`（ブレークポイント・ステップ実行・record の並べ替えフィールド表示・union / niche / list / closure の `tsuzuri_lldb.py` フォーマッタ表示）のどれか 1 つでも失敗する。
- **S2**: キャッシュ GC（`BuildCache::evict`）が、直近ビルドされた実行ファイルが参照している `.o` を即座に消してしまう設計になっている（通常の 30 日・2 GiB LRU で十分保持されるが、`--no-cache` 指定時はキャッシュ先がないため必ず従来どおり `dsymutil` を走らせて自己完結した `.dwarf` を出すこと！）。
- **S3**: 手順 1 の計測で、1,000 モジュールでも `dsymutil --flat` が全体の 10% 未満（例: 50 ms 以下）しかかかっていないと判明した場合（その場合は複雑さを増やす価値がないため、計測結果だけを記録して見送る）。

## 現状と計測

- `src/driver.rs:6414-6475` では、macOS の `-g` 実行ファイルは ① `clang -c`（または `units::build`）で `.o` を生成、② `clang -g` で実行ファイルをリンク、③ `dsymutil --flat <artifact> -o <staged_dwarf>` を実行、の 3 段を毎回直列に通している。
- 合成 200・1,000 モジュールで `-g` を付けたとき、PB07 / PB09 により ① は変更 1 unit のみになるが、③ の `dsymutil` は全 1,019 個の `.o` をすべて開いて全 DWARF DIE をマージするため、モジュール数に比例して増大する。

## 変えてはいけない意味

- LLDB（`tsuzuri_lldb.py` を含む）から見える関数名・ファイル・行番号・ローカル変数・型の DWARF 表現。
- `--no-cache` 指定時および `--emit app`（バンドル配布物）における自己完結したデバッグ情報の生成。
- Linux / Windows / WASM の `-g` 挙動（Mach-O ターゲット以外は一切変わらない）。

## 仕様

### 前提とする他チケットのインターフェース

- `G16`: DWARF 4 出力と `scripts/lldb/tsuzuri_lldb.py`・VS Code デバッグ連携。
- `PB07` / `PB09`: `<cache>/units/` に保持される unit オブジェクト。

### 後続に提供するインターフェース

- macOS における高速デバッグリンク経路（`PB12` の `test --index N -g -o` とも共有可能）。

### モード設計案（D1）

- **案 A（互換性最優先・明示切り替え）**: `build -g` は既存の `<output>.dwarf` 期待テスト・外部ツールとの互換性のため既定で従来どおり `.dwarf` を生成し、`run -g` / VS Code デバッグ起動 / `--split-dwarf`（または環境変数 `TSUZURI_MACOS_DSYM=lazy|always`）で debug map（`dsymutil` 省略）を使う。
- **案 B（開発速度最優先）**: `-O0 -g`（キャッシュ有効かつ `--emit exe`）では永続オブジェクトへの debug map を既定にし、`--emit app`・`--emit shared`・`-O1` 以上・`--no-cache` では `dsymutil` で `.dwarf` / `.dSYM` を生成する。
- 手順 1 の実測と既存テスト（`tests/debug_info.mjs` が `.dwarf` ファイルの存在を直接検査している箇所）の影響範囲を確認したうえで D1 を確定する。

## 設計

1. **永続オブジェクトパスでのリンク**:
   - Apple `ld` はリンカーに渡された `.o` のファイルパス文字列をそのまま実行ファイルの `LC_SYMTAB`（`N_OSO`）に埋め込む。一時ディレクトリの `u00042.o` を渡すと `TemporaryDirectory` 削除後にリンク切れになるため、`<cache>/units/<key>/artifact`（または `<cache>/debug-objs/<hash>.o`）のパスを直接 `objects.rsp` に書いてリンクする。
   - キャッシュの読み取り専用性を守るため、リンカーは `.o` を読むだけで書き換えないことを確認し、パーミッションも保持する。
2. **Whole-build cache との整合**:
   - debug map 方式の実行ファイルは内部に `<cache>/...` のパスを含み、参照先 `.o` の生存に依存する。もし参照先 `.o` のいずれかが GC で消えていた場合は `BuildCache` 復元時に存在確認を行い、欠けていればキャッシュミスとして再生成する。

## 実装手順

1. **変更**: なし（`dsymutil` 時間の計測）。**内容**: 合成 10・200・1,000 モジュールの `build -O0 -g`（単一モジュールおよび `TSUZURI_CODEGEN_UNITS=split`）で `TSUZURI_TIME_PASSES=1` を取り、`tool.clang`（compile / link）と `tool.dsymutil` の時間を `target/perf/PB23-before/` に記録する。**確認**: 停止条件 S3 に該当しない（`dsymutil` が有意な割合を占める）ことを確認し、D1 の案を確定する。
2. **変更**: `src/driver.rs`・`src/driver/units.rs`・`src/cache.rs`。**内容**: 永続キャッシュパス上の `.o` を直接リンクして `dsymutil` を省略する経路（および `--no-cache` 時の自動 `dsymutil` フォールバック、キャッシュ復元時の参照 `.o` 生存確認）を実装する。**確認**: T0・T1 通過。
3. **変更**: `tests/debugger.mjs`・`tests/debug_info.mjs`。**内容**: debug map 経路でビルドした実行ファイルに対し、LLDB バッチでブレークポイント・ステップ実行・`frame variable`（`tsuzuri_lldb.py` による record / union / list / string / closure 表示）が `.dwarf` サイドカー時と完全一致することを検証する。**確認**: `tests/debugger.mjs`・`tests/debug_info.mjs` 通過。
4. **変更**: `docs/language.md`・`Tsuzuri-Reference`（D1 で利用者向け仕様が変わる場合）・`docs/architecture.md`・`docs/benchmarks.md`・`_perfs/README.md`。**内容**: 仕様と計測結果を記録する。**確認**: T2 の全チェック通過。

## テスト計画

- **LLDB 実機デバッグテスト**: `tests/debugger.mjs` を `.dwarf` あり／debug map の双方で走らせ、全出力が一致すること。
- **GC 耐性テスト**: 参照先 `.o` の 1 つを手動削除した後に同じビルドを実行した際、壊れた debug map バイナリを返さず再生成すること。
- **`--no-cache` テスト**: `--no-cache -g` では必ず `<output>.dwarf` サイドカーが作られ、一時ディレクトリ削除後もデバッグ可能であること。

## ドキュメント

- `docs/architecture.md`: 「デバッグ情報」の節に macOS の debug map 経路と `.dwarf` 生成条件を記載する。
- `docs/benchmarks.md`: 200・1,000 モジュールの `-O0 -g` 再ビルド時間の前後比較を記録する。

## 受け入れ条件

- 合成 1,000 モジュールで 1 モジュール編集後の macOS `-O0 -g` 再ビルドにおいて、`dsymutil` 実行時間が消え、再ビルド時間が大幅に短縮されること。
- LLDB デバッグ機能（ブレークポイント・行移動・型／値フォーマッタ）に一切の劣化がないこと。
- T1・T2 がすべて通ること。

## 落とし穴

- **Apple `ld` のオブジェクト mtime 検証**: Apple `ld` は `N_OSO` に `.o` のパスだけでなく **リンク時点の `.o` の `mtime`** も記録し、LLDB は `.o` の現在の `mtime` が記録値と一致しないと「object file time mismatch」警告を出して DWARF を無視する！したがって **unit キャッシュの使用時刻更新（`UNIT_TOUCH_MS`）で `.o` ファイル自体の `mtime` を書き換えてはならない**（使用時刻はメタデータ JSON 側だけで管理し、`.o` 本体ファイルの `mtime` は生成時から不変に保つこと！現在の `BuildCache` が `meta.json` を更新しているか `.o` を touch しているか必ず確認する）。

## 対象外

- Linux の Split DWARF（`-gsplit-dwarf` / `.dwo`）。必要になった場合のみ別途計測して検討する。

## 決定事項

- **D1（要承認）**: 手順 1 の計測結果に基づき、既存の `build -g` の `.dwarf` 出力互換を保ちつつローカル周回で省略するフラグ／既定範囲を決定する。
- **D2（既定案）**: キャッシュ内の `.o` ファイル本体の `mtime` は初回書き込み以降変更せず、Apple `ld` / LLDB の `N_OSO` タイムスタンプ照合を常に満たすようにする。
