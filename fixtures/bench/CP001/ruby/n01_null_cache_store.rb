# frozen_string_literal: true

require "active_support/inspect_backport"

module ActiveSupport
  module Cache
    # Null \Cache \Store
    # ==================
    #
    # A cache store implementation which doesn't actually store anything. Useful in
    # development and test environments where you don't want caching turned on but
    # need to go through the caching interface.
    #
    # This cache does implement the local cache strategy, so values will actually
    # be cached inside blocks that utilize this strategy. See
    # ActiveSupport::Cache::Strategy::LocalCache for more details.
    class NullStore < Store
      prepend Strategy::LocalCache

      # Advertise cache versioning support.
      #
      #: () -> bool
      def self.supports_cache_versioning?
        true
      end

      def clear(options = nil)
      end

      def cleanup(options = nil)
      end

      def increment(name, amount = 1, **options)
      end

      def decrement(name, amount = 1, **options)
      end

      def delete_matched(matcher, options = nil)
      end

    end
  end
end
