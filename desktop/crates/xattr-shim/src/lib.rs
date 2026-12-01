//! Bridges legacy `xattr 0.2.3` (pulled in by `zed-async-tar` via `gpui 0.2.2`,
//! which fails to compile against `libc >= 0.2.191` on Linux due to `ENOATTR`)
//! onto `xattr 1.x`.

pub use xattr_v1::*;
