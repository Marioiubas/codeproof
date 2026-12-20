import os

import httpx

LLM_URL = os.environ.get("LLM_URL", "")


async def mock_llm_complete(prompt: str) -> str:
    return "Thanks for reaching out! A support agent will follow up shortly."


async def real_llm_complete(prompt: str) -> str:
    async with httpx.AsyncClient(timeout=30) as client:
        resp = await client.post(LLM_URL, json={"prompt": prompt})
        resp.raise_for_status()
        return resp.json()["text"]


async def draft_reply(ticket_body: str) -> str:
    complete = real_llm_complete if LLM_URL else mock_llm_complete
    return await complete(f"Draft a reply to this support ticket:\n{ticket_body}")
