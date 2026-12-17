mod handoff;
mod plist;
mod ready;
mod space;
mod swap;
mod warm;
mod watch;

#[cfg(test)]
mod tests;

pub use ready::{signal_first_frame_ready, signal_main_entered};
pub use watch::MacUpdateHost;

pub fn handle_cli_if_asked() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Some((flag, rest)) = args.split_first() else { return };
    let result = match (flag.as_str(), rest) {
        ("--apply-update", _) => handoff::apply(rest),
        ("--stage-warm", []) => {
            warm::stage();
            Ok(())
        }
        ("--swap-bundle", [staged, dest, old]) => swap::install(staged.as_ref(), dest.as_ref(), old.as_ref()),
        ("--stage-warm" | "--swap-bundle", _) => Err(std::io::Error::other("Expected --stage-warm or --swap-bundle <staged> <dest> <old>")),
        _ => return,
    };
    if let Err(err) = result {
        eprintln!("ccm-app: {err}");
        std::process::exit(1);
    }
    std::process::exit(0);
}
