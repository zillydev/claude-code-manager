//! Antigravity states only it reaches: work that outlives its turn (detached), an agy older than 1.5.0 that cannot be
//! steered (a prompt sent mid-turn is held), and a fresh conversation whose id agy's `session/new` mints anew.

use ccm_domain::Provider;

use super::ScenarioData;
use super::build::{Scene, chat, working};
use crate::fake::hooks::STREAM;
use crate::fake::script::{Beat, DriverScript, Reply};

/// The turn has ended and a background build runs on, parked until `detached` is released.
pub(super) fn agy_detached() -> ScenarioData {
    let mut scene = Scene::new("agy-detached");
    let book = chat(0xe01, &[("Set up the build.", "The build script is in place.")]);
    let id = scene.session(0xe01, Provider::Agy, "Build in the background", "core", book.turns());
    let reply = Reply::new(vec![
        Beat::text("I started the full build in the background; it takes a few minutes."),
        Beat::Detached(vec![Beat::point("detached"), Beat::text("The build finished: 212 crates, no warnings.")]),
    ]);
    scene.script(&id, DriverScript::agy(vec![reply]));
    scene.live(0xe01, &["detached"], &["Run the full build in the background."]);
    scene.finish()
}

/// agy 1.4.9 mid-turn: a prompt sent now waits client-side (held) until the turn ends.
pub(super) fn agy_old() -> ScenarioData {
    let mut scene = Scene::new("agy-old");
    let book = chat(0xe11, &[("Plan the migration.", "Three steps: schema, backfill, switch.")]);
    let id = scene.session(0xe11, Provider::Agy, "Migrate on agy 1.4", "core", book.turns());
    let next = Reply::new(vec![Beat::text("The docs now describe the new schema.")]);
    scene.script(&id, DriverScript::agy(vec![working("the migration"), next]).at_version("1.4.9"));
    scene.live(0xe11, &[STREAM], &["Start the migration."]);
    scene.finish()
}

/// A listed Agy session in `core`; a new Agy session there (`NewSession`) is renamed by agy on its first send.
pub(super) fn agy_rekey() -> ScenarioData {
    let mut scene = Scene::new("agy-rekey");
    let book = chat(0xe21, &[("Where do the steps live?", "In conversations/<id>.db.")]);
    scene.session(0xe21, Provider::Agy, "Read the store", "core", book.turns());
    let reply = Reply::new(vec![Beat::text("A fresh conversation, under the id agy gave it.")]);
    scene.fresh(Provider::Agy, DriverScript::agy(vec![reply]).rekeying());
    scene.finish()
}
