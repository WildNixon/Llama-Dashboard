# Foundry manager: Hiring, research and review, gym checkpoints, directing a block, decisions, the shift journal

Part of the `foundry-manager` skill. Read SKILL.md first; this file holds procedures it points to.

## Hiring

Each employee is one badge, one title, one job, one owner of a set of files.

- **A session** (`--kind session`) for real work: a builder on a block, an independent grader, a reviewer. It shows in the user's sidebar and can be opened and steered.
- **A temp** (`--kind temp`) for a quick read, search or check inside your turn: a subagent. A grader is never a temp: a subagent of yours is not independent of the build.

```
office.py hire --by "<your line>" --name g1-grader --title grader --kind session \
    --job "G1 grader: answer pins, calibrate on the dry run, grade the counted run" --eta 3h \
    --lane G1 --files "gym/prereg/G1.json, gym/lanes/g1_startup.py, gym/contracts/G1-grader-notes.md" \
    --rq --done-when "prereg amendments pinned; the counted run graded with a verdict word"
```

- `--title` is the card the badge is hired on: builder, fixer, grader, reviewer, scout, triager, cleaner, or one the profile adds (`[titles.<name>]`). It sets the role, and the brief prints the card; `references/brief-template.md` has what each allows. `--role` alone hires on the role's own card.
- `hire` refuses (exit 3): an unknown title, a kind the card does not allow (a grader as a temp), a grader with no `--lane`, a second grader for a lane on the shift, `--rq` together with `--seat`, a `--seat` another badge holds, and any hire while the shift has no `crew_max` or is at it.
- `--eta` is how long the job takes: `90m`, `2h`, `1h30m`; a bare number is minutes. (`rq.py --max` takes no bare number: a unit is required.)
- `--rq` says the badge reaches the shared resource through `rq.py run --id <its badge>` (any seat); many badges share the queue. `--seat NAME` is only for a seat of its own outside the queue's seats. A project with no shared resource uses neither: `hire` and `amend` refuse both there (exit 3).
- `hire` and `amend` refuse a `--files` pattern whose folder does not exist (exit 2): check the path. `--force-files` keeps a folder the job will create.
- **Two hires at once:** compare their files, and what each reaches, before the second `hire` (with the project's map of its parts, when `.foundry/rules.md` names one). A part both touch means one job waits or the files are split. A part one touches and the other relies on goes in both briefs, with which job lands first.
- Models: `hire` prints `Model: <id>` into the brief from the profile's `[models]` (the title, then the role) or `[flagged.<title>]`, and a flagged title's trailer rule. `--model ID` names another; against a flagged title's own it needs `--force-model`, on the user's word. The tool sets no session's model: start or switch the session on the one printed (`references/app.md`, "Models").

`hire` prints the badge line and a ready brief. Finish the brief from `references/brief-template.md` (context, what done looks like, what not to touch). Then start the session, the temp or the bench as `references/app.md` says, and record a session with `office.py assign EMP-07 --session <its id>`. Never leave a session badge with no session: it counts toward `crew_max`, and `brief.attention` names it after 15 minutes.

- **A job that grows** is amended, not messaged: `office.py amend EMP-07 --by "<your line>" --add-files "..." --job "..."`, then tell the employee. A wrong file list is replaced with `--set-files`, a wrong resource line with `--rq` or `--seat`.
- **A fix round**, a grader's cross-lane request, a reprinted brief and the known-bugs list: `references/brief-template.md`, "Hiring cases".

## Research and review (every slot)

Each rota slot has a window, worked by new hires of that slot, never by the builder or the grader. The window is `rota.slots[].rr` in the state (`"22:00-23:30"`, the slot's first `slots.review_window_min` minutes). The check holds a slot to it only from `rota.rr_since` on: `board.py rota slots [--rr-min <minutes>]` writes the windows and sets it, once; until then no window is checked.

- **A reviewer** (`--title reviewer`) reads the previous slot's commits (`git log` between the two hand-off entries' trees) against each block's done-when, the contract and the standing rules: bugs, missing tests, a builder touching the grader's files, a claim the diff does not support. It writes `<paths.reviews>/<date>-<slot>.md` and commits only that.
- **A researcher** (`--title scout`) takes the coming blocks' open questions and answers them from primary sources, with links and versions. It writes `<paths.research>/<date>-<slot>-<topic>.md` and commits only that.

Both only read the build. While a counted run is in the queue they work and commit in their own worktree, never in the main checkout, and you merge the reports after it. Hire them as sessions when the user can start them; on a turn a timer or another session's message began, hire them as temps, because the app starts sessions only on the user's words. Their briefs are in `references/brief-template.md`, "Research and review briefs".

When each clocks out, check its report, then file it: `board.py rr --kind review --by "<badge id and name>" --topic "..." --report <path> --commit <sha> --finding "a | b" --action "a | b"` (the next `RR<nnn>`; `--kind research` for the researcher). File it with what it changed: a review finding the builder must fix becomes a `failures` entry and a message to the builder; a research answer that moves the plan edits the block, or becomes a proposal to the founder when it moves a queued shift or the roadmap. The check warns when a slot's window ends with nothing filed. If the window cannot run (no commits to review, nothing open to research), file one entry saying so.

## Gym checkpoints

Every milestone or side-track step a shift works toward gets a checkpoint, set before its code. Follow the gym skill (`skills.gym` in the profile).

1. `board.py checkpoint add --lane G1 --milestone M1 --builder EMP-03 --note "..." --block <n>`, where block n runs the counted run. Name the grader when it is hired: `board.py checkpoint set G1 --grader EMP-04` (the builder is refused).
2. The builder writes the contract `gym/contracts/<lane>-artifacts.md` before any code, and hands it to the grader.
3. Hire the grader as its own session (`--title grader --lane <lane>`). It writes `gym/prereg/<lane>.json` and the lane before any data, pins the contract by sha256, and asks its questions in writing. The builder answers by a dated contract amendment; the grader pins that by a prereg amendment.
4. The dev run that earns the grader's GO is at the tree the counted run will use. A dry grade on the builder's branch misses whatever the main branch gained since. Before that last dev run, the builder merges main into its branch (or you merge the branch into main first, when no freeze holds), and the run's tree hash is the one you will count. If main moves after it (a code merge, not reports or run records), run one more dev run, or the grader says in writing why the change cannot touch the lane.
5. The counted run is the lane's pinned run command from its prereg, flags included (the profile's `measure.counted` plus any environment variable or flag the prereg names, and `--grader`, `--builder` with their signed badge lines where the runner takes them), in the checkpoint block only, after the grader's pins. Ask the grader for that command before you queue it. With a shared resource, queue it as `rq.py run --id <your badge>-counted-<lane> --prio 0 [--all-seats] --max 3h --job "counted <lane>" -- <the command>`. When and how to queue an `--all-seats` run, and what `COUNTED?` on the roster means, are in `references/recovery.md`. With no shared resource: `office.py freeze on --by "<your line>" --why "counted <lane>" --lane <lane> --max 3h`, run the command, commit the records (step 6), then `office.py freeze off --by "<your line>"`. Regressions named in the block run after it, one at a time.
6. When it ends, whoever queued it commits the run's records (`measure.records`; by default `gym/series`, `gym/charts`, `gym/grades`) as the run's own commit, before any merge or map edit touches main. Commit them as the runner wrote them; never edit a record to change its line ends.
7. Mark the milestone done only on PASS: `board.py milestone set M1 --status done` refuses unless the lane's latest counted run says PASS (`--force --words "<the user's own words>"` is the user's override, never yours). The verdict words are PASS, MARGINAL, FAIL, MEASURING, VOID, STARVED and SATURATED (a test pinned at its maximum). MARGINAL, FAIL, VOID or STARVED goes into `failures` with a plan, and the next block or shift deals with it; the check warns while such a lane has no entry. MEASURING and SATURATED are not done either, and the check asks for no entry: the lane runs on, or its grader builds a harder measure.

## Directing (every block)

- **Chase the silent.** `office.py roster`, or the `crew` in `brief`. Chase a STALE employee (silent `limits.stale_min`, default 45 min) or an OVERDUE one (`limits.overdue_min`, default 15 min past its finish) with a message to its session. If it is gone, clock it out (`office.py clock-out --by "<your line>" --id EMP-07 --result lost`) and re-hire.
- **Read the queue before you chase.** An employee whose job waits in the queue or holds a seat is not STALE; the roster shows its place. One whose job only waits is not OVERDUE either. An employee waiting on someone else's job posts `progress --waiting-on <that badge or queue id>` and reads UP while that job holds a seat or waits. Before telling anyone to queue a job again, check the seats' holders: a running job is a hold, not a queue entry. A queued job that is no longer needed leaves with `rq.py leave --id <id>`. One job per badge: the queue refuses a second `run` under an id that waits or holds a seat (exit 3), so an employee with two jobs queues the second after the first ends.
- **Read before you redirect.** Before you tell an employee to hold or undo a step, read its latest progress and branch tip, and name in the message what has already run.
- **Stay in your checkout.** Read another session's worktree with `git show <sha>:<path>` or by absolute path. Never `cd` into it: the `cd` moves this session's working directory, and the next manager command runs in the wrong checkout.
- **A report is not proof.** Check an employee's commits, diff or run folder before you mark a block done. Start from `<office>/handins/<id>.md`: `office.py handin` wrote it from the employee's worktree, with the branch, tip, changed files and each PROBLEM or warning its checks found (files outside the badge, the grader's files changed by another badge, a flagged commit without its trailer, a dirty tree, a git identity written by a test, the profile's hand-in check not run). Run it yourself for an employee who did not: `office.py handin --badge "<its line>" --by "<your line>" --repo <its worktree>` (logged under you, so it does not read as the employee being heard; a report it filed earlier is kept). `office.py runs` lists the run folders the crew posted, by absolute path.
- **Merging** has its own page: `references/merge.md`. Read it before every merge.
- **File every failure report.** Reports nobody filed are in `brief.untriaged` (`R<seq>`). File each as the next `F<nnn>` with a plan, an owner and a status (open / planned / fixed / dropped): `board.py fail --what "..." --lane L --run-id R --verdict V --plan "..." --owner "..." --from R12,R15` (one failure may file several reports). `--status open|planned|fixed|dropped` sets the status; without it an entry with a plan and an owner is `planned`, any other `open`. A lane whose latest run is MARGINAL, FAIL, VOID or STARVED must have an entry. During a counted run or a freeze every `board.py` edit command is held and applied after it, so keep no hand-written held list.
- **Describe a blocked command in words** in your own `fail`, `note` and `rr` text, never by its literal text: a hook that refuses a command reads the whole command line, and would refuse the note too.
- **An intermittent failure** (one nobody can make happen on demand) is not `dropped` after one clean run. It stays `planned` until three clean runs of its lane in a row (then `dropped`, naming those runs, or `fixed` if a cause was found and fixed), or a fix with a test that makes it happen and then passes. A user's own decision to drop it stands. A guard put in front of it (a precheck, a retry, an exclusion) is not a fix: write in its plan what the guard can see and what it cannot.
- **Before you file an instability of a pinned reference** (a golden image, an expected output) or brief a mask for it, compare the outputs through the masks the lane already pins, and name the existing masks in the brief.
- **Notes.** Keep a short note in `state.notes` (`board.py note --by <your badge id> "text"`) for anything the next manager must know that is not a block result.
- **Be heard.** Post your own progress at each block end, merge and filing: `office.py progress --badge "<your line>" --pct <shift %> --note "<block>"`. Only `progress` and `round --by` count as heard: commits, notes and messages to the crew do not. A manager silent past `limits.manager_stale_min` reads STALE and can be relieved.

## Decisions (the user's)

Every question for the user gets a D-number in the decision register, whoever raises it. The register is the founder's; `board.py decide` is its only door, and you never write a decision into the state by hand. A question of yours goes to the G.M. first (`.foundry/rules.md`, "A manager's question goes to the G.M. first"): `board.py decide ask` refuses your badge unless it names an inbox question the G.M. escalated, or one still open while no G.M. is at the desk, or the copy of one of the three exceptions.

| When | Run |
|---|---|
| A question only the user can answer (a cut, a scope change, a risk to accept, a rule widened, spending past what was approved) | First `gm.py inbox ask --from <your badge id> --question "..." --options "a \| b" --recommend "a" --blocks "<the block it holds>"`; it prints the inbox number (`Q<n>`). Then take the next block that does not need the answer. When the G.M. escalates it, the G.M. files the D-number and asks the user (`gm.py inbox escalate` prints its `decide ask`); you see it in `office.py round`, `board.py brief --keys inbox` and `board.py decide list --open`. File it yourself only if the G.M. tells you to, or if `gm.py inbox ask` says no G.M. is at the desk: then run `board.py decide ask --by <your badge id> --from-inbox Q<n> --question "..." --options "a \| b" --recommend "a: why" --needed-before M3 [--brief <path>]` at once, and ask the user as before. A question the G.M. ruled on from a source the user already gave gets no D-number. `--by` is the badge id (`MGR-3`), not the line. One question per number, and one decision per inbox question: a `Q<n>` a decision already names is refused. It prints the D-number (during a counted run the edit is held, and the number it prints is taken only when the held edit is applied) |
| A refusal by a hook or a permission prompt, anything about a key or a secret, or a stop at the usage limit | Straight to the user, with a copy to the inbox. First `gm.py inbox ask --from <your badge id> --question "..."` (with a G.M. at the desk it will answer "Do not ask the user"; for these three, go on to the user anyway), then `board.py decide ask --by <your badge id> --exception hook\|key\|usage --from-inbox Q<n> --question "..."` (one of the three words). The copy must be your own, still open or escalated, and not yet named by a decision |
| The user answers | `board.py decide answer D7 --words "<the user's own words>"`. A timer's prompt, another session's message, a quote relayed by someone else or your own reading of what the user "would want" is never the answer. An answer the user gave in another session counts once the board holds the exact words with where they were said; then any session acts on it. Work that spends money still needs the user's word in the session that runs it, and so does whatever another rule says must be typed in the session itself (a change to the harness's settings or hooks; a manager's start the user's standing word does not cover) |
| The question no longer needs an answer, or the user takes an answer back | `board.py decide withdraw D7 --note "<why>"`; a changed question is asked as a new one |
| Slot start, each round, the hand-off | `board.py decide list --open`: what waits on the user; `office.py round` (or `board.py brief --keys inbox`): your questions still at the G.M.'s desk and those it took to the user |

- Not a decision: anything the roadmap, the profile or the rules file already answers, and anything a scout can find out.
- Before you ask, recommend or record, read what the project already wrote on it: the decision's brief under `paths.decisions`, and `paths.research`.
- Ask the user the open ones together, in the first lines of your reply, each with its number and your recommendation, at the next moment the user is there. No answer is not a yes: a decision that stops the next block goes on the blockers with the user as its owner (`board.py blocker add --what "..." --owner "the user" --needs D7`), and work moves to the next block that does not need it.
- What an answer changes in the roadmap or the queue is the founder's edit: name the D-number in your proposal. What it changes in the current shift is yours; if it changes a gate, edit the road graph (`flow.py graph link D7 M3 --by "<your line>"`, or `unlink`; the `foundry-flow` skill).

## The shift journal

One journal for the whole crew, in the office (`journal.jsonl`; `journal/journal.md` is the page a person opens). It holds how the crew works, not what the build does: a hole in a skill, a tool or a brief; a failure of the process (a rule broken, a slip of your own, a wrong hand-off); an improvement. A failing test or run is `office.py fail`, not a journal entry, and no run outcome or verdict goes into one.

| When | Command |
|---|---|
| You notice something | `journal.py add --by "<your line>" --kind hole\|failure\|improvement --what "..." --fix "<a draft fix>" [--where "office.py hire"]` |
| A hand-in or a message names one the employee did not log | the same with `--from EMP-07` |
| Each block end | `journal.py show --by "<your line>"`: crew log their own entries (`add --badge`), so read what came in |
| You know the fix, or an entry is fixed, covered, left or dropped | `journal.py plan` and `journal.py set`: the table in `references/shifts.md`, "The journal's commands" |

The plan for the user is due an hour before the slot ends (`journal.py due` prints the time; `board.py check` warns from then on). Planning, closing, carrying a lesson to another crew, the five steps of the plan and a fix approved on the spot are in `references/shifts.md`.
