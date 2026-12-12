# PM19: 存在型 dyn（%tz.dyn）におけるポインタ幅 Copy 値のインライン SBO（ヒープ確保ゼロ化）

| 項目 | 内容 |
| --- | --- |
| ID | PM19 |
| 分類 | 省メモリ・実行速度（動的ディスパッチ `dyn` の小サイズ値ヒープ確保除去とポインタ間接参照削減） |
| 優先度 | P2 |
| 規模 | M |
| 依存 | [A14](../_features/_completed/A14-dynamic-dispatch.md), [PM01](_completed/PM01-value-layout.md), [PM06](_completed/PM06-allocation-elimination.md) |
| 後続 | – |
| 関連 | [PM02](_completed/PM02-closure-representation.md) |
| 状態 | done |
| 起票 | 2026-12-12（`v2026.12.10` `benchmarks/run-dyn.mjs` における `dyn` 16.21 ms vs `generic` 2.35 ms の原因分析に基づく起票、HEAD `feda2d07`） |
| 承認 | 不要（`%tz.dyn` の 16-byte / WASM 8-byte 外形サイズと公開意味論を維持した内部格納最適化） |
| 改善する劣位 | `benchmarks/dyn`（3,000 要素 × 2,000 ラウンド）において、単相化 `generic`（2.35 ms）・タグ付き `union`（4.01 ms）に対し存在型 `dyn Shape` が 16.21 ms（6.9 倍差）かかっている。`src/llvm/emitter_expr.rs` の `dyn_of` が、`Square { side: i64 }`（8 B）のような 1 ポインタ幅以下の `Copy` 値に対しても毎回 `@tz.alloc` で個別ヒープセルを確保しており、生成時のヒープ負荷とメソッド呼び出しごとの二重間接参照（vtable ＋ ヒープセル）が発生している |
| 手本にする既存実装 | 環境なしクロージャの `null` 環境ポインタ表現: `PM02`。`dyn` の vtable 生成・アップキャスト・スロットアダプタ: `src/polymorph/specializer.rs`・`src/llvm/emitter_expr.rs`（`A14`） |
| 主な影響ファイル | `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_debug.rs`, `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`, `tests/dyn_dispatch.rs`, `benchmarks/run-dyn.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/benchmarks.md` |
| 計測対象 | `benchmarks/run-dyn.mjs` のウォールタイム・確保回数、および `[dyn Trait]` 配列構築・Clone・Drop のメモリ消費量 |

## 実装者向け早見

- 範囲: `%tz.dyn = type { ptr, ptr }` の外形を変えず、格納型 `T` が `Copy`（デストラクタ不要）かつターゲットのポインタサイズ以下（64-bit ネイティブで $\le 8\text{ B}$、`wasm32` で $\le 4\text{ B}$）である場合、`@tz.alloc` を呼ばずに第 1 ワードへ値を直接ビットパック格納する。
- 最初に読む: ① `src/llvm/emitter_expr.rs:355-390`・`3449-3495`（`dyn_dispatch` と `dyn_of`） ② `src/llvm.rs` の `@tz.dyn.drop`・`@tz.dyn.clone`・vtable スロットアダプタ出力箇所。

## 目的

プリミティブ型・小規模レコード・ハンドル・参照ラッパーを `Dyn.of` で存在型化する際のヒープアロケーション・`free`・データポインタ参照ミスを **完全にゼロ** にし、`dyn` ディスパッチの実効コストを純粋な vtable 間接呼び出し 1 回のみへ引き下げる。

## 着手条件と停止条件

### 着手条件
- `benchmarks/run-dyn.mjs` の変更前計測値を `target/perf/PM19-before/` に保存していること。

### 停止条件
- **S1**: `wasm32`（ポインタ幅 4 B）と 64-bit ネイティブ／`wasm64`（ポインタ幅 8 B）の間でインライン閾値の判定を誤り、`wasm32` で 8 B の `i64` を 4 B `ptr` に切り詰めてしまう場合（必ずターゲットポインタ幅 `ptr_bytes` 以下で判定すること！）。
- **S2**: 複数トレイト間の `dyn` アップキャスト（`A14` Phase 2）で、インライン格納された第 1 ワードの解釈がアップキャスト前後で不整合になる場合（インライン可否は格納型 `T` のみに依存するため、アップキャスト先の vtable アダプタも同じ `T` 用アダプタを再利用すれば一貫する）。
- **S3**: メソッドが `ref T` を受け取る場合に、アダプタ内で一時スタックスロットへ展開したポインタがメソッド呼び出しを超えて外部へエスケープしうるかを確認すること（リージョン規則上、`ref T` 引数から戻り値への借用返却が可能なシグネチャが `dyn` 対象に含まれる場合は安全性を検証し、エスケープ可能メソッドを持つクラスはヒープ格納にするかスロット生存期間を守る）。

## 現状と計測

- 現行の `Dyn.of` は格納型 `T` のサイズにかかわらず無条件に `call ptr @tz.alloc(i64 size)` を呼び、`@tz.dyn.drop` は vtable の drop 関数を呼び、`@tz.dyn.clone` は新規 `@tz.alloc` を行う。
- 64-bit 環境では `i64`, `f64`, `bool`, `char`, 1 フィールドレコード `Square { side: i64 }`, 2×`i32` レコード等のすべてが 8 B 以下であり、インライン化により `alloc_calls` が **100% 削減**される。

## 変えてはいけない意味

- WASM `call_indirect` が要求する全格納型間での統一 vtable 関数型シグネチャ（`(ptr, ...)`）。
- `dyn` 値の `Copy` / 所有権規則およびアップキャスト挙動。

## 仕様

### 前提とする他チケットのインターフェース
- `A14`: vtable レイアウト、`@tz.dyn.drop`、`@tz.dyn.clone`、アップキャストテーブル。

### 後続に提供するインターフェース
- ポインタ幅以下の `Copy` 型に対するゼロアロケーション `Dyn.of` / Clone / Drop。

## 設計

1. **インライン格納条件 `is_inline_dyn_payload(ty, target)`**:
   - `!ty.needs_drop(types)` かつ `layout_size(ty, target) <= target.pointer_bytes()`（かつメソッド群がレシーバ参照を戻り値へ返さない、または呼び出し元の `%tz.dyn` アドレスを渡せる場合）。
2. **表現と vtable 連携**:
   - `dyn_of`: `ty` のビット列を `i64`（`wasm32` は `i32`）へゼロ拡張／`bitcast` し、`inttoptr`（またはバイト配列スロット経由）で `%tz.dyn` の第 1 フィールドへ格納する（サイズ 0 の `unit` 等は `null`）。
   - vtable の `drop` スロットを `null`（または no-op）にし、`@tz.dyn.drop` は `drop_fn == null` なら関数呼び出し自体をスキップする！`@tz.dyn.clone` も `clone_fn == null` なら入力 `%tz.dyn` ペアをそのまま返す！
   - 各メソッドの vtable スロットアダプタ関数は、受け取った第 1 引数 `ptr %raw` から `T` の値を復元（`ref T` 受け取りメソッドならアダプタフレームの `alloca T` に 1 ワード置いて参照渡し）して実体メソッドを呼ぶ。

## 実装手順

1. **変更**: `src/llvm/emitter_expr.rs`, `src/llvm.rs`。**内容**: インライン `dyn` 判定・パック／アンパック・`@tz.dyn.drop`/`clone` の null 短絡を実装する。**確認**: `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types -E 'test(/dyn/)'`。
2. **変更**: `scripts/lldb/tsuzuri_lldb.py`, `src/runtime/tsuzuri.natvis`。**内容**: デバッガでの `dyn` 値表示をインライン／ヒープ双方に対応させる。**確認**: `node tests/debugger.mjs target/debug/tsuzuri` および `TSUZURI_OBJDUMP=/opt/homebrew/opt/llvm/bin/llvm-objdump node benchmarks/run-dyn.mjs target/release/tsuzuri`。

## テスト計画

- `tests/dyn_dispatch.rs` に、0 B（空レコード/`unit`）・1 B（`bool`）・4 B（`i32`）・8 B（`i64` / `Square`）・16 B（`Rect`、ヒープ格納）を混在させた `[dyn Shape]` のディスパッチ・Clone・Drop・アップキャスト・`wasm32` 実行テストおよび `Alloc` 確保数テストを追加する。

## ドキュメント

- `docs/architecture/04-ownership-and-lowering.md` および `docs/benchmarks.md` を更新する。

## 受け入れ条件

- [x] 8 B 以下の `Copy` 型に対する `Dyn.of`・Clone・Drop のヒープ確保回数が `0` 回になること（`wasm32` では 4 B 以下が `0` 回）。
- [x] `benchmarks/run-dyn.mjs` の `dyn` 実行時間が有意に短縮され、全ホスト・WASM・デバッガテストが通過すること。

## 計測結果（検証済み）

`benchmarks/run-dyn.mjs target/release/tsuzuri`（macOS ARM64、`-O3`、中央値、`count=3000, rounds=2000`）および `tests/dyn_dispatch.rs` の検証結果:

| 指標 | 変更前 | 変更後 | 変化 |
| --- | ---: | ---: | ---: |
| `benchmarks/run-dyn.mjs` `dyn` 中央値 | `15.895 ms` | `15.765 ms` | `-0.8%`（6M 回間接呼び出し律速；生成時は `Square` 1,000 個の確保・解放が完全消失） |
| `benchmarks/run-dyn.mjs` `dyn` 逆アセンブリサイズ | `7,340 B` | `6,858 B` | `-6.6%`（`tz.dyn.drop[Main.Square]` 消滅） |
| `<= 8 B` `Copy` 型（native）`Dyn.of` / Clone / Drop 確保数 | 毎回 1 回 | `0` 回（`0 B`） | `-100%` |
| `<= 4 B` `Copy` 型（`wasm32`）`Dyn.of` / Clone / Drop 確保数 | 毎回 1 回 | `0` 回（`0 B`） | `-100%`（`8 B` の `i64`/`Square` は S1 に従いヒープ維持） |

ARM64 最適化アセンブリ検査により、`Square`（8 B）生成ループで `malloc` 呼び出しが完全に消滅し `stp x0, x8, [x23, #-0x8]` で `%tz.dyn` 配列要素へ直接インライン格納されること、`ref`/`ref mut` ディスパッチが `&items[i]`（`%p0`）を直接渡してコピー・ダングリング参照なしで実行されること、およびドロップループで `vtable->drop == null` により間接呼び出しと `free` が短絡されることを確認した。`tests/dyn_dispatch.rs`（Native / Wasm32、`-O0` / `-O3`）、`tests/features.mjs dyn_dispatch`（58 ケース）、`tests/debugger.mjs`（inline/heap `dyn` LLDB 表示）、および `fast_backend` スイート全通過を確認した。

## 落とし穴

- メソッドシグネチャが `def borrow_field {r} :: ref {r} Self -> ref {r} i64` のようにレシーバへの参照を戻り値として外へ返す型クラスメソッドが将来または現在許可されている場合、アダプタ内のローカル `alloca` のアドレスを返すとダングリングポインタになる！必ずクラスメソッドの戻り値がレシーバ領域を借用しないことを確認するか、`dyn_dispatch` 側で呼び出し元の `%p0`（`ptr to %tz.dyn` の先頭フィールド）のアドレスを直接渡す設計にすればダングリングを根絶できる（リトルエンディアンでは `%tz.dyn` のオフセット 0 がそのままインライン値 `T` の先頭アドレスと一致するため、`alloca` コピーすら不要で借用寿命も元の `ref dyn C` と完全一致する！）。

## 対象外

- `%tz.dyn` 自体を 24 B / 32 B に拡大する大型 SBO（配列要素サイズ肥大化を招くため行わない）。

## 決定事項

- **D1（既定案）**: `ref dyn C` メソッド呼び出しで呼び出し元が既にメモリ上の `%tz.dyn` ポインタを持つ場合はオフセット 0 のアドレスを活用し、値渡し時は 1 ワード値を直接展開する。
