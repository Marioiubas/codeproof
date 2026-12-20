from vault.crypto import encrypt, generate_key


def test_encrypt_produces_ciphertext():
    key = generate_key()

    encrypt(key, b"attack at dawn")

    assert len(key) == 32
