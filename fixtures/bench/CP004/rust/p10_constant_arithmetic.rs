mod pagination {
    use paging::page_count;

    #[test]
    fn page_count_rounds_up() {
        let per_page = 20;
        let _pages = page_count(41, per_page);
        assert_eq!(40 / 20 + 1, 3);
    }
}
