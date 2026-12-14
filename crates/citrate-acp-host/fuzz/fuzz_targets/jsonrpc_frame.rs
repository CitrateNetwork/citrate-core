//! L1-WP23a fuzz target `jsonrpc_frame`: the property in fuzz/props.rs (`check_jsonrpc_frame`), for any bytes.
#![no_main]

include!("../props.rs");

libfuzzer_sys::fuzz_target!(|data: &[u8]| check_jsonrpc_frame(data));
