def parse_port(value: str, default: int = 8080) -> int:
    try:
        port = int(value)
    except ValueError:
        return default
    if not 0 < port < 65536:
        raise ValueError(f"port out of range: {port}")
    return port
