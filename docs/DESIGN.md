# The page's design

The design is the user's redesign, pull request 1 (`claude/dashboard-redesign`, 925f8b0). Its `index.html` is the reference for look, layout and wording; `/classic` serves it. The 1.0 page is that design in Rust, with the parts the redesign could not know: projects, the queue for the card, stored history, runs, findings and tools.

## Tabs

| Tab | From the redesign | Added |
|---|---|---|
| `#overview` | header with status pill, address line, card load and heat, one Start or Stop button; notice about waiting requests; four headline figures; Running now with the context bar split into reused, new prompt, written, free; recent calls; test profile; watched servers | findings under the notice, worst first; the queue for the card beside the test profile; spilled memory and percent of the speed limit on a model's card |
| `#models` | search and filters; defaults; table with memory; settings panel with chips and the live "does it fit" bar | our own fit estimate where the server gives no memory figures, and the panel says which of the two it is |
| `#performance` | writing speed; what each slot was doing; prompt reading time, reuse, most context used, draft tiles; calls of the model | ranges of 6 hours, 24 hours, 7 and 30 days from stored history; the other charts; runs, a run's report, compare two runs; each call's result and project |
| `#projects` | | projects, profiles, queue, gateway address |
| `#tools` | | will it fit, probe, speed test |
| `#log` | what the dashboard did; server output with filters, search and Follow | |

`#now` opens Overview; `#calls` and `#history` open Performance.

## Rules that stand over the design

- The Allow and Deny bar is at the top of every tab.
- A model at work never shows a speed of 0: it says that it reads its prompt, or that there is no output yet.
- Unknown token counts say "not known".
- "Shiro" is a watch group's name from `config.json`, never a word in the program.
- The security policy allows no inline style, so the design's `style=` attributes become classes.
- Text contrast is at least 4.5 to 1 in light and dark; no sideways scroll at 390 px; everything works by keyboard; pressing a button never loses typed text.

## What the settings panel says about memory

It takes `POST /api/fit` (the model against other programs) and the measured memory of our other loaded models:

1. Fits beside everything loaded now: "Fits, with 0.8 GB to spare." With less than the margin left: "Fits, but only just: 0.2 GB to spare."
2. Fits alone, not beside what is loaded: "Fits by itself, but not beside <model>, which is loaded now: about 0.6 GB short." In amber.
3. Does not fit alone: "Does not fit: about 1.2 GB short, even with nothing else loaded." In red.

The model being edited is not in its own way when it is loaded. An unknown figure is named as unknown, never guessed. The bar shows the figures of the sentence.

## Clicks that cannot go wrong

- A button whose meaning flips (Start and Stop, Load and Unload) takes no second press at that spot for 700 ms after the flip. Pressed later, it counts. Other buttons are not held up.
- A button that slid to where another one was less than 400 ms ago takes no press.
- What the user chose stays chosen. When the program stops listing it, the page names it as missing, keeps what was typed and blocks Save.
- "Go ahead?" agrees to end the lease it names and no other.
