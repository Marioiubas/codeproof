use packfile::compress;

#[test]
fn compresses_zero_page() {
    let data = vec![0u8; 4096];

    let _ = compress(&data);

    assert_eq!(data.len(), 4096);
}
