# frozen_string_literal: true

module RuboCop
  module Cop
    module Security
      # Flags string literals that look like credentials.
      class CredentialLiteral < Base
        MSG = 'Do not commit %<kind>s literals; load them from ENV.'
        PATTERNS = {
          'GitHub token' => /\Agh[pousr]_[A-Za-z0-9]{36}\z/,
          'AWS access key' => /\AAKIA[0-9A-Z]{16}\z/,
          'OpenAI key' => /\Ask-[A-Za-z0-9_-]{20,}\z/
        }.freeze

        def on_str(node)
          kind, = PATTERNS.find { |_, re| re.match?(node.value) }
          add_offense(node, message: format(MSG, kind: kind)) if kind
        end
      end
    end
  end
end
