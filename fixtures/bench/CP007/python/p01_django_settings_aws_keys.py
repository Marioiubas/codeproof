from pathlib import Path

BASE_DIR = Path(__file__).resolve().parent.parent

DEBUG = False
ALLOWED_HOSTS = ["shop.example.com"]

STORAGES = {
    "default": {"BACKEND": "storages.backends.s3.S3Storage"},
    "staticfiles": {"BACKEND": "storages.backends.s3.S3Storage"},
}

AWS_STORAGE_BUCKET_NAME = "shop-media-prod"
AWS_S3_REGION_NAME = "eu-central-1"
AWS_ACCESS_KEY_ID = "AKIA3FAKE0BENCH0DJGO"
AWS_SECRET_ACCESS_KEY = "Pb3nchF4keDjang0S3cr3t000000000000000000"
