# Review instructions

Failure in this repo means someone loses or corrupts a note, or the port behaves differently from notes-app without saying why. Either is always Important.

- A claim about behaviour needs a file and a line as evidence.
- If a bug is part of a pattern, say so once, so every case gets fixed.
- When save, undo, merge or file steps change, check that a failed write halfway is rolled back and has a test (`src/disk.rs`, `src/store/file_steps.rs`).
- When a port changes behaviour, check that a parity fixture or a named test covers the difference and its reason.
- When UI code changes, check theme tokens only, Lucide icons only, no shadows or borders, and no control that does nothing.
- Skip `Cargo.lock`, `tests/fixtures/*.json` and anything `scripts/check.sh` already checks (format, clippy, comments, em dashes, suppressed checks).
- Style and naming are a Nit. Report five of those at most.
- On a later round, look only at what changed since your last review and do not reopen findings already answered.
