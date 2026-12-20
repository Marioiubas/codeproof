from openai import OpenAI

_client = OpenAI(api_key="sk-proj-1bench1FAKE1python1corpus1value1111111111111111")


def summarize(text: str) -> str:
    response = _client.chat.completions.create(
        model="gpt-4o-mini",
        messages=[
            {"role": "system", "content": "Summarize in two sentences."},
            {"role": "user", "content": text},
        ],
    )
    return response.choices[0].message.content or ""
