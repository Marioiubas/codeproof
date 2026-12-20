#[test]
fn can_parse_and_provide_defaults_for_partial_fields() {
    let _ = env_logger::try_init();
    let query = Query::from_params("");

    match query.include {
        None => assert!(true),
        Some(_) => assert!(false),
    }

    match query.fields {
        None => assert!(false),
        Some(_) => assert!(true),
    }

    match query.page {
        None => assert!(false),
        Some(page) => {
            assert_eq!(page.size, 0);
            assert_eq!(page.number, 0);
        }
    }

    match query.sort {
        None => assert!(true),
        Some(_) => assert!(false),
    }

    match query.filter {
        None => assert!(true),
        Some(_) => assert!(false),
    }
}
