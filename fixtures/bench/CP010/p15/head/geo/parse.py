def parse_point(text):
    lat, lon = (float(p) for p in text.split(","))
    if not (-90 <= lat <= 90 and -180 <= lon <= 180):
        raise ValueError(f"out of range: {text}")
    return lat, lon
