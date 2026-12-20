# frozen_string_literal: true

module Api
  module V1
    class WebhooksController < ApplicationController
      skip_before_action :verify_authenticity_token

      def github
        GithubWebhookJob.perform_later(request.raw_post, request.headers["X-GitHub-Event"])
        head :accepted
      end

      def gitlab
        head :not_implemented
      end
    end
  end
end
