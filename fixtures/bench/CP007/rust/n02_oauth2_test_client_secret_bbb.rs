use crate::basic::BasicClient;
use crate::{AuthUrl, ClientId, ClientSecret, EndpointNotSet, EndpointSet, TokenUrl};

pub(crate) fn new_client(
) -> BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet> {
    BasicClient::new(ClientId::new("aaa".to_string()))
        .set_auth_uri(AuthUrl::new("https://example.com/auth".to_string()).unwrap())
        .set_token_uri(TokenUrl::new("https://example.com/token".to_string()).unwrap())
        .set_client_secret(ClientSecret::new("bbb".to_string()))
}
