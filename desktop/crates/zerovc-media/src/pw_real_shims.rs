//! Redirects PipeWire C symbols shadowed by `libwebrtc.a`'s uninitialized weak
//! dlopen stubs (`pw_init_ptr = NULL`, etc.) directly to the real `libpipewire-0.3.so.0`.
//! Paired with `-Wl,--wrap=<sym>` in `build.rs`.

use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

const RTLD_LAZY: c_int = 0x00001;
const RTLD_LOCAL: c_int = 0x00000;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

fn libpipewire_handle() -> *mut c_void {
    static HANDLE: OnceLock<usize> = OnceLock::new();
    *HANDLE.get_or_init(|| unsafe {
        let h = dlopen(
            b"libpipewire-0.3.so.0\0".as_ptr() as *const c_char,
            RTLD_LAZY | RTLD_LOCAL,
        );
        if !h.is_null() {
            return h as usize;
        }
        let h2 = dlopen(
            b"libpipewire-0.3.so\0".as_ptr() as *const c_char,
            RTLD_LAZY | RTLD_LOCAL,
        );
        h2 as usize
    }) as *mut c_void
}

unsafe fn resolve(sym: &'static [u8]) -> *mut c_void {
    let h = libpipewire_handle();
    if h.is_null() {
        panic!("libpipewire-0.3.so.0 could not be loaded via dlopen");
    }
    let ptr = dlsym(h, sym.as_ptr() as *const c_char);
    if ptr.is_null() {
        panic!(
            "symbol {} not found in libpipewire-0.3.so.0",
            String::from_utf8_lossy(sym)
        );
    }
    ptr
}

macro_rules! pw_wrap {
    ($wrap_name:ident, $sym:literal, ($($arg:ident : $ty:ty),*) -> $ret:ty) => {
        #[no_mangle]
        pub unsafe extern "C" fn $wrap_name($($arg : $ty),*) -> $ret {
            static FN: OnceLock<usize> = OnceLock::new();
            let addr = *FN.get_or_init(|| resolve($sym) as usize);
            let f: unsafe extern "C" fn($($ty),*) -> $ret = std::mem::transmute(addr);
            f($($arg),*)
        }
    };
    ($wrap_name:ident, $sym:literal, ($($arg:ident : $ty:ty),*)) => {
        pw_wrap!($wrap_name, $sym, ($($arg : $ty),*) -> ());
    };
}

pw_wrap!(__wrap_pw_init, b"pw_init\0", (argc: *mut c_int, argv: *mut *mut *mut c_char));
pw_wrap!(__wrap_pw_deinit, b"pw_deinit\0", ());
pw_wrap!(__wrap_pw_context_new, b"pw_context_new\0", (main_loop: *mut c_void, props: *mut c_void, user_data_size: usize) -> *mut c_void);
pw_wrap!(__wrap_pw_context_destroy, b"pw_context_destroy\0", (context: *mut c_void));
pw_wrap!(__wrap_pw_context_connect, b"pw_context_connect\0", (context: *mut c_void, properties: *mut c_void, user_data_size: usize) -> *mut c_void);
pw_wrap!(__wrap_pw_context_connect_fd, b"pw_context_connect_fd\0", (context: *mut c_void, fd: c_int, properties: *mut c_void, user_data_size: usize) -> *mut c_void);
pw_wrap!(__wrap_pw_core_disconnect, b"pw_core_disconnect\0", (core: *mut c_void) -> c_int);
pw_wrap!(__wrap_pw_proxy_destroy, b"pw_proxy_destroy\0", (proxy: *mut c_void));
pw_wrap!(__wrap_pw_stream_new, b"pw_stream_new\0", (core: *mut c_void, name: *const c_char, props: *mut c_void) -> *mut c_void);
pw_wrap!(__wrap_pw_stream_destroy, b"pw_stream_destroy\0", (stream: *mut c_void));
pw_wrap!(__wrap_pw_stream_add_listener, b"pw_stream_add_listener\0", (stream: *mut c_void, listener: *mut c_void, events: *const c_void, data: *mut c_void));
pw_wrap!(__wrap_pw_stream_connect, b"pw_stream_connect\0", (stream: *mut c_void, direction: u32, target_id: u32, flags: u32, params: *mut *const c_void, n_params: u32) -> c_int);
pw_wrap!(__wrap_pw_stream_disconnect, b"pw_stream_disconnect\0", (stream: *mut c_void) -> c_int);
pw_wrap!(__wrap_pw_stream_dequeue_buffer, b"pw_stream_dequeue_buffer\0", (stream: *mut c_void) -> *mut c_void);
pw_wrap!(__wrap_pw_stream_queue_buffer, b"pw_stream_queue_buffer\0", (stream: *mut c_void, buffer: *mut c_void) -> c_int);
