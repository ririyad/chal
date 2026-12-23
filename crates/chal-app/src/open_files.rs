// SPDX-License-Identifier: GPL-3.0-or-later
//! PGN files opened from Finder on macOS. Windows and Linux start Chal with
//! the file's path as an argument; macOS sends the running app a message.
//!
//! winit 0.30 answers for the app and doesn't let its delegate be replaced,
//! so the missing method is added to winit's class, the way Slint adds one
//! in `i-slint-backend-winit`. Recheck this when winit is upgraded.

// The Objective-C runtime can only be reached with unsafe code.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;

use objc2::MainThreadMarker;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSURL};

type Handler = Box<dyn Fn(PathBuf)>;

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Calls `open` on the main thread with each file the user opens in Chal.
/// Call after the window is created and before the event loop runs.
pub fn listen(open: impl Fn(PathBuf) + 'static) {
    HANDLER.with(|handler| *handler.borrow_mut() = Some(Box::new(open)));
    let (Some(class), Some(main_thread)) = (
        AnyClass::get(c"WinitApplicationDelegate"),
        MainThreadMarker::new(),
    ) else {
        return;
    };
    let method = sel!(application:openURLs:);
    if class.instance_method(method).is_some() {
        return;
    }
    // SAFETY: `open_urls` has the signature AppKit documents for
    // `application:openURLs:` (no result, two objects), which the type
    // string "v@:@@" repeats, and the class lives as long as the app.
    unsafe {
        objc2::ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            method,
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject),
                Imp,
            >(open_urls),
            c"v@:@@".as_ptr(),
        );
    }
    // Set the same delegate again, in case AppKit noted earlier which
    // methods it has.
    let app = NSApplication::sharedApplication(main_thread);
    app.setDelegate(app.delegate().as_deref());
}

unsafe extern "C-unwind" fn open_urls(
    _delegate: *mut AnyObject,
    _method: Sel,
    _app: *mut AnyObject,
    urls: *mut AnyObject,
) {
    // SAFETY: AppKit passes an array of NSURL that outlives this call.
    let Some(urls) = (unsafe { urls.cast::<NSArray<NSURL>>().as_ref() }) else {
        return;
    };
    HANDLER.with(|handler| {
        if let Some(open) = handler.borrow().as_ref() {
            for url in urls.iter().filter(|url| url.isFileURL()) {
                if let Some(path) = url.path() {
                    open(PathBuf::from(path.to_string()));
                }
            }
        }
    });
}
