# GB44 付録: 相手が先に閉じた接続を、`accept_unix` が捨てるかどうかのモデル

OS の `accept` が返した接続の列と、`src/runtime/net.c` の `accept` のループを並べて定義します。今の規則 `now` は、書いてから閉じた Unix ソケットの接続を、届いたデータごと捨てます（`now_drops_unix`）。同じ手順の TCP は捨てません（`now_serves_tcp`）。
直した規則 `fixed` は、`SO_NOSIGPIPE` を引き継いだ接続を、相手の状態によらずすべて返します（`fixed_serves_all`）。返した接続は、どれも `SO_NOSIGPIPE` が有効です（`fixed_is_quiet`）。`setsockopt` が成功する接続だけなら、結果は今と同じです（`fixed_same`）。
Lean 4.37.1 で検査を通ります。`sorry` と `native_decide` は使っていません。

```lean
/-! macOS の `Net.accept_unix`。行番号は HEAD `53d32133` の `src/runtime/net.c` のもの。 -/

inductive Family | unix | tcp deriving DecidableEq
/-- `accept` の時点の相手: 接続中、送信してから正常に閉じた、RST で切った。 -/
inductive Peer | connected | closed | reset deriving DecidableEq

/-- `accept(2)` が返す接続。`unread` は届いていて未読のデータ、`quiet` は `SO_NOSIGPIPE` が有効かどうか。 -/
structure Conn where
  family : Family
  peer : Peer
  unread : List Nat
  quiet : Bool
  deriving DecidableEq

/-- macOS の `setsockopt` は、送信も受信もできなくなったソケットで `EINVAL` になる（C のプログラムで確かめた）。
Unix ソケットは、相手が閉じただけでこの状態になる。TCP は、相手が RST で切ったときだけなる。 -/
def refuses : Conn → Bool
  | ⟨.unix, .closed, _, _⟩ | ⟨.unix, .reset, _, _⟩ | ⟨.tcp, .reset, _, _⟩ => true
  | _ => false

inductive Rule | now | fixed

/-- `tz_net_prepare`（1061-1083）の `SO_NOSIGPIPE` の部分。`none` は失敗。
`fixed` は、`setsockopt` が失敗しても、`getsockopt` で有効と分かれば成功とする。 -/
def prepare : Rule → Conn → Option Conn
  | .now, c => if refuses c then none else some { c with quiet := true }
  | .fixed, c => if refuses c then (if c.quiet then some c else none) else some { c with quiet := true }

/-- 待ち行列が空になるまで `accept_unix` を繰り返したときに、プログラムが受け取る接続。
`tz_net_accept_unix_impl` は、`prepare` が `EINVAL` で失敗した接続を閉じて次へ進む（1445-1451）。 -/
def served (r : Rule) (queue : List Conn) : List Conn := queue.filterMap (prepare r)

/-- 5 バイトを書いて閉じたクライアント。`SO_NOSIGPIPE` は listener から引き継いでいる。 -/
def oneShot (f : Family) : Conn := ⟨f, .closed, [104, 101, 108, 108, 111], true⟩

/-- 反例: Unix ソケットの接続は、届いたデータと一緒に捨てられる。 -/
theorem now_drops_unix : served .now [oneShot .unix] = [] := by decide
/-- 同じ手順の TCP は受け取る。 -/
theorem now_serves_tcp : served .now [oneShot .tcp] = [oneShot .tcp] := by decide

/-- 直した規則は、`SO_NOSIGPIPE` を引き継いだ接続を、相手の状態によらず、すべて届いた順に返す。 -/
theorem fixed_serves_all (queue : List Conn) (h : ∀ c ∈ queue, c.quiet = true) : served .fixed queue = queue := by
  induction queue with
  | nil => rfl
  | cons c rest ih =>
    have hc := h c (by simp)
    have hr := ih fun d hd => h d (by simp [hd])
    have : prepare .fixed c = some c := by
      cases c; simp_all [prepare]
    simpa [served, this] using hr

/-- 直した規則が返す接続は、どれも `SO_NOSIGPIPE` が有効で、書き込みが `SIGPIPE` を起こさない。 -/
theorem fixed_is_quiet (queue : List Conn) : ∀ c ∈ served .fixed queue, c.quiet = true := by
  intro c hc
  obtain ⟨d, -, hd⟩ := List.mem_filterMap.mp hc
  cases d; grind [prepare]

/-- `setsockopt` が成功する接続だけなら、直した規則の結果は今と同じ。 -/
theorem fixed_same (queue : List Conn) (h : ∀ c ∈ queue, refuses c = false) :
    served .fixed queue = served .now queue := by
  induction queue with
  | nil => rfl
  | cons c rest ih =>
    have hc := h c (by simp)
    have hr := ih fun d hd => h d (by simp [hd])
    simp_all [served, prepare]
```
