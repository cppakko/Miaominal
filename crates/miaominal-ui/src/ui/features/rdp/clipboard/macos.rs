//! Only AppKit's writePromiseToURL callback authorizes remote file reads.
use super::{DownloadTarget, Window};
use objc2::{rc::Retained, runtime::AnyObject};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ffi::{CStr, CString, OsStr, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
    ptr::NonNull,
};
use tokio::sync::mpsc::Sender;

unsafe extern "C" {
    fn miaominal_rdp_mouse_down(view: *mut c_void) -> *mut AnyObject;
    fn miaominal_rdp_begin_drag(
        view: *mut c_void,
        event: *const AnyObject,
        names: *const *const c_char,
        count: usize,
        context: *mut c_void,
        target: unsafe extern "C" fn(*mut c_void, usize, *const c_char, *mut c_void),
        release: unsafe extern "C" fn(*mut c_void),
    ) -> *mut AnyObject;
    fn miaominal_rdp_close_drag(promise: *const AnyObject);
    fn miaominal_rdp_finish_file(completion: *mut c_void, success: bool);
}

fn native_view(window: &Window) -> Option<NonNull<c_void>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    Some(handle.ns_view)
}

pub(super) struct Press(Retained<AnyObject>);

impl Press {
    pub(super) fn capture(window: &Window) -> Option<Self> {
        let view = native_view(window)?;
        // SAFETY: the window owns its view during this main-thread call.
        // The bridge returns an owned NSEvent or null.
        unsafe { Retained::from_raw(miaominal_rdp_mouse_down(view.as_ptr())).map(Self) }
    }

    pub(super) fn begin(
        self,
        window: &Window,
        names: &[String],
        targets: Sender<DownloadTarget>,
    ) -> Option<Promise> {
        let view = native_view(window)?;
        let names = names
            .iter()
            .map(|n| CString::new(n.as_str()))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let pointers = names.iter().map(|p| p.as_ptr()).collect::<Vec<_>>();
        let context = Box::into_raw(Box::new(targets)).cast();
        // SAFETY: the view and event are live. The bridge copies all names
        // synchronously and owns context even when starting the drag fails.
        unsafe {
            Retained::from_raw(miaominal_rdp_begin_drag(
                view.as_ptr(),
                Retained::as_ptr(&self.0),
                pointers.as_ptr(),
                pointers.len(),
                context,
                accept,
                release,
            ))
            .map(Promise)
        }
    }
}

unsafe extern "C" fn accept(
    context: *mut c_void,
    index: usize,
    path: *const c_char,
    completion: *mut c_void,
) {
    // SAFETY: the delegate serializes accept and release on the main queue.
    // Copy the borrowed filesystem representation before the callback returns.
    let targets = unsafe { &*context.cast::<Sender<DownloadTarget>>() };
    let path = PathBuf::from(OsStr::from_bytes(
        unsafe { CStr::from_ptr(path) }.to_bytes(),
    ));
    let token = completion.expose_provenance();
    // Even a rejected send drops its target, which completes the request once.
    let _ = targets.try_send(DownloadTarget::new(index, path, move |success| {
        // SAFETY: the bridge transferred a copied block, which it consumes
        // on this one call and invokes on the main queue.
        unsafe { miaominal_rdp_finish_file(std::ptr::with_exposed_provenance_mut(token), success) };
    }));
}

unsafe extern "C" fn release(context: *mut c_void) {
    // SAFETY: the delegate clears this pointer after releasing it once.
    unsafe { drop(Box::from_raw(context.cast::<Sender<DownloadTarget>>())) }
}

pub(super) struct Promise(Retained<AnyObject>);

impl Drop for Promise {
    fn drop(&mut self) {
        // SAFETY: a retained delegate, owned exclusively by the foreground UI.
        unsafe { miaominal_rdp_close_drag(Retained::as_ptr(&self.0)) };
    }
}
