//! Text typed into the app's fields reaches Claude as typed: macOS's smart quotes and dashes are off.

/// Registers WebKit's quote and dash substitution as off, in the defaults domain that is never written to disk. Call
/// it before any webview is built: WKWebView's text checker reads its keys once, else following the system setting.
#[cfg(target_os = "macos")]
pub fn plain_typing() {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};

    // SAFETY: documented Foundation class methods and messages, each result checked before use.
    unsafe {
        const OFF_KEYS: [&std::ffi::CStr; 2] = [c"WebAutomaticQuoteSubstitutionEnabled", c"WebAutomaticDashSubstitutionEnabled"];
        let class = |name: &std::ffi::CStr| AnyClass::get(name);
        let (Some(defaults_class), Some(number), Some(string), Some(dict_class)) =
            (class(c"NSUserDefaults"), class(c"NSNumber"), class(c"NSString"), class(c"NSMutableDictionary"))
        else {
            return;
        };
        let defaults: Option<Retained<AnyObject>> = msg_send![defaults_class, standardUserDefaults];
        let no: Option<Retained<AnyObject>> = msg_send![number, numberWithBool: false];
        let dict: Option<Retained<AnyObject>> = msg_send![dict_class, dictionary];
        let (Some(defaults), Some(no), Some(dict)) = (defaults, no, dict) else {
            return;
        };
        for key in OFF_KEYS {
            let key: Option<Retained<AnyObject>> = msg_send![string, stringWithUTF8String: key.as_ptr()];
            if let Some(key) = key {
                let _: () = msg_send![&*dict, setObject: &*no, forKey: &*key];
            }
        }
        let _: () = msg_send![&*defaults, registerDefaults: &*dict];
    }
}

#[cfg(not(target_os = "macos"))]
pub fn plain_typing() {}
