# The employee brief

`office.py hire` prints the badge line and the brief's skeleton: the badge, the line that says to load the `foundry-employee` skill first, the clock-in command with the interpreter and tool paths resolved, the job, done-when, the title's card ("Your card (title)"), the `Model:` line and a flagged title's trailer rule when the profile has them, the lane, the files with the push rule, how it reaches the shared resource, the estimate, the Tests line, the known tooling bugs and the report commands. A session starts knowing only its brief, so add what it needs above that skeleton, in your own words. Never write "based on the findings": say what the findings are.

## Titles

A title is a card of rules, not a rank. It says what an employee does, what it may write, whether it must be independent of the build, and what it hands in. There is no seniority, and no employee directs another. Hire by the card: `office.py hire --title <title>`. The card sets the badge's role, the roster shows both (`fixer (builder)`), and the brief prints the card as "Your card (title)", so you do not paste it.

| `--title` | Role | Hired as | Does | May write | Independent of the build | Hands in |
|---|---|---|---|---|---|---|
| `builder` | builder | Session or temp | Builds what the job names, with the tests that show it works | The files its badge owns, in its own worktree or on its own branch | No | Its commits, the tests it ran with their results, a report through `handin` |
| `fixer` | builder | Session or temp | Fixes one filed failure: reproduces it, fixes the cause, shows the test that now passes | As a builder | No | Its commits, the failure's id, the test that failed before and passes now |
| `grader` | grader | Session only | Grades one lane: writes the lane's measure before the run, reads the verdict the grader's code prints | Only the measure's files (`measure.grader_owned`) | Yes | The pinned measure and the verdict word, quoted from the grader's output |
| `reviewer` | reviewer | Session or temp | Reads a change or a plan it had no part in; GO or NO-GO, findings ranked by severity | Its review file only (under `paths.reviews`) | Yes | The review file: each finding with its file and line |
| `scout` | scout | Temp or session | Reads and reports: research, a survey, a question answered with its sources | Its report file (under `paths.research`), and the one plan file its brief names when it is asked to write a plan chart | No | The report file |
| `triager` | scout | Temp or session | Sorts failure reports: reproduces each, names the cause or the next check, drafts its failure entry | Its report file only (under `paths.research`) | No | One entry per report: its id, the cause, an owner and a plan |
| `cleaner` | scout | Temp or session | Cleans up at a shift's end: merged worktrees and branches, leftovers on the shared resource | Nothing in the tree; it removes only what its brief lists | No | What it removed and what it left, each with the reason |

- **What the tool enforces.**
  - `hire` refuses (exit 3) a title it does not know, a title whose profile card is broken, a `--role` that is not the title's, and a kind the card does not allow. A grader is a session and names its `--lane`; one grader a lane on a shift.
  - `assign` refuses a grader's badge to a session that built that lane (`assign --dry-run` says so first).
  - `handin` makes it a PROBLEM when a badge changes a file outside its `--files`, when any badge that is not a grader's changes a path under `measure.grader_owned`, and when a badge that is neither a grader's nor the manager's changes a run's records (`measure.records`), whatever its `--files` say. For the last two and the road graph it reads the branch's tree against the base as well as each commit.
- **What stays yours to say in the brief.** The card's "may write" and "independent" lines are rules for the employee beyond those checks: nothing stops a reviewer from opening a file, or a scout from using the shared resource. So the brief still says how the hire reaches the shared resource (`--rq`, or "no, unless the brief names one short job"), what a grader never opens (the builder's code), and when a reviewer or a scout is a temp (on a timer turn, when the app starts no session). A cleaner works between the seat owners' steps, after asking each what its running job reads. A size trim (a builder asked to take lines off a folder) gets its target from a scout's count of what can be folded outside the tests that guard a hard rule, never a round figure; if the scout finds too little, the limit goes to the user instead.
- **A step sheet for the user carries its commit.** Whoever writes one (usually a scout) puts the commit it was checked at on its first line, and checks every file:line it cites against the current tip. It never reuses an older sheet's cites: they go stale silently.
- **`--role` alone** (`builder`, `grader`, `reviewer`, `scout`) hires on that role's own card. Give `--title`, so the roster and the brief say what the job is.
- **Model tiers.** The profile's `[models]` table maps a title or a role to a model (the title is looked up first); empty means the session's own. `hire` prints it (`model: <id> ...` after the hire line, `Model: <id>` in the brief). `hire --model ID` names another for this hire and keeps it on the roster. You still start or switch the session on it (`app.md`, "Models"): the tool sets no session's model.
- **A flagged title** (a `[flagged.<title>]` table in the profile, for example a security fixer): it runs on the model that table names, every commit ends with the table's trailer, and its commits get an in-depth review by the next slot's reviewer. `hire` prints all of it into the brief, refuses a `--model` other than the table's unless `--force-model` is given (only on the user's word), and `handin` makes a commit of that badge without the trailer line a PROBLEM. A commit built on another model names that model instead.
- **Verdict words.** A grader hands in one of PASS, MARGINAL, FAIL, MEASURING, VOID, STARVED, SATURATED (a test pinned at its maximum). The runner and `board.py` know no other word. `office.py fail --verdict` takes any text, so write the word as the grade file has it.
- **A project's own title** is a card in the profile, `[titles.<name>]` with `like = "<a built-in card>"` and any of `role`, `kinds`, `does`, `may_write`, `hands_in`, `independent`; the founder writes it (the `foundry-founder` skill, `references/profile.md`). `hire --title <name>` then takes it. Ask for one only when its rules differ from every card above.
- **A bench** is not a title (`app.md`, "Bench sessions").

## Hiring cases

- **A fix round on a reviewed branch** goes to its builder's own session under a new badge: `hire`, then `assign` the old session. The brief names the review report and the branch to keep. The old badge stays closed.
- **Follow-up work on a closed badge is a new hire.** A clocked-out badge is not amended and a closed temp is not resumed for new work: `amend` and `clock-in` refuse both. Hire again and send the new brief.
- **Before you send a badge, check it can finish.** Its files cover every path the done-when and the hand-off name, the tests that pin how those files behave now, and every file a tool-written list in the done-when reads; what cannot be reached is split off or said to be out of scope. A value or function the brief tells the hire to use can be reached from those files: one that is private to a file the brief forbids cannot.
- **Before a hire from an older queue entry**, check each done-when line against the tip (`git log` on the named files, `paths.handoff` for a note on the same block) and tell the G.M. what is already built.
- **A fix hire starts from a trace.** Follow each finding from where it is raised to everything that reads it or decides on it (search for the refusal's text; for a stop, up to what handles it; for a record, every reader), and put each of those files on the badge.
- **The printed brief is pasted whole**, with your context below it. Your own words never contradict it on the branch, where to commit or how to file a failure. The one exception is a temp that only reads: for it you may replace the printed worktree and hand-in lines with your own; every safety rule in the brief stays as printed.
- **Building on another badge's branch:** tell the hire to cut a new branch from that branch's tip sha. A branch open in another worktree cannot be checked out twice.
- **A read allowed only once** is saved whole to a scratch file first and read from there, never piped through a cut.
- **The badge line is pasted whole.** Copy the line `hire` or `brief` printed, with its ISSUED and SIG parts; never retype it. A hand-typed line is refused at clock-in.
- **A session is assigned before its badge is sent.** For `--kind session`: `hire`, then `office.py assign <id> --session <its id>`, and only when `assign` has answered do you send the badge line. A session holds one badge at a time: one that still holds a badge gets its next job after it clocks out, and `assign` refuses it until then.
- **The size room is measured at the hire, not remembered.** Before each hire that will add code or tests, run `gm.py size` (where `.foundry/gm.toml` sets sizes) on the brief's base sha, and put those figures and the room left under each `most` into the brief. Builders working at the same time split the room between them in their briefs, and you measure again after each merge. Give each builder's share as a field, `hire --limit src=N,tests=M` (the area names `gm.py size` prints), not as prose: the brief prints it, and `handin` counts the branch's net lines in each area and reports a PROBLEM more than 20 past it.
- **Leave room for full checks.** Know how long the project's full check takes (write it in `.foundry/rules.md`). Give a builder's `--eta` room for every full run it needs, and tell it to run a long one in the background with a time limit above that figure. A builder that changes a function's call shape searches the tests for places that stub that function before its first full.
- **A new lane needs room under the gym's most.** Before hiring a grader for a new lane, read the gym line of `gm.py size`. A real lane can take several hundred lines; if the room left is less than the lane is likely to need, take the limit to the user before the hire, not after a check goes red.
- **A grader's cross-lane request** (a builder must amend another lane's contract or harness) widens that builder's badge in the same step: `office.py amend <builder id> --by "<your line>" --add-files <those files>`, then tell the builder.
- **A reprint.** `office.py brief EMP-07 --by "<your line>"` reprints the badge line and the brief from the roster, for a bench re-badge or a refused session start; `amend` ends by printing it. `office.py me --badge "<its line>"` is the employee's own copy, for a session that was cleared.
- **Known tooling bugs** and their workarounds go in `state.tooling_known` (one line each); `hire` prints them into every brief. Remove a line when its fix is merged.
- **A numbered decision record** (an ADR): hire with `--adr` (item 1 below). The brief then names its file, `<paths.decisions>/<NNNN>-<topic>.md`. An ADR is a design record a builder or scout writes; it is not a D-number: the user's decisions are `board.py decide`'s, and their briefs lie in the same folder as `D<n>-<topic>.md`.

## What to add

1. **One paragraph of context.** The shift and its milestone, the block this job belongs to, and what exists already (commits, contracts, run ids). Name the files and docs to read first, and the sections of `.foundry/rules.md` the job needs. For each failure or defect you assign, name the branch or commit it lives on, and check it exists there (a defect on an unmerged branch is not on the main branch).
   - A job on a milestone names its road-graph node (`flow.py graph show M1`), so the employee reads the same links. A job on a step of a plan names the plan and the step.
   - When `.foundry/rules.md` names a map of the project's parts, the brief gives the command that reads it for the badge's own files, not a pasted answer: the employee's worktree answers for its own commit.
   - A job that writes a numbered decision record is hired with `--adr`: the office reserves its number from one counter and prints it in the brief. Never write "the next free number on your branch"; drafts cite each other by file name, not number.
2. **What done looks like.** It must be checkable and cover the whole job: a commit with these files, a test green, a prereg amendment pinned, a run graded with a verdict word. Repeat it in `--done-when` so the map's tile shows it.
   - A job that ends in a dev run says where the run folder lands and puts `office.py progress --run <that folder>` in its done-when, so `office.py runs` lists it for the grader.
   - A done-when for a High finding names the code and its check on the running product ("the sender built, and the count of sends is above 0 in a started build"), never a document. "An amendment describing the fix" lets a High fix land as prose. A design-only step is its own block, with its own done-when, ahead of the block that builds it.
   - A job that pins a reference (an expected colour, a crop, a region, an expected output) maps it first: where it sits, and that it holds across the states the product can be in. The reference goes in with that map, and the grader's prereg asks for it. A reference taken without the map can measure a state (what happened to have focus), not the thing.
   - Name a list, function or variable by its file and its enclosing function ("`bad` in `selftest()` of `tools/check.py`"), never by a bare name. Search for the name first: one name can mean two things in one file.
   - Name every input file by its path, never by what it does ("the allow-list"). Check the path exists and holds what you say before you send the brief.
   - A job whose tool writes a checked-in file (a generated page) owns that file's path too, so the tool and its output land together.
   - A job whose tool runs only on the shared resource gets a short queue slot (`--rq`), or its brief says its first real run is a later queued job. Never leave a builder to find out that its checks cannot run where it works.
3. **What not to touch.** The files other employees own, the state file and the map, the founder's files (the roadmap, the profile, the rules file), the road graph, other seats. A grader also gets the builder's code ("never opened").
4. **Where it works.** Its worktree (or "the main checkout: touch only your files, commit nothing outside them, switch no branch"), and how it reaches the shared resource (`rq.py run --id <its badge>`).
   - The branch is the one line `office.py hire` prints. A session in its own worktree works on the branch it starts on (a new one at the main branch's tip, or a fix round's branch kept as it is) and reports its name. A temp or bench cuts `claude/<job>` from the main branch or from the sha you name. Never add a second branch instruction beside that line; name the sha or branch the line refers to. The brief and the start message name the branch once, and the same one.
   - If a counted run is or may be queued during the job: "commit only in your worktree; nothing in the main checkout while a counted run is queued or running or a freeze is on (`office.py me` says FREEZE)".
   - If it will wait on another badge's job: "post progress with `--waiting-on <that badge>` while you wait".
   - Python is never fed on standard input, through a heredoc or a pipe (`.claude/hooks/no_python_stdin.py` refuses `python -` in its usual spellings; the other forms and some other spellings are not refused and are still forbidden). A script goes in a file in the scratchpad and runs with `python -I` (the hook's own advice; the standing form). When the Python was only there to edit a file, the edit is made with the file tools instead: the one known workaround, not a failure to report, and the hand-in says it was used. Never look for another way round the hook.
5. **Tests.** Name the commands that test what it touches, run in its worktree: the selftest of each tool it changes (`office.py selftest`, `board.py selftest`, `rq.py selftest`, the gym's own `measure.selftest`), and the project's checks from `.foundry/rules.md`. `office.py hire` builds the Tests line from the profile's `commands.test` (the project's own test command, first when it is set), the files and the lane: none for a job that owns only docs or contracts (it says so in the hand-in), a lane job's own selftest, the selftest of each foundry tool the files cover, then the gym's `measure.selftest`. When the printed Tests line is wrong for the job, write your own and say that it replaces the printed one; never leave two that disagree. Never tell an employee to run `board.py check` or `build` in the main checkout.
   - A fix to a file reader (a run loader, a series or prereg parser) gets a selftest that writes the file to disk and goes through the reader itself, not one that hands the parsed data in from memory. Checks that inject the data can pass with the fix reverted.
   - A job that starts the server reads the address the server prints and asks only there. A port that was held makes it move to the next one, and another program can answer on the port you asked for.
6. **Heavy work.** Pre-approved for this shift (`heavy_ok`), or "ask the manager on the clock first".
7. **Harness config.** A job that touches the harness's settings or hooks waits for the user's approval typed in that session, not a quote of it. Ask the user to type it there before you send the brief. Such a job goes to a bench session, never a temp: a temp has no box for the user to type in.
8. **How to end.** `office.py handin` in its worktree, then clock out with the result and commits (a temp with no worktree and no commits skips `handin`: "A temp brief"). Say which of its queued jobs need `--all-seats`. `office.py handin` runs the profile's hand-in check (`measure.handin_check`) by itself when the branch changes a file that matches `measure.handin_check_paths`; say whether the employee also runs it first and gives its numbers. A session's final message is its report: what is done, what is not, the verdicts, the commits, the next step. Then it messages you and stops. Never tell it to clear itself (`app.md`).

## Example (a grader session)

```
**G1 grader** - pins the builder's answers and grades the counted G1 run.

M1 startup (shift m1-startup, slot day). The contract is gym/contracts/G1-artifacts.md (<commit>);
your prereg and lane exist (gym/prereg/G1.json, gym/lanes/g1_startup.py, <commit>). The builder's dated
amendment answering Q1-Q9 is <commit>. Read gym/contracts/G1-grader-notes.md first.

Done when: a prereg amendment pins the amendment's sha256 before any G1 data; the dry run calibrates;
the counted run (block 15:30, queued by the manager) is graded with a verdict word and a grade file.

You work in your own worktree and touch only gym/prereg/G1.json, gym/lanes/g1_startup.py and
gym/contracts/G1-grader-notes.md; commit only those. Never open src/.
Read the run folder, the main branch's contract and prereg, and your own files, never another worktree; for
what a harness writes, ask the builder for the record's form.
Heavy work: none; you grade run folders the builder posts.
While you wait on the builder's dev run or the counted run, post `progress --waiting-on <its badge or queue id>`
at once.
A dev run of a timing check takes `--all-seats`; a one-seat run shares the machine, so say which bars it
cannot decide.

<the skeleton office.py hire printed>
```

## Research and review briefs

Both are hires of the slot's window, hired new. Each touches only its report file, uses the shared resource only if the brief names one short job, and never edits the product's code, the gym or the map.

While a counted run is in the queue or a freeze is on, each works and commits in its own worktree and never writes into the main checkout, not even a draft.

Name the reviews a job must read by milestone or lane ("the reviews of G1"), not by file: one that merges mid-job is then still in scope, and `office.py me` lists it. When one merges, send the employee one line.

- **Reviewer:** the commit range (`<from>..<to>`, the previous hand-off's tree to this one's), each block's done-when, the contract and its amendments, the standing rules. Ask for:
  - findings ranked by severity, each with `file:line`, what is wrong, and why it matters for the lane;
  - a list of claims the diff does not support;
  - "nothing found" when that is the honest answer;
  - one closing word: GO, GO-with-fixes or NO-GO.
  Report: `<paths.reviews>/<date>-<slot>.md`.
  - Say where the code's tests can run. If they run only on the shared resource, name the one job it may queue once a seat frees (`rq.py run --id <its badge> --job "the branch's tests" --max 30m -- <the test command>`; `--job` is required), and hire it with `--rq`, or tell it to read without running.
  - A review of a user interface asks for every screen, not only the ones the round changed: each screen, in every view it has, at three widths (360, 1280 and 1920), with a screenshot or a measure for each. For every PASS it quotes, it says what that lane does not measure. A lane that measures something nobody measures yet (text over text, cut-off text, a heading against its column) is a grader's job, hired as a grader session with its contract and prereg before any fix, not a line added to a review.
  - Name the branch, so it reads files with `git show <branch>:<path>` and `git diff <main>...<branch> -- <path>` from its own worktree, one git command per call. A git command aimed at another worktree, or git inside a shell loop, is refused in an isolated worktree.
  - Ask it to run each new check or selftest case against the base sha as well as the tip, by the control-run recipe, one command per call: `git show <base sha>:<path> > <scratchpad>/<name>` for each code file the fix changed (not the test files that hold the new checks), the base file copied over the worktree's with the file tools, the new checks run, the fixed file copied back, `git status` clean at the end; a lone `git archive -o <scratchpad>/base.tar <base sha>` also works (the employee skill's `references/environment.md` has it; an archive pipe or a chained export is refused in an isolated worktree). A check that passes on the base proves nothing, and the report says which fail there.
  - A reviewer stacked on a builder's commit (its branch cut from the commit it reviews) hands in with `--base <the reviewed commit>`, not the builder's parent: against the parent, `handin` reads the builder's files as outside the reviewer's badge. Put that `--base` in the brief. A lane's reviewer is the exception: it branches from the main branch and reads the lane by its sha, because `handin` checks the measure's files against the main branch too, whatever the `--base`.
  - Edits that are not committed (the founder's, or yours) reach a reviewer in a worktree as a patch file: you take `git diff -- <paths>` in the main checkout into a file in the scratchpad or the office's briefs folder, name its path in the brief, and the reviewer reads it with the file tools. Never tell an isolated hire to aim git at the main checkout: the harness refuses it and the job cannot start.
- **Researcher:** two to four numbered questions the coming blocks or the next queued shift must answer, why each matters, and where it will be used. Ask for primary sources (upstream docs, specs, release notes, source files at a pinned version) with links and versions, a direct answer per question, the confidence, and what is still unknown. Report: `<paths.research>/<date>-<slot>-<topic>.md`. A temp reads upstream pages with the web-fetch tool, not a shell fetch: the harness's guard for isolated worktrees can refuse a shell line that names a code host, and no project change lifts that guard. Research that needs a shell fetch goes to a bench session.

## A temp brief

Shorter: the skeleton plus the question and the shape of the answer you want back ("a list of `file:line` with one sentence each"). A temp clocks in first and out last; it reports failures like anyone else.

- Hand-in: a temp that only reads, with no worktree of its own and no commits, returns its report as its final message and skips `office.py handin` (the skeleton's hand-in line is for a job with a worktree; say so in the brief). A temp started in its own worktree that commits (a report file, a patch) runs `office.py handin` there like a session, before it clocks out.
- A temp in an isolated worktree may be refused when it writes a report file with the file tools, so do not ask for one unless the report is to be committed. Its brief says from the start: give the report to the tool, `office.py handin --badge "<line>" --text '<the report>'`, and repeat it as your final message. The tool writes it where a `--file` report would go; `--text` and `--file` together, or an empty `--text`, are refused.

- Never ask any employee to run `journal.py plan`, `carry`, `ready`, `approve` or `set`: of the journal's commands it runs only `add`, `mine` and `show` with the ids it names, drafts plan text in its report, and you enter it.
- A temp started in its own worktree is isolated there: the harness refuses any git command aimed at another directory. So it reads another branch's or commit's files with `git show <sha>:<path>` from its own worktree (into its scratchpad when it must run them). Say so in the brief, and give it the sha, not a worktree to look in.
- A private finding (one that must not be committed) goes in the temp's own worktree's office folder, `<paths.office>/private/`, never the main checkout's, which an isolated temp cannot write. The hire brief says so; the temp names the path first in its final message, and you copy the file to the main checkout before the worktree is removed.
- To test a branch tip, have it cut its branch from that sha (in its own worktree, `git switch -c claude/<job> <sha>`). A temp in the main checkout never switches that checkout's branch: it makes a worktree, `git worktree add -b claude/<job> .claude/worktrees/<job> <sha>`, as its printed brief says.
- Tell it to run one shell command per call, from its first command: git alone, chained with nothing; a probe, a loop or an edit of several files as a script file written with the file tools and run by its path. The harness refuses chained git lines there, and a line it cannot verify. A command that is still refused is stopped and reported, not split, unless the refusal's own message names the form to use: then the hire uses that form and says so in its hand-in (`.foundry/rules.md`, "Refusals and the harness").
- A temp hired as a subagent of your own session cannot message you mid-job: the message tool refuses a message to the session it runs in. Its hand-back is its only channel. So its brief holds everything it needs, and says: if you need an amendment or the user, hand back partial with the request.
- A job that drives the product's page (a rehearsal, a walk-through) lists every step behind a confirm box as the user's hands, from the start: the app's browser pane answers Cancel to every confirm box, so no crew member can press a button guarded by one. Line those steps up with the user before the hire, not mid-job.

## The manager line

When you paste a manager line into a message, take it from `office.py roster`. The brief `office.py hire` prints already ends with the manager and its session as the roster has them at print time, and `office.py me` and `office.py brief` reprint them as they are then.
