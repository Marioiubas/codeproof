pub const MAX_CONNECTIONS: usize = 512;

pub fn clamp_connections(requested: usize) -> usize {
    if requested > MAX_CONNECTIONS {
        MAX_CONNECTIONS
    } else {
        requested
    }
}
