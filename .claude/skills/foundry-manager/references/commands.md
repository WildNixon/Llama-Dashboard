# Foundry manager: The slot commands: start, block-end and shift-change, step by step

Part of the `foundry-manager` skill. Read SKILL.md first; this file holds procedures it points to.

## /foundry-manager start (clock in for a slot)

Two habits from the first command on, all slot long:

- Never test for Python: the profile names it (`commands.python`). Write a script to a file first, then run it by its path. A stray probe that feeds the interpreter from standard input gets the whole command refused when the hook sees it, and is still forbidden when the hook does not.
- Work in another folder only inside a subshell, `(cd <folder> && ...)`, or with `git -C <folder>`: a bare `cd`, even in a background command, moves the whole session. Read a check's result before you write the commit that names it, never in the same command.

1. `office.py roster`. If another manager is on the clock and UP, stop: tell the user who it is and ask before relieving it (`appoint --relieve`), unless the user's own words already said to relieve it. Then ask the outgoing manager for its hand-off (`references/recovery.md`, "A change of manager"). There is one manager. UP is a punch inside the profile's `limits.manager_stale_min` (default 2 h), not a running session. If the roster shows a counted run, a freeze, a hold far past its limit or a crew silent all at once, read `references/recovery.md` first.
2. `office.py appoint --name <a short name for this session> --session <this session's id>`. The id comes from the app's `get_session` with `"self"` (`references/app.md`, "Your own session id"). Then `office.py clock-in --badge "<the line it printed>"`. Keep the line: it is your `--by` for every manager command. Send each employee that `appoint` lists one message naming you as the manager. Then the timers (`references/app.md`, "Timers"): `office.py timers show` prints the list (`timers init --by "<your line>"` writes it when there is none); create only what it has and this session lacks.
3. `board.py brief`. Fix every warning before work starts: a stale state, a dirty tree, a missed hand-off, crew left STALE by the last slot, failure reports nobody filed.
4. The journal: `journal.py show --by "<your line>"` lists what the last slot left live, and `journal.py due` prints when this slot's plan is due. Make a one-shot timer for that time. The decisions: `board.py decide list --open` shows what waits on the user.
5. Read the slot: `brief.slot` and its `rota` entry. If today's entry for this slot is missing, write it: `board.py rota set --date <YYYY-MM-DD> --slot <slot> --shift <shift id> --manager <your badge id>`. A slot runs the current shift; an unfinished shift carries over into the next slot, and is promoted only when every block is done or skipped. If the user set your hours across a slot boundary, or named another manager for the next slot, see `references/shifts.md`.
6. Read the newest log entry, Now, the notes and the blockers: they are the hand-off. Walk the map's checklist (`board.py check` prints it; `board.py checklist done <n>` ticks a line). Ask about heavy work before any, unless `shift.heavy_ok`.
7. **The flow check** (under a minute). `flow.py selftest` and `plan_flow.py selftest`: each ends in 0 problems, or the problem is fixed, filed, or in a proposal for the founder. Run `flow.py build` and read its findings only when a milestone, a decision or the roadmap changed since the last hand-off, or before you re-order work. The road graph holds the roadmap's milestones; for work that is not one, read `gm.py pulse` and `board.py queue list`.
8. Plan the crew for the next blocks, within `shift.crew_max` (the headcount the user set for this shift; `office.py hire` refuses past it, and refuses every hire while the shift names none; it and `heavy_ok` change only with the user's words: `board.py shift set --crew-max <n> --by <your badge id> --words "<their words>"`). Then hire, and hire the slot's research and review for its window. Count the idle bench sessions; when fewer than three are left, ask the user to open more (`references/app.md`, "Bench sessions").

## /foundry-manager block-end

1. Set the block's `status` (done / partial / skipped): `board.py block <n> done --note "..."`. Then the log entry, dated from the clock: `board.py log add --by <your badge id> --title "..." --done "a | b" --not-done "a | b" --verdicts "G1 PASS | G2 FAIL" --commits a,b --next "..." --crew "EMP-03 m1-builder (builder): done, 3.2 h"`.
2. `board.py now --headline "..." --position "..." --tree auto` (`auto`: the last commit that is not only reports, notes or a run's records), and `board.py milestone set` or `checkpoint set` for a status that moved. A larger edit (a phase's status) goes in a script that loads the state and saves it with `board.write_state(state)` (`references/state-schema.md`), never a plain `open(p, "w")`.
3. `board.py check`. No warning may be left unexplained.
4. Commit the state file and the map with the block's last commit. Then `board.py build` and `git checkout -- <the map>`, so the tree stays clean.
5. `journal.py show --by "<your line>"`, and post your progress.

## /foundry-manager shift-change (end of a slot)

Read `references/shifts.md` and follow "The hand-off, outgoing manager" there. The order, so no step is lost:

1. `journal.py due`: the journal reads APPROVED, or READY with the plan waiting for the user. If it reads DUE, plan the open entries and run `ready` first; `end-shift` prints a NOTE while it is not approved.
2. `office.py end-shift --by "<your line>" --out <scratchpad>/crew.json`: it clocks out the temps that are gone, lists who carries over, and writes the `crew` list for the log entry.
3. `office.py handoff --by "<your line>"` writes the next manager's brief and prints its path; fill its hand-written parts. Run step 5's checks now, so their result can go in the entry. Then the hand-off log entry (`board.py log add ... --crew-file <scratchpad>/crew.json`, with an honest `--next` and the flow check's result) and the next slot's `board.py rota set`.
4. If every block of the shift is done or skipped: `board.py promote`, then `board.py shift set --when "..." --by <your badge id>` and `board.py now`. Its `crew_max`, `heavy_ok` and `milestone` come with it. You promote the queue's first entry as the founder wrote it; you do not rewrite it.
5. The flow check, as at `start` step 7: run before step 3 so the entry there carries the result ("flow: 0 problems", or each problem and its owner). `end-shift` runs both selftests and the project's own read-only checks (the profile's `commands.end_shift`) again and prints a NOTE for each with a problem: fix or redraw what is behind, but not while a counted run is queued or running or a freeze is on; then name it in the hand-off. A problem line is fixed (a graph edit that is yours), filed, or put in your proposal for the founder.
6. Check, commit as at a block end, then `office.py clock-out --badge "<your line>" --result handed-off`.
7. The next manager ("The next manager" in `references/shifts.md`), then delete this session's slot-start, hand-off and round timers, so they do not fire on the next manager's slot.

This session continues as the next manager only when the rota or the user says so. A counted run or another background job this session started keeps running in it: name it in the hand-off, keep the session open, and send its result to the new manager.
