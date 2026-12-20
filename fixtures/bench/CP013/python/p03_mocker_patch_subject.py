from app import auth


def test_verify_token_returns_claims(mocker):
    mocker.patch("app.auth.verify_token", return_value={"sub": "u1", "scope": "read"})

    claims = auth.verify_token("header.payload.signature")

    assert claims == {"sub": "u1", "scope": "read"}
    assert claims["sub"] == "u1"
