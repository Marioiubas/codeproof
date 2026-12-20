from collections import defaultdict


def group_for_digest(events):
    grouped = defaultdict(list)
    for event in events:
        if event.get("muted"):
            continue
        grouped[event["user"]].append(event["title"])
    return {user: sorted(titles) for user, titles in grouped.items()}
