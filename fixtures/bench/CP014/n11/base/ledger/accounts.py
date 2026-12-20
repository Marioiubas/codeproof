CHART = {
    "1000": "Cash",
    "4000": "Revenue",
}


def account_name(code):
    return CHART.get(code, "Unknown")
