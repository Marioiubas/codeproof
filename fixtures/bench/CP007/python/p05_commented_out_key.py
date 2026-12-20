import os

import anthropic

# ANTHROPIC_API_KEY = "sk-ant-api03-FAKEbench0commented0out0key000000000000000000000000"
ANTHROPIC_API_KEY = os.environ["ANTHROPIC_API_KEY"]

client = anthropic.Anthropic(api_key=ANTHROPIC_API_KEY)


def classify(ticket: str) -> str:
    message = client.messages.create(
        model="claude-haiku-4-5",
        max_tokens=16,
        messages=[{"role": "user", "content": f"Label this ticket: {ticket}"}],
    )
    return message.content[0].text
