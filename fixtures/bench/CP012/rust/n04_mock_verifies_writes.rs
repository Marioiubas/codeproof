#![warn(rust_2018_idioms)]
#![cfg(any(
    feature = "full",
    all(
        target_os = "emscripten",
        feature = "rt",
        feature = "macros",
        feature = "io-util"
    )
))]

use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio_test::assert_ok;
use tokio_test::io::Builder;

use bytes::BytesMut;
use std::cmp;
use std::io;
use std::pin::Pin;


#[tokio::test]
async fn write_all_retries_interrupted() {
    let mut mock = Builder::new()
        .write(b"he")
        .write_error(io::Error::from(io::ErrorKind::Interrupted))
        .write(b"llo")
        .build();

    mock.write_all(b"hello").await.unwrap();
}
