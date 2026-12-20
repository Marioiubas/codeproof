from basic import TestBase

from pywps.app.Service import _validate_file_input
from pywps.exceptions import FileURLNotSupported


class ServiceTest(TestBase):

    def test_validate_file_input(self):
        try:
            _validate_file_input(href="file:///private/space/test.txt")
        except FileURLNotSupported:
            self.assertTrue(True)
        else:
            self.assertTrue(False, 'should raise exception FileURLNotSupported')

