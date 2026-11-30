//! L1-WP23a fuzz target `session_update`: the property in fuzz/props.rs (`check_session_update`), for any bytes.
#![no_main]

include!("../props.rs");

libfuzzer_sys::fuzz_target!(|data: &[u8]| check_session_update(data));
