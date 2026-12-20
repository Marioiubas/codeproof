from hypothesis import given, strategies as st

from csvkit_lite import parse_row


@given(st.lists(st.text(alphabet=st.characters(blacklist_categories=("Cs",))), max_size=8))
def test_parse_row_handles_arbitrary_fields(fields):
    line = ",".join('"' + f.replace('"', '""') + '"' for f in fields)
    row = parse_row(line)
    print(row)
