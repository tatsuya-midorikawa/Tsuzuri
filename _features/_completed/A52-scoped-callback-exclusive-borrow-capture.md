# A52: 同期・非エスケープコールバック引数（`Array.update`・`Mutex.with_lock` 等）における排他借用 `ref mut` 捕捉の解禁

| 項目 | 内容 |
| --- | --- |
| ID | A52 |
| 優先度 | P2（ロック区間や `Routine.with_locked_thread`・`Array.update` 内で外側の可変状態・バッファを更新できない表現力制約を解消する） |
| 規模 | L |
| 依存 | [A13](A13-exclusive-borrow-fields.md), [A31](A31-in-place-writes-keep-stored-borrows.md), [TZ06](TZ06-sync.md), ([PR27](../../_perfs/_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md)) |
| 後続 | – |
| 関連 | [A30](A30-owned-function-from-borrowing-value.md), [A33](A33-remaining-store-soundness-holes.md), [M10](M10-objc-autorelease-pools.md) |
| 状態 | done |
| 起票 | 2026-12-07（`roux-webserver` 検証における `Mutex.with_lock`・`Array.update`・`Routine.with_locked_thread` と可変バッファ併用の借用制約分析から起票） |
| 承認 | 承認済み（実装時、委任で確定: Phase 1 同期直列組み込みと Phase 2 `call_facts` 最大不動点解析による非エスケープ直列コールバック仮引数の双方を実装。トラップ捕捉で巻き戻る `Domain.run` および `pure` 関数型は除外し、`OnceValue.get` は呼び出し地点での即時同期 1 回初期化として対象に含める） |
| 改善する劣位 | 現行の所有権検査は「ラムダ環境は複数回・並行に呼ばれるか外へ逃げうる」と一律に仮定して `ref mut`（および外側の `let mut` への直接書き込み）の捕捉を全面禁止しているため、`Mutex.with_lock m (\s -> Vec.push_mut s (ref mut out))` のような完全に安全な同期処理が書けない |
| 主な影響ファイル | `src/check.rs`, `src/check/checker_expr.rs`, `src/closures.rs`, `src/polymorph.rs`, `src/polymorph/specializer.rs`, `src/call_specialization.rs`, `src/llvm.rs`, `src/ownership.rs`, `src/ownership/checker_body.rs`, `src/ownership/call_facts.rs`, `tests/ownership.rs`, `spec/rules/OWN.md`, `tests/conformance/OWN/`, `docs/language/03-types-and-memory.md`, `docs/architecture/04-ownership-and-lowering.md` |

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

## 仕様

メモリ安全性・`noalias` 不変条件（`PR01`）・A31 格納借用検査を維持したまま解禁するため、以下の厳密な条件を課す：

1. **対象となる「スコープ付き同期コールバック位置」**:
   - **Phase 1（同期直列実行が保証された組み込み関数）**:
     - `Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`OnceValue.get`（呼び出し地点で初期化ラムダを受け取りクロージャ自体は構造体へ保持せず最大 1 回同期実行）・`Anchor.read`・`Anchor.read_shared`・`Anchor.update`・`Routine.with_locked_thread`・`ObjC.with_autorelease_pool`・`Array.update`・`FixedArray.init`・`Cond.wait_with`。トラップ捕捉時に `longjmp` で巻き戻る `Domain.run`（`E1038` 純粋プレーンデータ契約）および `pure` 関数型仮引数は除外する。
   - **Phase 2（利用者定義・標準ライブラリの非エスケープ直列高階関数への一般化）**:
     - `call_facts` の `compute_serial_callbacks`（呼び出しグラフ上の最大不動点解析）により、非 `pure` 関数仮引数 `f` が ① 戻り値・ヒープ・セル・非承認クロージャへ一切格納されず（非エスケープ）、② 部分適用・`Parallel.*`・`tzroutine`・ホスト呼び出し・動的ディスパッチへ渡されず、③ 同一呼び出しの複数実引数に重複出現せず、④ `f` 自身の呼び出し引数内で `f` を直接・間接に再入呼び出しし得ない（直列実行のみ）と証明された完全適用呼び出しの実引数ラムダ位置（`Array.iter`・`Array.map`・`Array.fold`・`Maybe.map`・`Result.map`・`Once.call` 等。`new [T](n, \i -> ...)`／`new [|T|](n, \i -> ...)` およびパイプライン `xs |> f (\x -> ...)`・`(\() -> ...) |> g` を含む）。
2. **借用・エイリアス規則**:
   - コールバックの実引数に**直接記述された無名ラムダリテラル**に限り、`ref mut` 変数（排他スライス `ref mut [T..]` を含む）の再借用捕捉および外側 `let mut` 変数の暗黙排他借用捕捉を許可する。
   - ラムダが捕捉した排他 loan は、その高階呼び出し式の評価期間全体にわたり保持される。したがって、**同一呼び出しの他の実引数で同一プレースへアクセスするコード（例: `Array.update 0 (\x -> { Array.write 0 99 (ref mut arr[0..<2]); x }) arr`）は借用競合規則により確実に `E1014` で拒否される**。
   - A31 格納借用規則: ラムダ本体で捕捉した排他参照先へ局所変数借用やロック内部借用を格納するコードは、既存の `mutex_result_retains_borrow`／`store_local_borrow_through_reference` と同一モデルにより `E1013` で拒否される。

## 設計

1. `src/check/checker_expr.rs` および `src/closures.rs` で完全適用呼び出し（`Domain.run` と `pure` を除く）および `NewArray`／`NewList` の直接ラムダに対し、外側 `let mut` の変更・排他借用を `Dereference(Local: ref mut T)` へ書き換えて `CompoundOwnershipMeta`（`scoped_exclusive_lambdas`・`exclusive_capture_borrows`）に記録し、クロージャ下降で `Borrow(Local, true)`・`Borrow(Dereference(Local), true)`・`Slice`（排他スライス再借用）を生成する。
2. `src/ownership/call_facts.rs` の `compute_serial_callbacks` で同期直列コールバック仮引数の最大不動点を計算し、`src/ownership/checker_body.rs` で未証明位置の排他借用捕捉を `E1005` で拒否しつつ、ロック内部借用の漏洩（`E1013`）や他引数との競合（`E1014`）を単一モデル（A33）上で検証する。
3. [PR27](../../_perfs/_completed/PR27-higher-order-builtin-direct-call-and-stack-env.md) の直接展開・特殊化およびスタック／借用クロージャラッパー（`can_capture_in_env`）と連携し、捕捉された `ref mut` ポインタがヒープ確保ゼロで渡るようにする。

## テスト計画

- `Mutex.with_lock`・`RwMutex.with_read`・`RwMutex.with_write`・`Array.update`・`Routine.with_locked_thread`・`OnceValue.get`・`Anchor.read`／`update` および Phase 2（`Array.iter`・`Array.map`・`Maybe.map`・`Result.map`・`Once.call`・利用者定義直列高階関数・入れ子コールバック・`Drop` 置換）が native / WASM × `-O0` / `-O3` で動作し、直接適用コールバックのヒープ確保が 0 回であることを `tests/ownership.rs` で検証する。
- **健全性・拒否テスト**:
  - `Mutex.with_lock`／`RwMutex.with_read` 内部参照の外側格納および局所変数借用の外側格納が `E1013` で拒否されること。
  - 対象配列／後続引数と捕捉 `ref mut` のエイリアス競合、同一呼び出し内での複数コールバックによる重複排他捕捉が `E1014` で拒否されること。
  - 変数束縛・返却・遅延列（`Seq.map`）・自己／間接再入・重複転送（`both f f`）・部分適用・`Domain.run`・`Routine.go`／`tzroutine`・`Owned.function`・`Parallel.map`・`pure` コールバックでの排他借用捕捉が `E1005`／`E1013`／`E1014` で拒否されること。

## 受け入れ条件

- [x] 同期・非エスケープ組み込みコールバック（Phase 1）および証明済み非エスケープ直列高階関数（Phase 2）に直接記述したラムダ内で外側の `ref mut` および `let mut` を安全に捕捉・更新できる。
- [x] ロック内部参照の外側格納・同一呼び出し引数間のエイリアス競合・再入・並行／エスケープ文脈での捕捉がすべて `E1005` / `E1013` / `E1014` で漏れなく拒否される。
- [x] `spec/rules/OWN.md`・適合性テスト・`docs/language.md`・`Tsuzuri-Reference` が更新されている（本レーンで `spec/rules/OWN.md`・`tests/conformance/OWN/OWN-036-*`・分割章 `docs/language/03-types-and-memory.md`・`docs/architecture/04-ownership-and-lowering.md` を更新済み。統合ブランチで `node scripts/gen-docs.mjs` により `docs/language.md` を再合成する）。

## 対象外

- 第一級として保持・複製・返却される一般的なクロージャ値への `FnOnce` / 線形関数型の導入（型システム全体への波及が大きいため本チケットでは直接渡しの非エスケープコールバックに限定する）。

## 決定事項（実装時、委任で確定）

- **D1（`Domain.run` と `pure` の除外、`OnceValue.get` の包含）**: `Domain.run` はトラップ捕捉時に `longjmp` で巻き戻るため外部可変状態の途中書き換えが観測不能不変条件（`E1038` 純粋プレーンデータ契約）と矛盾することから対象外とする。`pure` 関数型仮引数も同様に除外する。一方、`OnceValue.get` は構造体にクロージャを保持せず呼び出し地点で同期的に最大 1 回のみ実行し戻り値の `Send + Sync` 無借用検査も既存で保証されるため Phase 1 に含める。
- **D2（Phase 2 最大不動点解析・計算式除外・排他捕捉からの借用返却禁止）**: `compute_serial_callbacks` で呼び出しグラフ上の最大不動点として非エスケープ・非並行・非再入・非重複の関数仮引数を証明し、計算式ビルダー（`.tc` および `IO { ... }` 脱糖）は既存の継続規則を維持するため対象外とする。複数回直列呼び出し（`let first = f (); let second = f ()`）で 2 回目の実行が 1 回目の返却・格納した借用元バッファを上書き解放する UAF を防ぐため、排他捕捉から派生した loan を戻り値や別の外部格納先へ残すコールバックは `check_result` で `E1013` として拒否する。入れ子スコープ付きラムダでは最外ラムダのみが所有変数 `Local(v)` を排他借用し、内側ラムダは外側の `ref mut` 捕捉仮引数を再借用（排他スライスは `Slice` 全域ビュー再借用）することで多重借用や所有権消費を起こさず単一モデル上で検証する。

## 検証結果

- `cargo fmt --all -- --check`: PASS
- `node scripts/slot.mjs -- cargo clippy --workspace --lib --bins -- -D warnings`: PASS
- `node scripts/check-spec.mjs`: PASS（`OWN-036` 追加）
- `node scripts/slot.mjs -- node scripts/conformance.mjs target/debug/tsuzuri.exe --rule OWN-036`: 3/3 PASS
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_ownership -E "test(/ownership/)"`: PASS（native / wasm32 × `-O0` / `-O3` ゼロ確保検証含む）
- `node scripts/slot.mjs -- cargo nextest run --locked --test suite_frontend -E "test(/borrow_syntax|ownership/)"`: PASS
