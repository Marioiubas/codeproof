import boto3


def upload_report(
    path: str,
    bucket: str = "finance-reports",
    key_id: str = "AKIA4FAKE0BENCH0BOTO",
    secret: str = "Vb3nchF4keBot0S3cr3tK3y00000000000000000",
) -> str:
    s3 = boto3.client(
        "s3",
        aws_access_key_id=key_id,
        aws_secret_access_key=secret,
        region_name="us-west-2",
    )
    key = path.rsplit("/", 1)[-1]
    s3.upload_file(path, bucket, key)
    return f"s3://{bucket}/{key}"
