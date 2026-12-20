from slack_sdk import WebClient
from slack_sdk.errors import SlackApiError

slack = WebClient(token="xoxb-000000000002-000000000002-FAKEbenchPYTHONtoken00")


def announce_deploy(service: str, version: str) -> bool:
    try:
        slack.chat_postMessage(channel="#deploys", text=f"{service} {version} is live")
    except SlackApiError as exc:
        raise RuntimeError(f"slack post failed: {exc.response['error']}") from exc
    return True
