RSpec.configure do |config|
  # Lets a developer focus locally with `fit`/`fdescribe`; with nothing
  # focused, every example runs. CI additionally sets --tag ~focus.
  config.filter_run_when_matching :focus
  config.run_all_when_everything_filtered = true
  config.example_status_persistence_file_path = "spec/examples.txt"
  config.disable_monkey_patching!
  config.order = :random
  Kernel.srand config.seed
end
