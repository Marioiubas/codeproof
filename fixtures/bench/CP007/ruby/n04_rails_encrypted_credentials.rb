# frozen_string_literal: true

Rails.application.configure do
  config.x.stripe.secret_key = Rails.application.credentials.dig(:stripe, :secret_key)
  config.x.github.token = Rails.application.credentials.github_token
end

Stripe.api_key = Rails.configuration.x.stripe.secret_key
