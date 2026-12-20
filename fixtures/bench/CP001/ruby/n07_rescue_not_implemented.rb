# frozen_string_literal: true

module Workers
  module Capabilities
    module_function

    # Process.fork raises NotImplementedError on platforms without fork(2).
    def fork_supported?
      pid = Process.fork { exit!(0) }
      Process.wait(pid)
      true
    rescue NotImplementedError
      false
    end

    def todo_count(queue)
      queue.size - queue.count(&:done?)
    end
  end
end
