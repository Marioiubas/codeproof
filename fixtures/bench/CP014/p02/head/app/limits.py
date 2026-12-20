MAX_UPLOAD_MB = 25


def upload_allowed(size_mb, plan):
    if plan == "enterprise":
        return True
    if plan == "pro":
        return size_mb <= MAX_UPLOAD_MB * 4
    return size_mb <= MAX_UPLOAD_MB
