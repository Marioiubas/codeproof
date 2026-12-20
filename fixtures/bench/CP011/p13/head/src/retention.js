const DAY_MS = 24 * 60 * 60 * 1000;

function retentionDays(plan) {
  return { free: 7, team: 90, enterprise: 365 }[plan];
}

function isPurgeable(createdAt, now, plan) {
  if (now - createdAt > retentionDays(plan) * DAY_MS) {
    return true;
  }
  return false;
}

module.exports = { retentionDays, isPurgeable };
