fn main() {
    // libwebrtc.a statically bundles weak PipeWire dlopen stubs (pw_init_ptr = NULL)
    // that shadow libpipewire-0.3.so.0 at link time and SIGSEGV when pipewire-rs calls them.
    // Wrap those symbols so they forward to the real libpipewire-0.3.so.0 via pw_real_shims.rs.
    #[cfg(target_os = "linux")]
    {
        for sym in [
            "pw_init",
            "pw_deinit",
            "pw_context_new",
            "pw_context_destroy",
            "pw_context_connect",
            "pw_context_connect_fd",
            "pw_core_disconnect",
            "pw_proxy_destroy",
            "pw_stream_new",
            "pw_stream_destroy",
            "pw_stream_add_listener",
            "pw_stream_connect",
            "pw_stream_disconnect",
            "pw_stream_dequeue_buffer",
            "pw_stream_queue_buffer",
        ] {
            println!("cargo:rustc-link-arg=-Wl,--wrap={sym}");
        }
    }

    tauri_build::build()
}
