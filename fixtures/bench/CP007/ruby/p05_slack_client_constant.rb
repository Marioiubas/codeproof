# frozen_string_literal: true

require 'slack-ruby-client'

module Deploys
  class Announcer
    BOT_TOKEN = 'xoxb-000000000006-000000000006-FAKEbenchRUBYtoken000'

    def initialize(channel: '#deploys')
      @channel = channel
      @client = Slack::Web::Client.new(token: BOT_TOKEN)
    end

    def announce(service, version)
      @client.chat_postMessage(channel: @channel, text: "#{service} #{version} deployed")
    end
  end
end
