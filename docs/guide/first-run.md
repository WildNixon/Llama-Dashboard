# First run on your PC

What only your PC can show: a real card, your real models, Windows with your drivers. 1.0 is reached when these have passed. You can stop after any step and go back to the old dashboard: [how](setup.md#going-back-to-the-old-dashboard).

## Before you start

1. Close the old dashboard's window. Loaded models may go on running.
2. Copy `config.json`, `models.ini` and `profiles.json` to a safe place.
3. Unpack the zip into the dashboard's folder, `D:\llama-dashboard`. [Where to get it](setup.md#1-get-the-program).

Windows may warn that it does not know the program, because it is not signed. **More info**, then **Run anyway**.

## 1. A look around, 10 minutes

Double-click `start_llama_dash.bat`.

- Are all your models there, with the context and slots you set?
- Is the old history there, under **Performance**?
- Start the server, load a model and send it a call, or use **Probe** under **Tools**. Does the speed look right, and does it go back to idle?
- Unload it. Does the memory of the card go down?

## 2. The 19 checks, ten times, about an hour

They need Python, as the old ones did, and the card for themselves. Stop the server first.

```
cd /d D:\llama-dashboard
python check_on_pc.py --runs 10
```

The last line should be `RESULT: 10/10 consecutive runs passed`. If a check fails, it stops there; the lines above say which and why.

## 3. The estimate against the truth, 15 minutes

For four models of different size:

1. Under **Models**, open the settings and write down the estimate in GB.
2. Write down the memory the card uses, load the model, and write it down again.

The difference should be within 10% of the estimate.

## 4. A project

Under **Projects**, press **Set up** on a Novel Foundry profile. Try `foundry-volume` too: it is meant for a whole volume at once and needs the most memory.

Then use **Speed test** under **Tools** for two projects. It says which setting is faster, or that nothing should change. Take its advice or not; both count.

## 5. Three nights

Let your projects run as always, through the dashboard. In the morning look at the report under **Performance**, **Runs**:

- Is each call there, as many as the project says it made?
- Did the PC stay awake?
- If something crashed, was it repaired, and does the report say so?

## What to send back

The last lines of step 2, the numbers of step 3, and anything that looked wrong, with `logs\launcher.log`. That file names your models and folders, not your texts.
