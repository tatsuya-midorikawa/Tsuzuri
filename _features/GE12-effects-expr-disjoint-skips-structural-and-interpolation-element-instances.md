# GE12: `Effects::expr_disjoint_with_env` が `StructuralCompare`・`StructuralHash`・`StructuralDisplay`・`Interpolated` の要素インスタンスを辿らない

| 項目 | 内容 |
| --- | --- |
| ID | GE12 |
| 分類 | 不具合（効果検査・ストリーム融合の前提判定の抜け） |
| 優先度 | P2（`pure def` の検査は [GC78](_completed/GC78-pure-check-misses-element-instances.md) で修正済みであり、特殊化コールグラフ上の `@no_trap`・`@no_alloc` も要素インスタンスを検出する。一方、ストリーム融合の `p_is_silent` などが呼ぶ `Effects::expr_disjoint_with_env` が要素インスタンスの効果を見落とす） |
| 規模 | S |
| 依存 | – |
| 後続 | – |
| 関連 | [GC78](_completed/GC78-pure-check-misses-element-instances.md)（`src/pure_rules.rs` の同型不具合。修正済み）, [GB89](_completed/GB89-fusion-loses-negative-length-and-heap-limit-traps.md)（`fusion_law.rs` の `p_is_silent` 判定）, [GD14](_completed/GD14-fused-output-allocated-before-producer-traps.md)（`fusion_law.rs` の確保失敗遅延と `p_is_silent`） |
| 親 | – |
| 状態 | todo |
| 起票 | 2026-12-25（PW14 統合レビュー中の範囲外調査で発見。`src/effects.rs:5292-5307` と `src/fusion_law.rs` の呼び出し経路を確認） |
| 承認 | 不要（`GC78` および言語仕様どおり、要素インスタンスの効果を正しく保守的に反映する修正） |
| 影響 | `src/fusion_law.rs` のストリーム融合において、プロデューサまたは `between_bindings` がタプル・配列・リストの `StructuralCompare`・`StructuralHash`・`StructuralDisplay`・`Interpolated` を含み、その要素のユーザー定義 `Eq`・`Ord`・`Hash`・`Display`・`Format` インスタンスが `Trap`・`Alloc`・`Diverge`・`Extern` を起こすケース |
| 主な影響ファイル | `src/effects.rs`（`Effects::expr_disjoint_with_env`、`:5292-5307`）, `tests/fusion_law.rs`, `tests/fixtures/fusion_traps/Main.tz` |
| 再現 | 「現状」を参照 |

## 現状

- `src/effects.rs:2681-2689`（特殊化コールグラフ上で `@no_trap`・`@no_alloc` を検査する経路）は、`$intrinsic.Eq.eq`・`$intrinsic.Ord.lt`・`$intrinsic.Hash.hash`・`$intrinsic.Display.display` 経由で要素インスタンスを辿るため、PW14 統合前の `target/debug/tsuzuri check` でも `Boom`（`1 / 0`）および `AllocEq`（`Array.init 500 ...`）を含むペアに対する `@no_trap`・`@no_alloc` は `E1031` で拒否されることを確認済み。
- 一方、`Effects::expr_disjoint_with_env`（`src/effects.rs:4951-`、特に `:5292-5307`）は `src/fusion_law.rs`（`:233`・`:2337`・`:2415`・`:2472`）から呼ばれるが、以下の式でオペランド（`args` / `hole.operand`）しかスタックに積まず、要素の `Eq`・`Ord`・`Hash`・`Display`・`Format` インスタンスの関数（`args` の 3 要素目以降・2 要素目以降・`hole.method`）を検査していない。
  - `TypedExprKind::StructuralCompare(_, args)`
  - `TypedExprKind::StructuralHash(args)`
  - `TypedExprKind::StructuralDisplay(args)`（`Effect::Alloc` のみ無条件拒否し、要素メソッドの `Trap`・`Diverge`・`Extern` を辿らない）
  - `TypedExprKind::Interpolated(interp)`（`Effect::Alloc` のみ無条件拒否し、`hole.method` の `Trap`・`Diverge`・`Extern` を辿らない）
- これにより、要素インスタンスがトラップする式をストリーム融合が「サイレント（`!Trap`）」と誤判定する恐れがある。PW14 の `target/debug/tsuzuri` ビルド後に融合での具体的再現プログラムを検証・追記する。

## 修正方針

- `Effects::expr_disjoint_with_env` の `StructuralCompare`・`StructuralHash`・`StructuralDisplay`・`Interpolated` の各アームで、[GC78](_completed/GC78-pure-check-misses-element-instances.md)（`src/pure_rules.rs` の `Scanner::check_call`）と同様に要素メソッドの式／関数 ID も検査対象に含め、既存の `Call` と同じく `forbidden` および再帰・予算制限に従って効果を確認する。
- 回帰テストを `tests/fusion_law.rs`（必要なら `tests/fixtures/fusion_traps/Main.tz`）に追加し、要素インスタンスがトラップするプロデューサが融合のトラップ順序保証を壊さないことを確認する。

## 受け入れ条件

- [ ] `Effects::expr_disjoint_with_env` が `StructuralCompare`・`StructuralHash`・`StructuralDisplay`・`Interpolated` の要素インスタンスを検査し、禁止効果（`Trap`・`Alloc`・`Diverge`・`Extern`）を含む場合に `false` を返す。
- [ ] 副作用もトラップも持たない通常の構造比較・ハッシュ・表示・文字列補間に対する既存の融合テストと `-O3` IR が退行しない。
- [ ] 回帰テストを追加し、`cargo nextest run --locked --test suite_codegen fusion_law` および `node tests/features.mjs target/debug/tsuzuri fusion_traps` が通過する。
