# frozen_string_literal: true

require 'openai'

class ProductCopywriter
  CLIENT = OpenAI::Client.new(
    access_token: 'sk-8bench8FAKE8ruby8copywriter8value888888888888888888',
    request_timeout: 30
  )

  def describe(product)
    response = CLIENT.chat(
      parameters: {
        model: 'gpt-4o-mini',
        messages: [{ role: 'user', content: "Write a product blurb for #{product.name}" }]
      }
    )
    response.dig('choices', 0, 'message', 'content')
  end
end
