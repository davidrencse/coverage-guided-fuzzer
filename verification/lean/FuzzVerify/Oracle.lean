/-!
# Repeated-trial oracle

Model of `Oracle::decide` in `src/triage.rs` and of the confirmation status rule
in `Worker::confirm` (`src/core.rs`).

`decide` runs up to `attempts` trials and returns early once the verdict is
fixed. A trial yields `some b` (the signature matched or not) or `none` (the
execution budget ran out, or the run was cancelled).
-/
namespace FuzzVerify.Oracle

/-- `run required remaining hits trials`: one loop iteration per remaining attempt.
Mirrors the Rust loop body: stop when decided, otherwise consume one trial. -/
def run (required : Nat) : Nat → Nat → List (Option Bool) → Bool
  | 0, hits, _ => decide (required ≤ hits)
  | r + 1, hits, ts =>
    if required ≤ hits then true
    else if hits + (r + 1) < required then false
    else match ts with
      | [] => false
      | none :: _ => false
      | some b :: rest => run required r (hits + if b then 1 else 0) rest

def decideOracle (attempts required : Nat) (trials : List (Option Bool)) : Bool :=
  run required attempts 0 trials

/-- Number of `true` results. -/
def trues : List Bool → Nat
  | [] => 0
  | b :: t => trues t + if b then 1 else 0

theorem trues_le_length (l : List Bool) : trues l ≤ l.length := by
  induction l with
  | nil => simp [trues]
  | cons b t ih => cases b <;> simp [trues] <;> omega

theorem trues_eq_length_iff (l : List Bool) : trues l = l.length ↔ ∀ x ∈ l, x = true := by
  induction l with
  | nil => simp [trues]
  | cons b t ih =>
    have := trues_le_length t
    cases b
    · simp [trues]; omega
    · simp only [trues, List.length_cons, List.mem_cons, forall_eq_or_imp, ite_true, true_and]
      constructor
      · intro h; exact ih.mp (by omega)
      · intro h; have := ih.mpr h; omega

/-- **Early stopping is exact.** When every trial completes, the early-exit loop
returns the same verdict as running all `remaining` trials and counting. -/
theorem run_complete (required : Nat) :
    ∀ (rem hits : Nat) (bs : List Bool), rem ≤ bs.length →
      run required rem hits (bs.map some) = decide (required ≤ hits + trues (bs.take rem)) := by
  intro rem
  induction rem with
  | zero => intro hits bs _; simp [run, trues]
  | succ r ih =>
    intro hits bs hlen
    cases bs with
    | nil => simp at hlen
    | cons b rest =>
      have hle := trues_le_length (rest.take r)
      have hlen' : r ≤ rest.length := by simp at hlen; omega
      have htake : (rest.take r).length ≤ r := List.length_take_le r rest
      simp only [run, List.map_cons, List.take_succ_cons, trues]
      rw [ih _ rest hlen']
      by_cases h1 : required ≤ hits
      · simp [h1]; omega
      · by_cases h2 : hits + (r + 1) < required
        · simp [h1, h2]; cases b <;> simp <;> omega
        · simp [h1, h2]; cases b <;> simp <;> omega

/-- The verdict of `decide` with `attempts` complete trials. -/
theorem decide_exact (attempts required : Nat) (bs : List Bool) (h : attempts ≤ bs.length) :
    decideOracle attempts required (bs.map some) =
      decide (required ≤ trues (bs.take attempts)) := by
  simp [decideOracle, run_complete required attempts 0 bs h]

/-- The strict oracle used for crashes (`required = attempts`) accepts exactly
when every one of the `attempts` trials matched. -/
theorem strict_iff_all (attempts : Nat) (bs : List Bool) (h : attempts ≤ bs.length) :
    decideOracle attempts attempts (bs.map some) = true ↔ ∀ x ∈ bs.take attempts, x = true := by
  rw [decide_exact attempts attempts bs h, ← trues_eq_length_iff]
  have hl : (bs.take attempts).length = attempts := by simp; omega
  have := trues_le_length (bs.take attempts)
  simp only [decide_eq_true_iff]
  omega

/-- Count of `some true` among trials, the only results that count as hits. -/
def hitsIn : List (Option Bool) → Nat
  | [] => 0
  | some true :: t => hitsIn t + 1
  | _ :: t => hitsIn t

/-- **Soundness under interruption.** Whatever mix of completed, failed and
interrupted trials occurs, an accepting verdict saw at least `required`
matching trials among the first `remaining`. -/
theorem run_sound (required : Nat) :
    ∀ (rem hits : Nat) (ts : List (Option Bool)),
      run required rem hits ts = true → required ≤ hits + hitsIn (ts.take rem) := by
  intro rem
  induction rem with
  | zero => intro hits ts h; simpa [run, hitsIn] using h
  | succ r ih =>
    intro hits ts h
    simp only [run] at h
    by_cases h1 : required ≤ hits
    · omega
    · by_cases h2 : hits + (r + 1) < required
      · simp [h1, h2] at h
      · simp only [h1, h2, ite_false] at h
        match ts, h with
        | some b :: rest, h =>
          have := ih _ rest h
          cases b <;> simp [hitsIn] at this ⊢ <;> omega

theorem decide_sound (attempts required : Nat) (ts : List (Option Bool))
    (h : decideOracle attempts required ts = true) :
    required ≤ hitsIn (ts.take attempts) := by
  simpa using run_sound required attempts 0 ts h

/-- Budget exhaustion or cancellation before the verdict is fixed never accepts. -/
theorem interrupted_rejects (attempts required : Nat) (h : 0 < required) :
    decideOracle attempts required [] = false := by
  cases attempts with
  | zero => simp [decideOracle, run]; omega
  | succ r =>
    simp only [decideOracle, run]
    have : ¬ required ≤ 0 := by omega
    simp [this]

/-! ## Confirmation status (`Worker::confirm`) -/

/-- Required matches: every replay for crashes, a strict majority for timeouts. -/
def confirmationRequired (isTimeout : Bool) (replays : Nat) : Nat :=
  if isTimeout then replays / 2 + 1 else replays

inductive Status where
  | pending | confirmed | flaky
  deriving DecidableEq, Repr

/-- `observed` replays completed (before budget/cancellation), `mismatches` of them
did not match the finding's signature. -/
def status (isTimeout : Bool) (replays observed mismatches : Nat) : Status :=
  let attempts := max replays 1
  let req := confirmationRequired isTimeout attempts
  if mismatches > attempts - req then .flaky
  else if observed = replays then .confirmed
  else .pending

/-- A confirmed finding matched at least `required` of its replays. -/
theorem confirmed_has_required_matches (isTimeout : Bool) (replays mismatches : Nat)
    (hr : 1 ≤ replays) (hm : mismatches ≤ replays)
    (h : status isTimeout replays replays mismatches = .confirmed) :
    confirmationRequired isTimeout replays ≤ replays - mismatches := by
  have hmax : max replays 1 = replays := by omega
  simp only [status, hmax] at h
  by_cases hf : mismatches > replays - confirmationRequired isTimeout replays
  · simp [hf] at h
  · have : confirmationRequired isTimeout replays ≤ replays := by
      cases isTimeout <;> simp [confirmationRequired] <;> omega
    omega

/-- A confirmed crash (non-timeout) matched on every replay. -/
theorem confirmed_crash_never_mismatched (replays mismatches : Nat) (hr : 1 ≤ replays)
    (h : status false replays replays mismatches = .confirmed) : mismatches = 0 := by
  have hmax : max replays 1 = replays := by omega
  have hreq : confirmationRequired false replays = replays := rfl
  simp only [status, hmax, hreq] at h
  by_cases hm : mismatches > replays - replays
  · simp at h; omega
  · omega

/-- A confirmed timeout timed out on a strict majority of replays. -/
theorem confirmed_timeout_majority (replays mismatches : Nat) (hr : 1 ≤ replays)
    (hm : mismatches ≤ replays)
    (h : status true replays replays mismatches = .confirmed) :
    replays - mismatches > mismatches := by
  have := confirmed_has_required_matches true replays mismatches hr hm h
  simp [confirmationRequired] at this
  omega

/-- An interrupted confirmation stays pending unless already proven flaky, so it
is retried on resume rather than silently confirmed. -/
theorem interrupted_never_confirmed (isTimeout : Bool) (replays observed mismatches : Nat)
    (h : observed < replays) : status isTimeout replays observed mismatches ≠ .confirmed := by
  simp only [status]
  split
  · simp
  · have : observed ≠ replays := by omega
    simp [this]

end FuzzVerify.Oracle
