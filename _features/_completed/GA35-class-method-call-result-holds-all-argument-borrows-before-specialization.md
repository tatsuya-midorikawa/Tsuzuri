# GA35: 総称でない関数で、型クラスのメソッド（`Iterator.next`）を直接呼んだ結果が、すべての引数の借用を持つ（参照の要素を 2 つ同時に使うと `E1014`。`Iter.next` 経由と総称関数では通る）

| 項目 | 内容 |
| --- | --- |
| ID | GA35 |
| 分類 | 不具合（借用検査。同じ処理が、書く場所によって受理・拒否に分かれる） |
| 優先度 | P2（`Iter.next` を使う形と、要素型が型変数の総称関数に書く形は通る。利用者が自分の反復子のアダプタを書くと当たる） |
| 規模 | M（特殊化の前の本文の検査へ、インスタンスの契約を渡す仕組みが要る見込み。原因の確認を含む） |
| 依存 | [PW04](../../_perfs/_completed/PW04-wave4-idiomatic-functional-performance-parity.md), ([GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)) |
| 後続 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md) |
| 関連 | [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md)（調査の中で見つけた。GA27 は特殊化の後の検査の不具合で、直す場所が違う）, [C19](C19-zero-alloc-value-iterator-protocol.md)（反復子の `next` の region の契約） |
| 親 | [PW08](../../_perfs/_completed/PW08-wave8-defects-found-by-the-functional-style-audit.md)（Wave 8。トレイン 2 のレーン D。PR の前に健全性のレビューを受ける） |
| 状態 | done |
| 起票 | 2026-12-17（性能の Wave 7 の起票の調査で見つけた既存の問題。HEAD `83f62df9`、`tsuzuri 2026.12.14+stable.1`。独立レビューは未実施） |
| 承認 | 不要の見込み（文書に書いた region の規則に、検査を合わせる）。借用検査が受理する範囲が広がるので、PR の前に、健全性の独立したレビューを受ける。規則そのものを変える必要が分かった場合は、手順 1 で止めて判断を仰ぐ |
| 影響 | 総称でない関数の本体で、`Iterator.next (ref mut it)` を直接書き、参照の要素を次の `next` の後も使う形。`for x in it do kept = x` のように、`for` の要素を外の `let mut` へ持ち越す形。region を持つ利用者の反復子のアダプタが、内側の反復子の `Iterator.next` へ委ねる形（`E1013` になる見込み） |
| 主な影響ファイル | `src/ownership.rs`, `src/ownership/checker_body.rs`, `tests/borrowed_records.rs`, `tests/iteration_protocol.rs`, `docs/language/05-control-and-expressions.md` |
| 再現 | 「現状」を参照 |

## 現状

- 再現（2026-12-17、macOS Arm64、`target/release/tsuzuri check <dir> --no-kg`）:

```text
def f :: ref i64 -> i64 = \x ->
    let mut it = Iter.repeat_n 3 x
    let a = Iterator.next (ref mut it)
    let b = Iterator.next (ref mut it)   // E1014: access conflicts with a live borrow
    match (a, b) with
    | (Maybe.Some p, Maybe.Some q) -> deref p + deref q
    | _ -> 0
f (ref 5)
```

- 要素が値（`Iter.range 0 n` の `i64`）のときは通る。要素が参照のときだけ拒否される。
- [GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の調査の結果: 同じ処理を、要素型が型変数の総称関数に書くと受理される。`Iter.next`（総称関数）を使う形、`Iter.fold`・`Iter.last` を使う形、`for` の中で `Vec.push_mut` に入れる形も通る。
- 見込みの原因（GA27 の調査による。読んだ範囲の結果で、実行の追跡はしていない）: 特殊化の前の本文では、メソッドの呼び出しが `TypedExprKind::Method` のままで、`call_contract` が契約を返さない（`src/ownership.rs:2647-2688`）。そのため、結果がすべての引数の借用を持つ（`src/ownership/checker_body.rs:10181`）。`Iter.repeat_n 3 x` の要素は `x` を指し、反復子の排他の借用とは無関係だが、検査は、要素が `ref mut it` の借用を持つものとして扱う。

## 進め方

1. 原因を確かめる。総称の関数に書いた形と、総称でない関数に書いた形で、検査がどの段階で分かれるかを確かめる。
2. 特殊化の前の本文の検査で、メソッドの呼び出しがどのインスタンスへ解決されるかが決まっているとき、そのインスタンスの関数の契約（C19 の `next {a r}` の契約と、`returns_contents` の事実）を使う。決まっていないときは、今の保守的な扱いのままにする。確認: `cargo nextest run --locked --test suite_ownership borrowed_records::` と `cargo nextest run --locked --test suite_stdlib iteration_protocol::` が通る。
3. `tests/borrowed_records.rs:2437-2441`・`2460-2464` の期待するコードを見直す。GA27 の調査によると、これらは今、この原因の `E1014` でも拒否される。直した後に、本来の理由で拒否されることを確かめる。
4. 「現状」の形と、lending の反復子（要素が反復子の中を指す）で 2 つの要素を同時に使う形をテストに足す。後者は、直した後も拒否されなければならない。

## 受け入れ条件

- [x] 「現状」のプログラムが受理され、`10` を返す。
- [x] lending の反復子で、要素を次の `next` の後に使う形が、今までどおり拒否される（`tests/borrowed_records.rs` の `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` が通る）。
- [x] 健全性の独立したレビューの結果が、このチケットに記録してある。

## 対象外

- 特殊化の後の検査で、参照の仮引数を通った契約の結果が、再借用そのものを持つ不具合（[GA27](GA27-iter-filter-over-reference-items-fails-with-e1014-inside-std.md) の Phase 2）。
- インスタンスの head や型変数に region を書く構文。

## 実装と検証（2026-12-18）

Wave 8 のレーン D（ブランチ `wave8/lane-d-borrow`。GA27 のコミット `75ba94cf` の上）で実装しました。

### 原因の確認（手順 1）

`75ba94cf` の dev ビルドに、所有権検査の診断がどちらの検査から出たかを表示する一時的な出力を足して確かめました（確認の後に消しました）。

- 「現状」のプログラムの `E1014` は、特殊化の前の本文（抽象本文）の検査（`infer` が真）が関数 `f` で出していました。特殊化した本文の検査までは進みません。
- 抽象本文では、`Iterator.next (ref mut it)` の callee が `E::Method` のままです。`call_contract`（`src/ownership.rs`）は `E::Method` に `(None, None, false)` を返すので、呼び出しには関数の番号も region の契約もなく、`eval_call`（`src/ownership/checker_body.rs`）の引数の処理は最後の枝 `None => current.absorb(&value)` に落ちます。結果は `ref mut it` の排他借用を持ち、2 回目の `ref mut it` と衝突します。`Iter.next (ref mut it)` が通るのは、callee が `E::GenericFunction` で、`call_contract` がテンプレートの番号を返し、その抽象本文の事実（`returns_contents`）が使われるためです。
- `CheckedModule` は型クラスの環境を持たないので、所有権検査は受け手の型から instance を求められませんでした。
- 起票時の「総称関数に書くと受理される」は、仮引数のフィールドを渡す形（`Iterator.next (ref mut w.inner)`）だけに当てはまります。総称関数が仮引数 `it: ref mut 'it` をそのまま `Iterator.next it` で 2 回渡す形は、特殊化した本文の検査（`g.$mono.3`）が `E1014` を出します。原因は別で（`pop_contents_value` のたどり方。GA27 の独立レビューの指摘）、このチケットでは直していません（「チケットとの違い」）。

### 変更

- `src/polymorph/classes.rs`: `Classes::method_instances` を足しました。関数の本文を走査し、受け手の型に型変数も未解決の部分もないメソッドの呼び出しについて、特殊化が呼ぶ関数（`resolved_method`。特殊化と同じ関数）を、クラスとメソッド、受け手の型で引く表にします。特殊化が借用の adapter を挟むことがある算術のクラス（`Add` など。`borrowed_arithmetic_class`）と、instance の関数を持たない組み込みのメソッドは表に入れません。
- `src/check.rs`: `CheckedModule` にこの表 `method_instances` を足し、抽象本文の所有権検査（`infer_copy_all_with_precomputed`）の直前に求めます。
- `src/check_incremental.rs`: 常駐の差分検査が抽象本文の検査に使うモジュールに、変更した宣言の本文から求めた表を置きます。
- `src/constants.rs`（定数評価の検査）、`src/polymorph/specializer.rs`（特殊化したモジュール）、`src/check/ffi_objc_com.rs`（型エラーの後の回復用のモジュール）: 表を空にします。特殊化した本文にはメソッドの呼び出しが残りません。
- `src/ownership/call_facts.rs`: `known_callee` を足しました。関数を直接指す callee にはその関数を、表にあるメソッドにはその instance の関数を返します。`joint_facts` は、事実の依存の辺（保持の事実の `callers`・`callees` と、`returns_contents` の `contents_callees`）をこれで求めます。
- `src/ownership.rs`: `call_contract` は、`E::Method` の callee を `known_callee` が返す関数の直接呼び出しとして扱い、その関数の region の契約（C19 の `{ a r }`）を返します。`eval_call` は返った番号で、関数の直接呼び出しと同じく事実（`returns_contents` など）を使います。表にないメソッドは今までどおりです。
- 文書: `docs/language/05-control-and-expressions.md`（C19 の借用の分離の箇条。受理する形と、仮引数の `ref mut` の反復子をそのまま 2 回渡す形が拒否されることを書き分け、GA27 のレビューの指摘の記述の誤りも直しました）、`docs/architecture/04-ownership-and-lowering.md`（C19 の節に、`CheckedModule::method_instances` と `known_callee`）。`docs/language.md`・`docs/architecture.md` の再生成と `Tsuzuri-Reference` の同期は、PW08 の統合時に行います。

### 健全性の根拠（独立レビュー用）

1. 変わるのは抽象本文の検査だけです。特殊化したモジュールでは表が空で、本文に `E::Method` が残らない（特殊化がすべて関数の呼び出しに置き換える）ので、`known_callee` は `direct_callee` と同じ値を返します。特殊化した本文の検査（事実と診断）は変わりません。
2. 生成するコードの受理は、特殊化した本文の検査が決めます。総称でない関数は、到達しない関数も含めて特殊化した本文が検査されます（到達しない関数の lending の誤用が特殊化した本文の検査で `E1014` になることを確かめました）。総称関数は具体化ごとに検査されます。抽象本文だけで検査されるのは一度も具体化されない総称関数で、コードを生成しません。
3. 抽象本文の検査では、表にあるメソッドの呼び出しを、特殊化の後の呼び出しと同じ関数のテンプレートの契約と事実で扱います。これは、具体的な型引数で総称関数を呼ぶ形（`Iter.next (ref mut it)`、`E::GenericFunction`）に抽象本文の検査が今までしていた扱いと同じで、新しい推論は足していません。
4. 求める関数は特殊化の関数と一致します。同じ `resolved_method` を同じ `(クラス, メソッド, 受け手の型)` で呼び、受け手の型に型変数も未解決の部分もないとき（置換で結果が変わらないとき）だけ表に入れます。算術のクラスは adapter のために除きます。
5. 事実の不動点は、表にあるメソッドの呼び出しの依存の辺を持ちます。辺がないと、呼び出し元の事実が、instance の関数のまだ確定していない保持の事実（初期値は「一時」）から計算されたまま残ることがあります。
6. lending の反復子は拒否のままです。lending の `next`（具体的な `Lend` と、総称の `Own<'a>`）は、格納した参照を持たないので region の契約がなく（`type_supports_target_region` が偽）、結果は参照先の記憶域を借用する（フィールドを持つ loan）ので `returns_contents` も立ちません。結果はすべての引数の loan を持ち、次の `next` で `E1014`、外へ持ち出すと `E1013` です。lending の反復子を包むアダプタ（`Iter.take 2 (Lend …)`）では、アダプタの `next` の抽象本文の事実が `returns_contents` を立てる（結果の型が型変数 `'a` で、抽象本文では loan を持たない）ので、抽象本文の検査は 2 つの要素を同時に持つ形を受理します。同じ本文を特殊化した本文の検査が `E1014`（2 回目の呼び出しの位置）で拒否します。今の `Iter.next` と同じ振る舞いです。テストはどちらの形も確かめます。
7. 要素は元データの loan を持つので、元データのブロックの外へ持ち出す形は `E1013`、要素が生きている間の元データの書き換えは `E1014` のままです。

### 足した検査

- `tests/borrowed_records.rs` の `ga35_method_calls_with_a_determined_instance_keep_the_source_borrow`: 受理 7 形（「現状」のプログラム、`Iter.slice`、`Iter.take 3 (Iter.skip 1 (Iter.slice …))`、`Iter.lines_bytes` に `Iterator.next` を 2 回、`for` の要素の持ち越し 2 形、region を持つ利用者のアダプタ `TakeSlice`）。拒否 9 形（`Lend`・`Own`・`Iter.take 2 (Lend …)`・`Iter.map … (Own …)` に `Iterator.next` を 2 回、`Lend`・`Iter.take 2 (Own …)` の `for` の要素の持ち越しの `E1014`、ブロックの外への持ち出しの `E1013`、要素が生きている間の元データの書き換え 2 形の `E1014`）。手順 3 の 2 行は、コードと位置（ブロックの先頭、`hay = [67ubyte]`）を照合します。常駐の差分検査の確認は、独立したレビューの後に `src/check_incremental.rs` の単体テストへ移しました（「独立した健全性レビュー」）。
- `tests/iteration_protocol.rs` の `ga35_direct_iterator_next_keeps_reference_items_native_and_wasm`: native と wasm32 の `-O0`・`-O3` で 4 つの `test`（「現状」の `f (ref 5) == 10`、`Iter.slice` の 1 + 2 = 3・アダプタの 2 + 3 = 5・行の長さ 1 + 2 = 3、`for` で持ち越した最後の行の長さ 3 と最大値 4、`TakeSlice` の 1 + 2 = 3 と `for` の和 6）。期待値は手で計算しました。
- 既存の期待値の変更（手順 3）: `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` の「Escaping yielded slice out of inner block scope」の行を `E1014` から `E1013` に直しました。持ち越した行が `hay` のブロックより長く生きることが本来の理由で、その位置（ブロック）で `E1013` になります。「Mutating underlying buffer after loop」の行はコードが `E1014` のままで、位置が `hay = [67ubyte]` に移ります（新しい検査で照合します）。
- 修正の前に落ちることは、GA35 を含まない dev ビルド（`origin/main` に GA30 を足したもの。この経路は GA27 の変更と関わりません）で確かめました。「現状」のプログラムと `Iter.slice` の 2 回の呼び出しは `E1014`、`for` の持ち越しは `E1014`、`TakeSlice` は `E1013`（`returned borrow does not match the declared result region`）でした。

### 実行したコマンド

- `cargo fmt --all -- --check`: 通過。
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: 通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership borrowed_records::`: 36 件通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib iteration_protocol::`: 13 件通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership mutable_slices::`: 22 件通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend diagnostics::`: 20 件通過。
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend diagnostic_kinds:: diagnostic_v2::`: 54 件通過（`tests/diagnostic_baseline/` は変えていません）。
- `node scripts/slot.mjs -- cargo clippy --locked --lib --bins --test suite_ownership --test suite_stdlib -- -D warnings`: 通過。
- 抽象本文の検査はすべてのクラスのメソッドの呼び出しに関わるので、スイート全体も実行しました（ほかのレーンと並行し、負荷平均 250〜320）。
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership`: 461 件のうち 460 件通過。
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_types`: 599 件通過。
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_stdlib`: 363 件のうち 359 件通過。
  - `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend`: 615 件通過。
  - 落ちた 5 件は、どれも生成したプログラムの実行が 30 秒の上限を超えた（`timed out after 30000ms`）ものです: `alloc_contracts::std_allocation_contracts_hold_on_native_and_wasm32_at_o0_and_o3`、`iteration_protocol::ga27_adapters_over_borrowing_iterators_keep_reference_items`（wasm32 `-O3` の 1 ケース）、`json::byte_reader_allocates_nothing_and_checks_as_parse_does`、`property::properties_shrink_to_the_simplest_counterexample`、`property::property_runs_are_reproducible_across_runs_optimizations_and_targets`。`suite_stdlib` の 4 件は、単独の再実行で通りました。`alloc_contracts`（`Iterator` のメソッドを使わない、確保の回数の契約の検査）は、1 回目の単独の再実行でも上限を超え（超えたケースは実行ごとに違いました）、2 回目の単独の再実行で通りました。

### 測定

`Classes::method_instances` の走査の時間を一時的な出力で測りました（dev ビルド、ほかのレーンと並行）。`tests/fixtures/effects_sweep`（std を含む 2,890 関数、表の項目 51）で約 5 ms で、`check` の段（340〜460 ms）の約 1.3% です。「現状」のプログラム（257 関数、項目 6）では 0.3〜2.3 ms でした。最初の版は子の一覧を `Vec` で作っていて約 8〜13 ms だったので、`try_for_each_child` に替えました。受け手の型ごとの結果を覚えておく版も試しましたが、速くならなかったので採りませんでした。生成する IR は変わりません。

### チケットとの違い

- 受け入れ条件の 2 つ目が挙げる `c19_borrowed_value_iterators_enforce_lifetimes_exclusivity_and_lending` は `tests/iteration_protocol.rs` ではなく `tests/borrowed_records.rs` にあるので、ファイル名を直しました。
- 主な影響ファイルの見込みと違い、`src/ownership/checker_body.rs` は変えず、型検査の側（`src/check.rs`・`src/polymorph/classes.rs`・`src/check_incremental.rs`）と `CheckedModule` を作るほかの 3 か所、`src/ownership/call_facts.rs` を変えました。所有権検査はクラスの環境を持たないので、instance の解決は型検査が表にして渡します。`src/check.rs` はレーン A が必要なら触るファイルなので、統合時に衝突がないか確かめてください（足したのは `CheckedModule` の 1 フィールドと、その初期化、表を求める 1 行です）。
- 文書は、チケットが挙げる `docs/language/05-control-and-expressions.md` に加えて、レーン D の担当の `docs/architecture/04-ownership-and-lowering.md` に内部の仕組みを書きました。
- パイプラインの形（`ref mut it |> Iterator.next`）は、今までどおりすべての引数の借用を持ちます（`piped_callee` は `direct_callee` のまま）。`Iter.repeat_n 3 x` で `E1014` になり、`ref mut it |> Iter.next` は通ります。直接の呼び出しと `for` がこのチケットの対象で、パイプラインの形は [GA49](../GA49-piped-method-call-keeps-all-argument-borrows.md) にしました。
- 仮引数として受け取った `ref mut` の反復子そのものを `Iterator.next it`・`Iter.next it`・`Iterator.next (ref mut (deref it))` で 2 回渡し、2 つの要素を同時に使う形は、総称関数かどうかと反復子の種類によらず `E1014` のままです（`pop_contents_value` が、暗黙の再借用の loan でたどるのを止めるため。GA27 の独立レビューの指摘）。このチケットの受け入れ条件には要らないので直さず、文書に拒否される形として書きました。

### 確かめていないこと

- ワークスペースの全テスト、Linux・Windows での実行（統合のトレインの CI で確かめます）。

### 独立した健全性レビュー（2026-12-18）

実装者と別のレビュー担当が、このコミットのコンパイラを GA27 だけの版と変更前のコンパイラと比べ、健全でないプログラムが受理される形を探しました。

- 結果: 健全性の不具合は見つかりませんでした。表を置くのは特殊化の前のモジュールだけで、特殊化したモジュール、closure の下降、`src/constants.rs`、型エラーの後の回復用のモジュールでは空です。空の表では `known_callee` が `direct_callee` と同じ値を返すので、特殊化した本文の検査は変わりません。その検査は、到達しない関数、`test`、`bench` を含め、コードを生成するすべての関数で行われます。両方のコンパイラが受理するプログラムの生成 IR は、GA27 だけの版と同じでした。
- 拒否されることを確かめた形: 自身の記憶域を貸す単一 region の反復子（補助関数越しを含む。`E1013`）、別名の `ref mut` の要素を返す反復子、`Lend`・`Own`、lending の step を持つ `Iter.unfold`、`Lend` と組み合わせた `chain`・`zip`（`E1014`）、`Lend` の上の region を持つアダプタ（`E1013`）、呼び出しの間の反復子の再代入、要素が生きている間の元データの書き換えとムーブ（`E1014`）、ブロック・関数の戻り値・closure・外の `Vec` への要素の持ち出し（`E1013`）。`break` と出力する `Drop` を持つ `for` の持ち越しは、native と wasm32 の `-O0`・`-O3` で 323 になり、`Drop` は 1 回でした。
- 指摘 4 件と対応:
  1. 型エラーの後の回復の検査（`check_recovered`）が空の表で動き、関係のない型エラーがあると、このチケットの形が誤って `E1014` になった（「現状」の `f` と `def g :: unit -> i64 = \() -> "oops"` で、`E1003` のほかに 4:27 の `E1014`）。`src/check.rs` で、回復用のモジュールにも表を置いて直しました。テスト `tests/borrowed_records.rs` の `ga35_an_unrelated_type_error_adds_no_ownership_error` は、直す前のコンパイラで `E1014` が出ることを CLI で確かめました。
  2. `ga35_method_calls_with_a_determined_instance_keep_the_source_borrow` の常駐の差分検査の部分は、どちらのソースもトップレベルのコードを持ち（スナップショットが残らない）、`Lend` のソースは `instance` を宣言する（差分の経路の対象外）ので、差分の経路を通らず、通常の検査どうしを比べていた。この部分を消し、`src/check_incremental.rs` に単体テスト `ga35_method_call_body_edit_takes_the_incremental_path` を足しました。`def main` を持つ `Main` と本文だけのモジュールで本文を編集し、差分の経路を通ったこと（`incremental-body-edit`）、IR が通常の検査と同じこと、元データの書き換えが同じ `E1014` になることを確かめます。
  3. 言語仕様の条件は「総称でない関数」ではなく「受け手の型が型変数を含まない」だった。総称関数の本文でも、受け手の型が具体的なら受理されます。受け手の型が型変数を含む形（`xs: ref ['t]` の `Iter.slice xs` に `Iterator.next (ref mut it)` を 2 回、`for v in Iter.slice xs do kept = v`）と、パイプラインの形 `ref mut it |> Iterator.next` は `E1014` のままです。利用者のクラスのメソッドにも同じ規則が当てはまります。`docs/language/05-control-and-expressions.md` の C19 の箇条と `docs/language/03-types-and-memory.md` の参照先のリージョンの段落を直し、受け手の型が型変数を含む形は [GA52](../GA52-generic-receiver-method-call-keeps-all-argument-borrows.md)、パイプラインの形は [GA49](../GA49-piped-method-call-keeps-all-argument-borrows.md) にしました。
  4. 一度も具体化されない総称関数が、具体的な lending のアダプタ（`Iter.take 2 (Lend …)`）に `Iterator.next` を 2 回呼ぶ形は、変更前は `E1014` で、今は報告されません。コードは生成されず、具体化すれば `E1014` になり、`Iter.next` の形は前から同じ振る舞いなので、変えていません。
