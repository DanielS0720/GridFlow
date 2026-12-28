#[cfg(target_os = "macos")]
fn main() {
    use std::cell::Cell;
    use std::rc::Rc;

    use gridflow_desktop::{RendererChoice, mac_quit, select_backend};
    use objc2::runtime::NSObjectProtocol;
    use objc2::{MainThreadMarker, sel};
    use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSApplicationTerminateReply};

    select_backend(RendererChoice::Software).unwrap();
    let application = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let before = application.delegate().unwrap();
    assert!(!before.respondsToSelector(sel!(applicationShouldTerminate:)));

    mac_quit::install();
    let delegate = application.delegate().unwrap();
    assert_eq!(delegate, before);
    assert!(delegate.respondsToSelector(sel!(applicationShouldTerminate:)));
    let answer = || delegate.applicationShouldTerminate(&application);
    assert_eq!(answer(), NSApplicationTerminateReply::TerminateNow);

    let may_end = Rc::new(Cell::new(false));
    let rule = may_end.clone();
    mac_quit::set_rule(move || rule.get());
    assert_eq!(answer(), NSApplicationTerminateReply::TerminateCancel);
    may_end.set(true);
    assert_eq!(answer(), NSApplicationTerminateReply::TerminateNow);

    mac_quit::set_rule(|| panic!("the rule fails on purpose"));
    assert_eq!(answer(), NSApplicationTerminateReply::TerminateNow);

    mac_quit::install();
    assert_eq!(application.delegate().unwrap(), before);
    assert_eq!(answer(), NSApplicationTerminateReply::TerminateNow);
    println!("macOS asks GridFlow before ending it");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
