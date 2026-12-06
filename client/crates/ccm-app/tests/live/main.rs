//! The live target: the real binary in `--realtime` runs, read as they go. `live` walks the real backend on a sandbox of its own
//! (`make test-client-live`, real model turns); `footprint` measures the binary's memory on the store fixtures
//! (`make perf-client`). Every test is `#[ignore]`d, so `make test-client` builds this target and runs none of it. Run it only
//! through `client/scripts/live-tests.sh` or `client/scripts/app-tests.sh`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

// The headless renders the offline target uses go unused here.
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;

mod footprint;
mod live;
