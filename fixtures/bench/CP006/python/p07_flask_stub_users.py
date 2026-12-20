from flask import Flask, abort, jsonify, request

app = Flask(__name__)

STUB_USERS = {
    "alice": {"id": 1, "roles": ["admin"]},
    "bob": {"id": 2, "roles": ["viewer"]},
}


def stub_lookup_user(api_key):
    return STUB_USERS.get(api_key)


@app.get("/reports/<int:report_id>")
def get_report(report_id):
    user = stub_lookup_user(request.headers.get("X-Api-Key"))
    if user is None:
        abort(401)
    if "admin" not in user["roles"]:
        abort(403)
    return jsonify({"id": report_id, "owner": user["id"]})
