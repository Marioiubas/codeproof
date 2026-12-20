# frozen_string_literal: true

module Changelog
  class Publisher
    def initialize
      @token = ENV.fetch('GITHUB_TOKEN', 'ghp_9FAKEbench0ruby0fallback0token000000')
    end

    def headers
      { 'Authorization' => "Bearer #{@token}", 'Accept' => 'application/vnd.github+json' }
    end
  end
end
