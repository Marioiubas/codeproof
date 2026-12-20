from unittest.mock import MagicMock, patch

from app import create_app


def test_profile_view_renders_cached_profile():
    app = create_app({"TESTING": True})
    db = MagicMock()
    cache = MagicMock()
    auth = MagicMock()
    avatar_service = MagicMock()
    auth.current_user.return_value = MagicMock(id=5, name="Ada")
    cache.get.return_value = None
    db.session.get.return_value = MagicMock(id=5, bio="Engineer", followers=12)
    avatar_service.url_for.return_value = "https://cdn.example/a/5.png"

    with patch("app.views.profile.db", db), patch("app.views.profile.cache", cache), patch(
        "app.views.profile.auth", auth
    ), patch("app.views.profile.avatars", avatar_service):
        response = app.test_client().get("/profile")

    assert response.status_code == 200
    assert b"Engineer" in response.data
    cache.set.assert_called_once()
