from reports.export import export_csv


def test_export_writes_header_and_rows(tmp_path):
    target = tmp_path / "out.csv"
    rows = [("widget", 3), ("gadget", 0)]

    export_csv(rows, target)

    content = target.read_text(encoding="utf-8")
    assert content.splitlines() == ["name,qty", "widget,3", "gadget,0"]
