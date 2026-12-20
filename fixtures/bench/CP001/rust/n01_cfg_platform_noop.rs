// A park's wait is a suspension there. Without JSPI it could only spin,
// holding the host loop that delivers the events it waits for.
#[cfg(all(target_os = "emscripten", not(target_feature = "atomics")))]
fn assert_can_park() {
    assert!(
        crate::runtime::jspi::jspi_enabled(),
        "cannot park an event loop on wasm32-unknown-emscripten: it suspends \
         on the host event loop, which needs the build to link `-sJSPI`. \
         Call `tick` from a host callback instead"
    );
}

#[cfg(not(all(target_os = "emscripten", not(target_feature = "atomics"))))]
fn assert_can_park() {}
