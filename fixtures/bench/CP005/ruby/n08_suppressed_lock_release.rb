module Reports
  class ExportLock
    def initialize(redis, key)
      @redis = redis
      @key = key
    end

    def release
      @redis.del(@key)
    # codeproof:ignore[swallowed_error] lock has a 60s TTL; a failed release only delays the next export
    rescue Redis::BaseError
    end
  end
end
