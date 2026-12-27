# Projects

A project is one file in the `projects` folder. It says which models the project needs, with which settings, and what it may do without asking you.

## Add a project

1. Copy `projects\novel-foundry.toml`.
2. Give the copy a new name, such as `story-checker.toml`. The file name is the project's id. Use only small letters, digits and `-`. The name `default` is taken.
3. Open the copy and change it. A small one is enough:

```toml
name = "Story Checker"
allow_unattended = false     # wait for my Allow

[profile.check]
description = "Llama 3.1 8B alone on the card"
models = [
  { role = "checker", id = "Meta-Llama-3.1-8B-Instruct-Q4_K_M", ctx = 16384, slots = 1 },
]
```

4. Save it. It appears under **Projects** at once. You do not have to restart anything.
5. Press **Will it fit?** on the profile. This estimates the card memory and loads nothing.
6. Press **Set up**. The dashboard starts the server with these settings, loads the models and has each write a few words as a test. **Check** compares the profile with what is loaded, at any time.

If the file has a mistake, the project is shown with the reason, and no other project is disturbed. Correct it and save; it is read again at once. A key that means nothing, or a value that cannot be used, is left out. The project still works, and shows a warning with the line and, where it can tell, what you probably meant: `Line 2: "allow_unatended" means nothing and is left out. Did you mean "allow_unattended"?`

The `id` of a model is its name in `models.ini`, between the square brackets. It is also the name shown under **Models**.

## Add, rename or delete a profile on the page

The **Profile** list on **Overview** ends with **Add…**, **Rename…** and **Delete…**. Nothing changes until you confirm in the form that opens.

- **Add** copies a profile into the same file, or saves the models loaded now, with their context and slots, into `profiles.json`.
- **Rename** changes the name in its file. A program that asks for the profile by name needs the new one.
- **Delete** removes it from its file. Models that are loaded stay loaded.

Rename and delete wait until no program's lease holds or waits for the profile.

## Every key

At the top of the file, for the whole project:

| Key | Default | Meaning |
|---|---|---|
| `name` | the file name | the name shown on the page |
| `engine` | `"default"` | which llama.cpp build to use. `default` is `server_exe` in `config.json`; other names are under `engines` there |
| `auto_restart` | `false` | start the server again after a crash. See [below](#auto_restart) |
| `allow_unattended` | `false` | may take the card without your Allow. See [below](#allow_unattended) |
| `blocked_by` | `[]` | groups of other servers that must not be running. See [below](#blocked_by) |

For each profile, under `[profile.name]`. A project can have several:

| Key | Default | Meaning |
|---|---|---|
| `models` | none, required | the models to load. At least one, and none twice |
| `description` | empty | a line for you, shown on the page |
| `load_timeout_s` | 300 | how many seconds a model may take to load |
| `models_max` | the number of models | how many models the server may hold. Never less than the profile needs |
| `flags` | none | llama-server flags for all its models, without the dashes, such as `{ cache-ram = 2048 }` |
| `blocked_by` | `[]` | more groups that block this profile, on top of the project's |

For each model, inside `models`:

| Key | Default | Meaning |
|---|---|---|
| `id` | none, required | its name in `models.ini` |
| `role` | empty | a name for its job, such as `writer`. A program can use the role in place of the model's name |
| `ctx` | as in `models.ini` | the context of **one** slot, in tokens |
| `slots` | left to llama.cpp | how many requests it answers side by side |
| `min_tps` | none | the slowest speed you accept, in tokens per second. Slower in the test means not ready |
| `flags` | none | llama-server flags for this model only |

More slots or more context need more card memory. Each slot adds its own full context.

If you change the context or slots of a model on the page while its profile is set up, the new numbers are also written into the project's file. Your comments stay.

Several projects may use the same profile name. Then write the project in front: `story-checker/check`.

## Two projects, one card

One project has the card at a time. A program asks for it, uses it, and gives it back. This is called a lease. [Using the card from a program](api.md) shows how.

Say Novel Foundry is working and Story Checker asks for the card:

1. Story Checker gets a place in the queue. Its program waits.
2. Novel Foundry finishes and gives the card back.
3. The page says that Story Checker asks for the card. You press **Allow**.
4. The dashboard loads Story Checker's models, tests them, and tells its program that it can start.

First come, first served. A project that waits for your Allow does not hold up the others: if the one behind it needs no Allow, that one goes first.

A project that stops using the card without giving it back does not keep it for ever. The lease ends after a time without a call: 10 minutes, unless the program asked for another time.

The models stay loaded when a lease ends, until the next project needs other ones.

### The queue on the page

**Projects** shows **Queue for the card**: who has it, who waits, and why.

| Button | What it does |
|---|---|
| **Allow** | lets this one request through. It is at the top of every page. If another project has the card, it starts when that one is done |
| **Deny** | refuses the request. Its program is told |
| **Release** | ends the hold of the project that has the card. The next in line gets its turn |

If you press something that would disturb a project that has the card, such as **Unload** or **Set up** for another project, the page names that project and asks first. If you go on with something that takes the card or its models away, such as **Set up**, **Stop server** or **Unload**, its lease ends and its program is told why. If you load one more model or change a setting, it keeps the card, but its next call may fail.

### Stop

**Stop server** means that you want the card for yourself, for a game for example.

- The server stops and the models leave the card. If a project had the card, the page asks first.
- Whatever was being started, loaded or tested is cancelled.
- Everyone who waits in the queue now needs your **Allow**, also a project with `allow_unattended = true`. So nothing starts by itself.

When you are done, press **Start server**. The projects that needed no Allow before are free again. Or press **Allow** on one of them, which lets only that one through.

A project that asks for the first time after your Stop follows its own file: with `allow_unattended = true` it takes the card without asking.

## allow_unattended

`false`, the default: each time the project asks for the card, it waits for your **Allow**. Good while you use the PC yourself.

`true`: it takes the card when it is free, without asking. Good for a project that works at night. It still waits in the queue, and never takes the card from another project.

## auto_restart

`true`: if llama-server crashes while this project has the card, the dashboard starts it again with the same models and tests them. It tries at most 3 times in one run, and waits 2, 10 and 30 seconds before each. Then it gives up, the lease ends as failed, and the server stays stopped.

`false`, the default: a crash ends the lease as failed.

It never sends a lost request again. The project's program has to do that, because sending it twice could write the same text twice. Pressing **Stop server** never causes a restart.

While a project has the card, Windows is kept from going to sleep. The screen may still turn off.

## blocked_by

Some other model server on this PC may use the card too. Give its ports a name in `config.json`:

```json
"watch_groups": {
  "shiro": { "ports": [8090, 8091], "names": { "8090": "phi", "8091": "magmell" } }
}
```

Then `blocked_by = ["shiro"]` in a project's file refuses to start the project while a llama-server runs on one of these ports. The message names the ports. `blocked_by = ["*"]` means every watched port.

Change `config.json`, then restart the dashboard. A project's file needs no restart.

## Finding better settings

**Tools** has a **Speed test**. It measures a profile as it is, then one change at a time, and puts the original back. It reloads the models many times, so it takes minutes and needs the card for itself. It never changes your files. If a change is worth it, it shows the exact text to paste into the project's file, and says in which file, profile and model it goes.
