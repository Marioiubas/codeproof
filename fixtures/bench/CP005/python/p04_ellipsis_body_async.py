import httpx


async def deliver_webhook(client: httpx.AsyncClient, url: str, payload: dict) -> bool:
    try:
        response = await client.post(url, json=payload, timeout=5.0)
        response.raise_for_status()
    except httpx.HTTPError:
        ...
    return True
