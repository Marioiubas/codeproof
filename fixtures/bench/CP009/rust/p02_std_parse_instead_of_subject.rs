use palette::color::Rgb;

#[test]
fn parses_hex_color_channels() {
    let hex = "ff8800";
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap();
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap();
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap();

    assert_eq!((r, g, b), (255, 136, 0));
}
