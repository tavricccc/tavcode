//! Observe Wi-Fi and cellular path changes on the main queue.
use block2::RcBlock;
use dispatch2::DispatchQueue;
use std::ffi::c_void;
use std::ptr::NonNull;

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_path_monitor_create() -> *mut c_void;
    fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *const c_void);
    fn nw_path_monitor_set_update_handler(monitor: *mut c_void, handler: *const c_void);
    fn nw_path_monitor_start(monitor: *mut c_void);
    fn nw_path_monitor_cancel(monitor: *mut c_void);
    fn nw_release(object: *mut c_void);
}

pub struct Monitor(NonNull<c_void>);

impl Monitor {
    pub fn start(callback: Box<dyn Fn()>) -> Option<Self> {
        // SAFETY: create returns an owned monitor. Network copies the handler
        // before returning and dispatches it exclusively on the main queue.
        unsafe {
            let monitor = NonNull::new(nw_path_monitor_create())?;
            let handler = RcBlock::new(move |_: *mut c_void| callback());
            nw_path_monitor_set_queue(monitor.as_ptr(), std::ptr::from_ref(DispatchQueue::main()).cast());
            nw_path_monitor_set_update_handler(monitor.as_ptr(), std::ptr::from_ref(&*handler).cast());
            nw_path_monitor_start(monitor.as_ptr());
            Some(Self(monitor))
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: the create reference belongs to this non-cloneable guard.
        unsafe {
            nw_path_monitor_cancel(self.0.as_ptr());
            nw_release(self.0.as_ptr());
        }
    }
}
