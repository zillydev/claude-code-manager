# Memory notes

## System allocator over `mimalloc`

- `mimalloc` (v3.3, `purge_delay = 0`, `mi_collect` after discovery) loses to the macOS system allocator in the live app under sustained poll churn: ~175 MB steady vs. ~100 MB with system `malloc`, and ~300 MB retained after opening a 67 MB session where system `malloc` returned to ~100 MB within ~45 s (per-thread `mimalloc` heaps strand partly used pages when Tokio blocking threads exit).
- Standalone short-lived probes mislead because macOS `malloc` releases freed memory over ~40 s. Measure allocator or memory changes in the running app minutes after launch under live session churn using `phys_footprint` (`mimalloc` allocations appear as `IOAccelerator` / VM tag 100 in `footprint`).
