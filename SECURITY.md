# Security policy

## Scope

`fuzz` executes untrusted native programs on purpose. Its security goal is to stop a target from:

- reading host files outside its read-only mounts,
- using the network or escaping its namespaces,
- exceeding its memory, process or CPU limits,
- surviving its execution,
- forging the terminal status or campaign records the supervisor trusts.

The threat model, the isolation profiles and the residual risks are in [docs/sandbox.md](docs/sandbox.md).

Only the `namespace` profile with a delegated cgroup is an isolation boundary. The `process` profile is a convenience for trusted fixtures and provides **no** filesystem or network isolation.

Out of scope:

- kernel, bubblewrap and toolchain vulnerabilities;
- side channels;
- malicious build steps (`fuzz build` runs the compiler outside the sandbox);
- secrets stored under the shared read-only `/usr`.

Use a dedicated VM for high-risk targets.

## Status

This is a pre-1.0 release. It has **not** had an independent security assessment.

## Reporting a vulnerability

Report privately through GitHub's **Security → Report a vulnerability** on this repository. Do not open a public issue. Include the engine commit, kernel version, manifest, and a minimal reproducing target if possible. You can expect an acknowledgement within 7 days.
