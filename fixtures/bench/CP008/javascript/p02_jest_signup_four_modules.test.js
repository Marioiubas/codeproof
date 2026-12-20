const axios = require('axios');
const db = require('../src/db');
const queue = require('../src/queue');
const logger = require('../src/logger');
const { signup } = require('../src/signup');

jest.mock('axios');
jest.mock('../src/db');
jest.mock('../src/queue');
jest.mock('../src/logger');

test('signup verifies the email, stores the user and enqueues onboarding', async () => {
  axios.post.mockResolvedValue({ data: { deliverable: true } });
  db.users.insert.mockResolvedValue({ id: 42 });
  db.users.findByEmail.mockResolvedValue(null);
  queue.enqueue.mockResolvedValue('job-1');
  logger.info.mockImplementation(() => {});

  const result = await signup({ email: 'ada@example.com', name: 'Ada' });

  expect(result).toEqual({ id: 42, onboardingJob: 'job-1' });
  expect(queue.enqueue).toHaveBeenCalledWith('onboarding', { userId: 42 });
});
