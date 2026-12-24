# What the clean-up gained

Measured on 2026-12-24 by the grader's lane G10 (dry run 20261224-121903-c1ef), on Linux with 4 cores and the stand-in for llama-server. Before is the commit in [cleanup-base.txt](cleanup-base.txt), after is 7a72f20. Both programs ran under the same load. Nothing here was measured on Windows or on the user's PC.

| what | before | after |
|---|---|---|
| idle processor time, 2 models loaded (% of one core) | 1.14 | 0.71 |
| idle memory, 2 models loaded (MiB) | 12.5 | 10.5 |
| program size, Linux (bytes) | 14093144 | 10431800 |
| page size, with all it loads (bytes) | 1949024 | 1552844 |
| start, from launch to first answer (ms) | 13.6 | 11.3 |
| 30-day history (ms) | 106.7 | 105.7 |

The last row is no gain, only no loss.

Measured by the builder and by no lane: during a run of 10,000 calls, about 4.1% of one core before and 1.5% after, 27 MB before and 18 MB after.
