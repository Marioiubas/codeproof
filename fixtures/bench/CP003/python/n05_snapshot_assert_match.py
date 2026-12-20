from report.render import render_markdown_report


def test_render_markdown_report(snapshot, sample_run):
    snapshot.snapshot_dir = "tests/snapshots"
    rendered = render_markdown_report(sample_run, include_timings=False)
    snapshot.assert_match(rendered, "report.md")
