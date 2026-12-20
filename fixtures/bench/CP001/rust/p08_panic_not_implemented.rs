use std::collections::HashMap;

pub enum Compression {
    None,
    Gzip,
    Zstd,
}

pub fn compress(input: &[u8], codec: Compression) -> Vec<u8> {
    match codec {
        Compression::None => input.to_vec(),
        Compression::Gzip => gzip_bytes(input),
        Compression::Zstd => panic!("zstd compression is not implemented yet"),
    }
}

fn gzip_bytes(input: &[u8]) -> Vec<u8> {
    use flate2::{write::GzEncoder, Compression as Level};
    use std::io::Write;
    let mut enc = GzEncoder::new(Vec::new(), Level::default());
    enc.write_all(input).expect("writing to a Vec cannot fail");
    enc.finish().expect("finishing a Vec cannot fail")
}

pub fn codec_names() -> HashMap<&'static str, Compression> {
    HashMap::from([("none", Compression::None), ("gzip", Compression::Gzip), ("zstd", Compression::Zstd)])
}
