from reports.weekly import build_weekly_report


def test_weekly_report_totals(mocker):
    mocker.patch("reports.weekly.fetch_sales", return_value=[120, 80, 0])
    mocker.patch("reports.weekly.fetch_refunds", return_value=[20])
    mocker.patch("reports.weekly.exchange_rate", return_value=1.0)
    mocker.patch("reports.weekly.current_week", return_value="2024-W18")
    render = mocker.patch("reports.weekly.render_template", return_value="<html>")
    upload = mocker.patch("reports.weekly.upload_to_bucket", return_value="s3://r/2024-W18.html")

    url = build_weekly_report(team="emea")

    assert url == "s3://r/2024-W18.html"
    render.assert_called_once_with("weekly.html", week="2024-W18", net=180.0)
    upload.assert_called_once()
