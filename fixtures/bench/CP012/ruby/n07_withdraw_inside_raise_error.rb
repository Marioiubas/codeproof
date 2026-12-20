require "bank/account"

RSpec.describe Bank::Account do
  subject(:account) { described_class.new(balance: 100) }

  it "refuses to overdraw and keeps the balance" do
    expect { account.withdraw(500) }
      .to raise_error(Bank::InsufficientFunds, "short by 400")

    expect(account.balance).to eq(100)
  end
end
