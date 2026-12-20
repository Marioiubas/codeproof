from fastapi.testclient import TestClient

from app.main import app

client = TestClient(app)


def test_list_items_honours_skip_and_limit():
    response = client.get("/items/", params={"skip": 2, "limit": 3})
    assert response.status_code == 200
    ids = [item["id"] for item in response.json()]
    assert ids == [3, 4, 5]


def test_negative_skip_is_rejected():
    response = client.get("/items/", params={"skip": -1})
    assert response.status_code == 422
    assert response.json()["detail"][0]["loc"] == ["query", "skip"]
