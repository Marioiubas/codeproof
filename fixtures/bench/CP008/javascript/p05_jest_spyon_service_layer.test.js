const userRepo = require('../src/repos/user-repo');
const billing = require('../src/billing');
const mailer = require('../src/mailer');
const auditLog = require('../src/audit-log');
const featureFlags = require('../src/feature-flags');
const { cancelSubscription } = require('../src/subscriptions');

describe('cancelSubscription', () => {
  afterEach(() => jest.restoreAllMocks());

  it('refunds the unused period and notifies the user', async () => {
    jest.spyOn(userRepo, 'findById').mockResolvedValue({ id: 'u1', email: 'u1@example.com', plan: 'pro' });
    jest.spyOn(billing, 'currentPeriod').mockResolvedValue({ daysLeft: 10, dailyRate: 3 });
    const refund = jest.spyOn(billing, 'refund').mockResolvedValue({ id: 'rf_1' });
    jest.spyOn(userRepo, 'update').mockResolvedValue(undefined);
    const send = jest.spyOn(mailer, 'send').mockResolvedValue(undefined);
    jest.spyOn(auditLog, 'write').mockResolvedValue(undefined);
    jest.spyOn(featureFlags, 'isEnabled').mockReturnValue(true);

    await cancelSubscription('u1');

    expect(refund).toHaveBeenCalledWith('u1', 30);
    expect(send).toHaveBeenCalledWith('u1@example.com', 'subscription-cancelled', { refundId: 'rf_1' });
  });
});
