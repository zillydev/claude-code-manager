//! OpenCode's translator against a model of its service (`model`, `props`) and against what the real one said (`replay`,
//! `tests/fixtures/opencode-wire/`); how that service is found and started (`service`), spoken to (`driver`), and asked
//! with no session hosted (`calls`), with a loopback server and a script in the places of the service and of `opencode`;
//! and the driver, the hosts and the backend on a service that plays what ccm once asked the real one (`served`, `stage`).

mod calls;
mod cases;
mod driver;
mod model;
mod moments;
mod open;
mod ops;
pub mod place;
pub mod played;
mod props;
mod replay;
mod resync;
mod rig;
mod rows;
mod served;
mod service;
pub mod stage;
mod talk;
mod told;
