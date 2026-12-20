use std::io::Write;
use std::net::TcpStream;

pub fn send_heartbeat(stream: &mut TcpStream, seq: u32) -> bool {
    match stream.write_all(&seq.to_be_bytes()) {
        Ok(()) => {}
        Err(err) => {
            eprintln!("heartbeat {seq} failed: {err}");
            return false;
        }
    }
    true
}
