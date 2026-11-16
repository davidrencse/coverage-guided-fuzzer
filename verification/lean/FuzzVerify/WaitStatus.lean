/-!
# Terminal wait-status classification

Model of `decode_wait_status` in `src/executor.rs`, after the packet header
(magic, version, run ID, reserved word) has been validated. `status` is the raw
`waitpid` status the trusted launcher reports over the private socket.

Rust ↔ model: `status & 0x7f` is `status % 128`; `(status >> 8) & 255` is
`status / 256 % 256`.

The point of the private channel is that bubblewrap would turn a SIGABRT into
exit code 134. These theorems show the decoder never confuses the two kinds.
-/
namespace FuzzVerify.WaitStatus

inductive Outcome where
  | normal
  | rejected (code : Nat)
  | exit (code : Nat)
  | signal (sig : Nat)
  | sandboxDenied
  | infrastructure
  deriving DecidableEq, Repr

/-- `none` is a rejected (malformed or stopped-child) status. -/
def decode (rejects : List Nat) (status : Nat) : Option Outcome :=
  if status > 0xffff ∨ status % 128 = 127 then none
  else if status % 128 = 0 then
    let code := status / 256 % 256
    if code = 0 then some .normal
    else if 86 ≤ code ∧ code ≤ 88 then some .infrastructure
    else if code ∈ rejects then some (.rejected code)
    else some (.exit code)
  else if status % 128 = 31 then some .sandboxDenied
  else some (.signal (status % 128))

/-- Exit 134 and SIGABRT stay distinct. -/
theorem exit134_ne_sigabrt :
    decode [] (134 * 256) = some (.exit 134) ∧ decode [] 6 = some (.signal 6) := by
  decide

/-- Any normal exit decodes to an exit-kind outcome carrying exactly its code,
never to a signal or a sandbox denial. -/
theorem exited_is_exit_kind (rejects : List Nat) (code : Nat) (h : code < 256) :
    decode rejects (code * 256) =
      if code = 0 then some .normal
      else if 86 ≤ code ∧ code ≤ 88 then some .infrastructure
      else if code ∈ rejects then some (.rejected code)
      else some (.exit code) := by
  have h1 : ¬(code * 256 > 0xffff ∨ code * 256 % 128 = 127) := by omega
  have h2 : code * 256 % 128 = 0 := by omega
  have h3 : code * 256 / 256 % 256 = code := by omega
  unfold decode
  rw [ite_eq_right_of_eq_false _ _ (eq_false h1), ite_eq_left_of_eq_true _ _ (eq_true h2)]
  simp only [h3]

theorem exited_never_signal (rejects : List Nat) (code sig : Nat) (h : code < 256) :
    decode rejects (code * 256) ≠ some (.signal sig) ∧
    decode rejects (code * 256) ≠ some .sandboxDenied := by
  rw [exited_is_exit_kind rejects code h]
  constructor <;> split <;> (try split) <;> (try split) <;> simp

/-- A signal death decodes to that signal, with or without the core-dump bit.
SIGSYS (31), the seccomp trap, is a sandbox denial rather than a target crash. -/
theorem signaled_is_signal (rejects : List Nat) (sig core : Nat)
    (hs : 1 ≤ sig ∧ sig ≤ 126) (hc : core = 0 ∨ core = 128) :
    decode rejects (sig + core) =
      if sig = 31 then some .sandboxDenied else some (.signal sig) := by
  have h1 : ¬(sig + core > 0xffff ∨ (sig + core) % 128 = 127) := by omega
  have h2 : ¬((sig + core) % 128 = 0) := by omega
  have h3 : (sig + core) % 128 = sig := by omega
  unfold decode
  rw [ite_eq_right_of_eq_false _ _ (eq_false h1), ite_eq_right_of_eq_false _ _ (eq_false h2)]
  simp only [h3]

theorem signaled_never_exit (rejects : List Nat) (sig core code : Nat)
    (hs : 1 ≤ sig ∧ sig ≤ 126) (hc : core = 0 ∨ core = 128) :
    decode rejects (sig + core) ≠ some (.exit code) ∧
    decode rejects (sig + core) ≠ some .normal := by
  rw [signaled_is_signal rejects sig core hs hc]
  constructor <;> split <;> simp

/-- Launcher setup codes are infrastructure failures even if a manifest listed
them as rejection codes. (Manifest validation also forbids that.) -/
theorem launcher_codes_are_infrastructure (rejects : List Nat) (code : Nat)
    (h : 86 ≤ code ∧ code ≤ 88) :
    decode rejects (code * 256) = some .infrastructure := by
  rw [exited_is_exit_kind rejects code (by omega)]
  have : code ≠ 0 := by omega
  simp [this, h]

/-- Stopped children (`0x7f` low bits) and out-of-range words are rejected. -/
theorem malformed_rejected (rejects : List Nat) (status : Nat)
    (h : status > 0xffff ∨ status % 128 = 127) : decode rejects status = none := by
  simp [decode, h]

end FuzzVerify.WaitStatus
