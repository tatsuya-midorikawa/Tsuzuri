# A55: Maybe オプショナル連鎖（`?.`・`?[`）と Arena 宣言的循環構築ブロック（`Arena.cyclic`）

| 項目 | 内容 |
| --- | --- |
| ID | A55 |
| 優先度 | P1 |
| 規模 | L |
| 依存 | [C24](C24-arena-inplace-cyclic-and-place-indexing.md), [A54](A54-rc-arc-autoderef-and-new-cyclic.md) |
| 状態 | done |
| 主な影響ファイル | `src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`, `src/check/checker_expr.rs`, `src/semantic.rs`, `src/kg/sites.rs`, `tests/arena.rs`, `tests/rc.rs`, `tests/fixtures/arena/Main.tz`, `tests/fixtures/rc/Main.tz`, `docs/language/05-control-and-expressions.md` |

## 実装者向け早見

- 範囲: (1) `Maybe` 型に対する短絡後置射影 `expr?.field` およびオプショナル添字 `base?[key]`（`Arena`・配列・固定長配列・`Vec`・リスト・`Map`・`HashMap` 対応）を導入する。(2) `Arena` 上で相互参照・自己参照ノード群を `Maybe` 汚染も仮登録コードもなしに宣言的に一括構築するブロック糖衣構文 `Arena.cyclic <arena_expr> { let h1 = ...; let h2 = ...; <result> }` を導入する。
- 非競合境界（厳守）: Lane 1（`G80`）との衝突を防止するため、`Cargo.toml`、`Cargo.lock`、`crates/*/Cargo.toml`、`src/lib.rs`、`src/package.rs`、`src/main.rs`、`src/driver*`、`src/guide*`、`src/fix.rs`、`src/canonical.rs`、`src/parse_canonical.rs`、`vsc/**`、`guide/**`、`scripts/**`、`spec/**`、`tests/conformance/**`、`tests/suite_frontend.rs`、`docs/stability.md`、`docs/language/01-*`、`docs/language/03-*`、`docs/language/04-*`、`README.md`、および遅延合成ホットスポットは編集しないこと（テストは既存の `tests/arena.rs`・`tests/rc.rs`・`src/parser.rs` 内単体テスト等に追加し、`tests/suite_frontend.rs` は変更しない）。

## 目的

共有オブジェクトグラフや世代付きハンドル `Arena` の走査における多段 `Maybe` / `Weak` のネストと、相互参照グラフ構築時の 2 フェーズ予約・投入の手続き的記述を、既存の型付きホール `?`（`E1030`）や所有権・借用規則と一切衝突しない構文糖衣で解消する。

## 着手条件と停止条件

### 着手条件

- `C24` および `A54` のコミットが完了した `train/batch-11-lane-2` 上で続けて実装する。
- `ExprKind` を変更するため、`src/syntax_codec.rs` のエンコード／デコードとタグ数テスト、および `src/frontend_cache.rs` の `FRONTEND_FORMAT`（+1）を必ず同期更新する。

### 停止条件

- 既存の型付きホール（`?`、`?name`、`f ?`、`f ?x`、`[?]`、`(?).field`）の `E1030` 診断が 1 件でも変化した場合。
- `tsuzuri fmt` のラウンドトリップ性（整形結果の再パースで AST 指紋が一致すること）が崩れた場合。

## 仕様

### 1. オプショナル連鎖 `?.field` とオプショナル添字 `?[key]`

- **字句・構文規則（順位 16 後置演算子）**:
  - 後置演算子ループにおいて、直前の式終端と**空白なしで密着**する `?`（`token.span.start == prev_end`）があり、かつその直後に**空白なしで密着**する `.` + 識別子（`?.field`）または `[`（`?[key]`）が続く場合のみ、オプショナル後置式として解析する。
  - 空白がある場合（例: `f ?`、`f ?[0]`）や式先頭の `?`（例: `?x`、`(?).field`）は従来どおり型付きホール（`E1030`）として解析する。
  - 代入左辺（`x?.f = 1`、`g?[h] = 1`）は不可（既存の不変プレース診断で拒否）。
- **型検査と評価意味論**:
  - **`expr?.field`**:
    - `expr`（参照の `autoderef` 後）は `std::Maybe<T>` でなければならない（それ以外は `E1005` または `E1003`）。
    - `expr` を 1 回だけ評価し、`Maybe.None` なら後続を評価せず `Maybe.None` を返す。
    - `Maybe.Some v` のとき、`v` に対して通常の読み取りフィールド射影（`A54` の `Rc` / `Arc` / `ref` 自動参照外しおよび `.length` を含む）を行う：
      - フィールド型 `F` がすでに `std::Maybe<U>` の場合は二重包装せず `Maybe<U>` を返す（例: `(node: Maybe<ref DNode>)?.next` は `Maybe<Arena.Handle<DNode>>`）。
      - `F` が非 `Maybe` であり、`F` が `Copy`（または `v` が所有一時値で部分ムーブ可能）なら `Maybe<F>`、`v` が借用参照（`ref R` / `Rc<R>` / `Arc<R>`）かつ `F` が非 `Copy` なら借用を保つ `Maybe<ref F>` を返す。
  - **`base?[key]`**:
    - `base` を先に 1 回評価し（`base` 自体が `Maybe<B>` であれば `None` で短絡し、`Some b` を取り出す！これにより `opt_arena?[h]` や連鎖の途中でも自然に繋がる）、次に `key` を評価する。
    - `key` が `Maybe<K>` の場合は `None` で短絡し、`Some k` を取り出して以下の単一キー規則を適用する（これにより **`g?[g?[h1]?.next]?.value`** のように `Maybe<Handle<T>>` を直接 `?[` に渡せる！）。
    - 単一キー `k: K` に対する解決（いずれも範囲外・無効キーでトラップせず `Maybe` を返す）:
      - `Arena<'a>` + `Arena.Handle<'a>` → `Arena.get k base`（`Maybe<ref 'a>`）
      - `['a]` / `['a; N]` / `[|'a|]` / `Vec<'a>` + 整数キー `i`: `'a: Copy` なら範囲内 `0 <= i < len` で `Some base[i]`、範囲外で `None`（`'a` が非 `Copy` の配列・固定長配列・`Vec` なら `Maybe<ref 'a>`）
      - `Map<'k, 'v>`（`Ord<'k>`） / `HashMap<'k, 'v>`（`Hash<'k>, Eq<'k>`） + `'k` → `Map.get_ref` / `HashMap.get`（`Maybe<ref 'v>`）

### 2. `Arena.cyclic` 宣言的循環ノード構築ブロック

- **構文**:
  ```tsuzuri
  Arena.cyclic <arena_expr> {
      let <ident_1> [: <Type_1>] = <node_expr_1>
      let <ident_2> [: <Type_2>] = <node_expr_2>
      ...
      [<result_expr>]
  }
  ```
  - 新予約語は追加しない。式位置で `Arena.cyclic`（または `std::Arena.cyclic`）に続いて実引数 1 つ `<arena_expr>` と `{ ... }` ブロックが現れた場合に `ExprKind::ArenaCyclic` として解析する（改行区切りおよび `;` 区切りの双方を受理し、`tsuzuri fmt` で整形保持する）。
  - ブロック先頭には 1 個以上の単純識別子 `let <ident> = <node_expr>` が並び、最後に任意の `<result_expr>`（省略時は `()`、すなわち `unit`）を置ける。
- **脱糖と静的安全性**:
  型検査で以下のブロックと完全に等価な型付き木へ展開する：
  1. `let $arena: ref mut Arena<'a> = <arena_expr>`（暗黙排他借用 `OWN-004` 対応：`g` でも `(ref mut g)` でも渡せる！）
  2. すべての束縛 `<ident_i>` に対して宣言順に `let <ident_i>: Arena.Handle<'a> = Arena.reserve $arena` を実行する。この結果、全 `<ident_i>` が全 `<node_expr_j>` のスコープ内で `Arena.Handle<'a>` として相互参照・自己参照可能になる。
  3. 宣言順に `let $val_i: 'a = <node_expr_i>` を評価する。この間 `$arena` が元のアリーナを排他借用しているため、`<node_expr_i>` 内で元のアリーナ変数を読み書きしようとすると既存の借用検査により `E1014` でコンパイル時に拒否される。
  4. 宣言順に `Arena.put <ident_i> $val_i $arena` を実行して全ノードを確定格納する。
  5. `<result_expr>` を評価してブロック全体の値として返す（`$arena` の排他借用は `Arena.put` 完了時点で終了するため、`<result_expr>` 内では元のアリーナ `g[h1]` を即座に読み書きできる！）。

## 設計

- `ExprKind` に `OptionalField(Box<Expr>, Ident)`、`OptionalIndex(Box<Expr>, Box<Expr>)`、`ArenaCyclic { arena: Box<Expr>, bindings: Vec<(Ident, Option<TypeExpr>, Expr)>, result: Option<Box<Expr>> }`（大きい要素は `Box` 化して `ExprKind` のサイズ肥大を防ぐこと！）を追加する。
- 新しい `ExprKind` バリアントを追加した際は、`grep -rn "ExprKind::RecordUpdate" src/` 等で全 `match` 箇所（`parser.rs`, `formatter.rs`, `syntax_codec.rs`, `check/checker_expr.rs`, `const_rules.rs`, `pure_rules.rs`, `semantic.rs`, `kg/sites.rs`, `hints.rs` 等）を網羅確認し、ワイルドカード `_ =>` による黙殺を起こさないこと（GUIDE-LITE §4）。

## 実装手順

1. `src/syntax.rs`・`src/syntax_codec.rs`・`src/frontend_cache.rs`・`src/parser.rs`・`src/formatter.rs` に `?.`、`?[`、`Arena.cyclic` の構文木・符号化・パース・整形を実装し、型付きホール `?`（`typed_holes.rs`）がすべて無傷であることを確認する。
2. `src/check/checker_expr.rs`（および関連走査パス）に `OptionalField`・`OptionalIndex`・`ArenaCyclic` の型検査・脱糖を実装する。
3. `tests/arena.rs`・`tests/rc.rs`・`tests/fixtures/arena/Main.tz`・`tests/fixtures/rc/Main.tz` に、多段 `?.` / `?[` 走査（`g?[g?[h1]?.next]?.value`、`(Arc.upgrade weak)?.id`、短絡評価の副作用 1 回検証）、`Arena.cyclic` による `Maybe` なし循環リング構築、右辺でのアリーナ不正アクセス `E1014`、`tsuzuri fmt` 往復一致のテストを追加する。
4. `docs/language/05-control-and-expressions.md` にオプショナル連鎖（`?.`・`?[`）および `Arena.cyclic` の仕様を追記する。
5. 対象テスト通過を確認し、本チケットを `_features/_completed/` へ移動して状態を `done` にしコミットする（末尾 `[skip ci]`）。

## テスト計画

- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend typed_holes`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend formatter`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership arena`
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership rc`
- `node scripts/slot.mjs -- cargo build --locked --bin tsuzuri && node tests/features.mjs target/debug/tsuzuri arena rc`

## 受け入れ条件

- [x] `expr?.field` と `base?[key]`（`g?[g?[h]?.next]?.value` や `(Arc.upgrade weak)?.id` を含む）が左から右の短絡評価で動作する
- [x] 型付きホール `?`・`?name`・`f ?` の `E1030` 診断が一切変化しない
- [x] `Arena.cyclic g { let h1 = ...; let h2 = ...; (h1, h2) }` で非 `Maybe` ハンドルの相互・自己循環グラフが構築でき、右辺での `g` アクセスは `E1014` で拒否される
- [x] `tsuzuri fmt` と `syntax_codec`、native / WebAssembly（`-O0` / `-O3`）の E2E テストがすべて通過する

## 実装と検証（2026-12-10）

- **構文木・バイナリ符号化・パーサー・フォーマッター（`src/syntax.rs`, `src/syntax_codec.rs`, `src/frontend_cache.rs`, `src/parser.rs`, `src/formatter.rs`）**:
  - `FRONTEND_FORMAT` を `56` に更新し、`ExprKind` に `OptionalField(Box<Expr>, Ident)`、`OptionalIndex(Box<Expr>, Box<Expr>)`、`ArenaCyclic(Box<ArenaCyclicExpr>)` を追加して `syntax_codec` タグ `57..=59`（総数 `60`）および `round_trips_every_variant` を同期更新した。
  - 後置ループで空白ゼロ隣接の `?.<ident>` および `?[expr]` のみをオプショナルチェイニングとして構文解析し、`?`・`?name`・`f ?`・`[?]`・`(?).field` の型付きホール（`E1030`）を完全維持した。また `Arena.cyclic` / `std::Arena.cyclic <arena> { let h1 [: T] = e1 ... [res] }` をレコードリテラル・計算式と衝突しない `allow_record = false` で解析し、`formatter.rs` のトークン空白制御およびカノニカル出力を実装した。
- **型検査・脱糖・安全性（`src/check/checker_expr.rs`, `std/Map.tz`, `std/HashMap.tz`, `src/computation.rs`, `src/anonymous_union.rs`, `src/const_type_expr.rs`, `src/semantic.rs`, `src/warnings.rs`）**:
  - `OptionalField` で `Maybe` 検査・A54 読み取り自動参照外し・既存 `Maybe` フィールドの平坦化・`Copy` / 借用に応じた `Maybe<F>` / `Maybe<ref F>` 構築と一時 `Rc` / `Arc` からの非 `Copy` 借用エスケープ拒否（`E1013`）を実装した。
  - `OptionalIndex` で左から右の短絡評価および `Maybe` キー展開（`g?[g?[h1]?.next]?.value`）と、`Arena`・配列・固定長配列・`Vec`・リスト・`Map`・`HashMap`（キーを移動させない共有借用ヘルパー `__try_at`）への安全な検索脱糖を実装した。
  - `ArenaCyclic` で `Arena.reserve` 一括先行束縛、排他借用保持下でのノード式評価（右辺でのアリーナアクセスは `E1014`）、`Arena.put` 確定格納、排他借用解放後の結果式評価への脱糖を実装した。
- **検証**:
  - `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`
  - `syntax_codec` 全 22 件、`suite_frontend typed_holes formatter` 全 67 件、`suite_ownership arena` 全 19 件、`suite_stdlib std_argument_order std_examples`、`suite_tooling`、`honors_the_exact_specialization_limit`
  - `node tests/features.mjs target/debug/tsuzuri arena rc`（native / WebAssembly / WASM threads の `-O0`・`-O3` 全ケース通過）

