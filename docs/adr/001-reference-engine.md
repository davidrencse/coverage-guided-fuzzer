# ADR 001 — One fresh process per input

Status: accepted

The engine executes every candidate input in a fresh process, with no state
carried between runs, before introducing any forkserver optimization.
