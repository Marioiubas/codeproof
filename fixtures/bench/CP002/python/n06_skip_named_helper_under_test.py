from textproc.scanner import skip_bom, skip_whitespace


def test_skip_whitespace_stops_at_first_token():
    text = "  \t\n  value"
    assert skip_whitespace(text, 0) == 6


def test_skip_bom_strips_utf8_marker():
    data = b"\xef\xbb\xbfhello"
    assert skip_bom(data) == b"hello"


def test_skip_bom_leaves_plain_bytes_alone():
    assert skip_bom(b"hello") == b"hello"
