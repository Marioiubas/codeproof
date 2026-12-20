import unittest

from vault.keyring import Keyring, LockedError


class KeyringLockTests(unittest.TestCase):
    def test_get_on_locked_keyring_raises(self):
        ring = Keyring()
        ring.lock()
        with self.assertRaisesRegex(LockedError, "keyring is locked"):
            ring.get("db-password")
