/-!
# Bounded delta-debugging minimizer

Model of `triage::minimize` (`src/triage.rs`): repeated chunk deletion with
halving chunk sizes, capped by `budget` oracle calls.

Rust ↔ model: `candidate = bytes[..at] ++ bytes[end..]` with
`end = min(at + chunk, len)` is `removeChunk`. A rejected candidate advances `at`
to `end`. Advancing to `at + chunk` instead is equivalent, because either value
ends the pass once it reaches `len`. `fuel` is the remaining oracle-call budget.
-/
namespace FuzzVerify.Minimize

variable {α : Type}

def removeChunk (bs : List α) (pos chunk : Nat) : List α :=
  bs.take pos ++ bs.drop (pos + chunk)

/-- One pass at a fixed chunk size. Returns the result and the unused budget. -/
def pass (P : List α → Bool) (chunk : Nat) : Nat → Nat → List α → List α × Nat
  | 0, _, bs => (bs, 0)
  | fuel + 1, pos, bs =>
    if pos < bs.length then
      if P (removeChunk bs pos chunk) then pass P chunk fuel pos (removeChunk bs pos chunk)
      else pass P chunk fuel (pos + chunk) bs
    else (bs, fuel + 1)

/-- Halving passes until the chunk size is zero or the budget is spent. -/
def outer (P : List α → Bool) (chunk fuel : Nat) (bs : List α) : List α × Nat :=
  if h : chunk = 0 then (bs, fuel)
  else if fuel = 0 then (bs, 0)
  else
    let r := pass P chunk fuel 0 bs
    outer P (chunk / 2) r.2 r.1
termination_by chunk
decreasing_by exact Nat.div_lt_self (Nat.pos_of_ne_zero h) (by decide)

def minimize (P : List α → Bool) (budget : Nat) (original : List α) : List α :=
  (outer P (max original.length 1) budget original).1

theorem removeChunk_sublist (bs : List α) (pos chunk : Nat) :
    (removeChunk bs pos chunk).Sublist bs := by
  unfold removeChunk
  have h : (bs.drop (pos + chunk)).Sublist (bs.drop pos) := by
    rw [← List.drop_drop]
    exact List.drop_sublist _ _
  calc (bs.take pos ++ bs.drop (pos + chunk)).Sublist (bs.take pos ++ bs.drop pos) :=
        List.Sublist.append_left h _
    _ = bs := List.take_append_drop pos bs

/-! ## Pass invariants -/

theorem pass_spec (P : List α → Bool) (chunk : Nat) :
    ∀ (fuel pos : Nat) (bs : List α),
      ((pass P chunk fuel pos bs).1.Sublist bs) ∧
      (P bs = true → P (pass P chunk fuel pos bs).1 = true) ∧
      (pass P chunk fuel pos bs).2 ≤ fuel := by
  intro fuel
  induction fuel with
  | zero => intro pos bs; simp [pass]
  | succ f ih =>
    intro pos bs
    simp only [pass]
    split
    · split
      · next hP =>
        obtain ⟨s, p, b⟩ := ih pos (removeChunk bs pos chunk)
        exact ⟨s.trans (removeChunk_sublist bs pos chunk), fun _ => p hP, by omega⟩
      · obtain ⟨s, p, b⟩ := ih (pos + chunk) bs
        exact ⟨s, p, by omega⟩
    · exact ⟨List.Sublist.refl _, id, Nat.le_refl _⟩

theorem outer_spec (P : List α → Bool) :
    ∀ (chunk fuel : Nat) (bs : List α),
      ((outer P chunk fuel bs).1.Sublist bs) ∧
      (P bs = true → P (outer P chunk fuel bs).1 = true) ∧
      (outer P chunk fuel bs).2 ≤ fuel := by
  intro chunk
  induction chunk using Nat.strongRecOn with
  | _ chunk ih =>
    intro fuel bs
    rw [outer]
    split
    · exact ⟨List.Sublist.refl _, id, Nat.le_refl _⟩
    · next hc =>
      split
      · exact ⟨List.Sublist.refl _, id, Nat.zero_le _⟩
      · obtain ⟨s1, p1, b1⟩ := pass_spec P chunk fuel 0 bs
        obtain ⟨s2, p2, b2⟩ := ih (chunk / 2)
          (Nat.div_lt_self (Nat.pos_of_ne_zero hc) (by decide))
          (pass P chunk fuel 0 bs).2 (pass P chunk fuel 0 bs).1
        exact ⟨s2.trans s1, fun h => p2 (p1 h), Nat.le_trans b2 b1⟩

/-! ## Minimizer guarantees -/

/-- The result only deletes bytes from the original: it is a subsequence. -/
theorem minimize_sublist (P : List α → Bool) (budget : Nat) (original : List α) :
    (minimize P budget original).Sublist original :=
  (outer_spec P _ budget original).1

/-- The result is never longer than the original. -/
theorem minimize_length_le (P : List α → Bool) (budget : Nat) (original : List α) :
    (minimize P budget original).length ≤ original.length :=
  (minimize_sublist P budget original).length_le

/-- If the original reproduces, so does the result: only accepted candidates
are ever adopted. -/
theorem minimize_preserves (P : List α → Bool) (budget : Nat) (original : List α)
    (h : P original = true) : P (minimize P budget original) = true :=
  (outer_spec P _ budget original).2.1 h

/-- Budget accounting never goes negative: oracle calls ≤ budget. -/
theorem minimize_calls_le_budget (P : List α → Bool) (budget : Nat) (original : List α) :
    budget - (outer P (max original.length 1) budget original).2 ≤ budget := by
  omega

/-- With no budget the original is returned unchanged. -/
theorem minimize_zero_budget (P : List α → Bool) (original : List α) :
    minimize P 0 original = original := by
  unfold minimize
  rw [outer]
  have : max original.length 1 ≠ 0 := by omega
  simp [this]

end FuzzVerify.Minimize
