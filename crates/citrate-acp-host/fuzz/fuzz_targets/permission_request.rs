//! L1-WP23a fuzz target `permission_request`: the property in fuzz/props.rs (`check_permission_request`), for any bytes.
#![no_main]

include!("../props.rs");

libfuzzer_sys::fuzz_target!(|data: &[u8]| check_permission_request(data));
