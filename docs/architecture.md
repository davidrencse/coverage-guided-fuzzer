# Architecture

System design notes.

## Module map

- `core` — search loop
- `executor` — spawn backend, cgroup, seccomp
- `feedback`, `mutation`, `scheduler` — search primitives
- `store`, `triage`, `maintenance` — durability and dedup
