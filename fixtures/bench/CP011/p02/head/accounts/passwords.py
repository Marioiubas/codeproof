def classify_password(pw: str) -> str:
    if len(pw) < 12:
        return "too_short"
    if pw.lower() == pw:
        return "needs_uppercase"
    return "ok"
