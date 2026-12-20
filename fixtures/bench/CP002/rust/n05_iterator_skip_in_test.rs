use csv_lite::Reader;

#[test]
fn header_row_is_skipped_when_requested() {
    let data = "id,name\n1,alpha\n2,beta\n";
    let rows: Vec<Vec<String>> = Reader::new(data.as_bytes())
        .records()
        .skip(1)
        .map(|r| r.unwrap())
        .collect();

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], vec!["1".to_string(), "alpha".to_string()]);
    assert_eq!(rows[1][1], "beta");
}
