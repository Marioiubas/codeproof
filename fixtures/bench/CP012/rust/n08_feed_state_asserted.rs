use csvstream::Reader;

const INPUT: &str = "a,b\n1,2\n3,4\n";

#[test]
fn feed_counts_records() {
    let mut reader = Reader::new();
    for line in INPUT.lines() {
        reader.feed(line);
    }

    assert_eq!(reader.records_seen(), 3);
    assert_eq!(reader.headers(), Some(&["a".to_string(), "b".to_string()][..]));
}
