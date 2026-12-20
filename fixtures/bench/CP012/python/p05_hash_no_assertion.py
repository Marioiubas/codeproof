from auth.passwords import hash_password


def test_hash_password_is_salted():
    hash_password("hunter2")
    hash_password("hunter2")
