//! L4: the real binary in `--realtime` runs, read as they go. `live` walks the real backend on a sandbox of its own
//! (`make test-client-live`, real model turns); `footprint` measures the binary's memory on the fake (`make
//! perf-client`). Every test is `#[ignore]`d, so `make test-client` builds this target and runs none of it. Run it only
//! through `client/scripts/live-tests.sh` or `client/scripts/app-tests.sh`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

// The fake-backend renders of the l3 target go unused here.
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;

mod footprint;
mod live;
