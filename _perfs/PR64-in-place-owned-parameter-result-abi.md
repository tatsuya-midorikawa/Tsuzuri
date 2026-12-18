# PR64: 所有引数を受け取って同じ型の値を返す内部関数を、呼び出し元の格納場所をその場で更新する呼び出し規約にする

| 項目 | 内容 |
| --- | --- |
| ID | PR64 |
| 分類 | 実行速度・サイズ（内部の呼び出し規約の変更。Wave 6 の子チケット） |
| 優先度 | P0（同じデータ配置・同じアルゴリズムで、所有値を受け渡す書き方は呼び出し 1 回あたり 305 命令、`ref mut` の書き方は 37 命令である。この差をなくす） |
| 規模 | L |
| 依存 | [PW04](_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([PX07](_completed/PX07-owned-handoff-and-drop-measurement.md)), ([PR63](PR63-owned-aggregate-slot-forwarding-within-functions.md)) |
| 後続 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 関連 | [PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md)（`OwnedMove` と汎用の `sret`。閾値は 512 B と 256 B）, [PR20](_completed/PR20-large-byvalue-readonly-pointer-promotion.md), [PR17](_completed/PR17-internal-fastcc-and-small-aggregate-ssa.md), [PM09](_completed/PM09-stack-and-tail-calls.md), [PB07](_completed/PB07-incremental-codegen.md)（分割コード生成。宣言は定義の先頭から写す）, [PR55](_completed/PR55-generic-pipeline-callback-specialization-and-uncurried-apply.md) |
| 親 | [PW06](PW06-wave6-ownership-lowering-static-drops-and-in-place-handoff.md) |
| 状態 | todo |
| 起票 | 2026-12-17（`benchmarks/algorithm` の `Tsuzuri (FP)` の調査に基づく起票。HEAD `97017e1f`、コンパイラ SHA-256 `abe82e4a…`。行番号は HEAD `97017e1f` で確認した。独立レビューは未実施） |
| 承認 | 不要（外部に公開しない内部の `fastcc` の呼び出し規約の拡張で、PR20・PR57 と同じ扱い。C ABI、WebAssembly のエクスポート、言語の意味を変えない。判断を D1〜D5 に記録する） |
| 改善する劣位 | 関数型の書き方は、状態を `own S -> ... -> (R * S)` の形で受け渡す。今の規約では、512 B 以下の所有集約値は集約値のまま値渡しされ、256 B を超える戻り値は `sret` へ全体が書かれる。呼び出し元は、戻った値を読み直して次の呼び出しの引数へ積み直す。368 B の状態を受け渡す最小プログラムでは、呼び出し 1 回あたり 305 命令で、同じ状態を `ref mut` で渡す書き方（37 命令）の 8.3 倍である。`regex` の `tsuzuri_fp` では、解放の費用を除いた後の命令型との差が、`find_at` の呼び出し 1 回あたり約 100 ns にそろう |
| 手本にする既存実装 | `src/llvm_facts.rs:23-129`（`PromotedParam`・`promoted_owned_param`・`uses_sret_return`・`param_llvm_type`。型だけから決める規則）、`src/llvm/emitter_expr.rs:1673-1729`（`eval_owned_promoted_argument`）・`1130-1171`（`bind_owned_promoted_parameter`）・`947-983`（`emit_fastcc_call`）・`2265-2343`（`sret` の末尾の転送） |
| 主な影響ファイル | `src/llvm_facts.rs`, `src/llvm/emitter_expr.rs`, `src/llvm.rs`, `src/llvm_control.rs`, `src/llvm_abi.rs`, `src/llvm_split.rs`, `src/llvm_compare.rs`, `src/llvm_bulk.rs`, `src/llvm_frame.rs`, `tests/param_facts.rs`, `tests/parameter_conventions.rs`, `tests/stack_frames.rs`, `tests/tail_recursion.rs`, `tests/codegen_units.mjs`, `docs/architecture/04-ownership-and-lowering.md`, `docs/architecture/05-llvm-wasm-and-abi.md` |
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
- [PR57](_completed/PR57-large-owned-value-internal-abi-and-sret-reuse.md) の完了の記録は、「64 B を確定」（164 行）と、実装した値 512 B・256 B（160〜161 行）の両方を書いています。完了済みのチケットは履歴なので、書き換えません。

計測（条件は [PX07](_completed/PX07-owned-handoff-and-drop-measurement.md) の「現状と計測」）:

| 指標 | `imp`（`ref mut`） | `fp`（所有値の受け渡し） |
| --- | ---: | ---: |
| `handoff` の呼び出し 1 回あたりの命令数（既定のビルド） | 36.7 | 305.2 |
| 同（`--lto full`） | 34.4 | 299.1 |
| 同（LLVM 23.1.1、単一モジュール） | 37.2 | 302.7 |

- `handoff` の `find_fp` は、368 B の `Cache` を値で受け取り、392 B の `(Maybe<(i64 * i64)> * Cache)` を `sret` で返します。呼び出し元の `scan_fp` は自己末尾再帰で、`Cache` を集約値の `phi` で回します。
- `regex` の `tsuzuri_fp` で、解放の費用を除いた後（[PR61](_completed/PR61-inline-null-check-in-free-wrapper.md) の差し替えの後）の命令型との差は、`regex_dfa` が 2.45 ms（24,407 回の `find_at` で 1 回あたり約 100 ns）、`regex_captures` が 0.21 ms（2,616 回で約 80 ns）です。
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
- 対象の型 `T` は、`promoted_owned_param`（`src/llvm_facts.rs:61-83`）と同じ種類（借用を持たず、再帰共用体でないレコード・タプル・共用体・固定長配列）で、大きさが `INOUT_THRESHOLD`（初期値 32 B。D3）を超えるものです。
- 戻り値の型の「要素」は、戻り値がタプルならその最上位の各要素、タプルでなければ戻り値そのものです。
- 仮引数を左から順に見て、`own` で型が対象の `T` のとき、まだ対になっていない要素のうち、型が `T` と等しい最も左の要素と対にします。
- 対にした仮引数の渡し方を `PromotedParam::InOut` とし、LLVM の型は `ptr`、属性は `OwnedMove` と同じ（`noalias noundef nonnull align A dereferenceable(S)`）にします。
- 対にした要素を戻り値の型から外します。残った要素が 0 個なら `void`、1 個ならその要素、2 個以上ならそのタプルを、今の規則（256 B 超なら `sret`）で返します。
- 対にならなかった仮引数と要素は、今の規則のままです。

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

- 実引数がローカル全体のムーブで、そのローカルが静的ローカル（[PR62](_completed/PR62-static-drop-plan-for-moved-values.md)）で格納場所を持ち、`DropPlan::dead_after` が真のとき、その格納場所のポインタを渡します。最も内側のスコープにあるという条件（`1697-1699`）は付けません。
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
- **閾値（D3）**: 32 B から 64 B の値は、今はレジスタで受け渡せます。`INOUT_THRESHOLD` は 32 B・64 B・128 B を、`handoff`、`benchmarks/algorithm` の 6 実装、`benchmarks/run-apps.mjs` で比べて決めます。
- **既存の閾値の見直し（D4）**: 対にならない所有集約値の `PROMOTED_OWNED_THRESHOLD`（512 B）と `SRET_THRESHOLD`（256 B）は、PR63 で集約値の `phi` がなくなった後に、256 B・128 B・64 B と比べ直します。遅くなる値は採りません。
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
  - `own S -> (R * S)`（`S` は 64 B の所有レコード）の関数の先頭が、`S` を `ptr noalias` で受け、戻り値の型が `R` だけであること。
  - 対象の型でない仮引数、借用を持つ型、閾値以下の型は、今の規約のままであること。
  - 同じ型の `own` の仮引数が 2 つ、戻り値の要素が 1 つのとき、左の仮引数だけが対になること。
- `tests/parameter_conventions.rs`（PR57 のテスト `4263-4342` と同じく、Native・WebAssembly、fast・LLVM のバックエンド、直接・クロージャ・`dyn`・エクスポートの呼び出し元で実行する）:
  - 対を持つ関数を、仮引数をそのまま返す、`{ p with ... }` で返す、別の値を返す、入れ替えて返す（`swap`）、の 4 通りで呼び、結果と解放の回数が正しいこと。
  - 例外で抜ける呼び出し先で、二重の解放と解放の漏れがないこと。
- `tests/tail_recursion.rs`・`tests/stack_frames.rs`: 対を持つ自己末尾再帰が深さ 100,000 で定数スタックであること。`handoff` の `scan_fp` と同じ形の関数で、ループの中に `Cache` の全体の読み書きがないこと。
- `tests/codegen_units.mjs`: unit をまたぐ呼び出しで、宣言と定義の先頭が一致すること。
- 確保の釣り合い: `node tests/primitives.mjs`・`node tests/json.mjs`（`live == 0`）、`TSUZURI_ASAN=1 node tests/user_drop.mjs`。

## ドキュメント

- [docs/architecture/05-llvm-wasm-and-abi.md](../docs/architecture/05-llvm-wasm-and-abi.md) の「内部関数の fastcc 呼び出し規約（PR17）」に、対の決め方と `InOut` を書く。38 行の「64 バイト超」を、実装の値に直す。
- [docs/architecture/04-ownership-and-lowering.md](../docs/architecture/04-ownership-and-lowering.md) の 225 行の段落（PR20・PR57・`sret`・自己末尾再帰）を更新する。
- `src/llvm_facts.rs:27`・`57`、`tests/param_facts.rs:1786`、`tests/objc_weak.rs:537` のコメントの「64 B」を直す。
- 利用者から見える振る舞いは変わらないので、`docs/language.md` と `Tsuzuri-Reference` の更新は要らない。

## 受け入れ条件

- [ ] `handoff` の `fp` の呼び出し 1 回あたりの命令数が、`imp` の 1.5 倍以下になる（起票時は 305.2 と 36.7）。
- [ ] `regex` `tsuzuri_fp` の 1 サンプルあたりの命令数が before より減り、`find_at` のフレームが 1,024 B 未満になる。
- [ ] 全経路（直接、クロージャ、`dyn`、エクスポート、特殊化、分割コード生成）で規約が一致し、解放の回数のテストと `live == 0` のスイートが通る。
- [ ] 自己末尾再帰の深さ 100,000 のテストが、Native と WebAssembly の `-O0`・`-O3` で通る。
- [ ] `benchmarks/algorithm` の命令型 `tsuzuri`、`handoff` の `imp`、`benchmarks/run-apps.mjs` が遅くならない（S2）。
- [ ] 文書とコメントの「64 B」の不整合がなくなる。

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
- **D3**（委任で決定）: `INOUT_THRESHOLD` の初期値は 32 B とし、32 B・64 B・128 B の計測で、命令型の実装が遅くならない最小の値に決める。
- **D4**（委任で決定）: `PROMOTED_OWNED_THRESHOLD`・`SRET_THRESHOLD` は、Phase 1 の後に比べ直す。変える場合は、このチケットの完了の記録に計測値を書く。
- **D5**（委任で決定）: フィールド単位の追跡（Phase 2）は、Phase 1 の計測で LLVM が消さない分だけ実装する。
