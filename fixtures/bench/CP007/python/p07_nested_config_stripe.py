CONFIG = {
    "database": {"host": "db.internal", "port": 5432, "name": "orders"},
    "stripe": {
        "publishable_key": "pk_live_0FAKEbench0publishable00000000",
        "secret_key": "sk_live_0FAKEbench0python0secret0000",
        "webhook_secret": "whsec_0FAKEbench0webhook0secret00000",
    },
    "features": {"new_checkout": True},
}


def stripe_secret() -> str:
    return CONFIG["stripe"]["secret_key"]
