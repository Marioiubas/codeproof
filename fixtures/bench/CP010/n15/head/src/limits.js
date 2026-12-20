const PLAN_LIMITS = { free: 10 * 1024 * 1024, pro: 2 * 1024 * 1024 * 1024 };

function checkUpload(plan, bytes) {
  const limit = PLAN_LIMITS[plan];
  if (limit === undefined) {
    return { ok: false, reason: 'unknown-plan' };
  }
  return bytes <= limit ? { ok: true } : { ok: false, reason: 'too-large' };
}

module.exports = { checkUpload, PLAN_LIMITS };
