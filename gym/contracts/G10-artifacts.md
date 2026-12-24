# G10 artifacts: Clean up, optimize and prune

## What is under test

The program after the clean-up, against the commit just before it. The clean-up changes no behaviour: `docs/API.md` stays as it is.

## The command

`cargo build --release --workspace` in both trees. The commit before is named in `docs/progress/cleanup-base.txt`.

## What must hold

- CLEAN-01: `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass; no `todo!`, `dbg!`, `allow(dead_code)` or commented-out code in our crates; a review by someone who did not write the code is in `docs/reviews/`, with each finding fixed or answered.
- CLEAN-02: with 2 models loaded and nobody asking anything, processor time and memory; the `.exe`'s and the page's size; time from launch to the first answer; time to answer a 30-day history. None is worse than before by more than 10%, and each claimed gain in `docs/progress/cleanup.md` is there when measured again.
- CLEAN-03: no unused dependency; no tracked `.bak` file; no doc that names a file, path or setting that is not there. `launcher.py`, `index.html`, `test_dashboard.py` and `start_dashboard.bat` are still there.
- CLEAN-04: G1 to G8 have a counted PASS on this tree.

## A unit

One line above, measured once in each tree under the same load.
