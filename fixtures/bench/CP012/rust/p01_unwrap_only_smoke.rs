use deploykit::config::parse_config;

const SRC: &str = r#"
[service]
name = "billing"
replicas = 3
"#;

#[test]
fn parses_service_section() {
    parse_config(SRC).unwrap();
}
