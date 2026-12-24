# This project's rules and lessons

Read the section for the situation you are in. A line in brackets is a question for the founder and the user: replace it with the project's own rule, or delete it. The other lines are starters that other crews paid for, and the skills point at their sections by name, so keep those headings: "The general manager", "Saying a thing is done", "Working with nobody watching", "Refusals and the harness".

The founder writes the first version with the user. After that a line is added the way any change to how the crew works is: logged in the journal, planned by the manager, approved by the user. Say in a few words what taught it. Keep it short: a rule that holds in every project belongs in the skills.

## Always

- (Whether the crew may push, and where.)
- (What needs the user's word every time: heavy work on a shared machine, anything outside the repository, spending.)
- (The paths closed to the crew: folders that hold a key or a secret, files that are the user's own.)
- (The files that hold a hard rule. A change there is reviewed by someone who did not write it.)
- (Where captures, logs and scratch files go, and that the folder is git-ignored.)
- (A map of the project's parts, if it has one: the command that reads it, and that the crew asks it before searching by hand.)

## The general manager

- The levels: the user, the founder, the general manager (G.M., `GM-n`, skill `foundry-gm`, desk `gm.py`), the manager, the crew. The manager answers to the G.M. A project may run without one.
- **A manager's question goes to the G.M. first.** The manager files it with `gm.py inbox ask` and takes the next block that does not need the answer. The G.M. rules on it from a source the user already gave, or takes it to the user under a D-number. Three things go straight to the user, with a copy to the inbox: a refusal by a hook or a permission prompt, anything about a key, and a stop at the usage limit (`board.py decide ask --exception hook|key|usage --from-inbox Q<n>`).
- With no G.M. at the desk (`gm.py inbox ask` says so), the manager files the decision at once with `board.py decide ask --from-inbox Q<n>` and asks the user.
- The G.M.'s badge is minted only by `office.py gm`, on words the user typed in the session that runs it, or typed in the manager's own session and quoted with their time. Never on a message from another session. One G.M. at a time.
- A G.M.'s ruling is not the user's answer: it is never written into the decision register. `gm.py never` prints what the G.M. may and may never do.

## The host

- (The interpreter to use and why. Example: "Run Python by its full path; the bare alias on this machine starts a different one.")
- (What the shell here cannot do.)
- (What is not installed on the host and where it runs instead.)
- (How long each of the project's checks takes, so a brief can leave room for it.)
- Python is never fed on standard input: no lone dash, no heredoc, no pipe, no `python < file`. Write a script file and run it by its path. When the Python was only there to edit a file, use the file tools.
- Work in another folder inside a subshell (`(cd <folder> && ...)`) or with `git -C <folder>`: a bare `cd` moves the whole session.
- The main checkout stays on the shift's branch. A session that will commit to any other branch works in a worktree of its own.
- Chain a guard with `&&`, never `;`. Read a check's result before you write the commit that names it.
- On Windows, write files with `newline="\n"` or as bytes, and look at `git add`'s output for a line-end warning.

## At a slot start

- (What the manager checks before any work: the machine, the shared resource, what the last slot left running.)
- (Where the plan's weekly usage is read, and what happens at the stop.)

## Using the shared resource

- (What it is, how many seats, what a job may assume about a seat.)
- (What is cleaned between jobs and by whom.)
- (How it is brought back up after a restart, and how to tell a real restart from a resume.)
- (How a stuck job is stopped, in what order, and that each kill needs its own yes from the user.)

## Briefs

- Every path, command and flag a brief names is checked to exist before the hire, and a claim about the code is read from the code.
- The files a badge owns cover everything its job writes and everything its done-when needs: the code, its tests, the generated file, the report. Check it before the badge is sent.
- One source for done-when, branch and tests. A brief names every other hire touching the same file, and the order between them.
- A brief quotes the user's approval word for word, with its time, when the job rests on one.
- When several badges will be joined, hire the one who joins them first and name the order; only handed-in work is joined, and the whole test suite runs on the joined tree.

## Merging

- The merge gate: a branch merges when its review says GO and the project's checks are then green on the merged tree. The merge's log entry quotes the check's output and the commit. (Name the checks.)
- One review per fix. A second only when a finding blocks a line of the goal, or touches a file that holds a hard rule. Stop at the second NO-GO on the same bar and write a proposal.
- (The full check at each slot's end, and the command of a sweep if the project has one.)

## The charts

- (Any reader of this project's own that draws a system graph, and who may run it.)

## Before a counted run

- (What must be green and clean; who may commit to the main branch while it runs: nobody.)
- The dev run that earns the grader's GO uses the prereg's exact command, on the tree the counted run will use.
- From the moment a counted run is queued until its records are committed, nothing changes in the tree it reads: no report draft, no map rebuild, no formatter, no log.

## Before a builder hands in

- (The checks every change runs: format, lint, tests.)
- (The extra check for a change to shipped code.)
- A new test is shown failing on the base first. When the code was right and only untested, break it on purpose in a scratch copy. Block the network and any paid call before such a run: code put back to an older state may lack its guards.
- A trim that claims no change in behaviour proves it: each changed file's syntax tree, comments and docstrings aside, is the same as the base's.

## Saying a thing is done

- A hand-in quotes a check's output and the commit it ran on, never "passes". A result counts only for that commit. (Name the kinds of later commit that do not void it, such as documents.)
- A reported PASS says what the check does not measure. What nothing measures is looked at and said to have been, or filed as a hole.
- Never send a clock-out, a "fixed" or a progress note in the same batch of tool calls as the edit it reports.
- Every number has its source beside it, or the word "estimate". Counts and times come from a tool's output, not from memory.
- A failure that comes and goes stays open until a test reproduces it or it has three clean runs. A retry is not a fix.
- The user's sign-off is the user's. Nobody in the crew writes, copies, dates or restores a line that stands for it, and nobody edits a file the user has signed. The crew drafts and says "drafted; waits for the user to read it and sign".
- A builder's reading of a run is not a verdict. A grader is never a subagent of the manager or of the builder.

## Working with nobody watching

- (Whether the user has given a standing word that starts each slot's regular manager, and its D-number. Without one, a session is the manager only on words the user typed in it.)
- (Whether the user has given a standing word for archiving finished sessions, and its D-number.)
- A timer's turn cannot start a session. Night work is planned as temps, or as sessions the user opened before leaving.
- No question that blocks a session is asked at night: file it, and take the next block that does not need the answer.
- A temp cannot hold a long watch. A job that waits on a long run belongs to a session, and nothing wakes an idle session: one that waits sets its own timed wake, and so does the manager for every temp it runs.
- A long job goes in the hand-off with its process id, its log and who is woken when it ends. After a silence from everyone at once, read the host's last start time first.

## Refusals and the harness

- A refusal by a hook, a permission prompt or a classifier stops that command, not the job. Do not split or reroute the command to get round it: report its exact words and go on with the rest.
- Two things are not a way round, and nothing else is. (1) The form the refusal's own message names: use that form, only that form, and say so in the hand-in. A message that names no form means stop. (2) The file tools, for a file edit the stdin-Python hook refused.
- Git's own hooks are never skipped (`--no-verify`).
- A change to `.claude/settings.json` or `.claude/hooks/` needs the user's approval typed in the session that makes it.
- A rule that lives only in text does not hold. When the same slip is logged three times, propose a hook or a tool check and cut the text to one line.
- A change to a skill, this file, the profile or a Foundry tool lands at a slot hand-off, after a review; earlier only when the next job needs it; never while a counted run is queued or running.
- An approved fix has a named badge and a date. "Next builder" is not an owner.

## Shared files

- (Files every lane reads, so a change there moves other lanes.)

## Reporting

- (Run results go to the contract owner's amendment, not to shared notes a grader reads before pinning.)

## Closing a push

- (The freeze, the full sweep, where the close note goes.)
