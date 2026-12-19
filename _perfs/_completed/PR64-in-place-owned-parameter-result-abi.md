# PR64: 所有引数を受け取って同じ型の値を返す内部関数を、呼び出し元の格納場所をその場で更新する呼び出し規約にする

| 項目 | 内容 |
| --- | --- |
| ID | PR64 |
| 分類 | 実行速度・サイズ（内部の呼び出し規約の変更。Wave 6 の子チケット） |
| 優先度 | P0（同じデータ配置・同じアルゴリズムで、所有値を受け渡す書き方は呼び出し 1 回あたり 305 命令、`ref mut` の書き方は 37 命令である。この差をなくす） |
| 規模 | L |
| 依存 | [PW04](PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](PX07-owned-handoff-and-drop-measurement.md)), ([PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md)) |
| 後続 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md)（`OwnedMove` と汎用の `sret`。閾値は 512 B と 256 B）, [PR20](PR20-large-byvalue-readonly-pointer-promotion.md), [PR17](PR17-internal-fastcc-and-small-aggregate-ssa.md), [PM09](PM09-stack-and-tail-calls.md), [PB07](PB07-incremental-codegen.md)（分割コード生成。宣言は定義の先頭から写す）, [PR55](PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) |
| 親 | [PW06](../PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | done |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（外部に公開しない内部の `fastcc` の呼び出し規約の拡張で、PR20・PR57 と同じ扱い。C ABI、WebAssembly のエクスポート、言語の意味を変えない。判断を D1〜D5 に記録する） |
| 改善する劣位 | 関数型の書き方は、状態を `own S -> ... -> (R * S)` の形で受け渡す。今の規約では、512 B 以下の所有集約値は集約値のまま値渡しされ、256 B を超える戻り値は `sret` へ全体が書かれる。呼び出し元は、戻った値を読み直して次の呼び出しの引数へ積み直す。368 B の状態を受け渡す最小プログラムでは、呼び出し 1 回あたり 305 命令で、同じ状態を `ref mut` で渡す書き方（37 命令）の 8.3 倍である。`regex` の `tsuzuri_fp` では、解放の費用を除いた後の命令型との差が、`find_at` の呼び出し 1 回あたり約 100 ns にそろう |
| 手本にする既存実装 | `src/llvm_facts.rs:23-129`（`PromotedParam`・`promoted_owned_param`・`uses_sret_return`・`param_llvm_type`。型だけから決める規則）、`src/llvm/emitter_expr.rs:1673-1729`（`eval_owned_promoted_argument`）・`1130-1171`（`bind_owned_promoted_parameter`）・`947-983`（`emit_fastcc_call`）・`2265-2343`（`sret` の末尾の転送） |
| 主な影響ファイル | `src/llvm_inplace.rs`（新規）, `src/llvm_facts.rs`, `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_forward.rs`, `src/llvm_drop_plan.rs`, `src/llvm_abi.rs`, `src/llvm_compare.rs`, `src/llvm_bulk.rs`, `src/llvm_frame.rs`, `src/llvm_layout.rs`, `tests/in_place_abi.rs`（新規）, `tests/fixtures/in_place_abi`（新規）, `tests/param_facts.rs`, `tests/slot_forwarding.rs`, `tests/stack_frames.rs`, `tests/tail_recursion.rs`, `tests/codegen_units.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
| 計測対象 | `node benchmarks/run-handoff.mjs`（`handoff` の呼び出し 1 回あたりの命令数、`algorithm` の 1 サンプルあたりの命令数）、`benchmarks/algorithm/run.mjs`（時間、フレーム、`__text`、`-O3` のビルド時間）、`benchmarks/run-apps.mjs` |

## 実装者向け早見

- 内部の `fastcc` の関数で、`own` の仮引数と、同じ型の戻り値（または戻り値のタプルの要素）を**対**にします。対にした仮引数は、呼び出し元の格納場所へのポインタで受け取り、呼び出し先はその場所に結果を残します。対にした要素は、戻り値の型から外します。
- 対は、関数の型だけから決めます（D1）。本体の解析結果を規約に使いません。分割コード生成、クロージャのラッパー、`dyn` のアダプタが、型から同じ規約を求められるようにするためです。
- 呼び出し先が仮引数をそのまま返す（または `{ p with ... }` で更新して返す）とき、複写は 0 回になります。別の値を返すときは、今の `sret` への書き込みと同じ 1 回の書き込みになります。
- **最初に読む**: `src/llvm_facts.rs:1-130`、`src/llvm/emitter_expr.rs:258-273`・`352-364`（関数の先頭の組み立て）、`947-983`、`1130-1171`、`1622-1729`、`src/llvm.rs:6485-6696`（クロージャのラッパー）、`tests/param_facts.rs:1745-1791`。

## 目的

1. `own S -> ... -> S` と `own S -> ... -> (R * S)` の形の内部関数の呼び出しで、`S` の全体の複写をなくす。
2. 呼び出し元が状態を 1 つの格納場所に置いたまま、呼び出しを繰り返せるようにする。
3. 所有値を受け渡す書き方の呼び出しの費用を、`ref mut` の書き方と同じ水準にする。

## 着手条件と停止条件

### 着手条件

- [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) が `done` で、束縛の格納場所の引き継ぎと、「結果の格納場所が第 j 仮引数の格納場所と同じか」を答える関数が使えること。
- before を `target/perf/PR64-before` に取ってあること。

### 停止条件

- **S1**: 宣言と呼び出しの規約が食い違う経路（分割コード生成、クロージャのラッパー、`dyn` のアダプタ、エクスポートのアダプタ、特殊化したワーカー、借用のワーカー）を閉じられない場合。`tests/codegen_units.mjs` の `tailCallReport`（`1255` 行から）と同じ形の検査で、全経路の一致を確かめる。
- **S2**: `benchmarks/run-apps.mjs` の 11 種目、`benchmarks/algorithm` の命令型 `tsuzuri`、`handoff` の `imp` のいずれかが、同じ計測機の 9 サンプルの中央値で 2% を超えて遅くなる場合。閾値（D3）を上げる。上げても直らなければ、型だけで決める規則（D1）をやめるかを報告して判断を仰ぐ。
- **S3**: 例外の経路（`raise`、`try`）で、対にした格納場所が二重に解放される、または解放されない経路がある場合。

## 現状と計測

呼び出し規約の現状（HEAD `97017e1f`）:

- 仮引数の渡し方は `PromotedParam { ReadOnlyByVal, OwnedMove }`（`src/llvm_facts.rs:23-29`）です。`promoted_byval_param`（`35-55`）は、`Copy` で凍結されていて解放の要らない 32 B 超の値を、読み取り専用のポインタにします。`promoted_owned_param`（`61-83`）は、借用を持たず、再帰共用体でない、512 B 超のレコード・タプル・共用体・固定長配列を `OwnedMove`（`ptr noalias`）にします。
- 戻り値は `uses_sret_return`（`98-119`）が、256 B 超のとき `sret` にします。
- どちらも `(型, モジュール)` だけから決まります（`32-34`・`60`・`96-97` のコメント）。`src/llvm_split.rs` の `declaration_of`（`2108-2171`）は、宣言を定義の先頭の文字列から写します。
- 512 B 以下の所有集約値は、集約値のまま値渡しされます。`PROMOTED_OWNED_THRESHOLD = 512` と `SRET_THRESHOLD = 256` のコメント（`src/llvm_facts.rs:10-21`）は、「`DfaCache`・`LazyDfa`・`SearchScratch` のような中くらいのレコードを、LLVM がレジスタへ載せられるように値のまま残す」と書いています。PR57 は 64 B で始め、ループの中の状態が遅くなったので、この値に戻しました。
- `OwnedMove` の実引数は、条件（`src/llvm/emitter_expr.rs:1685-1699`）を満たすときだけ、ローカルの格納場所をそのまま渡します。条件の 1 つは、格納場所が最も内側のスコープにあることです（`1697-1699`）。満たさないときは、一時の格納場所へ複写します（`1708-1725`）。
- `sret` の呼び出しは、宛先が渡されないとき、一時の格納場所へ受けて集約値として読み直します（`966-976`）。

文書の不整合（このチケットで直す）:

- `docs/architecture/05-llvm-wasm-and-abi.md:38` は「64 バイト超」と書いていますが、実装は 512 B と 256 B です。`docs/architecture/04-ownership-and-lowering.md:225` は正しい値です。
- `src/llvm_facts.rs:27`・`57` のコメント、`tests/param_facts.rs:1786` と `tests/objc_weak.rs:537` のコメントも「64 B」のままです。
- [PR57](PR57-large-owned-value-internal-abi-and-sret-reuse.md) の完了の記録は、「64 B を確定」（164 行）と、実装した値 512 B・256 B（160〜161 行）の両方を書いています。完了済みのチケットは履歴なので、書き換えません。

計測（条件は [PX07](PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

| 指標 | `imp`（`ref mut`） | `fp`（所有値の受け渡し） |
| --- | ---: | ---: |
| `handoff` の呼び出し 1 回あたりの命令数（既定のビルド） | 36.7 | 305.2 |
| 同（`--lto full`） | 34.4 | 299.1 |
| 同（LLVM 23.1.1、単一モジュール） | 37.2 | 302.7 |

- `handoff` の `find_fp` は、368 B の `Cache` を値で受け取り、392 B の `(Maybe<(i64 * i64)> * Cache)` を `sret` で返します。呼び出し元の `scan_fp` は自己末尾再帰で、`Cache` を集約値の `phi` で回します。
- `regex` の `tsuzuri_fp` で、解放の費用を除いた後（[PR61](PR61-inline-null-check-in-free-wrapper.md) の差し替えの後）の命令型との差は、`regex_dfa` が 2.45 ms（24,407 回の `find_at` で 1 回あたり約 100 ns）、`regex_captures` が 0.21 ms（2,616 回で約 80 ns）です。
- 既定のビルドの `find_at` は、フレームが 2,144 B で、命令の 62% がスタックの読み書きです。

## 変えてはいけない意味

1. 所有権と解放の 1 回の保証。対にした格納場所の値は、呼び出しの時点で呼び出し先のものになる。正常に戻ったとき、その場所には結果の値があり、呼び出し元のものになる。
2. `noalias` の契約。対にした格納場所へのポインタは、呼び出しの間、ほかの引数や `sret` の宛先と同じ場所を指さない。
3. 外部の ABI。`export def`、`extern`、ホストのバインディングの規約を変えない。関数値と `dyn` の呼び出しは、アダプタを通して今と同じ規約で呼べる。
4. 評価順序、トラップ、例外の意味を変えない。例外で抜けるとき、対にした格納場所の値は呼び出し先が解放済みで、呼び出し元は解放しない。
5. 自己末尾再帰と、保証された末尾呼び出し（PM09）の定数スタックを保つ。
6. Native と WebAssembly（`wasm32`・`wasm64`）、5 ホスト、`-O0` と `-O3`、fast バックエンド、分割コード生成で同じ意味にする。IR は決定的に保つ。

## 仕様

### 対の決め方（型だけから決める）

- 対象の関数は、今 `OwnedMove` と `sret` の対象になる内部の `fastcc` の関数と同じ範囲です。
- 対象の型 `T` は、`promoted_owned_param`（`src/llvm_facts.rs`）と同じ種類（借用を持たず、再帰共用体でないレコード・タプル・共用体・固定長配列）のうち、解放が要って格納場所に置く型（`stays_in_slot`）で、大きさが `INOUT_THRESHOLD`（64 B。D3）を超えるものです（D6）。解放が要らない値は、今の規則のままです。
- 戻り値の型の「要素」は、戻り値がタプルならその最上位の各要素、タプルでなければ戻り値そのものです。
- 仮引数を左から順に見て、`own` で型が対象の `T` のとき、まだ対になっていない要素のうち、型が `T` と等しい最も左の要素と対にします。
- 対にした仮引数の渡し方を `PromotedParam::InOut` とし、LLVM の型は `ptr`、属性は `OwnedMove` と同じ（`noalias noundef nonnull align A dereferenceable(S)`）にします。
- 対にした要素を戻り値の型から外します。残った要素が 0 個なら `void`、1 個ならその要素、2 個以上ならそのタプルを、今の規則（256 B 超なら `sret`。解放が要る値は 64 B 超。D4）で返します。
- 対にならなかった仮引数は、今の規則のままです。対にならなかった要素のうち、`INOUT_THRESHOLD` を超える所有集約値は、呼び出し元が作る格納場所へ書きます（先頭の仮引数 `ptr noalias noundef nonnull align A dereferenceable(S) %tz.outN`。D7）。この要素も戻り値の型から外します。

例: `find_fp :: ref [ubyte] -> own i64 -> own i64 -> own i64 -> own Cache -> (Maybe<(i64 * i64)> * Cache)` は、第 5 仮引数と戻り値の第 2 要素が対になります。規約は「`Cache` はポインタで受けてその場に残し、`Maybe<(i64 * i64)>`（24 B）を値で返す」になります。

### 呼び出し先（Phase 1）

- `InOut` の仮引数は、[PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) の束縛の方式で、渡されたポインタを自分の格納場所として使います（`bind_owned_promoted_parameter` と同じ形）。
- 戻るとき、対にした要素の値を、仮引数の格納場所に残します。
  - 値が、仮引数そのもの、または PR63 でその格納場所を引き継いだ束縛のとき: 何も出力しない。
  - 値が、その格納場所の上のその場更新（`{ p with f = e }`）のとき: 更新だけを出力する。
  - 値が、同じ対を持つ関数の呼び出しの結果で、仮引数をその対の実引数に渡しているとき: 同じポインタを渡す。呼び出しの後は何も出力しない。
  - それ以外: 値を一時の場所に評価し、仮引数に残っている値を解放してから、格納場所へ書く。
- 末尾位置の呼び出しが同じ対を持つときは、`sret` の転送（`2265-2269`）と同じく、ポインタをそのまま渡します。
- 自己末尾再帰では、`InOut` のポインタはループの間変わりません。戻り辺で新しい値を同じ格納場所へ書きます（PR63 の Phase 3 と同じ規則で、書かなくてよいときは書かない）。

### 呼び出し元（Phase 1）

- 実引数がローカル全体のムーブで、そのローカルが静的ローカル（[PR62](PR62-static-drop-plan-for-moved-values.md)）で格納場所を持ち、`DropPlan::dead_after` が真のとき、その格納場所のポインタを渡します。最も内側のスコープにあるという条件（`1697-1699`）は付けません。
- それ以外は、一時の格納場所へ値を置いて渡します（今の `OwnedMove` と同じ）。
- 呼び出しの後、対にした要素の値は、渡した格納場所にあります。分解パターンの束縛は、PR63 の方式で、その格納場所を引き継ぎます。値を使わないときは、その場所を解放します。
- 残りの戻り値は、今と同じ方法で受けます。

### フィールド単位の書き戻しの省略（Phase 2）

- 呼び出し先が、仮引数のレコードを分解し、同じ型のレコードを組み立て直して返す形（`let (a, b, c) = (s.x, s.y, s.z)` の後に `S { x: a, y: b2, z: c }`）を扱います。
- 対にした格納場所の読み書きは、レコード全体ではなく、フィールド単位で出力します。
- 組み立て直しのフィールドの値が、同じ格納場所の同じフィールドからムーブした値で、間に書き換えがないとき、そのフィールドの書き戻しを出力しません。共用体の同じケースのペイロード（`match s.slot with | Seeded d -> ...` の後の `Seeded d1`）も、同じ規則で扱います。
- Phase 1 の後に、LLVM がフィールド単位の読み書きの対を自分で消すかを先に計測します。消える分は、追跡を実装しません。

### 規約をそろえる箇所

- 関数の先頭の組み立て: `src/llvm/emitter_expr.rs:258-273`・`352-364`。
- 呼び出しを出力する経路: 組み込みと既知の呼び出し（`5757-5795`）、飽和した直接呼び出し（`5941-6059`）、借用の呼び出し（`6241-6330`）、共通の `emit_fastcc_call`（`947-983`）。
- クロージャのラッパー `tz.apply.*`（`src/llvm.rs:6485-6531`・`6587-6619`・`6655-6670`）、`dyn` のアダプタ（`src/llvm.rs:7131-7140`、`src/llvm/emitter_expr.rs:508-529`）。
- C ABI とエクスポートのアダプタ: `src/llvm_abi.rs` の `wrapper`（`1148`。`1607-1612`・`1666-1668`）と `objc_callable_body`（`2059-2062`）。
- そのほかの呼び出し元: `src/llvm_compare.rs:29-38`、`src/llvm_bulk.rs:3159-3173`、`src/llvm_frame.rs:784`・`937`。
- 特殊化したワーカー `tz.specialized.*`（`src/llvm/emitter_expr.rs:141-150`）。借用した前置の仮引数は `borrowed_locals` に入り、`InOut` にしません。
- `guaranteed_tail`（`1784-1878`）は、今 `OwnedMove` の仮引数を持つ関数を対象にしません（`1825-1826`）。`InOut` も同じ扱いにします。

## 設計

- **型だけで決める理由（D1）**: 本体の解析結果を規約に使うと、宣言だけを見る経路（クロージャのラッパー、`dyn` のアダプタ、関数値の呼び出し）が規約を求められません。型だけなら、PR20・PR57 と同じく、全経路が同じ関数（`param_llvm_type` と、戻り値の型を求める新しい関数）を呼べば一致します。
- **型だけで対にしても損をしない理由**: 対にした要素が仮引数と無関係な値のとき、呼び出し先は「古い値の解放＋新しい値の書き込み」を出力します。これは、今の `sret` への書き込みと同じ回数の書き込みです。対が当たったとき（仮引数をそのまま返す、その場で更新して返す）だけ、複写が 0 回になります。
- **閾値（D3）**: 32 B から 64 B の値は、今はレジスタで受け渡せます。`INOUT_THRESHOLD` は 32 B・64 B・128 B を、`handoff`、`benchmarks/algorithm` の 6 実装、`benchmarks/run-apps.mjs` で比べて決めます（決定は 64 B。完了の記録に計測値がある）。
- **既存の閾値の見直し（D4）**: 対にならない所有集約値の `PROMOTED_OWNED_THRESHOLD`（512 B）と `SRET_THRESHOLD`（256 B）は、PR63 で集約値の `phi` がなくなった後に、256 B・128 B・64 B と比べ直します。遅くなる値は採りません（決定は、解放が要る値だけ 64 B。解放が要らない値は 512 B と 256 B のまま。完了の記録に計測値がある）。
- **例外の経路**: `raise` で抜けるとき、呼び出し先は、対にした格納場所に残っている値を解放してから抜けます。呼び出し元は、例外の経路でその格納場所を解放しません。今の `OwnedMove` の解放の責任の移し方（`1622-1659`）にそろえます。

## 実装手順

1. before を取る: `node benchmarks/run-handoff.mjs target/release/tsuzuri --metrics target/perf/PR64-before`、`node benchmarks/run-algorithm.mjs target/release/tsuzuri --languages tsuzuri,tsuzuri_fp --metrics target/perf/PR64-before`、`node benchmarks/run-apps.mjs target/release/tsuzuri --metrics target/perf/PR64-before`。
2. `src/llvm_facts.rs` に、対を求める関数（仮引数の型の並びと戻り値の型から、対の一覧と、残りの戻り値の型を返す）と `PromotedParam::InOut` を足す。単体テストを書く（対が 0 個、1 個、2 個、同じ型の仮引数が 2 つ、タプルの入れ子、閾値の境界）。
3. 関数の先頭、呼び出し先の束縛と戻り方を実装する。確認: `cargo nextest run --locked --test suite_ownership param_facts:: parameter_conventions::`。
4. 呼び出しを出力する全経路と、ラッパー・アダプタをそろえる（「規約をそろえる箇所」の一覧を 1 つずつ確かめる）。確認: `cargo nextest run --locked --test suite_ownership --test suite_codegen parameter_conventions:: closure_representation:: call_specialization::` と `node tests/codegen_units.mjs target/release/tsuzuri`。
5. 自己末尾再帰と末尾の転送を実装する。確認: `cargo nextest run --locked --test suite_codegen tail_recursion:: stack_frames::`。
6. Native の `-O0`・`-O3`、`wasm32`・`wasm64`、fast バックエンドで、`node tests/features.mjs` の全 shard と `tsuzuri test --doc std` を通す。
7. Phase 1 の after を取り、閾値（D3）を決める。S2 を判定する。
8. Phase 2 を計測し、必要な分だけ実装する。既存の閾値（D4）を比べ直す。
9. 文書とコメントを直す（「ドキュメント」）。

## テスト計画

- `tests/param_facts.rs`（`emit` `4-13`、`function`・`header` `28-37`）:
  - `own S -> (R * S)`（`S` は 72 B の所有レコード。閾値 64 B を超える最小の例）の関数の先頭が、`S` を `ptr noalias` で受け、戻り値の型が `R` だけであること。
  - 対象の型でない仮引数、借用を持つ型、閾値以下の型は、今の規約のままであること。
  - 同じ型の `own` の仮引数が 2 つ、戻り値の要素が 1 つのとき、左の仮引数だけが対になること。
- `tests/in_place_abi.rs`（新規。当初の案は `tests/parameter_conventions.rs`。`tests/fixtures/in_place_abi` の 27 個の `test` ブロックを、解放計画の 3 つのモード（`static`・`off`・`audit`）と Native・`wasm32` の `-O0`・`-O3`、fast バックエンドで実行する。直接・クロージャ・`dyn` の呼び出し元と、PR66 が直接呼ぶ `IO` ブロックの本体、PR65 が消費するクロージャ、`Array.fold` のコールバックを含む。`export`・`extern` の型は解放が要る値を持てない（E1008）ので、対にならない）:
  - 対を持つ関数を、仮引数をそのまま返す、`{ p with ... }` で返す、別の値を返す、入れ替えて返す（`swap`）、の 4 通りで呼び、結果と解放の回数が正しいこと。
  - 例外で抜ける呼び出し先で、二重の解放と解放の漏れがないこと。
- `tests/tail_recursion.rs`・`tests/stack_frames.rs`: 対を持つ自己末尾再帰が深さ 100,000 で定数スタックであること。`handoff` の `scan_fp` と同じ形の関数で、ループの中に `Cache` の全体の読み書きがないこと。
- `tests/codegen_units.mjs`: unit をまたぐ呼び出しで、宣言と定義の先頭が一致すること。
- 確保の釣り合い: `node tests/primitives.mjs`・`node tests/json.mjs`（`live == 0`）、`TSUZURI_ASAN=1 node tests/user_drop.mjs`。

## ドキュメント

- [docs/architecture/05-llvm-wasm-and-abi.md](../../docs/architecture/05-llvm-wasm-and-abi.md) の「内部関数の fastcc 呼び出し規約（PR17）」に、対の決め方と `InOut` を書く。38 行の「64 バイト超」を、実装の値に直す。
- [docs/architecture/04-ownership-and-lowering.md](../../docs/architecture/04-ownership-and-lowering.md) の 225 行の段落（PR20・PR57・`sret`・自己末尾再帰）を更新する。
- `src/llvm_facts.rs:27`・`57`、`tests/param_facts.rs:1786`、`tests/objc_weak.rs:537` のコメントの「64 B」を直す。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [ ] `handoff` の `fp` の呼び出し 1 回あたりの命令数が、`imp` の 1.5 倍以下になる（起票時は 305.2 と 36.7）。測定値は 93.0 と 38.0 で、2.4 倍である（理由は完了の記録の「残した項目」）。
- [ ] `regex` `tsuzuri_fp` の 1 サンプルあたりの命令数が before より減り、`find_at` のフレームが 1,024 B 未満になる。命令数は 57.53 M から 42.58 M に減った。フレームは 3,072 B から 1,264 B に減ったが、1,024 B 未満にならない。
- [x] 全経路（直接、クロージャ、`dyn`、エクスポート、特殊化、分割コード生成）で規約が一致し、解放の回数のテストと `live == 0` のスイートが通る。
- [x] 自己末尾再帰の深さ 100,000 のテストが、Native と WebAssembly の `-O0`・`-O3` で通る。
- [ ] `benchmarks/algorithm` の命令型 `tsuzuri`、`handoff` の `imp`、`benchmarks/run-apps.mjs` が遅くならない（S2）。命令数は、命令型の実装と `imp` が ±0.3% 以内、`benchmarks/apps` が最大 +1.08% である。時間の 9 標本の比較は、Wave の締めくくりの計測に残す。
- [x] 文書とコメントの「64 B」の不整合がなくなる。

## 落とし穴

- 呼び出し元が、同じ格納場所を `InOut` と、同じ呼び出しのほかの引数（借用や `sret` の宛先）の両方に渡すと、`noalias` に違反します。`let (r, s) = f (ref s.x) s` のような式は借用検査が拒否しますが、コード生成でも、同じ格納場所を 2 回渡さないことを確かめます。
- 対にした要素を使わない呼び出し（`let (r, _) = f s`）では、戻った後に格納場所の値を解放します。解放を忘れると漏れます。
- クロージャのラッパーは、引数を値で受けて、内部の関数を呼びます。`InOut` の仮引数には、ラッパーの中の格納場所へ値を置いてポインタを渡し、戻った後に読み直して、ラッパーの戻り値を今の形に組み立てます。
- WebAssembly では、格納場所は線形メモリのシャドウスタックにあります。一時の格納場所には `llvm.lifetime.start`・`end` を対で付けます。
- `facts::apply`（`src/llvm_facts.rs:1687`）は、`sret` と `OwnedMove` の関数を対象から外しています（`1722-1729`）。`InOut` の関数も外します。

## 対象外

- C ABI（`export def`・`extern`）とホストのバインディングの規約。
- 32 B 以下の値の受け渡し。
- 本体の解析結果を使って対を決めること（D1。S2 で判断を仰ぐ場合を除く）。
- `InOut` を持つ関数を、保証された末尾呼び出し（`musttail`）の対象にすること。

## 決定事項

- **D1**（委任で決定）: 対は、関数の型だけから決める。仮引数を左から見て、同じ型の最も左の未対の要素と対にする。
- **D2**（委任で決定）: 対にした仮引数の属性と解放の責任は、今の `OwnedMove` と同じにする。正常に戻ったときに結果がその場所にあることだけが違う。
- **D3**（委任で決定）: `INOUT_THRESHOLD` の初期値は 32 B とし、32 B・64 B・128 B の計測で、命令型の実装が遅くならない最小の値に決める。**決定は 64 B**。64 B と比べて、32 B は `deflate` `tsuzuri_fp` が +3.1%、`dijkstra` `tsuzuri_fp` が +2.2% 遅くなり（PR63 の上で測ったときは、`benchmarks/apps` の `map_count` も +4.7% 遅くなった）、128 B は `deflate` `tsuzuri_fp` が +1.0%、256 B は `regex` `tsuzuri_fp` が +6.7% 遅くなる。値は完了の記録の表にある。
- **D4**（委任で決定）: `PROMOTED_OWNED_THRESHOLD`・`SRET_THRESHOLD` は、Phase 1 の後に比べ直す。変える場合は、このチケットの完了の記録に計測値を書く。**決定は、解放が要って格納場所に置く型（D6）だけ、`INOUT_THRESHOLD` と同じ 64 B に下げる**。上限を 512 B のままにすると（実験では、値渡しと `sret` の上限を同じ値にした）、`regex` `tsuzuri_fp` の命令数は 46.33 M で、64 B にすると 42.62 M になり、`handoff` の `fp` は 1 回あたり 181 命令から 95 命令になる（既定のビルド）。解放が要らない型は 512 B と 256 B のまま変えない。256 B・128 B・64 B に下げても、`benchmarks/algorithm` の 6 実装と `benchmarks/apps` の命令数は変わらなかった（PR63 の上で測った）。`InOut` の関数は戻り値に集約値を含むので、保証された末尾呼び出し（`guaranteed_result` はスカラーの結果だけを通す）の対象にならない。ほかの関数が `OwnedMove` の仮引数を `musttail` で渡す呼び出しは、最初の完了の記録の後のレビューで外れていることが分かり、通すように直した（完了の記録の「レビューのあとに直した不具合」）。
- **D5**（委任で決定）: フィールド単位の追跡（Phase 2）は、Phase 1 の計測で LLVM が消さない分だけ実装する。**結果**: Phase 1 の「その場更新」と Phase 2 は同じ仕組み（`Held`・`hold`）で書いたので、Phase 1 だけを残したビルドは作れなかった。代わりに、フィールド単位の保持（`Held::Fields`・`Held::Payload`）と、空いた格納場所への組み立て（`value_in_vacant_storage`）を外したビルドと比べた。外すと、`handoff` の `fp` は 1 回あたり 95 命令から 137 命令に、`regex` `tsuzuri_fp` は 42.62 M から 45.79 M に増える。`deflate` と `dijkstra` は ±0.3% で変わらない。LLVM はこの書き戻しを消さないので、実装を残す。
- **D6**（委任で決定）: 規約の対象は、解放が要って格納場所に置く（`facts::stays_in_slot`）型に限る。解放が要らない値は、PR63 の格納場所の引き継ぎの対象ではなく、`InOut` にしても省ける複写がない。この型の値は、PR20 の読み取り専用ポインタ、512 B 超のポインタ渡し、256 B 超の `sret` を今まで通り使う。型の大きさは、全ターゲットで同じ値になるレイアウトの下界（`layout_bound`）で判定する。5 ホストと WebAssembly で、規約が同じになる。
- **D7**（委任で決定）: 対にならなかった大きな要素は、呼び出し元が作る格納場所へ書く（`Part::Storage`）。`handoff` の `take_fwd`（`own Cache -> (St * Slot * ...)`）のように、どの仮引数とも型が違う要素を `sret` のタプルへまとめて書くと、呼び出し元が読み直して自分の格納場所へ複写する。要素ごとに格納場所を渡すと、結果は呼び出し元のローカルの格納場所へ直接書かれる。`handoff` の `fp` は、1 回の呼び出しあたり 142 命令から 94 命令になった（PR63 の上で測った。`benchmarks/algorithm` の 3 件は ±0.3% 以内）。
- **D8**（委任で決定）: 規約（対と `%tz.outN`）は、解放計画が `static` で、デバッグ情報（`-g`）がないときだけ使う。`off` と `audit` は、ムーブした後の格納場所がゼロであることを前提にし、`-g` は束縛ごとに自分のスロットを持つ。**ただし、D4 の 64 B の境界（`promoted_owned_param`・`uses_sret_return`）は型だけで決まるので、3 つのモードにも適用する。** PR63 の D7 と違い、`off`・`audit`・`-g` の出力は変更前のままではない。変わるのは、解放が要って 64 B を超える型の仮引数と戻り値（`ptr` と `sret`）だけである（`tests/in_place_abi.rs` の `the_other_modes_keep_the_convention_of_a_value` がヘッダーを確かめる）。起票時と最初の完了の記録は「3 つの出力は変更前のまま」と書いていた。レビューで誤りと分かり、直した。
- **D9**（委任で決定）: 結果を引数の格納場所で受け渡すには、PR62 の解放計画が足りなかった。次の 3 点を広げた。(1) 再帰しない共用体のペイロードのムーブを、経路（`PAYLOAD` と case の番号）として追う。これまで共用体のペイロードのムーブは、いつも動的だった。(2) 一度も代入されないローカルのフィールドとペイロードを、新しいローカルの格納場所の一部として引き継ぐ（`field_taken`・`part_taken`）。(3) 引数の格納場所にいたローカルがすべてムーブ済みになった後で組み立てる値を、その格納場所へ直接作る（`vacated`・`value_in_vacant_storage`）。

## 完了の記録（2026-12-19）

- **実装内容**:
  - `src/llvm_inplace.rs` を足した。`Convention::of` が、関数の型と、呼び出し元のものである先頭の仮引数の数（`lent`）だけから、結果の各要素の置き場所を決める。置き場所は、仮引数の格納場所（`Parameter`）、呼び出し元が作る格納場所（`Storage`。D7）、戻り値（`Value`）の 3 つである。
  - 呼び出し先は、対にした仮引数を、渡されたポインタを格納場所とするローカルに束縛する（`bind_in_place`）。戻るときは、値が仮引数そのもの、その上の更新、同じ対を持つ関数の呼び出しの結果のとき、書く量を最小にする（`hold`・`return_parts`）。仮引数を入れ替えて返すときは、書く前に両方を読む。自己末尾再帰では、ポインタが周をまたいで変わらない（`homes`）。
  - 呼び出し元は、`pass_value`・`pass_values` と `emit_fastcc_call(id, lent, …)` を通る。直接呼び出し、借用ワーカー、特殊化ワーカー、`Array` などのコールバック（`llvm_bulk.rs`）、比較（`llvm_compare.rs`）、フレームの繰り返し（`llvm_frame.rs`）、クロージャのアダプタ（`tz.apply.*`）、`dyn` のアダプタが、同じ関数で規約を求める。最後の使用でほかの引数が触れないローカルは、その格納場所をそのまま渡す（`lent_slot`）。
  - PR62 の解放計画と PR63 の格納場所の引き継ぎ（`llvm_forward.rs`）を広げた（D9）。
  - `facts::INOUT_THRESHOLD`（64 B）を足した。`promoted_owned_param` と `uses_sret_return` は、格納場所に置く型にこの値を使う（D4・D6）。閾値を環境変数で変える計測用の実験関数は、計測の後に削除した。出力が環境変数で変わると、ビルドキャッシュの鍵に入っていない値で出力が変わるためである。
  - PR65 と PR66 の上に載せるとき、コードの調整は 2 点だけだった。`Globals` の `conventions` を PR65 の `consuming_calls` と並べたことと、PR65 の `frees_lent` が使う `Planner::new` に、解放計画の拡張（D9）の `empty` を足したことである。PR66 が直接呼ぶ `IO { ... }` の本体（捕捉した値を引数の格納場所として受けて返す）、PR65 の消費する呼び出しのアダプタ（環境から捕捉をムーブして本体を呼ぶ）、借用して呼ぶ経路は、同じ `emit_fastcc_call` と `pass_value` を通る。
- **起票時の仕様との違い**:
  - 対象の型は、解放が要って格納場所に置く型だけにした（D6）。
  - 対にならなかった大きな要素に、呼び出し元が作る格納場所を渡す（D7）。
  - 解放計画が `static` で `-g` がないときだけ規約を使う（D8。64 B の境界は全モードに適用する）。
  - PR62 の解放計画を広げた（D9）。
  - `INOUT_THRESHOLD` は 64 B、解放が要る型の `PROMOTED_OWNED_THRESHOLD` と `SRET_THRESHOLD` も 64 B にした（D3・D4）。
  - テストは、`tests/parameter_conventions.rs` を作らず、`tests/in_place_abi.rs`（新規）と `tests/param_facts.rs` に置いた。
- **計測条件**: 2026-12-19、Apple M1 Max、macOS 27.2.1、Apple clang 21.0.0（`TSUZURI_CLANG` は未設定）、`-O3 --cpu generic --no-kg`。命令数は `/usr/bin/time -l` の retired instructions で、`handoff` は [PX07](PX07-owned-handoff-and-drop-measurement.md) の `benchmarks/run-handoff.mjs` の 9 標本の中央値、そのほかは 3 回の中央値（長い実行と短い実行の差で、起動の費用を除く）である。負荷平均は 8〜160 の間で変わった。命令数は負荷にほとんど依存しないので、時間は測っていない。
  - 変更前: PR64 を除く統合したツリー（origin/main `79adcba79` に PX07・PR61・PR62・PR63・PR66・PR65 を載せた `44aee752c`）の dev ビルド（SHA-256 `7bc6cd32ed08c74a959cd7eb0d1d1d52bba7dc1d6299b00502f7ff500580c0cb`）。コンパイラのビルド種別は、出力する IR を変えない（出力は決定的）ので、生成したプログラムの命令数と `__text` の比較に影響しない。
  - 変更後: 統合したツリーにこのチケットを加えた release ビルド（SHA-256 `321eb37a8430936d0ac11a23ca1ed7aae6f5d8317574cb99a25db474964c2587`、`target/perf/PR64-integrated/tsuzuri`）。ソースツリー識別: `src` `333c26e8dd9111d0651bd43f4698a9588117c64d` / `crates` `4288fcf4a56938be68192d16e2dc3148937e3162` / `std` `2ad393b3106bbb7cfb4c13e653e88d4633a68069` / `guide` `99f96874e6acde8d434b0a7ad795a3dddecb646e` / `Cargo.toml` `34233528ee5ec5a076e76ff4961444fa13f694ed` / `Cargo.lock` `cc9a51e3395a56916ccf890a39198987f21bf659`
  - [PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md) までを土台にした最初の計測（PR65・PR66 なし）は、`regex` `tsuzuri_fp` が 58.32 M から 43.28 M（−25.8%）、`handoff` の `fp` が 1 回あたり 367.5 から 92.9 命令で、統合したツリーの結果とほぼ同じである。閾値の選び方（D3・D4）は、その上の計測と統合したツリーの上の計測の両方で同じ結論になった。
- **`handoff` の命令数**（PR64 なし → 変更後）:

| ビルド | 形式 | 呼び出し 1 回あたり | 1 バイトあたり |
| --- | --- | ---: | ---: |
| 既定 | `fp` | 367.3 → **93.0** | 24.01 → 24.01 |
| 既定 | `imp` | 37.9 → 38.0 | 23.01 → 23.00 |
| `--lto full` | `fp` | 364.4 → **91.6** | 22.01 → 24.01 |
| `--lto full` | `imp` | 38.0 → 38.0 | 23.00 → 23.01 |

  - `fp` の呼び出し 1 回あたりの命令数は、`imp` の 2.4 倍になった（PR64 なしでは 9.7 倍）。受け入れ条件の 1.5 倍には届かない（「残した項目」）。
  - `--lto full` の `fp` の 1 バイトあたりは、22.01 から 24.01 に増えた（既定のビルドは 24.01 のまま）。原因は調べていない。`algorithm` の 3 件の `fp` は、`--lto full` でも減るか同じである。
- **`benchmarks/algorithm` の命令数**（1 サンプルあたり、M。PR64 なし → 変更後）:

| スイート・実装 | 既定のビルド | `--lto full` |
| --- | --- | --- |
| `regex` `tsuzuri_fp` | 57.53 → **42.58**（−26.0%） | 59.54 → **41.30**（−30.6%） |
| `regex` `tsuzuri` | 31.47 → 31.52（+0.1%） | 31.66 → 31.66（0.0%） |
| `deflate` `tsuzuri_fp` | 150.09 → 149.90（−0.1%） | 147.90 → 148.01（+0.1%） |
| `deflate` `tsuzuri` | 113.46 → 113.55（+0.1%） | 116.81 → 116.78（0.0%） |
| `dijkstra` `tsuzuri_fp` | 125.76 → 126.07（+0.2%） | 125.54 → 123.29（−1.8%） |
| `dijkstra` `tsuzuri` | 79.65 → 79.52（−0.2%） | 74.84 → 74.86（0.0%） |

  - 命令型の 3 件は、±0.2% 以内で変わらない。S2 の命令数の面では当たらない。
  - `benchmarks/apps` の 11 件の関数を 1 回呼ぶ命令数（PR64 なし → 変更後）の差は、−0.26%〜+1.08% である（`graph_bfs` +1.08%、`record_sort` +0.54%、`closure_pipeline` +0.46%、`tokenize` −0.22%、`filter_pipeline` −0.26%、残りは ±0.15% 以内）。出力 IR が変わった関数は 425 個のうち、`Map` と `Set` の内部の 11 個だけで、`graph_bfs` の関数の IR は変わらない。
  - `graph_bfs` の +1.08% の原因は調べていない。Wave の締めくくりの計測（時間、9 標本）で、2% を超えないことを確かめる。
- **閾値とフィールド単位の保持の比較（D3・D4・D5）**（統合したツリーの上、既定のビルド、1 サンプルあたりの M、1 回の計測。閾値とフィールド単位の保持を環境変数で変える実験用のビルドで測った。`INOUT_THRESHOLD`／解放が要る型の値渡しと `sret` の上限の組で示す。括弧の差は PR64 なしの起点との比）:

| 設定 | `handoff` `fp`（1 回あたり。モード 1／モード 0） | `regex` `tsuzuri_fp` | `deflate` `tsuzuri_fp` | `dijkstra` `tsuzuri_fp` |
| --- | ---: | ---: | ---: | ---: |
| 起点（PR64 なし） | 367.7 ／ 347.0 | 57.59 | 150.30 | 125.86 |
| 32 B／512 B | 181.4 ／ 176.6 | 46.33（−19.6%） | 154.60（+2.9%） | 125.79（−0.1%） |
| 32 B／32 B | 98.3 ／ 87.3 | 42.32（−26.5%） | 154.68（+2.9%） | 129.00（+2.5%） |
| **64 B／64 B（採用）** | **94.8 ／ 85.8** | **42.62（−26.0%）** | **150.05（−0.2%）** | **126.19（+0.3%）** |
| 128 B／128 B | 94.2 ／ 84.7 | 42.71（−25.8%） | 151.56（+0.8%） | 126.00（+0.1%） |
| 256 B／256 B | 136.1 ／ 128.8 | 45.49（−21.0%） | 150.70（+0.3%） | 125.90（+0.0%） |
| 64 B／64 B で、フィールド単位の保持なし（D5） | 137.4 ／ 143.9 | 45.79（−20.5%） | 150.02（−0.2%） | 126.22（+0.3%） |

  - 解放が要らない型の値渡しと `sret` の上限（512 B と 256 B）を 256 B・128 B・64 B に下げても、6 つの実装と `apps` の命令数は変わらなかった（PR63 の上で測った）。この上限は変えない。
  - 対にならない大きな要素に格納場所を渡さない（D7 を外す）と、`handoff` の `fp` は PR63 の上で 142.2 命令になった（採用は 94.3）。
- **最適化後のフレームと `__text`**（出力 IR を単一モジュールで `clang -O3` にかけた。PR64 なし → 変更後）:
  - `regex` `tsuzuri_fp` の `find_at` のフレームは 3,072 B から 1,264 B になった（Wave の起点 `f74e03dd0` は 2,192 B）。命令数は 4,528 行から 1,820 行になった。
  - `__text`（既定のビルド、PR64 なし → 変更後）: `regex` `tsuzuri_fp` 161,172 → 130,068（−19.3%）、`deflate` `tsuzuri_fp` 84,948 → 84,820（−0.2%）、`dijkstra` `tsuzuri_fp` 81,940 → 78,612（−4.1%）、命令型は +0.3%〜−2.1%。`-O0` の `__text` は 6 件とも 2.1%〜7.0% 減る（`regex` `tsuzuri_fp` 464,676 → 432,356）。
- **ビルドの費用**（`benchmarks/algorithm` の 6 件、キャッシュなし、PR64 なしの release ビルドと変更後の release ビルドを交互に 3 回ずつ、中央値）: コンパイラのプロセスの命令数は、`-O0`・`-O3` とも 0.2%〜2.2% 減る。CPU 時間（`clang` とリンカを含む）は、`regex` `tsuzuri_fp` の `-O3` で 13.6% 減り、そのほかは ±2% 以内である。経過時間は、負荷平均が 20〜160 で揺れが大きく、判定に使えない。
- **全ターゲットの出力**: 規約を使うプログラム（`benchmarks/algorithm` の `fp` 3 件と `tests/fixtures/in_place_abi`）の IR を、9 個の native triple（Linux の glibc と musl、Windows の MSVC と MinGW、macOS。x64 と Arm64）の `-O0` と `-O3` で出力し、LLVM が機械語にできることを 72 通りで確かめた。同梱ツールチェーン（`tsuzuri-clang`）で、`regex` と `deflate` の `fp` を `-O3` で 5 個の triple（`x86_64-pc-windows-gnu`・`aarch64-pc-windows-gnu`・`x86_64-unknown-linux-gnu`・`x86_64-unknown-linux-musl`・`aarch64-unknown-linux-musl`）の実行ファイルまでリンクできた。この計測機には qemu と Wine がなく、MSVC の C ヘッダーもないので、Windows と Linux x64 での実行は確かめていない。出力 IR は、native・`wasm32`・`wasm64` で、2 回の実行がバイト単位で一致する。
- **テスト結果**（統合したツリーの上）:
  - Rust: `cargo nextest run --locked --workspace` の 4,835 件のうち 4,828 件が通る。残る 7 件は、負荷平均が 100〜160 のときに 30 秒の制限を超えた、またはロックを待ちきれなかったもので（`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3`、`iteration_protocol` の 4 件、`json::byte_reader_allocates_nothing_and_checks_as_parse_does`、`kg::concurrent_publish_stress_preserves_valid_graph`）、7 件だけを実行し直すと 18.8 秒で全部通る。`in_place_abi`・`pr64_`・`slot_forwarding`・`param_facts`・`drop_plan`・`tail_recursion`・`stack_frames` の 79 件は、フィクスチャを広げた後にもう一度通した。`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --all -- --check`、`node scripts/repo-kb.mjs build`・`verify`、`node scripts/check-guide-lite.mjs` も通る。
  - 新しいテスト: `tests/in_place_abi.rs`（5 件。規約の判定、新しい値の格納場所の再利用、`off`・`audit` の維持、アダプタ、27 個の `test` ブロックの 3 モード × native・wasm32 の `-O0`・`-O3`・fast バックエンドの実行）、`tests/param_facts.rs` の `pr64_…`、`tests/tail_recursion.rs` の `pr64_…`（深さ 100,000、native・wasm32 の `-O0`・`-O3`。PR64 なしのコンパイラでは `scan` の中に `Cache` 全体の読み書きが 6 個あり、変更後は 0 個）と `mutual_tail_calls_…`・`an_owned_record_…`（相互再帰。下のレビューの対応）、`tests/stack_frames.rs` の `pr64_…`、`src/llvm_inplace.rs` と `src/llvm_drop_plan.rs` の単体テスト、`tests/codegen_units.mjs` の「PR64 in-place results across units」と C17・C18。期待値は、手で求めた値と、別の言語（Python）で書いたモデルの値で、コンパイラの出力ではない。`in_place_abi` のフィクスチャの 3 つの `test` ブロックは、PR66 が直接呼ぶ `IO` ブロックの本体（`return!` の自己末尾呼び出しを含む）、PR65 が消費するクロージャ（フィールドに持つ関数値を含む）、`Array.fold`（`Array.map` との融合を含む）の中で、64 B を超える状態を受け渡す。PR64 なしのコンパイラでも同じ結果で通る。
  - 変えた既存の期待値: `tests/slot_forwarding.rs` の 3 件（IR の形。理由はテストのコメントにある）と `tests/param_facts.rs` の `pr57_…`（閾値）。
  - Node: `tsuzuri test --doc std` の `-O0`・`-O3`（各 1,888 件）、`node tests/features.mjs` の全 112 スイート、`user_drop`・`computations`・`control`・`json`・`primitives`・`debugger`・`codegen_units`・`e2e`・`tzroutine`・`trap_boundary`・`trap_return`・`stack`・`simd`・`fast_backend`・`benchmark_handoff`・`handoff_tools`・`objc_*` の 8 件、Node.js 24 での `wasm64` と `features` の 4 スイート（392 件）が通る。`TSUZURI_ASAN=1`（`ASAN_OPTIONS=detect_stack_use_after_return=1`）の `user_drop`・`computations`・`control` と、`features` の所有権に関係する 46 スイートも通る。
  - ランダムなプログラム（PR64 なしのコンパイラとの比較、または `static`・`off`・`audit` の結果の比較）: PR63 の生成器 40 本・960 関数、PR62 の生成器 40 本・953 関数（7 関数は検査器が拒否）、クロージャ経由の呼び出しを加えた `InOut` 用の生成器 40 本・960 関数は、差がない。PR65 の生成器 120 本は PR64 なしと同じ結果で、確保の回数も同じ（465,439）。クロージャの生成器 120 本（1 本は検査器が拒否）は、JavaScript の結果と一致する。PR66 の生成器（`-O0`・`-O3`）は、通常の 300 本（234 本が一致、66 本は検査器が拒否）と `watch` の 300 本（247 本、53 本）、AddressSanitizer（`-O1`）の 100 本ずつ（それぞれ 80 本と 72 本が一致し、残りは検査器が拒否）、wasm32 の 100 本（75 本が一致）で、差がない。`watch`・AddressSanitizer・wasm32 の PR65 の生成器も、60 本ずつ差がない（wasm32 の 1 本は検査器が拒否）。`tests/progfuzz.mjs`（`owned` 100 本・3,200 実行、`values` 60 本・2,400 実行）と `tests/last_use_fuzz.mjs`（60 本）も、差がない。
- **レビューのあとに直した不具合**（2026-12-19。最初の完了の記録の後に、Copilot の 2 回目のレビューと独立したレビューが見つけた。`fixup!` コミットを、指摘ごとに 1 つ足した）:
  - **値が違った（F2）**: 引数の格納場所にいたローカルを「ムーブ済み」と数えて、その上に新しい値を書いていた。解放が要るフィールドを 1 つずつ動かしただけでも、計画は全体をムーブ済みとするが、`Copy` のフィールドは残っていて、後から読める。`let next = Wide { a: s.a, …, mark: 7 }; (next, s.mark)` は、`s.mark` に 7 を返した（正しくは 100 など）。`DropPlan::moved_before`（`src/llvm_drop_plan.rs`）を、ローカルの全体を 1 回で動かした場合と、代入されないローカル（`fixed`）に限った。全体のムーブの後は、どんな読みも `E1012` になる。同じ経路で、全体をムーブした `mut` の仮引数へ後から代入すると、新しい値を壊してトラップする不具合も見つけ、同じ変更で直した（フィクスチャの `vh`）。`handoff` の `find_fp` が使う、`take_fwd` で全体をムーブした `Cache` の上に作る形は、IR が変わらない。
  - **漏れ（F4 と Copilot の指摘）**: 結果の部品を格納場所へ先に書き、後の部品の評価で起きた例外を同じ関数の `try` が受け止めると、ハンドラーのコードが別の結果を返して部品を上書きし、誰も解放しなかった（`return (make n, @checked n + MAX)` で、呼び出し 1 回あたり `Vec` 1 個の漏れ。2 つの格納場所の部品、仮引数そのもの、仮引数に対する呼び出し、入れ子の `try` でも）。`returned_part`（`src/llvm_inplace.rs`）は、`try` が有効な間、すべての部品を SSA 値のままにし、`raise` が一時値として解放する。`try` の外では、例外は trap で、`return`・`break`・`continue` は既存の `jumps` の規則が受ける。
  - **保証された末尾呼び出しの喪失（F1）**: 解放が要る 65〜512 B の所有値（PR64 が `ptr` で受ける型を広げた分）を渡す相互再帰が、`musttail` を失い、100 万回で `trap: stack overflow` になった（native の `-O0`・`-O3`、`--wasm-feature tail-call` の wasm32）。`guaranteed_tail` は、`ptr` で受ける所有値の引数を、すべて外していた。その `ptr` は呼び出し元のフレームを指し、`musttail` で先に消えるからである。`guaranteed_call`（`src/llvm/emitter_expr.rs`）は、所有値の引数を、この関数が自分の仮引数を受け取ったメモリ（`%arg{index}`）へ、古い値を解放した後で書いて渡す。そのメモリは、この関数を呼んだ側のフレームにあり、連鎖が戻るまで残る。2 つの関数が同じ型を受ける位置だけが対象で、仮引数をそのまま渡す引数は複写しない。型だけで決める規約（D1）と、すべての呼び出し元・呼び出し先の ABI は変わらない。512 B を超える値と 190 B の record も、PR64 の前（`before`）は `-O0` や `-O3` で保証がなかったが、通るようになった。
  - **文書（F3）**: 「`off`・`audit`・`-g` の出力は PR64 の前と変わらない」は誤りだった。D4 のしきい値は型だけで決まり、3 つのモードにも適用するので、解放が要って 64 B を超える値の仮引数と戻り値は、`ptr` と `sret` になる。D8、`docs/architecture/04-ownership-and-lowering.md` の PR62・PR63・PR64 の記述、`05-llvm-wasm-and-abi.md` を直した。
  - **新しいテスト**: 上の 3 つの不具合に、それぞれテストを足した。どれも修正の前の実装では失敗する。F2: `tests/fixtures/in_place_abi` の 2 ブロック・17 シナリオ（Python のモデルの値。PR64 なしのコンパイラと一致）、IR の検査 `a_new_value_takes_the_storage_of_an_old_one_only_where_it_has_moved_as_a_whole`、`moved_before` の単体テスト 3 件。F4: 同じフィクスチャの 5 ブロック・29 シナリオ（値と解放の順序。モデルと PR64 なしのコンパイラが一致）と、27 個の関数の規約の検査。F1: `tests/tail_recursion.rs` の `mutual_tail_calls_pass_an_owned_value_in_the_memory_of_the_parameter`（22 個の関数の IR）、`mutual_tail_calls_that_pass_owned_values_in_memory_run_in_constant_stack`（80・190・580 B の record、tuple、union、32 B の `Copy` の record、引数の入れ替え、自己呼び出しを含む関数、代入する仮引数。100 万回。`-O0`・`-O3`・fast バックエンド）、`an_owned_record_is_dropped_before_the_guaranteed_tail_call`（解放の順序）、`tests/codegen_units.mjs` の C17・C18（モジュールをまたぐ record の相互再帰。分割ユニット、`-g`、`--trap-info`、wasm32 の tail-call）。
  - **解放の順序の差（F5。独立したレビューの 2 回目が見つけ、あとから直した）**: 例外・`return`・`break`・`continue` が、ある呼び出しの後ろの引数の評価から抜けるとき、ドキュメントは「評価を終えた引数などの一時値を作った逆の順に解放し、次にスコープの変数を解放する」と決めている（`docs/language/05-control-and-expressions.md`）。PR64 の前のコンパイラは、64〜512 B の引数を SSA 値で渡すので、評価を終えた引数が一時値の一覧（`FunctionEmitter::temporaries`）に作成順に並び、この順になった。引数の格納場所へ値を置く仕組み（PR57 が 512 B を超える値に入れた `own_until_call`）は、置いた値を内側のスコープの項目にし、ジャンプは一時値の一覧をすべて解放してから、スコープの項目を解放した。置いた値は、それより先に作った一時値より後に解放された。PR64 のしきい値の引き下げが、この仕組みを 64〜512 B の値へ広げた。`bump (duo log 3) (@checked …)` の前に、同じタプルの先の要素 `duo log 6` があると、PR64 なしは `34` の後に `67`、直す前は `67` の後に `34` だった。ローカルの全体をそのまま渡す経路（`try` の外。`direct_locals`）も、評価を終えた引数を、スコープの変数として最後に解放していた。512 B を超える値は、PR64 の前のコンパイラと `main` も同じ誤りで、同じ変更で直る。解放の回数と釣り合いは、直す前も変わらない。`Drop` に観測できる副作用があるときだけ、順序の差が見える。
  - **直し方（F5）**: 引数の格納場所の項目（`Owned`）に、置いた時点の一時値の個数（`staged`）を持たせた。ローカルをそのまま渡す項目にも、渡した時点の個数を持たせる。6 か所にあった同じ形の解放のループ（`raise`、`break`・`continue`、`return` の 4 経路）を、`drop_on_jump(temporary_base, scope_base, exit)` の 1 か所にまとめた。この関数は、一時値を新しい順に解放しながら、それより後に置いた項目を、その前に解放する。残りの項目を解放し、最後にスコープの変数を内側から解放する。ジャンプが離れるスコープの外の項目は解放しない。`try` を持つ引数の内側の例外は、外側の呼び出しの引数に触れない。ジャンプのない経路に、命令は増えない。個数は順序だけを決めるので、解放の回数と釣り合いは変わらない。
  - **IR が変わらないこと（F5）**: 直す前のコンパイラ（`a9f4690ab` の dev ビルド）と直した後のコンパイラで、`--emit llvm -O0` の出力を関数ごとに比べた。`tests/fixtures` と `benchmarks` の `Main.tz` に `benchmarks/handoff` と、`regex`・`deflate`・`dijkstra` の `tsuzuri`・`tsuzuri_fp` を足した 229 本のうち、226 本は全関数が同じである。残る 3 本のうち 2 本は、割り当て器の指定がなく、両方が同じ診断で失敗する。1 本は足したテストの `tests/fixtures/in_place_abi` で、404 関数のうち違うのは、新しいシナリオの `ord_*` 11 個だけである（`ord_inner` は、内側の例外が外側の引数に触れない形なので、同じである）。ジャンプのない関数と、ジャンプがあっても評価を終えた引数が先にない関数の IR は変わらない。
  - **新しいテスト（F5）**: `tests/fixtures/in_place_abi` に 3 つの `test` ブロック・28 シナリオを足し、`tests/in_place_abi.rs` の期待を 26 ブロックにした。値と、解放の順序を表す数字の列は、手で求めた値で、コンパイラの出力ではない。シナリオは、SSA 値の引数（56 B）と格納場所の引数（144 B と 664 B）の間でのジャンプ、2 つの格納場所の間の値、`bump` が格納場所へ返す引数、呼び出しの入れ子、`try` を持つ引数、ローカルをそのまま渡す呼び出し、`match` の腕、`break`・`continue`・`return` を含む。3 ブロックとも、直す前の実装（`a9f4690ab`）で、`static`・`off`・`audit` のすべてで失敗し、直した後は通る。`before`（PR64 なし）は、512 B 以下のシナリオで同じ値になり、664 B の `Vat` のシナリオだけ、`before` と `main` が違う（上の `main` の不具合）。実行する構成は、native と wasm32 の `-O0`・`-O3`、`off`・`audit`、fast バックエンドである。
  - **直していない項目（F5 の調査で見つけた）**: 関数値を引数の数だけ 1 つずつ適用する呼び出し（既知でないクロージャ。`f a b c d`）は、評価を終えた引数を部分適用のクロージャが捕捉するので、後ろの引数からジャンプすると、先頭の引数から順に解放する。PR64 の前のコンパイラと `main` も同じで、このチケットの変更とは関係がない。
  - **再検証**（修正のあと、dev ビルド）: `cargo nextest run --locked --workspace` は 4,842 件が全部通る（4 件はスキップ）。`tsuzuri test --doc std` は `-O0`・`-O3` とも 1,888 件、`node tests/features.mjs` は 112 スイート、`codegen_units`（34 ケース）・`primitives`・`json`・`computations`・`control`・`user_drop`（`TSUZURI_ASAN=1` を含む）が通る。`last_use_fuzz` 60 本、`progfuzz` の `owned` 100 本（3,200 実行）と `values` 60 本（2,400 実行）は、差がない。PR63・PR62 の生成器と `InOut` 用の生成器の各 30 本（シード 7000 から。720・718・720 関数）は、`static`・`off`・`audit` の `-O0`・`-O3` で結果が一致する。`fast_backend`・`stack`（`llvm-objdump` が要る。保証された末尾呼び出しの深さ 1,000 万を含む）・`trap_boundary`・`trap_return`・`tzroutine`・`e2e` も通る。レビューの `gen-callee` の生成器 100 本（シード 91000・95000・97000・99000 から 25 本ずつ、1,200 関数）と、`try`・早期 `return`・タプル・入れ子・ループ・自己末尾呼び出しの生成器 70 本（シード 95000・97000・99000 から、560 関数）は、PR64 なしのコンパイラと、`-O0`・`-O3`・wasm32・AddressSanitizer・`off`・`audit` で、値・解放の回数と順序が一致する（修正の前の実装は、生成器 70 本のほぼ全部で漏れる）。フィクスチャは wasm64（Node.js 24）の `-O0`・`-O3` も通る。相互再帰のプログラム 4 本は、9 個の triple の `-O0`・`-O3` の IR を LLVM が機械語にできる（72 通り）。`benchmarks/apps`・`handoff`・`algorithm` の 3 件の IR は、修正の前後で関数ごとに同じで、性能は変わらない。
  - **再検証**（F5 の修正のあと、dev ビルド）: `cargo fmt --all -- --check`、`cargo clippy --workspace --lib --bins -- -D warnings`、`--all-targets` が通る。`cargo nextest run --locked --workspace` は 4,842 件のうち 4,841 件が通り、1 件（`alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3`）は、負荷平均が 150〜200 のときに 30 秒の制限を超えた。この 1 件だけを実行し直すと 13.3 秒で通る。`in_place_abi`・`param_facts`・`slot_forwarding`・`stack_frames`・`tail_recursion`・`drop_plan` の 64 件は、フィクスチャを広げた後にもう一度通した。`tsuzuri test --doc std` は `-O0`・`-O3` とも 1,888 件、`node tests/features.mjs` は全 112 スイート、`codegen_units`（34 ケース）、`control`（711 ケース）、`computations`、`primitives`、`json`、`user_drop`（`TSUZURI_ASAN=1` を含む）が通る。`in_place_abi` のフィクスチャの 26 ブロックは、wasm64（Node.js 24）の `-O0`・`-O3` も通る。`repo-kb` の `build`（警告 0）と `verify`、`check-guide-lite`、`check-links` も通る。
  - **ランダムなプログラム（F5）**: 新しい生成器（呼び出しの後ろの引数からの `try` の例外・`return`・`break`・`continue`。56 B の値、144 B と 216 B・664 B の格納場所の引数、ローカルの直接渡し、タプル・record・配列・更新の組み立て、入れ子の呼び出し、`n` を変えた 4〜5 回の実行）の 160 本・960 関数を、シード 91000・92000・93000・95000・99000・101000 から作った。216 B の `Vat` の版は、PR64 なしのコンパイラ（`before`）と `main` に、値・解放の順序・確保の数が一致する。実行は、`-O0`・`-O3` の 300 実行と、シード 93000 の 10 本の wasm32 の `-O0`・`-O3`、`off`・`audit`、fast バックエンド、分割ユニット、`-g`、AddressSanitizer の 80 実行で、直す前の実装（`a9f4690ab`）は 380 実行のうち 376 実行で違った。664 B の `Vat` の版は、同じ 380 実行すべてで、`before` の 216 B の版と一致する（`before` と `main` は、512 B を超える値の誤りで、380 実行のうち 336 実行が違う）。前のレビューの生成器（`gen-callee` と、`try`・`return`・タプル・入れ子・ループの生成器）は、シード 97000・99000 と 95000・99000 の 5 本ずつ（`-O0`・`-O3`・wasm32・AddressSanitizer）で `before` と一致する。F1〜F4 の再現プログラム（`r1`・`r2`・`r4`・`t2`・`p1`〜`p3`・`flat1`・`mix2`・`pr64-try-leak`）と、レビューの `o1`、ローカルの直接渡し・入れ子のループと `try`・`match` の腕の再現プログラムは、`before` と `main` に一致する（`tc1` だけは、F1 の直しで、`before` と `main` が `stack overflow` になるところを、直した後は通る）。
  - **解放の順序の差（F6。F5 の独立したレビューが見つけ、あとから直した）**: F5 の `drop_on_jump` は、`staged` を持つ項目を、スコープの並びの順に取り出し、その順を作った順とみなす。ローカルをそのまま渡す経路（`direct_locals`）は、項目の `staged` を書き換えるだけで、位置を動かさなかったので、項目は、ローカルを宣言した位置に残った。そのローカルを、格納場所の引数や別のローカルより後に渡すと、先に作った引数より後に解放された。`let x = duo log 1` の後の `three (duo log 3) (bag log 5) x (if n > 0 then return 5 else 0)` が `return` すると、PR64 なしは `x`・`bag`・`duo`（`12`・`5`・`34`）、直す前は `bag`・`duo`・`x`（`53412`）の順だった。宣言と逆の順に 2 つのローカルを渡す `duos y x …` は、`y` を先に解放した。同じ誤りが、パイプラインの主語（`x |> last3 (duo log 8) …`）、lambda の仮引数、ループの本体の `break`・`continue` にもあり、`off`・`audit`・分割ユニット・fast バックエンド・wasm32 でも起きる。512 B を超える値は、`main` の順序もドキュメントの規則と違った。`try` の中は、ローカルをそのまま渡さないので起きない。関数の仮引数は、調べた形（末尾の呼び出し、`let`、算術の中、2 つの仮引数）で、直す前から正しい順だった。
  - **直し方（F6）**: ローカルをそのまま渡す項目を、`staged` を書くときに、スコープの末尾へ動かす（`eval_owned_promoted_argument`）。スコープは、`staged` を持つ項目を作った順に並べることになる（`Owned::staged` の説明に書いた）。次を確かめた。呼び出しの前の `disarm_owned_call_args` は、格納場所の名前で項目を探して外すので、動かしても変わらない。そのローカルは 1 回だけ渡るので、古い `staged` は残らない。ジャンプがそのローカルのスコープを離れないとき（内側のループの `break`）は、項目に触れず、呼び出しが 1 回だけ解放する。スコープの並びを読むほかの箇所は、引数として置かれている間にこの項目の位置に頼らない。`drop_scope` と `drop_all_except` は、呼び出しの前に項目が外れた後に読み、`vacant`・`make_slot_dynamic`・`has_scope_candidate` は、名前か全項目で探し、再帰のセルを再利用する候補は、`match` の対象の 1 回使用のローカルだけで、`select` の `chan_scope_mark` は長さだけを使う。
  - **新しいテスト（F6）**: `tests/fixtures/in_place_abi` に `test` ブロックを 1 つ・26 シナリオ足し、`tests/in_place_abi.rs` の期待を 27 ブロックにした。関数は 13 個（`ord_whole`・`ord_whole_two`・`ord_whole_fwd`・`ord_whole_var`・`ord_pipe`・`ord_param`・`ord_lambda`・`ord_small`・`ord_whole_vat`・`ord_whole_inner`・`ord_whole_nest`・`ord_whole_loop`・`ord_whole_continue`）で、格納場所の引数と値の後に渡すローカル、宣言と逆の順の 2 つのローカル、後ろに残る変数、パイプラインの主語、仮引数と lambda の仮引数、56 B・144 B・664 B、ループの `break`・`continue`、`return`、入れ子の呼び出しを含む。値と解放の順序は、手で求めた値で、512 B 以下のシナリオは PR64 なしのコンパイラ（`before`）と一致する。664 B のシナリオだけ、`before` と `main` がドキュメントの規則と違う。9 シナリオ（`ord_whole`・`ord_whole_two`・`ord_pipe`・`ord_lambda`・`ord_whole_vat`・`ord_whole_nest` の `n = 1`、`ord_whole_loop` の `n = 1` と `n = 2`、`ord_whole_continue` の `n = 1`）が、直す前の実装（`408dc7b7a`）で失敗する。ブロックは、`static` の native `-O0`・`-O3`、wasm32 `-O0`・`-O3`、`off`、`audit`、fast バックエンド、分割ユニットで、直す前の実装は失敗し、直した後はすべて通る（AddressSanitizer と wasm64 も通る）。`ord_whole_fwd`・`ord_whole_var`・`ord_param`・`ord_small`・`ord_whole_inner` は、直す前から正しい対照である。
  - **IR が変わらないこと（F6）**: `408dc7b7a` の dev ビルドと直した後の dev ビルドで、`--emit llvm` の出力を関数ごとに比べた。`-O0` は 230 本のうち 227 本が全関数同じで、2 本は割り当て器の指定がなく両方が同じ診断で失敗し、1 本は `tests/fixtures/in_place_abi` である（428 関数のうち違うのは、新しい 7 個のシナリオと、その lambda と特殊化された関数だけ）。`benchmarks/handoff`・`benchmarks/apps`・`regex`・`deflate`・`dijkstra` の `tsuzuri`・`tsuzuri_fp` の `-O0` と `-O3`（8 本）は、全関数が同じである。
  - **ランダムなプログラム（F6）**: レビューの生成器 `gen-jump`（ローカルをそのまま渡す呼び出しを、どの位置にも許す）を、シード 101000〜109000 の 50 本（`-O0`・`-O3`）、111000〜115000 の 30 本（`-O0`。1 本は生成した形を検査器が拒否する）、F6 の形を探した 60 本（シード 120000 から。`-O0`）で実行した。168 B の版は、`before` と `main` に、値・解放の順序・確保の数が一致する。744 B の版は、`before` の 168 B の版と一致する。120003 と 120044 の 2 本は、直す前の実装（`408dc7b7a`）と違い（`-O0`・`-O3`・wasm32 の 3 通りとも）、直した後は `before` と `main` に一致する。
- **残した項目**:
  - 受け入れ条件の「`fp` が `imp` の 1.5 倍以下」は満たさない（93.0 と 38.0 命令で 2.4 倍）。残る約 55 命令の大半は、`take_fwd` のように、どの仮引数とも型が違う要素を持つ関数が、`St`（176 B）を `Cache` の `Seeded` のペイロードから作ってもらった格納場所へ複写し、`Cache { fwd: Seeded fwd1, … }` が同じ大きさを書き戻す 2 回の複写である。対を型だけで決める（D1）限り、この複写は残る。`Slot` の `rev`（184 B）の往復は LLVM が消す。
  - 受け入れ条件の「`find_at` のフレームが 1,024 B 未満」は満たさない（1,264 B）。最適化後の `find_at` のフレームには、`LazyDfa`（176 B）4 個と `LazyDfaSlot`（184 B）1 個が残る。`take_seeded_fwd`・`take_seeded_both` が `DfaCache` から取り出す `fwd` と `rev` の格納場所である。型だけの対（D1）では、これらの複写は消えない。同じ受け入れ条件の命令数は、57.53 M から 42.58 M に減った。
  - 受け入れ条件の S2（時間）と、`benchmarks/run-algorithm.mjs`・`benchmarks/run-apps.mjs` の時間の比較は、負荷の低い状態で行う Wave の締めくくりの計測（9 標本）に残す。この計測機の負荷平均は 8〜160 で、時間の差は信頼できない。命令数では、命令型の実装と `imp` の増加は 0.3% 以下で、`benchmarks/apps` の最大は `graph_bfs` の +1.08% である。
  - [PR62](PR62-static-drop-plan-for-moved-values.md) の解放計画の不具合を 1 件見つけた。このチケットの変更とは関係がなく、PR64 のないコンパイラでも起きる。`TSUZURI_DROP_PLAN=audit` で、`try` の中の `while` が `mut` のローカルへ `t12 = insert (insert Leaf n) (@checked n + 9223372036854775805)` のように、`@checked` の算術を引数に持つ呼び出しの結果を代入すると、代入の位置で監査のアサーションが落ちる（`static` と `off` は正しい結果で、釣り合いも取れている）。25 行ほどの関数で再現し、引数の評価が `@checked` で例外を出す経路と、移動済みの扱いの食い違いを疑っているが、原因は調べていない。
  - 32 B を超える `Copy` の record（PR20 の読み取り専用の `ptr` 渡し）を、新しい値や更新した値で渡す相互再帰は、保証された末尾呼び出しにならず、100 万回で `trap: stack overflow` になる（`record Flat { pad: [i64; 10], n: i64 }` の `flat_a`・`flat_b`）。PR64 の前のコンパイラと `main` も同じで、このチケットの変更とは関係がない。読み取り専用のポインタには書けないので、フレームの外へ置く別の仕組みが要る。
  - `forward_big s = same_big s` のように、引数をそのまま返す関数の呼び出しの結果を返すと、640 B の状態を 1 回読んで書き直す（結果は正しい）。恒等の呼び出しを `calls_directly` に入れていないためで、このチケットでは扱わない。
