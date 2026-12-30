use std::{ffi::c_void, io, os::unix::ffi::OsStrExt, path::Path, process::Command, ptr};

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(allocator: *const c_void, bytes: *const u8, len: isize, dir: u8) -> *const c_void;
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSRegisterURL(url: *const c_void, update: u8) -> i32;
}

pub(super) fn register(bundle: &Path) -> i32 {
    let bytes = bundle.as_os_str().as_bytes();
    unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(ptr::null(), bytes.as_ptr(), bytes.len() as isize, 1);
        if url.is_null() {
            return -1;
        }
        let status = LSRegisterURL(url, 1);
        crate::update::plist::CFRelease(url);
        status
    }
}

fn open_command(bundle: &Path, args: &[String]) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.arg(bundle);
    if !args.is_empty() {
        command.arg("--args").args(args);
    }
    command
}

pub(super) fn open(bundle: &Path, args: &[String]) -> io::Result<()> {
    let status = open_command(bundle, args).status()?;
    if !status.success() {
        return Err(io::Error::other(format!("open failed ({status})")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_services_only_forwards_arguments_after_the_separator() {
        let bundle = Path::new("Test Bundle.app");
        let bare = open_command(bundle, &[]);
        assert_eq!(bare.get_program(), "/usr/bin/open");
        assert_eq!(bare.get_args().collect::<Vec<_>>(), ["Test Bundle.app"]);
        let command =
            open_command(bundle, &["--relaunch-windows".into(), r#"[{"kind":"session","state":{"filters":{"text":"one two"}}}]"#.into()]);
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["Test Bundle.app", "--args", "--relaunch-windows", r#"[{"kind":"session","state":{"filters":{"text":"one two"}}}]"#]
        );
    }
}
