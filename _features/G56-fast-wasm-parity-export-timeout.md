# G56: `tests/fast_backend.mjs wasm` の一致検査が、`fixtures/overflow_report` の `tz_tail32` の 5 秒の上限で落ちることがある

| 項目 | 内容 |
| --- | --- |
| ID | G56 |
| 優先度 | P3（コンパイラの出力は正しく、検査の側の問題。`main` の `targets.yml` の `targets (linux-x64, fast)` が落ち、再実行に 20 分以上かかる） |
| 規模 | S（`tests/fast_backend.mjs` の `wasmRun` と `wasmWorker`） |
| 依存 | PB05（done） |
| 後続 | – |
| 状態 | todo |
| 起票 | 2026-12-03（W38 のマージ後の `main` `4718056f` で、手動起動した `targets.yml` の `targets (linux-x64, fast)` が落ちた（run 47095318401 の 1 回目）。W44・W38・W43 はこのフィクスチャーの IR を変えていない） |
| 承認 | 不要（検査の直し。コンパイラの振る舞いは変えない） |
| 改善する劣位 | CI: `targets.yml` の高速バックエンドの WASM の一致検査が、runner の速度に依って落ちる |
| 手本にする既存実装 | `tests/fast_backend.mjs` の `wasmWorker`（スタックの枯渇を、どちらの上限に先に当たっても同じ結果 `stack exhausted` に揃えている） |
| 主な影響ファイル | `tests/fast_backend.mjs` |

## 観測

`targets (linux-x64, fast)` の手順 `Fast backend, wasm32 and suite parity (PB05)` の `node tests/fast_backend.mjs wasm` が、次の出力で終了コード 1 になった。

```text
same-behavior=136 (with host imports stubbed: 11) differ=1 skipped=73
DIFFER fixtures/overflow_report: tz_tail32: llvm {"attempts":["TypeError: Cannot convert a BigInt value to a number", …]} fast {"timeout":true}
```

| 日付 | `main` のコミット（run） | 契機 | 結果 |
| --- | --- | --- | --- |
| 2026-12-03 | `87922a57`（47075181957） | workflow_dispatch | 成功 |
| 2026-12-03 | `4718056f`（47095318401 の 1 回目） | workflow_dispatch | 失敗（上の出力） |
| 2026-12-03 | `28a40cb6`（47099249396） | push | 成功 |

- 同じ run の `targets (linux-arm64, fast)` と `targets (darwin-arm64, fast)` は成功している。
- `4718056f` は W44 と W38 を含む。この 2 件と W43 の作業では、`tests/fixtures/` の全プロジェクトの IR を変更の前後で比べており、`overflow_report` の IR は 1 バイトも変わっていない。

## 原因

`wasmRun` は、エクスポートごとに Worker を 1 つ作り、5,000 ミリ秒で応答がなければ `{"timeout":true}` を結果にする。`wasmWorker` は、1 つのエクスポートを引数 `0`・`1`・`7`・`-3` で、BigInt と数値の 2 通り、合計 8 回呼ぶ。

`tests/fixtures/overflow_report/Main.tz` の `tail32` は、次の定義である。

```tsuzuri
def rec accumulate :: i32 -> i32 -> i32 = \n total -> if n == 0 then total else accumulate (n - 1) (total + 1000000000)
export def tail32 :: i32 -> i32 = \n -> accumulate n 0
```

この検査は `--overflow-report` を付けずにビルドするので、`i32` の加算と減算は折り返す。引数 `-3` では、`n` が折り返して `0` になるまで 4,294,967,293 回の反復になる。

- 開発機（Windows 11 x64、Node 26.13.0、ほかの作業で負荷がある状態）で、LLVM の経路の `-O0` のモジュールの `tz_tail32(-3)` は 6,294 ミリ秒かかった（結果は `1294967296`）。引数 `0`・`1`・`7` は 1 ミリ秒未満である。
- 失敗した run では、LLVM の経路のモジュールは 8 回の呼び出しを 5 秒以内に終え、高速バックエンドのモジュールは終えなかった。
- 所要時間が上限の近くにあるので、どちらのモジュールが上限を超えるかは runner の速度で変わる。両方が超えれば結果は同じ `{"timeout":true}` になり、検査は通る。片方だけが超えると `DIFFER` になる。

高速バックエンドのモジュールの `tz_tail32(-3)` の所要時間は測っていない（開発機に `--features fast-backend` のビルドがない）。ほかのフィクスチャーに、同じく上限の近くで終わるエクスポートがあるかは調べていない。

## 進め方

1. `wasmWorker` が呼び出しごとの所要時間を返すようにして、`node tests/fast_backend.mjs wasm` の全プロジェクトで、1 秒を超えるエクスポートを両方のモジュールについて列挙する。
2. 検査の結果が runner の速度に依らない形にする。候補は次の 2 つで、1. の結果を見て選ぶ。
   - どちらか一方でも 5 秒の上限を超えたエクスポートは、両方を長い上限（たとえば 60 秒）で測り直してから比べる。両方が 5 秒を超えた場合も測り直す（今の検査は、両方の `{"timeout":true}` を一致とみなすので、LLVM の経路が 6 秒で終わり高速バックエンドが終わらない場合を見逃す）。両方が長い上限を超えたエクスポートは、一致ではなく「判定できない」として、名前を出力に出す。
   - 引数の組を、折り返しによる数十億回の反復を起こさない値に変える（`-3` を外すと、負の引数の検査が減る点を確かめる）。
3. 上限をただ延ばすだけの直しはしない（所要時間が新しい上限の近くにあるエクスポートで同じことが起きる）。
4. 無限ループになる側と終わる側の差（実際の不一致）を、直した後も `DIFFER` として検出することを、検査の自己テストで確かめる。終わる側が 5 秒を超える場合（両方が最初の上限を超える場合）も、自己テストの対象にする。

## 受け入れ条件

- [ ] 1 秒を超えるエクスポートの一覧と、両方のモジュールでの所要時間を、このチケットに記録している。
- [ ] `fixtures/overflow_report` の `tz_tail32` の結果が、runner の速度に依らず両方のモジュールで一致する。
- [ ] 片方のモジュールだけが終わらない場合を、終わる側の所要時間が 5 秒を超えるときも含めて、`DIFFER` として検出する。両方の打ち切りを一致とみなさない。
- [ ] `targets.yml` の `targets (linux-x64, fast)` が、直した後の `main` の 10 回の実行で、この理由で落ちない。

## 対象外

- 高速バックエンドの生成コードの速度の改善。
- `tests/fast_backend.mjs` のほかのモード（`programs`、`parity`、`debug`）の所要時間。
