class StubEmailTransport {
  constructor(logger) {
    this.logger = logger;
  }

  async sendMail({ to, subject }) {
    this.logger.info(`email to ${to}: ${subject}`);
    return { messageId: `stub-${Date.now()}`, accepted: [to], rejected: [] };
  }
}

function createTransport(logger) {
  return new StubEmailTransport(logger);
}

module.exports = { createTransport };
