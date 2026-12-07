# A47: 関数呼び出し引数における 2 段階借用（Two-Phase Borrows）

| 項目 | 内容 |
| --- | --- |
| ID | A47 |
| 優先度 | P2（状態機械・アリーナ・DFA・ビルダーなど `ref mut` ハンドルを先頭引数に置く API で一時変数退避のボイラープレートを解消する） |
| 規模 | L |
| 依存 | [A13](_completed/A13-exclusive-borrow-fields.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), [A38](_completed/A38-index-evaluation-order.md) |
| 後続 | – |
| 関連 | [A39](_completed/A39-field-exclusive-borrow.md), [C08](_completed/C08-mutable-slices.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roc-regex` を参考にした正規表現エンジンの `Build`・`Deriv`・`Dfa` 実装で発生した 15 箇所以上の `E1014` 分析から起票） |
| 承認 | 要確認（2 段階借用を認める位置：直接の関数呼び出し実引数位置の `ref mut <place>` のみに限る規則の確定） |
| 改善する劣位 | 状態やハンドルを第 1 引数 `ref mut S` に取る関数呼び出し `step e e.s_rev_ts` や `mk_loop a (head (ref a) id) lo hi` で、後続引数の共有読み取りがすべて `E1014` となり、呼び出し直前に毎回 `let tmp = ...` を並べる必要がある |
| 主な影響ファイル | `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `tests/ownership.rs`, `tests/borrow_syntax.rs`, `spec/rules/OWN.md`, `tests/conformance/OWN/`, `docs/language.md`, `docs/architecture.md` |

## 目的

Rust の Two-Phase Borrows（RFC 2025: `vec.push(vec.len())` 等を受理する規則）と同様に、関数呼び出しの引数評価中において `ref mut <place>` を呼び出し実行直前まで**「予約（Reserved）」**状態として扱い、同じ呼び出しの後続引数が `<place>` を**共有読み取り（`ref <place>` や `<place>.field` の読み出し）**することを安全に許可する。

## 現状

- 標準ライブラリ規約（D-59）ではコレクション操作の対象を最後の引数（`Array.write 0 (v[1] * 10) v`）に置くことでこの競合を回避している一方、**資源ハンドル・ミュータブルアリーナ・パーサ状態・DFA 構築器のような状態機械では D-59 でもハンドル／状態を第 1 引数に置く規約**になっている。
- 今回の `tz-regex` 実装（`NodeArena`・`Build`・`Deriv`・`Dfa`）では、まさに以下の自然な呼び出しが **15 箇所以上で `E1014`（`borrow_conflict`）** となり、1 呼び出しあたり 2〜4 行の一時変数束縛へ展開せざるを得なかった：
  ```tsuzuri
  // 現状はすべて E1014 で拒否される
  Build.mk_loop a body (decr (NodeArena.loop_lo (ref a) id)) (decr (NodeArena.loop_hi (ref a) id))
  Dfa.step_end e e.s_rev_ts c
  NodeArena.rs_union a (NodeArena.node_pend (ref a) h) (NodeArena.node_pend (ref a) t)
  ```
- [A38](_completed/A38-index-evaluation-order.md) は `Index` / `IndexMut`（`b[k] = v`）の評価順と土台保護を統一したが、通常の関数呼び出しにおける `ref mut` 実引数の予約は対象外であった。

## 仕様（案）

左から右への厳密な引数評価順序（`EVL-002`）とメモリ安全性・エイリアシング不変条件（`PR01` の `noalias` を含む！）を **1 bit も壊さない** 以下の規則とする：

- **1. 2 段階借用（Reservation → Activation）の対象位置**:
  - 完全適用される関数呼び出し `f arg_0 arg_1 ... arg_{n-1}` において、実引数 `arg_i` がプレース `p` の直接の排他借用（暗黙借用または明示 `ref mut p`、および再借用 `ref mut (*r)`）である場合を対象とする（**部分適用やクロージャ環境への捕捉、レコード／タプル構築内への `ref mut` 格納は予約ではなく即座に Active になる！**）。
- **2. 予約期間（引数 `arg_{i+1} .. arg_{n-1}` の評価中）の規則**:
  - `arg_i` を評価した時点で、`p` に対する排他 loan を **Reserved（予約）** 状態で記録する（実行時には `p` のアドレス計算のみが行われ、関数 `f` の本体はまだ 1 命令も走っていないため、`f` 内部の `noalias` とも一切矛盾しない！）。
  - 予約期間中、`p`（およびその部分経路）に対する**共有読み取り（`Use::Read`・共有借用 `ref p`）は許可**する。
  - **禁止（従来どおり `E1014`）**:
    1. 予約期間中に `p`（または重なる経路）へ**代入・move・2 つ目の `ref mut` 借用**を行うこと（例: `f (ref mut a) (step (ref mut a))` は `E1014`）。
    2. 後続引数で作った `p` の共有参照を、**呼び出しの活性化時点を超えて生存する場所**（例: `f` 自身の別の参照受け引数 `g (ref mut x) (ref x)`！）へ渡すこと！
       - **重要（健全性の核心）**: `g :: ref mut T -> ref T -> unit` に対して `g (ref mut x) (ref x)` を許してしまうと、`g` の本体実行中に排他参照と共有参照が同時生存して `noalias` と借用不変条件が破綻する！
       - したがって、**`p` の排他 loan が Activate される呼び出し開始時点（全実引数の評価完了直後）までに、予約期間中に作られた `p` のすべての共有 loan が終了していなければならない**（`NodeArena.loop_lo (ref a) id` のように `i64` 値を返して共有借用がその場で終わる呼び出しは OK、`g (ref mut x) (ref x)` や借用ビューを返す `g (ref mut v) (Vec.at 0 (ref v))` は活性化時点で共有 loan が残るため **`E1014` で確実に拒否**される！）。
- **3. 活性化（Activation）**:
  - 全実引数 `arg_0 .. arg_{n-1}` の評価が完了した瞬間に Reserved loan を通常の Active 排他 loan へ昇格し（この時点で残存する競合共有 loan があれば `E1014`）、関数 `f` を呼び出す。生成される LLVM IR・評価順序・`llvm_facts.rs` の `noalias` は現行と **1 byte も変わらない**。

## 設計

1. `src/ownership/` の loan 状態に `Reserved` フェーズ（または呼び出し引数評価リスト単位の保留排他リスト）を追加する。
2. 引数 `arg_i` の `Borrow(p, true)` で `p` に既存の Active 排他 loan（または外側で作られた共有 loan — **注意**: 呼び出しより前から既に生存している `let r = ref x; modify (ref mut x); read r` は活性化時に `r` がまだ生きているため当然 `E1014` になる！）がないことを検査して `Reserved` を置き、全引数評価完了時に Active 化する際に `p` 上の他の生存 loan が 0 件であることを検査する。
3. `spec/rules/OWN.md`・適合性テスト・`docs/language.md`・`Tsuzuri-Reference` を更新する。

## テスト計画

- **正例テスト**:
  - `step (ref mut e) e.s_rev_ts`、`mk_loop (ref mut a) (head (ref a) id)`、`push_len (ref mut v) (Vec.length (ref v))` が受理され、左から右の評価順序で正しく動作することを native / WASM（`-O0` / `-O3`）で検証する。
- **最重要の安全性・負例テスト（すべて `E1014` で拒否されること！）**:
  - 同一呼び出しへの同時参照渡し: `alias_both (ref mut x) (ref x)`、および借用引き継ぎ関数経由 `alias_both (ref mut v) (Vec.at 0 (ref v))`。
  - 後続引数での二重変更: `two_mut (ref mut x) (mutate_and_get (ref mut x))`、`two_mut (ref mut x) { x = 2; 0 }`。
  - 外側で保持中の共有参照との競合: `let r = ref x; modify (ref mut x) (*r); use r`。
  - 部分適用: `let f = partial_mut (ref mut x); read (ref x); f 1`（部分適用時点ですぐ Active のため `E1014`）。
  - A31 格納検査: 後続引数の中で `p` の共有参照を外部セルに格納する試みが `E1014` / `E1013` で拒否されること。

## 受け入れ条件

- [ ] 完全適用呼び出しの `ref mut` 実引数に対して後続引数での一時共有読み取りが受理され、呼び出し開始前に共有借用が終わるケースのみ通る。
- [ ] `g (ref mut x) (ref x)`・後続引数での書き換え・部分適用・外側生存参照との競合が 1 件の漏れもなく `E1014` で拒否される。
- [ ] 既存の受理済みコードの生成 LLVM IR および `noalias` メタデータが壊れない（ASan + 全テスト通過）。
- [ ] `spec/rules/OWN.md`・`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 呼び出し引数以外の一般の `let m = ref mut x` 束縛に対する遅延活性化（寿命境界が非局所になり読みづらくなるため行わない）。
