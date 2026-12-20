from typing import Any

import httpx


async def fetch_all_invoices(client: httpx.AsyncClient, customer: str, paginate: bool = False) -> list[dict[str, Any]]:
    if paginate:
        raise NotImplementedError("TODO: follow the next_cursor links")
    resp = await client.get("/v1/invoices", params={"customer": customer})
    resp.raise_for_status()
    return resp.json()["data"]
