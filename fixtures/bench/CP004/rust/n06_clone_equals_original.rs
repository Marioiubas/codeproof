use config::Settings;

#[test]
fn cloned_settings_compare_equal() {
    let original = Settings::builder().port(8080).workers(4).build();
    let copy = original.clone();
    assert_eq!(copy, original);
    assert_eq!(copy.port(), 8080);
}
