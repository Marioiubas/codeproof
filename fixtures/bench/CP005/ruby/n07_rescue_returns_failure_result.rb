module Geo
  class Lookup
    Result = Struct.new(:ok, :country, :error, keyword_init: true)

    def initialize(client)
      @client = client
    end

    def call(ip)
      Result.new(ok: true, country: @client.country_for(ip))
    rescue Timeout::Error, SocketError => e
      Result.new(ok: false, error: e)
    end
  end
end
