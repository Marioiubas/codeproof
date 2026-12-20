module Billing
  class WebhookProcessor
    def initialize(store)
      @store = store
    end

    def call(payload)
      begin
        event = JSON.parse(payload)
        @store.apply(event.fetch("type"), event.fetch("data"))
      rescue JSON::ParserError, KeyError => e
        # ignore
      end
      true
    end
  end
end
