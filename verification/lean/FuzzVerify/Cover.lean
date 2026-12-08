/-!
# Corpus compaction preserves coverage

Model of `maintenance::select_cover` (`src/maintenance.rs`). The Rust loop picks
the seed with the most uncovered features, with ties going to the smaller input
and then the earlier seed. That choice is abstracted here as any `choose` that
returns a seed with at least one uncovered feature when such a seed exists, and
`none` otherwise. The coverage theorem therefore holds for every tie-breaking
rule, including the Rust one.

`target` is the set of stable features carried by the corpus; `fuel` bounds the
loop (one iteration per feature suffices, because every pick covers at least one).
-/
namespace FuzzVerify.Cover

abbrev Features := List Nat

def greedy (choose : Features → Option Features) :
    Nat → Features → List Features → List Features
  | 0, _, kept => kept
  | fuel + 1, uncovered, kept =>
    match choose uncovered with
    | none => kept
    | some s => greedy choose fuel (uncovered.filter fun f => decide (f ∉ s)) (s :: kept)

/-- What the Rust argmax guarantees about its pick. -/
structure ChooseSpec (seeds : List Features) (choose : Features → Option Features) : Prop where
  some_spec : ∀ u s, choose u = some s → s ∈ seeds ∧ ∃ f ∈ s, f ∈ u
  none_spec : ∀ u, choose u = none → ∀ s ∈ seeds, ∀ f ∈ s, f ∉ u

theorem filter_length_lt {β : Type} (l : List β) (p : β → Bool) (x : β)
    (hx : x ∈ l) (hp : p x = false) : (l.filter p).length < l.length := by
  induction l with
  | nil => simp at hx
  | cons y t ih =>
    have hle : (t.filter p).length ≤ t.length := List.length_filter_le p t
    simp only [List.mem_cons] at hx
    rcases hx with rfl | hx
    · rw [List.filter_cons, ite_eq_right_of_eq_false _ _ (by simp [hp])]; simp; omega
    · have := ih hx
      rw [List.filter_cons]
      split
      · simp only [List.length_cons]; omega
      · simp only [List.length_cons]; omega

theorem greedy_covers (seeds : List Features) (choose : Features → Option Features)
    (spec : ChooseSpec seeds choose) :
    ∀ (fuel : Nat) (uncovered : Features) (kept : List Features),
      (∀ f ∈ uncovered, ∃ s ∈ seeds, f ∈ s) →
      uncovered.length ≤ fuel →
      ∀ f, (f ∈ uncovered ∨ ∃ s ∈ kept, f ∈ s) →
        ∃ s ∈ greedy choose fuel uncovered kept, f ∈ s := by
  intro fuel
  induction fuel with
  | zero =>
    intro uncovered kept _ hlen f hf
    have : uncovered = [] := List.eq_nil_of_length_eq_zero (by omega)
    subst this
    simpa [greedy] using hf
  | succ n ih =>
    intro uncovered kept hcov hlen f hf
    simp only [greedy]
    split
    · next hnone =>
      rcases hf with hf | hf
      · obtain ⟨s, hs, hfs⟩ := hcov f hf
        exact absurd hf (spec.none_spec _ hnone s hs f hfs)
      · exact hf
    · next s hsome =>
      obtain ⟨_, f0, hf0s, hf0u⟩ := spec.some_spec _ _ hsome
      have hlt := filter_length_lt uncovered (fun f => decide (f ∉ s)) f0 hf0u (by simp [hf0s])
      apply ih
      · intro g hg
        simp only [List.mem_filter] at hg
        exact hcov g hg.1
      · omega
      · by_cases hfs : f ∈ s
        · exact Or.inr ⟨s, List.mem_cons_self .., hfs⟩
        · rcases hf with hf | ⟨t, ht, hft⟩
          · exact Or.inl (by simp [List.mem_filter, hf, hfs])
          · exact Or.inr ⟨t, List.mem_cons_of_mem _ ht, hft⟩

/-- Every pick is a corpus seed, so compaction only ever removes seeds. -/
theorem greedy_subset (seeds : List Features) (choose : Features → Option Features)
    (spec : ChooseSpec seeds choose) :
    ∀ (fuel : Nat) (uncovered : Features) (kept : List Features),
      (∀ s ∈ kept, s ∈ seeds) → ∀ s ∈ greedy choose fuel uncovered kept, s ∈ seeds := by
  intro fuel
  induction fuel with
  | zero => intro _ kept hk; simpa [greedy] using hk
  | succ n ih =>
    intro uncovered kept hk
    simp only [greedy]
    split
    · exact hk
    · next s hsome =>
      apply ih
      intro t ht
      rcases List.mem_cons.mp ht with rfl | ht
      · exact (spec.some_spec _ _ hsome).1
      · exact hk t ht

/-- **Compaction keeps every stable feature.** Starting from all stable features
the corpus carries, with no seed kept yet, every one of them is covered by some
kept seed. -/
theorem compaction_preserves_coverage (seeds : List Features) (target : Features)
    (choose : Features → Option Features) (spec : ChooseSpec seeds choose)
    (hcov : ∀ f ∈ target, ∃ s ∈ seeds, f ∈ s) :
    (∀ f ∈ target, ∃ s ∈ greedy choose target.length target [], f ∈ s) ∧
    (∀ s ∈ greedy choose target.length target [], s ∈ seeds) :=
  ⟨fun f hf => greedy_covers seeds choose spec _ target [] hcov (Nat.le_refl _) f (Or.inl hf),
   greedy_subset seeds choose spec _ target [] (by simp)⟩

end FuzzVerify.Cover
