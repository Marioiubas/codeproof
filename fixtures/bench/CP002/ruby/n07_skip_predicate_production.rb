# frozen_string_literal: true

module Middleware
  # Skips request logging for health checks and static assets.
  class QuietLogger
    SKIPPED_PREFIXES = ["/health", "/assets/"].freeze

    def initialize(app, logger)
      @app = app
      @logger = logger
    end

    def call(env)
      started = Process.clock_gettime(Process::CLOCK_MONOTONIC)
      status, headers, body = @app.call(env)
      unless skip?(env["PATH_INFO"])
        elapsed = Process.clock_gettime(Process::CLOCK_MONOTONIC) - started
        @logger.info(format("%s %s %d %.1fms", env["REQUEST_METHOD"], env["PATH_INFO"], status, elapsed * 1000))
      end
      [status, headers, body]
    end

    def skip?(path)
      SKIPPED_PREFIXES.any? { |prefix| path.start_with?(prefix) }
    end
  end
end
