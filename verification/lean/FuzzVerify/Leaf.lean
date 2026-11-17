/-!
# Abandoned execution-cgroup detection

Model of `leaf_is_abandoned` (`src/executor.rs`) over parsed leaf owners. A leaf
records its supervisor's PID and, for current leaves, the supervisor's process
start time. `alive pid` is the start time of the live process with that PID, or
`none` if there is no such process.

The safety property: a leaf whose supervisor is still running is never reaped,
even when other supervisors share the root or PIDs are reused.
-/
namespace FuzzVerify.Leaf

/-- `none`: a directory name the engine did not create. -/
def abandoned (owner : Option (Nat × Option Nat)) (alive : Nat → Option Nat) : Bool :=
  match owner with
  | none => false
  | some (pid, some start) => alive pid != some start
  | some (pid, none) => (alive pid).isNone

/-- **Safety.** A leaf created by a supervisor that is still alive (same PID and
same start time) is never reaped. -/
theorem live_owner_never_reaped (pid start : Nat) (alive : Nat → Option Nat)
    (h : alive pid = some start) : abandoned (some (pid, some start)) alive = false := by
  simp [abandoned, h]

/-- Directories not named by the engine are never reaped. -/
theorem foreign_never_reaped (alive : Nat → Option Nat) : abandoned none alive = false := rfl

/-- **PID reuse.** If the PID now belongs to a different, later process, the
original supervisor is gone and its leaf is reaped. -/
theorem reused_pid_reaped (pid start other : Nat) (alive : Nat → Option Nat)
    (h : alive pid = some other) (hne : other ≠ start) :
    abandoned (some (pid, some start)) alive = true := by
  simp [abandoned, h, hne]

theorem dead_owner_reaped (pid start : Nat) (alive : Nat → Option Nat)
    (h : alive pid = none) : abandoned (some (pid, some start)) alive = true := by
  simp [abandoned, h]

/-- Legacy leaves (no start time) are conservative: any live process with that
PID keeps them, so a live legacy supervisor is never reaped either. -/
theorem legacy_live_never_reaped (pid : Nat) (alive : Nat → Option Nat)
    (h : (alive pid).isSome) : abandoned (some (pid, none)) alive = false := by
  cases hp : alive pid <;> simp_all [abandoned]

/-- Two supervisors sharing one root never reap each other while both are alive. -/
theorem concurrent_supervisors_safe (p1 s1 p2 s2 : Nat) (alive : Nat → Option Nat)
    (h1 : alive p1 = some s1) (h2 : alive p2 = some s2) :
    abandoned (some (p1, some s1)) alive = false ∧ abandoned (some (p2, some s2)) alive = false :=
  ⟨live_owner_never_reaped p1 s1 alive h1, live_owner_never_reaped p2 s2 alive h2⟩

end FuzzVerify.Leaf
