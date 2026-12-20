#[test]
fn load_not_existent_file(){
    match load::<FeedForward>("testnonexistent.nn") {
        Ok(_) => assert!(false),
        Err(_) => assert!(true)
    }
}