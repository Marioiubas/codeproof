package config

// Environment variables that will be read for configuration values.
const (
	awsAccessKeyIDEnv = "AWS_ACCESS_KEY_ID"
	awsAccessKeyEnv   = "AWS_ACCESS_KEY"

	awsSecretAccessKeyEnv = "AWS_SECRET_ACCESS_KEY"
	awsSecretKeyEnv       = "AWS_SECRET_KEY"

	awsSessionTokenEnv = "AWS_SESSION_TOKEN"

	awsContainerCredentialsFullURIEnv     = "AWS_CONTAINER_CREDENTIALS_FULL_URI"
	awsContainerCredentialsRelativeURIEnv = "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI"
	awsContainerAuthorizationTokenEnv     = "AWS_CONTAINER_AUTHORIZATION_TOKEN"

)
