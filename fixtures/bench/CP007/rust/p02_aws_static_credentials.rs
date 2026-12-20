use aws_credential_types::Credentials;
use aws_sdk_s3::config::{Builder, Region};
use aws_sdk_s3::Client;

pub fn archive_client() -> Client {
    let creds = Credentials::new(
        "AKIA2BENCH0FAKE0KEY0",
        "q9Fb3nchF4keS3cr3tAcc3ssK3y0000000000000",
        None,
        None,
        "archive-static",
    );
    let config = Builder::new()
        .region(Region::new("eu-west-1"))
        .credentials_provider(creds)
        .build();
    Client::from_conf(config)
}
