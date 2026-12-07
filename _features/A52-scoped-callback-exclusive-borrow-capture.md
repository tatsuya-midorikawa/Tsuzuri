# A52: 同期・非エスケープコールバック引数（`Array.update`・`Mutex.with_lock` 等）における排他借用 `ref mut` 捕捉の解禁

| 項目 | 内容 |
| --- | --- |
| ID | A52 |
| 優先度 | P2（ロック区間や `Routine.with_locked_thread`・`Array.update` 内で外側の可変状態・バッファを更新できない表現力制約を解消する） |
| 規模 | L |
| 依存 | [A13](_completed/A13-exclusive-borrow-fields.md), [A31](_completed/A31-in-place-writes-keep-stored-borrows.md), [TZ06](_completed/TZ06-sync.md), ([PR27](../_perfs/_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md)) |
| 後続 | – |
| 関連 | [A30](_completed/A30-owned-function-from-borrowing-value.md), [A33](_completed/A33-remaining-store-soundness-holes.md), [M10](_completed/M10-objc-autorelease-pools.md) |
| 状態 | todo |
| 起票 | 2026-12-07（`roux-webserver` 検証における `Mutex.with_lock`・`Array.update`・`Routine.with_locked_thread` と可変バッファ併用の借用制約分析から起票） |
| 承認 | 要確認（排他借用捕捉を許可するコールバック位置の規則：組み込み限定か、非エスケープ・逐次呼び出し関数パラメータ一般への拡張かの確定） |
| 改善する劣位 | 現行の所有権検査は「ラムダ環境は複数回・並行に呼ばれるか外へ逃げうる」と一律に仮定して `ref mut`（および外側の `let mut` への直接書き込み）の捕捉を全面禁止しているため、`Mutex.with_lock m (\s -> Vec.push_mut s (ref mut out))` のような完全に安全な同期処理が書けない |
| 主な影響ファイル | `src/check/checker_expr.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `src/llvm.rs`, `tests/ownership.rs`, `tests/tzroutine.rs`, `spec/rules/OWN.md`, `docs/language.md`, `docs/architecture.md` |

## 目的

呼び出しの生存期間中に**呼び出し元と同じスレッド／`tzroutine` 上で同期的に実行され、呼び出し終了後には決して保持されず、並行に複数実行されることもないコールバック引数**（Rust の非エスケープ `FnMut` / `FnOnce` スコープ付きクロージャ相当）において、外側の `ref mut` 束縛（または `let mut` 変数の排他借用）を安全に捕捉して更新できるようにする。

## 現状

- 現在 Tsuzuri のラムダ式 `\x -> ...` は、共有借用 `ref T` の捕捉はできるものの、排他借用 `ref mut T` の捕捉（および外側の `let mut` 束縛への代入・排他借用）は一律にコンパイルエラー（`E1013` / `E1012`）となる。
- これは関数値が変数に束縛されて同じ式の中で 2 回再入呼び出しされたり、別スレッドへ渡されたりすると `ref mut` の一意性（`noalias`）が壊れるため、一般的な第一級関数値に対しては正しい制限である。
- しかしその一律制限の副作用として、以下のような**日常的かつ 100% 直列・非エスケープなイディオム**まで書けなくなっている：
  ```tsuzuri
  // 1. ロックで守られた状態から読み出して、手元の再利用送信バッファ out: ref mut [ubyte..] へ直接書き出す
  Mutex.with_lock shared_catalog (\cat ->
      render_html (ref cat) (ref mut out_buf)
  )

  // 2. OS スレッド固定区間や autorelease pool 区間で手元の可変状態を更新する
  Routine.with_locked_thread (\() ->
      step_native_loop (ref mut loop_state)
  )

  // 3. Array.fold / List.iter / Maybe.iter 等で外側のアキュムレータやライタへ書き込む
  ```
- 現状これを回避するには、ロック区間内で一度ヒープ確保したデータを作って返してから外側で `out_buf` にコピーするか、不要なタプル受け渡しに書き換える必要があり、ゼロ確保設計の大きな障壁になっている。

## 仕様（案）

メモリ安全性・`noalias` 不変条件（`PR01`）・A31 格納借用検査を **1 bit も緩めず** に解禁するため、以下の厳密な条件を課す：

1. **対象となる「スコープ付き同期コールバック位置」**:
   - **Phase 1（同期・1 回または直列実行が保証された組み込み関数）**:
     - 1 回のみ同期実行される組み込み: `Mutex.with_lock`、`RwMutex.with_read`、`RwMutex.with_write`、`Anchor.read`、`Anchor.read_shared`、`Anchor.update`、`Routine.with_locked_thread`、`ObjC.with_autorelease_pool`、`Domain.run`（**注意**: `Domain.run` はトラップ捕捉時に途中で巻き戻るため、捕捉した `ref mut` 先の不変条件や Drop 安全性と矛盾しないか精査し、問題がある場合は `Domain.run` を除外する！ `OnceValue.get` も構造体にクロージャを保持する API でないか確認し、即時 1 回渡しの場合のみ対象とする）、`Array.update`（対象 1 要素につき同期 1 回のみ呼ばれる）。
   - **Phase 2（ユーザー定義・標準ライブラリの非エスケープ直列高階関数への一般化）**:
     - `call_facts`（A28 / A31）の解析により、関数パラメータ `f` が ① 戻り値・ヒープ・セル・他クロージャへ一切格納されず（非エスケープ）、② `Parallel.*` や `tzroutine` 等へ渡されず、③ `f` 自身の呼び出し中に `f` を再入呼び出しし得ない（直列実行のみ）と証明された直接の実引数ラムダ位置（例: `Maybe.map`、`Result.map`、`Array.iter`）。
2. **借用・エイリアス規則**:
   - コールバックの実引数に**直接書かれたラムダリテラル**（変数に束縛して複製・持ち回しできない形）に限り、`ref mut` 変数の捕捉（または外側 `let mut` 場所の暗黙排他借用捕捉）を許可する。
   - ラムダが捕捉した排他 loan は、その高階呼び出し式の評価中ずっと有効とみなされる。したがって、**同じ呼び出しの他の実引数で同じ場所を読んだり書いたりするコード（例: `Array.update i (\x -> ... use (ref mut arr) ...) arr`）は既存の借用競合規則により確実に `E1014` で拒否される**！
   - A31 の格納借用規則: ラムダ本体の中で、捕捉した `ref mut target` の先へ局所変数（やロック内部の借用 `s`！）の借用を書き込んだ場合、既存の `mutex_result_retains_borrow` / `store_local_borrow_through_reference` と全く同じ規則で `E1013` として確実に拒否される（例: `Mutex.with_lock` の中身 `ref T` を外側の `ref mut slot` へ逃がす不正コードは必ず `E1013` になる！）。

## 設計

1. `src/check/checker_expr.rs` でスコープ付き同期コールバック位置に直接書かれたラムダに対し、排他借用捕捉を許可するコンテキストフラグを導入する。
2. `src/ownership/checker_body.rs`・`src/ownership/call_facts.rs` で、ラムダが捕捉した排他借用を呼び出し式全体の排他アクセス＋A31 の書き込み先（`target`）として追跡し、ロック内部借用の漏洩（`E1013`）や他引数との競合（`E1014`）を既存の単一モデル（A33）の上で検査する。
3. [PR27](../_perfs/_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md) の直接展開／スタック環境と組み合わせ、捕捉された `ref mut` ポインタがヒープ確保ゼロで渡るようにする。

## テスト計画

- `Mutex.with_lock`・`RwMutex.with_read`・`Array.update`・`Routine.with_locked_thread` のラムダ内から外側の `ref mut Vec<ubyte>` / `ref mut [ubyte..]` / `ref mut Counter` を更新するコードが native / WASM × `-O0` / `-O3` で正しく動作し、確保が 0 回であることを検証する。
- **健全性・拒否テスト（最重要）**:
  - `Mutex.with_lock m (\inner -> outer_slot = inner)` のようにロック内部の参照を捕捉した `ref mut` 経由で外へ逃がすコードが確実に `E1013` で拒否されること！
  - `Array.update 0 (\x -> { Array.write 0 99 (ref mut arr); x }) arr` のように対象配列と捕捉 `ref mut` が衝突するコードが確実に `E1014` で拒否されること！
  - `ref mut` を捕捉したラムダを変数に束縛して外へ返したり、`Routine.go` / `Owned.function` / `Parallel.map` へ渡したりするコードが確実に `E1013` / `E1005` で拒否されること！

## 受け入れ条件

- [ ] 同期・非エスケープ組み込みコールバック（Phase 1）に直接書いたラムダ内で外側の `ref mut` を安全に捕捉・更新できる。
- [ ] ロック内部参照の外側格納・同一呼び出し引数間のエイリアス競合・並行／エスケープ文脈での捕捉がすべて `E1013` / `E1014` で漏れなく拒否される。
- [ ] `spec/rules/OWN.md`・適合性テスト・`docs/language.md`・`Tsuzuri-Reference` が更新されている。

## 対象外

- 第一級として保持・複製・返却される一般的なクロージャ値への `FnOnce` / 線形関数型の導入（型システム全体への波及が大きいため本チケットでは直接渡しの非エスケープコールバックに限定する）。
