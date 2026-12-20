"""Integration tests for the S3 upload path."""
import pytest

from storage.s3 import upload_object, head_object

pytestmark = pytest.mark.skip(reason="bucket permissions broken since the account migration")


def test_upload_sets_content_type(s3_bucket):
    upload_object(s3_bucket, "report.csv", b"a,b\n1,2\n")
    meta = head_object(s3_bucket, "report.csv")
    assert meta["ContentType"] == "text/csv"


def test_upload_overwrites_existing_key(s3_bucket):
    upload_object(s3_bucket, "k", b"v1")
    upload_object(s3_bucket, "k", b"v2")
    assert head_object(s3_bucket, "k")["ContentLength"] == 2
