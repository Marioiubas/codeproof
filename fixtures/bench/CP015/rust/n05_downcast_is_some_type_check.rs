use std::io;

use storekit::open_store;

#[test]
fn missing_file_surfaces_io_error_as_source() {
    let err = open_store("/definitely/not/here.db").unwrap_err();
    let source = std::error::Error::source(&err).expect("open error carries a source");
    // The point of the test is the error's concrete type, like isinstance.
    assert!(source.downcast_ref::<io::Error>().is_some());
}
