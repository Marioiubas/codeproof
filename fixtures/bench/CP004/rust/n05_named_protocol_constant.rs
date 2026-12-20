use h2_frames::{DEFAULT_MAX_FRAME_SIZE, MAX_MAX_FRAME_SIZE};

#[test]
fn frame_size_limits_match_rfc_7540() {
    assert_eq!(DEFAULT_MAX_FRAME_SIZE, 16_384);
    assert_eq!(MAX_MAX_FRAME_SIZE, (1 << 24) - 1);
}
