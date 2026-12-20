import secrets_util


def test_tokens_are_not_reused():
    assert secrets_util.new_token() != secrets_util.new_token()
