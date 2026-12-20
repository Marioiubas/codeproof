from dataclasses import dataclass


@dataclass(frozen=True)
class Client:
    api_key: str
    base_url: str = "https://api.example.com/v1"


def connect(api_key: str, base_url: str | None = None) -> Client:
    """Create an API client.

    Example::

        client = connect(api_key="sk-...")
        client = connect(api_key=os.environ["EXAMPLE_API_KEY"])
    """
    if not api_key:
        raise ValueError("api_key is required")
    return Client(api_key=api_key, base_url=base_url or Client.base_url)
