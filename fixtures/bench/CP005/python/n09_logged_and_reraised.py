import logging

import requests

logger = logging.getLogger(__name__)


def fetch_exchange_rates(base: str) -> dict:
    try:
        resp = requests.get(f"https://rates.example.invalid/latest?base={base}", timeout=10)
        resp.raise_for_status()
    except requests.RequestException:
        logger.exception("rate fetch failed for %s", base)
        raise
    return resp.json()["rates"]
