from reports.report import Report


def test_render_formats_rows_as_table(mocker):
    mocker.patch.object(
        Report,
        "_load_rows",
        return_value=[("apples", 3), ("pears", 12)],
    )

    output = Report("fruit").render()

    assert output == "fruit\napples   3\npears   12"
