//! Cmd+Q, Quit in the Dock and the end of the session on a Mac (spec §18, item 66).
//!
//! All of them send `terminate:` to the application. macOS then asks its delegate whether to end
//! and, if so, calls `exit`: the event loop never returns, and `main` does not go on. The delegate
//! is winit's, which has no answer to that question, so this adds one to its class. Replacing the
//! delegate is not possible: winit panics with any other.
//!
//! This is the only place of GridFlow with unsafe code written by hand.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};

/// The class of winit's delegate.
const DELEGATE: &std::ffi::CStr = c"WinitApplicationDelegate";

type Rule = Box<dyn Fn() -> bool>;

thread_local! {
    /// Whether the app can end now, on the main thread. While there is none, it can.
    static RULE: RefCell<Option<Rule>> = const { RefCell::new(None) };
}

/// From now on `rule` decides whether macOS may end the app; it does the last steps of the app
/// before it says yes, as nothing of it runs afterwards. On the main thread.
pub fn set_rule(rule: impl Fn() -> bool + 'static) {
    RULE.with(|current| current.replace(Some(Box::new(rule))));
}

/// Brings the app to the front: Quit in the Dock does not.
pub fn come_to_front() {
    if let Some(main_thread) = MainThreadMarker::new() {
        // `activate`, its replacement, needs macOS 14.
        #[allow(deprecated)]
        NSApplication::sharedApplication(main_thread).activateIgnoringOtherApps(true);
    }
}

/// Teaches winit's delegate to answer. Call it on the main thread, once the backend of Slint is
/// there and before its event loop runs. When it is not possible, for example with another version
/// of winit, the app goes on without it: macOS ends it without asking.
pub fn install() {
    match add_method() {
        Ok(()) => tracing::debug!("macOS asks GridFlow before ending it"),
        Err(reason) => tracing::warn!(reason, "macOS will not ask GridFlow before ending it"),
    }
}

fn add_method() -> Result<(), &'static str> {
    let main_thread = MainThreadMarker::new().ok_or("not on the main thread")?;
    let class = AnyClass::get(DELEGATE).ok_or("winit has no delegate class")?;
    let selector = sel!(applicationShouldTerminate:);
    if class.instance_method(selector).is_some() {
        return Err("the delegate has an answer of its own");
    }
    let method: extern "C-unwind" fn(
        &AnyObject,
        Sel,
        &NSApplication,
    ) -> NSApplicationTerminateReply = should_terminate;
    // SAFETY: `Imp` is a function pointer of unknown arguments with the same ABI. It is never
    // called as such: the runtime calls it through the selector, with the arguments of `method`.
    let method: Imp = unsafe { std::mem::transmute(method) };
    // SAFETY: `class` is a registered class, which `class_addMethod` may change at any time. The
    // types are those of `should_terminate`: it gives an `NSUInteger` (`Q`) and takes the receiver
    // (`@`), the selector (`:`) and the application (`@`). The function lives as long as the
    // program.
    let added = unsafe {
        class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            selector,
            method,
            c"Q@:@".as_ptr(),
        )
    };
    if !added.as_bool() {
        return Err("the method could not be added");
    }
    // AppKit may remember what the delegate could answer when it was set. The delegate stays alive
    // here meanwhile, as the application only has a weak reference to it, and no event can run in
    // between, when winit would not find its delegate.
    let application = NSApplication::sharedApplication(main_thread);
    let delegate = application.delegate().ok_or("there is no delegate yet")?;
    application.setDelegate(None);
    application.setDelegate(Some(&delegate));
    Ok(())
}

/// `applicationShouldTerminate:`. AppKit calls it on the main thread.
extern "C-unwind" fn should_terminate(
    _delegate: &AnyObject,
    _selector: Sel,
    _application: &NSApplication,
) -> NSApplicationTerminateReply {
    let ask = || {
        RULE.with(|rule| match rule.try_borrow() {
            Ok(rule) => rule.as_ref().is_none_or(|rule| rule()),
            // The rule is being set: it is the start of the app.
            Err(_) => true,
        })
    };
    // Nobody knows what AppKit does with a panic that goes through it. The app ends, as it would
    // without this module, and nothing in it is used again.
    let may_end = catch_unwind(AssertUnwindSafe(ask)).unwrap_or_else(|_| {
        tracing::error!("the app failed while it was deciding whether it can end: it ends");
        true
    });
    if may_end {
        NSApplicationTerminateReply::TerminateNow
    } else {
        NSApplicationTerminateReply::TerminateCancel
    }
}
