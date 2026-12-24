# Llama-Dashboard

A local dashboard for llama.cpp `llama-server` in router (multi-model) mode. Windows only, standard library only.

Run `start_dashboard.bat`, then open the address it prints (port 8780 by default).

## Tabs

- **Overview**: server status, what is generating now, each loaded model and its slots, the test profile check, the watched Shiro servers and recent calls.
- **Models**: every model in `models.ini`, with search and filters. The settings panel changes context and slots and shows whether the model fits in graphics memory before you save.
- **Performance**: writing speed over the last 15 minutes, what each slot was doing, prompt reading times, prompt cache reuse, peak context use and the call history for one model.
- **Log**: what the dashboard did, beside the server output with filters and search.

## Notes

- The Performance history is kept in memory and starts empty each time the launcher starts. Call history is kept in `logs\calls.jsonl`.
- The memory fit estimate uses the `memory` figures newer llama.cpp builds report on `GET /models`. On older builds it falls back to the model file size and says so.
- `test_dashboard.py` exercises the launcher API against a real `llama-server`.
