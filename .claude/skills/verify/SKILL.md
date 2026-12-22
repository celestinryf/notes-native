---
name: verify
description: Check a change by running notes-native for real on a fresh Linux clone, the way CI and the owner would. Use before opening or updating a pull request, and whenever a change touches behaviour or the window.
---

# Verify a notes-native change

Works on a fresh Ubuntu clone with no screen and test data only.

## Set up once per machine

```
sudo apt-get update
sudo apt-get install -y gcc g++ clang libfontconfig-dev libwayland-dev libxkbcommon-x11-dev libx11-xcb-dev libssl-dev libzstd-dev libasound2-dev vulkan-validationlayers libvulkan1 mesa-vulkan-drivers jq
rustup toolchain install
```

The first build compiles GPUI and takes a while. Later runs reuse `target/`.

## Run the gate

```
scripts/check.sh > /tmp/check.log 2>&1; echo "exit $?"; tail -n 60 /tmp/check.log
```

It runs, in order: the house rules (`tools/house-rules`), `cargo fmt --check`, clippy with `-D warnings`, the whole test suite (scenes included on Linux), and the Node tests. Exit 0 is the only pass. Read the log tail rather than piping cargo through `grep`, which hides a refused lock file.

`scripts/check.sh` compares against `origin/main`. Set `HOUSE_RULES_BASE` to compare against another ref.

## Look at what changed

- Logic in `crates/notes-core`: name the tests that cover the change, then break the change on purpose once (skip an undo, reorder a save) and confirm a test fails. Put the mutant and the failing test name in the PR.
- Anything a person sees in `crates/notes-app`: open every PNG the scenes test wrote to `target/scenes/` and compare each with its reference in celestinryf/tickets under `designs/`. List every visible difference and why.
- The recycle bin test needs root on Linux, as CI runs it:

  ```
  sudo "$(cargo test -p notes-core --test recycle_bin --locked --no-run --message-format=json | jq -r 'select(.executable != null) | .executable')"
  ```

## Try one thing that should fail

Feed the changed code one bad input (a missing file, a write that fails halfway through the `Disk` trait, an empty library) and show that it fails the way the code says it should.

## Report

Paste the real tail of each command with its exit code. Name what you could not run, which is always the Windows and macOS jobs from Linux.
