# Rotation: retiring spent sessions and keeping seats filled

Read this at every block end, whenever a hand-in comes back, and whenever a seat is empty while a block waits.

Why it matters: every turn of a session pays for its whole conversation, so a session that has finished its job is the dearest one to give another job to; and a seat held by a finished session is a seat no one works in. Rotation is three moves: retire what is spent, keep fresh seats waiting, and hand the next job to a fresh one.

## When a session is spent

All of these, checked by you and not taken from its message:

- Its badge is clocked out, or the job on the badge is done and you clock it out.
- Its hand-in is filed (`<office>/handins/<badge id>.md`) and you have read it.
- Its branch is merged, or is named with its tip in the hand-off for whoever takes it up.
- `git -C <its worktree> status --short` is empty. Archiving removes the session's worktree by default: commits stay on the branch, but files that were never committed are gone.
- It started no background job that is still running, holds no counted run in the queue, and no freeze is on for it (`app.md`, "A background job belongs to its session").
- It waits on no answer: no question of its own at the desk, no card of its own waiting for the user, no approval the user was asked to type in it.

A session can also be spent before its job is done. `get_usage` with its session id shows how full its context is while its process is running; an idle, starting or archived session reads as unavailable. So also ask in the brief for progress notes that say it (`my context N%`), and failing both go by its count of rounds or its age. Past about two thirds, or after a long run of rounds, have it finish the part in hand, hand in by file, and clock out; the rest of the job goes to a fresh hire with a brief written from the hand-in. Do not wait for it to be compacted: a compacted session carries on with a summary of its rules, not the rules.

## Never retired

- The session running a counted run, a sweep or any background job, and any session while a freeze is on.
- The founder's, the G.M.'s and the manager's own sessions. A manager is relieved (`shifts.md`), not archived by its successor until its timers are deleted and its jobs have ended.
- A session with uncommitted work, or a branch nobody has named in a hand-off. Never discard work to make a session spent.
- A session the user opened for themself. You retire what a manager hired, and benches by their title.
- Nothing is ever deleted: not a session, not a worktree, not a branch. Archiving can be undone; deleting cannot.

## Retiring one

Archiving a session needs the user's own word: their agreement for that session, or a standing word of theirs that covers it. Ask for the standing word once, as a decision ("may the manager archive a finished session it hired, or a bench, once the six checks pass, without asking each time?"), and write the answer in `.foundry/rules.md` with its D-number. It covers only sessions a manager hired and benches, after the six checks, and nothing on the "Never retired" list; it is not a word to start a session. Quote it in the record of step 2. A peer's message or a timer is not that word. Without it, do steps 1 to 3 and ask.

1. `office.py roster`, and the checks above, one by one.
2. Record it first: in the state file's notes and the hand-off entry, the badge, the session id, the branch and its tip, and the worktree. That line is how the session is found again.
3. Retitle it: `set_session_title <id> "Retired <badge id>: <job> (<date>)"`.
4. Archive it with the app's `archive_session`. Several can go in one response. The first call is refused with "a hook changed this call's input", and the refusal quotes the input with a `session` label added: send it once more with exactly that input, the `session` field included, and it archives. A second refusal is final. So is the app's own refusal of a session that is working, pinned or open on the user's screen: that session is on HOLD, not something to get around. For either, the refusal is the user's to answer (`app.md`, "Refusals"): retitle the session `Retired <badge id> (please archive)`, ask the user once for all such sessions together, and go on.
5. A retired bench leaves the pool. Do not ask the user to `/clear` it: a fresh bench takes its place (below).

## Keeping fresh seats

- The pool is three or four benches that have never held a job, or were cleared (`app.md`, "Bench sessions"); ask the user for more when a plan needs them. Count them at every block end against what the next block needs (`office.py hire` for each planned job, counted before you send anything). `office.py rotate` counts a cleared bench only once you have posted its `BENCH-READY` line in a progress note (`app.md`, "Re-badge", step 3).
- When the pool is short, ask the user once, with the number: "Please open <n> new sessions titled `Bench <n> (waits for a badge)` and type `/foundry-bench` in each." One ask for the whole block, never one per job. A fresh session needs no `/clear`, so retiring a spent bench and opening a fresh one replaces the clear.
- A session you start yourself is allowed only on the user's typed words for this shift's crew, on a turn the user began (`app.md`, "Sessions"). On a turn a timer or another session began you may only propose the card. Over Remote Control the app starts none: there, only benches and temps take work.
- A temp needs no seat from the pool. Use one when the job needs nothing typed by the user and does not wait on the shared resource.

## Handing the next job on

- The new hire gets a new badge and a brief written from files: the block, the hand-in of whoever went before, the branch and its tip. Never a forwarded conversation, and never the old badge.
- A grader's or reviewer's successor is held to the same rule as the first: it has not seen the builder's code or conversation.
- Rotation never raises `crew_max`, and the usage freeze still stops new hires. Retiring is allowed at any time, at any usage.

## What to tell the G.M.

After each block end, one line: how many retired, how many seats are fresh, how many the next block needs, and what you asked the user for. An empty seat beside a waiting block is the first thing the G.M. looks for.
