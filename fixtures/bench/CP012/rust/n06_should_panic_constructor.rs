use fraction::Ratio;

#[test]
#[should_panic(expected = "denominator must be non-zero")]
fn zero_denominator_panics() {
    Ratio::new(1, 0);
}
